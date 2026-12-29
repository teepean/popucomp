use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::thread;
use std::time::{Duration, Instant};

use pop_sim::protocol::{
    decode_frame, encode_frame, verify_turn_packet, Handshake22, ProtocolError, SubCmd7, SubCmd8,
    TurnPacket5, WireFrame,
};
use pop_sim::types::{Command, GameOptions, PlayerPerm, Side};
use pop_sim::GameState;

pub const DEFAULT_TURN_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_READ_BUF: usize = 65_536;
const MAX_WRITE_BUF: usize = 65_536;

pub type SideChannelBatch = (Vec<SubCmd7>, Vec<SubCmd8>, Vec<String>);

#[derive(Debug)]
pub enum NetError {
    Io(io::Error),
    Protocol(ProtocolError),
    Disconnected,
    Desync {
        expected_prng_lo: u8,
        actual_prng_lo: u8,
    },
    BadChecksum {
        expected: u8,
        actual: u8,
    },
    HandshakeMismatch(String),
    Timeout,
    NotConnected,
}

impl NetError {
    pub const fn banner(&self) -> &'static str {
        match self {
            Self::Desync { .. } | Self::BadChecksum { .. } | Self::HandshakeMismatch(_) => {
                "INCOMPATIBLE LANDSCAPE ERROR"
            }
            _ => "CONNECTION LOST",
        }
    }
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "network I/O error: {e}"),
            Self::Protocol(e) => write!(f, "protocol error: {e}"),
            Self::Disconnected => write!(f, "peer disconnected"),
            Self::Desync {
                expected_prng_lo,
                actual_prng_lo,
            } => write!(
                f,
                "PRNG desync: expected 0x{expected_prng_lo:02x}, got 0x{actual_prng_lo:02x}"
            ),
            Self::BadChecksum { expected, actual } => {
                write!(
                    f,
                    "bad turn checksum: expected 0x{expected:02x}, got 0x{actual:02x}"
                )
            }
            Self::HandshakeMismatch(msg) => write!(f, "handshake mismatch: {msg}"),
            Self::Timeout => write!(f, "network timeout"),
            Self::NotConnected => write!(f, "not connected"),
        }
    }
}

impl std::error::Error for NetError {}

pub struct TcpLockstep {
    listener: Option<TcpListener>,
    stream: Option<TcpStream>,
    local_addr: Option<SocketAddr>,
    handshake_sent: bool,
    peer_eof: bool,
    read_buf: Vec<u8>,
    write_buf: VecDeque<u8>,
    pending_handshake: Option<Handshake22>,
    pending_turns: VecDeque<TurnPacket5>,
    pending_sub7: VecDeque<SubCmd7>,
    pending_sub8: VecDeque<SubCmd8>,
    pending_chat: VecDeque<String>,
    turn_timeout: Duration,
}

fn configure_stream(stream: &TcpStream) -> Result<(), NetError> {
    stream.set_nodelay(true).map_err(NetError::Io)?;
    stream.set_nonblocking(true).map_err(NetError::Io)?;
    Ok(())
}

impl TcpLockstep {
    pub fn host(port: u16) -> Result<Self, NetError> {
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
        Self::host_addr(addr)
    }

    pub fn host_addr(addr: SocketAddr) -> Result<Self, NetError> {
        let listener = TcpListener::bind(addr).map_err(NetError::Io)?;
        listener.set_nonblocking(true).map_err(NetError::Io)?;
        let local_addr = listener.local_addr().ok();
        Ok(Self {
            listener: Some(listener),
            stream: None,
            local_addr,
            handshake_sent: false,
            peer_eof: false,
            read_buf: Vec::with_capacity(256),
            write_buf: VecDeque::with_capacity(256),
            pending_handshake: None,
            pending_turns: VecDeque::new(),
            pending_sub7: VecDeque::new(),
            pending_sub8: VecDeque::new(),
            pending_chat: VecDeque::new(),
            turn_timeout: DEFAULT_TURN_TIMEOUT,
        })
    }

    pub fn connect(addr: &str) -> Result<Self, NetError> {
        Self::connect_with_timeout(addr, DEFAULT_CONNECT_TIMEOUT)
    }

    pub fn connect_with_timeout(addr: &str, timeout: Duration) -> Result<Self, NetError> {
        let addrs: Vec<SocketAddr> = addr.to_socket_addrs().map_err(NetError::Io)?.collect();
        if addrs.is_empty() {
            return Err(NetError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no socket addresses resolved",
            )));
        }
        let mut last_err = None;
        let mut connected = None;
        for sock_addr in addrs {
            match TcpStream::connect_timeout(&sock_addr, timeout) {
                Ok(s) => {
                    connected = Some(s);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let stream = connected.ok_or_else(|| {
            NetError::Io(last_err.unwrap_or_else(|| io::Error::other("connect failed")))
        })?;
        configure_stream(&stream)?;
        let local_addr = stream.local_addr().ok();
        Ok(Self {
            listener: None,
            stream: Some(stream),
            local_addr,
            handshake_sent: false,
            peer_eof: false,
            read_buf: Vec::with_capacity(256),
            write_buf: VecDeque::with_capacity(256),
            pending_handshake: None,
            pending_turns: VecDeque::new(),
            pending_sub7: VecDeque::new(),
            pending_sub8: VecDeque::new(),
            pending_chat: VecDeque::new(),
            turn_timeout: DEFAULT_TURN_TIMEOUT,
        })
    }

    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local_addr
    }

    pub fn is_connected(&self) -> bool {
        self.stream.is_some()
    }

    pub fn pending_write_len(&self) -> usize {
        self.write_buf.len()
    }

    pub fn set_turn_timeout(&mut self, timeout: Duration) {
        self.turn_timeout = timeout;
    }

    fn try_accept(&mut self) -> Result<bool, NetError> {
        if self.stream.is_some() {
            return Ok(true);
        }
        let Some(listener) = self.listener.as_ref() else {
            return Err(NetError::NotConnected);
        };
        match listener.accept() {
            Ok((stream, _peer)) => {
                configure_stream(&stream)?;
                self.stream = Some(stream);
                self.listener = None;
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
            Err(e) => Err(NetError::Io(e)),
        }
    }

    /// Flushes queued outgoing bytes non-blockingly without sleeping.
    pub fn flush_writes(&mut self) -> Result<(), NetError> {
        if self.write_buf.is_empty() {
            return Ok(());
        }
        let Some(stream) = self.stream.as_mut() else {
            return Err(NetError::NotConnected);
        };
        while !self.write_buf.is_empty() {
            let chunk = self.write_buf.as_slices().0;
            match stream.write(chunk) {
                Ok(0) => {
                    self.stream = None;
                    self.peer_eof = true;
                    return Err(NetError::Disconnected);
                }
                Ok(n) => {
                    self.write_buf.drain(0..n);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::BrokenPipe
                            | io::ErrorKind::ConnectionReset
                            | io::ErrorKind::ConnectionAborted
                            | io::ErrorKind::UnexpectedEof
                    ) =>
                {
                    self.stream = None;
                    self.peer_eof = true;
                    return Err(NetError::Disconnected);
                }
                Err(e) => return Err(NetError::Io(e)),
            }
        }
        Ok(())
    }

    fn send_frame(&mut self, frame: &WireFrame) -> Result<(), NetError> {
        if self.stream.is_none() {
            return Err(NetError::NotConnected);
        }
        let encoded = encode_frame(frame).map_err(NetError::Protocol)?;
        if self.write_buf.len() + encoded.len() > MAX_WRITE_BUF {
            return Err(NetError::Timeout);
        }
        self.write_buf.extend(encoded);
        self.flush_writes()
    }

    fn poll_read_frames(&mut self) -> Result<(), NetError> {
        let mut disconnect_now = false;
        if let Some(stream) = self.stream.as_mut() {
            let mut scratch = [0u8; 1024];
            loop {
                match stream.read(&mut scratch) {
                    Ok(0) => {
                        self.peer_eof = true;
                        disconnect_now = true;
                        break;
                    }
                    Ok(n) => {
                        if self.read_buf.len() + n > MAX_READ_BUF {
                            return Err(NetError::Protocol(ProtocolError::InvalidPayloadLength {
                                tag: 0,
                                len: self.read_buf.len() + n,
                            }));
                        }
                        self.read_buf.extend_from_slice(&scratch[..n]);
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::ConnectionReset
                                | io::ErrorKind::ConnectionAborted
                                | io::ErrorKind::UnexpectedEof
                                | io::ErrorKind::BrokenPipe
                        ) =>
                    {
                        self.peer_eof = true;
                        disconnect_now = true;
                        break;
                    }
                    Err(e) => return Err(NetError::Io(e)),
                }
            }
        } else if !self.peer_eof {
            return Err(NetError::NotConnected);
        }

        if disconnect_now {
            self.stream = None;
        }

        loop {
            if self.read_buf.is_empty() {
                break;
            }
            match decode_frame(&self.read_buf) {
                Ok((frame, consumed)) => {
                    self.read_buf.drain(0..consumed);
                    match frame {
                        WireFrame::Handshake(h) => self.pending_handshake = Some(h),
                        WireFrame::Turn(t) => self.pending_turns.push_back(t),
                        WireFrame::Sub7(s) => self.pending_sub7.push_back(s),
                        WireFrame::Sub8(s) => self.pending_sub8.push_back(s),
                        WireFrame::ChatMsg(msg) => self.pending_chat.push_back(msg),
                    }
                }
                Err(ProtocolError::Truncated) => break,
                Err(e) => return Err(NetError::Protocol(e)),
            }
        }
        Ok(())
    }

    pub fn poll_handshake(
        &mut self,
        local_hs: Option<&Handshake22>,
    ) -> Result<Option<Handshake22>, NetError> {
        if let Some(h) = self.pending_handshake.take() {
            return Ok(Some(h));
        }
        if !self.peer_eof {
            if !self.try_accept()? {
                return Ok(None);
            }
            if let Some(hs) = local_hs {
                if !self.handshake_sent {
                    self.send_frame(&WireFrame::Handshake(*hs))?;
                    self.handshake_sent = true;
                }
            }
            if !self.write_buf.is_empty() {
                self.flush_writes()?;
            }
        }
        self.poll_read_frames()?;
        if let Some(h) = self.pending_handshake.take() {
            Ok(Some(h))
        } else if self.peer_eof {
            Err(NetError::Disconnected)
        } else {
            Ok(None)
        }
    }

    pub fn send_turn(&mut self, packet: &TurnPacket5) -> Result<(), NetError> {
        self.send_frame(&WireFrame::Turn(*packet))
    }

    pub fn poll_turn(&mut self, expected_prng_seed: u16) -> Result<Option<TurnPacket5>, NetError> {
        if self.stream.is_some() && !self.write_buf.is_empty() {
            self.flush_writes()?;
        }
        self.poll_read_frames()?;
        if let Some(pkt) = self.pending_turns.pop_front() {
            return match verify_turn_packet(&pkt, expected_prng_seed) {
                Ok(()) => Ok(Some(pkt)),
                Err(ProtocolError::Desync {
                    expected_prng_lo,
                    actual_prng_lo,
                }) => Err(NetError::Desync {
                    expected_prng_lo,
                    actual_prng_lo,
                }),
                Err(ProtocolError::BadChecksum { expected, actual }) => {
                    Err(NetError::BadChecksum { expected, actual })
                }
                Err(e) => Err(NetError::Protocol(e)),
            };
        }
        if self.peer_eof {
            Err(NetError::Disconnected)
        } else {
            Ok(None)
        }
    }

    pub fn exchange_turn(
        &mut self,
        local_cmd: Command,
        expected_prng_seed: u16,
    ) -> Result<Command, NetError> {
        let local_pkt = TurnPacket5::from_command(local_cmd, expected_prng_seed);
        self.send_turn(&local_pkt)?;
        let deadline = Instant::now() + self.turn_timeout;
        loop {
            if let Some(remote_pkt) = self.poll_turn(expected_prng_seed)? {
                return Ok(Command::from_wire(
                    remote_pkt.cmd,
                    remote_pkt.arg1,
                    remote_pkt.arg2,
                ));
            }
            if Instant::now() >= deadline {
                return Err(NetError::Timeout);
            }
            thread::sleep(Duration::from_micros(250));
        }
    }

    pub fn send_sub7(&mut self, sub: &SubCmd7) -> Result<(), NetError> {
        self.send_frame(&WireFrame::Sub7(*sub))
    }

    pub fn send_sub8(&mut self, sub: &SubCmd8) -> Result<(), NetError> {
        self.send_frame(&WireFrame::Sub8(*sub))
    }

    pub fn send_chat(&mut self, msg: &str) -> Result<(), NetError> {
        self.send_frame(&WireFrame::ChatMsg(msg.to_string()))
    }

    pub fn poll_side_channel(&mut self) -> Result<SideChannelBatch, NetError> {
        if self.stream.is_some() && !self.write_buf.is_empty() {
            self.flush_writes()?;
        }
        self.poll_read_frames()?;
        let s7: Vec<_> = self.pending_sub7.drain(..).collect();
        let s8: Vec<_> = self.pending_sub8.drain(..).collect();
        let ch: Vec<_> = self.pending_chat.drain(..).collect();
        if s7.is_empty() && s8.is_empty() && ch.is_empty() && self.peer_eof {
            return Err(NetError::Disconnected);
        }
        Ok((s7, s8, ch))
    }

    pub fn close(&mut self) {
        self.stream = None;
        self.listener = None;
        self.handshake_sent = false;
        self.peer_eof = false;
        self.read_buf.clear();
        self.write_buf.clear();
        self.pending_handshake = None;
        self.pending_turns.clear();
        self.pending_sub7.clear();
        self.pending_sub8.clear();
        self.pending_chat.clear();
    }
}

/// Builds a 22-byte handshake frame from `state`.
/// In OpenPopulous's `"OPOP"` v1 protocol (matching `ui.rs` `MP_SAVED_LAND`/`MP_THIS_LAND`),
/// `use_saved == true` encodes `use_this_landscape = 1` (keep both peers' already-loaded
/// saved landscape verified by `save_checksum`), while `use_saved == false` encodes `0`
/// (generate a fresh map from the host's seed and player rules).
pub fn handshake_from_state(
    state: &GameState,
    use_saved: bool,
    save_checksum: u16,
) -> Handshake22 {
    let p = &state.players[state.local_side.index()];
    Handshake22 {
        side: state.local_side as i16,
        map_seed: state.map_seed as i16,
        game_options: state.game_options.bits() as i16,
        aggression_inv: p.aggression_inv,
        options_flags: p.options_flags.bits() as i16,
        rate_inv: p.rate_inv,
        use_this_landscape: i16::from(use_saved),
        world_idx: state.world_idx as i16,
        paint_mode: i16::from(state.paint_mode),
        no_checking: 0,
        save_checksum: save_checksum as i16,
    }
}

pub fn apply_sub7_to_state(state: &mut GameState, sub: &SubCmd7) {
    let idx = (sub.target_side as usize).min(1);
    let p = &mut state.players[idx];
    p.options_flags = PlayerPerm(sub.options_flags);
    p.aggression_inv = (sub.aggression_inv as i16).clamp(1, 10);
    p.rate_inv = (sub.rate_inv as i16).clamp(1, 10);
}

pub fn apply_sub8_to_state(state: &mut GameState, sub: &SubCmd8) {
    state.game_options = GameOptions(sub.game_options);
    state.one_player = sub.one_player != 0;
    state.paint_mode = sub.paint_mode != 0;
    state.players[0].is_ai = sub.good_is_ai != 0;
    state.players[1].is_ai = sub.evil_is_ai != 0;
    state.surrender_side = match sub.surrender_side {
        0 => Some(Side::Good),
        1 => Some(Side::Evil),
        _ => None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::{IpAddr, Ipv4Addr};
    use std::thread;

    use pop_sim::protocol::{encode_frame, WireFrame};
    use pop_sim::types::{GameOptions, PlayerConfig, PlayerPerm, Side, WorldParams};

    fn make_2p_state(local_side: Side) -> GameState {
        let players = [
            PlayerConfig {
                is_ai: false,
                ..PlayerConfig::default()
            },
            PlayerConfig {
                is_ai: false,
                ..PlayerConfig::default()
            },
        ];
        GameState::new_custom(
            0x4242,
            WorldParams::default(),
            0,
            local_side,
            false,
            GameOptions::BUILD_NEAR_TOWNS,
            players,
        )
    }

    #[test]
    fn tcp_loopback_handshake_and_200_tick_lockstep() {
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        let mut host = TcpLockstep::host_addr(bind_addr).expect("bind host");
        let port = host.local_addr().expect("local addr").port();
        let connect_addr = format!("127.0.0.1:{port}");

        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let host_handle = thread::spawn(move || {
            let mut state = make_2p_state(Side::Evil);
            let hs = handshake_from_state(&state, false, 0);
            let remote_hs = loop {
                if let Some(r) = host.poll_handshake(Some(&hs)).expect("host handshake") {
                    break r;
                }
                thread::sleep(Duration::from_millis(1));
            };
            assert_eq!(remote_hs.side, Side::Good as i16);
            assert_eq!(remote_hs.map_seed, hs.map_seed);

            let mut got_sub7 = Vec::new();
            let mut got_sub8 = Vec::new();
            let mut got_chat = Vec::new();

            for tick in 0..200u16 {
                let local_cmd = match tick {
                    10 => Command::RaiseLand { x: 20, y: 20 },
                    30 => Command::MoveMagnet { x: 22, y: 22 },
                    50 => Command::TogglePause,
                    51 => Command::TogglePause,
                    _ => Command::None,
                };
                if tick == 40 {
                    host.send_sub7(&SubCmd7 {
                        options_flags: PlayerPerm::ALL.bits(),
                        target_side: Side::Evil as u8,
                        aggression_inv: 3,
                        rate_inv: 4,
                    })
                    .expect("host send sub7");
                }
                if tick == 60 {
                    host.send_chat("EVIL SAYS HI").expect("host chat");
                }
                let remote_cmd = host
                    .exchange_turn(local_cmd, state.prng.seed)
                    .expect("host turn");
                let (s7, s8, ch) = host.poll_side_channel().expect("host side channel");
                for x in s7 {
                    apply_sub7_to_state(&mut state, &x);
                    got_sub7.push(x);
                }
                for x in s8 {
                    apply_sub8_to_state(&mut state, &x);
                    got_sub8.push(x);
                }
                got_chat.extend(ch);

                state.queue_command(Side::Evil, local_cmd);
                state.queue_command(Side::Good, remote_cmd);
                let _ = state.step_tick();
            }

            // Drain trailing side-channel packets sent by client.
            let deadline = std::time::Instant::now() + Duration::from_millis(500);
            while (got_sub7.is_empty() || got_sub8.is_empty() || got_chat.is_empty())
                && std::time::Instant::now() < deadline
            {
                let (s7, s8, ch) = host.poll_side_channel().expect("host drain");
                for x in s7 {
                    apply_sub7_to_state(&mut state, &x);
                    got_sub7.push(x);
                }
                for x in s8 {
                    apply_sub8_to_state(&mut state, &x);
                    got_sub8.push(x);
                }
                got_chat.extend(ch);
                thread::sleep(Duration::from_millis(1));
            }
            let _ = done_rx.recv_timeout(Duration::from_secs(1));
            (state, got_sub7, got_sub8, got_chat)
        });

        let mut client = TcpLockstep::connect(&connect_addr).expect("connect client");
        let mut c_state = make_2p_state(Side::Good);
        let c_hs = handshake_from_state(&c_state, false, 0);
        let host_hs = loop {
            if let Some(r) = client.poll_handshake(Some(&c_hs)).expect("client handshake") {
                break r;
            }
            thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(host_hs.side, Side::Evil as i16);
        assert_eq!(host_hs.map_seed, c_hs.map_seed);

        let mut c_sub7 = Vec::new();
        let mut c_chat = Vec::new();

        for tick in 0..200u16 {
            let local_cmd = match tick {
                12 => Command::RaiseLand { x: 18, y: 18 },
                28 => Command::MoveMagnet { x: 15, y: 15 },
                _ => Command::None,
            };
            if tick == 45 {
                client
                    .send_sub7(&SubCmd7 {
                        options_flags: 0x0155,
                        target_side: Side::Good as u8,
                        aggression_inv: 6,
                        rate_inv: 2,
                    })
                    .expect("client send sub7");
            }
            if tick == 55 {
                client
                    .send_sub8(&SubCmd8 {
                        game_options: GameOptions::WATER_IS_FATAL.bits(),
                        one_player: 0,
                        paint_mode: 0,
                        local_side: Side::Good as u8,
                        good_is_ai: 0,
                        evil_is_ai: 0,
                        map_action: 0,
                        surrender_side: 0xff,
                        saved_flag: 0,
                        one_player_dup: 0,
                        reconnect_flag: 0,
                    })
                    .expect("client send sub8");
            }
            if tick == 70 {
                client.send_chat("GOOD SAYS HELLO").expect("client chat");
            }
            let remote_cmd = client
                .exchange_turn(local_cmd, c_state.prng.seed)
                .expect("client turn");
            let (s7, s8, ch) = client.poll_side_channel().expect("client side channel");
            for x in s7 {
                apply_sub7_to_state(&mut c_state, &x);
                c_sub7.push(x);
            }
            for x in s8 {
                apply_sub8_to_state(&mut c_state, &x);
            }
            c_chat.extend(ch);

            c_state.queue_command(Side::Good, local_cmd);
            c_state.queue_command(Side::Evil, remote_cmd);
            let _ = c_state.step_tick();
        }
        let _ = done_tx.send(());

        let (h_state, h_sub7, h_sub8, h_chat) = host_handle.join().expect("host thread join");
        assert_eq!(h_state.prng.seed, c_state.prng.seed);
        assert_eq!(h_state.terrain.heightmap, c_state.terrain.heightmap);
        assert_eq!(h_sub7.len(), 1);
        assert_eq!(h_sub7[0].options_flags, 0x0155);
        assert_eq!(h_sub8.len(), 1);
        assert_eq!(h_sub8[0].game_options, GameOptions::WATER_IS_FATAL.bits());
        assert_eq!(h_chat, vec!["GOOD SAYS HELLO".to_string()]);
        assert_eq!(c_sub7.len(), 1);
        assert_eq!(c_chat, vec!["EVIL SAYS HI".to_string()]);
    }

    #[test]
    fn tcp_peer_disconnect_and_desync_recover_gracefully() {
        // 1. Peer disconnect returns Err(NetError::Disconnected) promptly (Review Focus #3).
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        let mut host = TcpLockstep::host_addr(bind_addr).expect("bind host");
        host.set_turn_timeout(Duration::from_millis(250));
        let port = host.local_addr().expect("addr").port();

        let peer = TcpStream::connect(format!("127.0.0.1:{port}")).expect("connect");
        let hs = Handshake22 {
            side: 0,
            map_seed: 1,
            game_options: 0,
            aggression_inv: 5,
            options_flags: 0x01ff,
            rate_inv: 5,
            use_this_landscape: 0,
            world_idx: 0,
            paint_mode: 0,
            no_checking: 0,
            save_checksum: 0,
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !host.is_connected() && std::time::Instant::now() < deadline {
            let _ = host.poll_handshake(Some(&hs));
            thread::sleep(Duration::from_millis(1));
        }
        assert!(host.is_connected());
        drop(peer);

        let err = host
            .exchange_turn(Command::None, 0x1234)
            .expect_err("dropped peer must error cleanly");
        assert!(
            matches!(err, NetError::Disconnected),
            "expected Disconnected, got {err:?}"
        );
        assert_eq!(err.banner(), "CONNECTION LOST");

        // 2. Mutated prng_lo returns Err(NetError::Desync).
        let mut host2 = TcpLockstep::host_addr(bind_addr).expect("bind host2");
        host2.set_turn_timeout(Duration::from_millis(500));
        let port2 = host2.local_addr().expect("addr2").port();
        let mut peer2 = TcpStream::connect(format!("127.0.0.1:{port2}")).expect("connect2");
        let deadline2 = std::time::Instant::now() + Duration::from_secs(2);
        while !host2.is_connected() && std::time::Instant::now() < deadline2 {
            let _ = host2.poll_handshake(Some(&hs));
            thread::sleep(Duration::from_millis(1));
        }
        let mutated = WireFrame::Turn(TurnPacket5::new(0, 0, 0, 0x99));
        let bytes = encode_frame(&mutated).expect("encode");
        peer2.write_all(&bytes).expect("write mutated");

        let err2 = host2
            .exchange_turn(Command::None, 0x1234)
            .expect_err("mutated prng_lo must trigger Desync");
        assert!(
            matches!(
                err2,
                NetError::Desync {
                    expected_prng_lo: 0x34,
                    actual_prng_lo: 0x99
                }
            ),
            "expected Desync, got {err2:?}"
        );
        assert_eq!(err2.banner(), "INCOMPATIBLE LANDSCAPE ERROR");
    }

    #[test]
    fn tcp_nonblocking_buffered_writes_flush_cleanly() {
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        let listener = TcpListener::bind(bind_addr).expect("bind sink");
        let port = listener.local_addr().expect("addr").port();

        let mut client =
            TcpLockstep::connect_with_timeout(&format!("127.0.0.1:{port}"), Duration::from_secs(1))
                .expect("connect with timeout");
        let (mut peer, _) = listener.accept().expect("accept");
        peer.set_nonblocking(true).expect("peer nonblocking");

        // Enqueue chat messages without reading on peer until kernel send buffer hits WouldBlock
        // and bytes remain buffered in client.write_buf (never blocking/sleeping in send_chat).
        let msg = "X".repeat(100);
        let mut sent_count = 0usize;
        let start = Instant::now();
        for _ in 0..500 {
            match client.send_chat(&msg) {
                Ok(()) => {
                    sent_count += 1;
                    if client.pending_write_len() > 0 {
                        break;
                    }
                }
                Err(NetError::Timeout) => break,
                Err(e) => panic!("unexpected send error: {e}"),
            }
        }
        assert!(start.elapsed() < Duration::from_secs(1), "send_chat blocked");

        // Also verify explicitly seeded partial write_buf flushes incrementally across polls.
        let mut host_sock = TcpLockstep::connect_with_timeout(
            &format!("127.0.0.1:{port}"),
            Duration::from_secs(1),
        )
        .expect("connect2");
        let (mut peer2, _) = listener.accept().expect("accept2");
        peer2.set_nonblocking(true).expect("peer2 nonblocking");

        let frame_a = encode_frame(&WireFrame::ChatMsg("ALPHA".into())).unwrap();
        let frame_b = encode_frame(&WireFrame::ChatMsg("BETA".into())).unwrap();
        host_sock.write_buf.extend(&frame_a[..4]);
        host_sock.write_buf.extend(&frame_a[4..]);
        host_sock.write_buf.extend(&frame_b);
        assert_eq!(host_sock.pending_write_len(), frame_a.len() + frame_b.len());
        host_sock.flush_writes().expect("flush");
        assert_eq!(host_sock.pending_write_len(), 0);

        // Drain both sockets and confirm every frame arrived intact.
        let mut rx1 = Vec::new();
        let mut scratch = [0u8; 4096];
        let deadline = Instant::now() + Duration::from_secs(2);
        let expected_rx1 = sent_count * (8 + msg.len());
        while rx1.len() < expected_rx1 && Instant::now() < deadline {
            let _ = client.flush_writes();
            match peer.read(&mut scratch) {
                Ok(n) if n > 0 => rx1.extend_from_slice(&scratch[..n]),
                Ok(_) => break,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1));
                }
                Err(e) => panic!("peer read error: {e}"),
            }
        }
        assert_eq!(client.pending_write_len(), 0);
        assert_eq!(rx1.len(), expected_rx1);

        let mut rx2 = Vec::new();
        let expected_rx2 = frame_a.len() + frame_b.len();
        while rx2.len() < expected_rx2 && Instant::now() < deadline {
            match peer2.read(&mut scratch) {
                Ok(n) if n > 0 => rx2.extend_from_slice(&scratch[..n]),
                Ok(_) => break,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1));
                }
                Err(e) => panic!("peer2 read error: {e}"),
            }
        }
        let (d1, c1) = decode_frame(&rx2).expect("decode ALPHA");
        let (d2, c2) = decode_frame(&rx2[c1..]).expect("decode BETA");
        assert_eq!(d1, WireFrame::ChatMsg("ALPHA".into()));
        assert_eq!(d2, WireFrame::ChatMsg("BETA".into()));
        assert_eq!(c1 + c2, expected_rx2);
    }
}
