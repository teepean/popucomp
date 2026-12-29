use core::fmt;

use crate::types::Command;

pub const PROTOCOL_MAGIC: &[u8; 4] = b"OPOP";
pub const PROTOCOL_VERSION: u8 = 1;
pub const MAX_CHAT_LEN: usize = 100;

const HEADER_LEN: usize = 8;
const TAG_HANDSHAKE: u8 = 1;
const TAG_TURN: u8 = 2;
const TAG_SUB7: u8 = 3;
const TAG_SUB8: u8 = 4;
const TAG_CHAT: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handshake22 {
    pub side: i16,
    pub map_seed: i16,
    pub game_options: i16,
    pub aggression_inv: i16,
    pub options_flags: i16,
    pub rate_inv: i16,
    pub use_this_landscape: i16,
    pub world_idx: i16,
    pub paint_mode: i16,
    pub no_checking: i16,
    pub save_checksum: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnPacket5 {
    pub cmd: u8,
    pub arg1: u8,
    pub arg2: u8,
    pub prng_lo: u8,
    pub sum8: u8,
}

impl TurnPacket5 {
    pub const fn new(cmd: u8, arg1: u8, arg2: u8, prng_lo: u8) -> Self {
        let sum8 = cmd.wrapping_add(arg1).wrapping_add(arg2).wrapping_add(prng_lo);
        Self {
            cmd,
            arg1,
            arg2,
            prng_lo,
            sum8,
        }
    }

    pub const fn from_command(command: Command, prng_seed: u16) -> Self {
        let (cmd, arg1, arg2) = command.to_wire();
        Self::new(cmd, arg1, arg2, (prng_seed & 0xff) as u8)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubCmd7 {
    pub options_flags: u16,
    pub target_side: u8,
    pub aggression_inv: u8,
    pub rate_inv: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubCmd8 {
    pub game_options: u16,
    pub one_player: u8,
    pub paint_mode: u8,
    pub local_side: u8,
    pub good_is_ai: u8,
    pub evil_is_ai: u8,
    pub map_action: u8,
    pub surrender_side: u8,
    pub saved_flag: u8,
    pub one_player_dup: u8,
    pub reconnect_flag: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireFrame {
    Handshake(Handshake22),
    Turn(TurnPacket5),
    Sub7(SubCmd7),
    Sub8(SubCmd8),
    ChatMsg(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtocolError {
    Truncated,
    BadMagic,
    UnsupportedVersion(u8),
    UnknownFrameTag(u8),
    InvalidPayloadLength { tag: u8, len: usize },
    InvalidChat,
    BadChecksum { expected: u8, actual: u8 },
    Desync { expected_prng_lo: u8, actual_prng_lo: u8 },
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => write!(f, "truncated frame"),
            Self::BadMagic => write!(f, "bad protocol magic"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported protocol version: {v}"),
            Self::UnknownFrameTag(t) => write!(f, "unknown frame tag: {t}"),
            Self::InvalidPayloadLength { tag, len } => {
                write!(f, "invalid payload length {len} for tag {tag}")
            }
            Self::InvalidChat => write!(f, "chat message must be <= {MAX_CHAT_LEN} ASCII bytes"),
            Self::BadChecksum { expected, actual } => {
                write!(f, "bad turn checksum: expected 0x{expected:02x}, got 0x{actual:02x}")
            }
            Self::Desync {
                expected_prng_lo,
                actual_prng_lo,
            } => write!(
                f,
                "PRNG desync: expected low byte 0x{expected_prng_lo:02x}, got 0x{actual_prng_lo:02x}"
            ),
        }
    }
}

impl std::error::Error for ProtocolError {}

fn write_header(out: &mut Vec<u8>, tag: u8, payload_len: usize) {
    out.extend_from_slice(PROTOCOL_MAGIC);
    out.push(PROTOCOL_VERSION);
    out.push(tag);
    out.extend_from_slice(&(payload_len as u16).to_be_bytes());
}

/// Encodes a `WireFrame` as an `"OPOP"` v1 big-endian framed TCP message.
pub fn encode_frame(frame: &WireFrame) -> Result<Vec<u8>, ProtocolError> {
    let mut out = Vec::with_capacity(HEADER_LEN + 22);
    match frame {
        WireFrame::Handshake(h) => {
            write_header(&mut out, TAG_HANDSHAKE, 22);
            for v in [
                h.side,
                h.map_seed,
                h.game_options,
                h.aggression_inv,
                h.options_flags,
                h.rate_inv,
                h.use_this_landscape,
                h.world_idx,
                h.paint_mode,
                h.no_checking,
                h.save_checksum,
            ] {
                out.extend_from_slice(&v.to_be_bytes());
            }
        }
        WireFrame::Turn(t) => {
            write_header(&mut out, TAG_TURN, 5);
            out.extend_from_slice(&[t.cmd, t.arg1, t.arg2, t.prng_lo, t.sum8]);
        }
        WireFrame::Sub7(s) => {
            write_header(&mut out, TAG_SUB7, 5);
            out.extend_from_slice(&s.options_flags.to_be_bytes());
            out.extend_from_slice(&[s.target_side, s.aggression_inv, s.rate_inv]);
        }
        WireFrame::Sub8(s) => {
            write_header(&mut out, TAG_SUB8, 12);
            out.extend_from_slice(&s.game_options.to_be_bytes());
            out.extend_from_slice(&[
                s.one_player,
                s.paint_mode,
                s.local_side,
                s.good_is_ai,
                s.evil_is_ai,
                s.map_action,
                s.surrender_side,
                s.saved_flag,
                s.one_player_dup,
                s.reconnect_flag,
            ]);
        }
        WireFrame::ChatMsg(msg) => {
            if msg.len() > MAX_CHAT_LEN || !msg.is_ascii() {
                return Err(ProtocolError::InvalidChat);
            }
            write_header(&mut out, TAG_CHAT, msg.len());
            out.extend_from_slice(msg.as_bytes());
        }
    }
    Ok(out)
}

#[inline]
fn i16_be(p: &[u8], idx: usize) -> i16 {
    i16::from_be_bytes([p[idx], p[idx + 1]])
}

/// Decodes one `"OPOP"` v1 big-endian framed message from `buf`, returning `(frame, bytes_consumed)`.
pub fn decode_frame(buf: &[u8]) -> Result<(WireFrame, usize), ProtocolError> {
    if buf.len() < HEADER_LEN {
        return Err(ProtocolError::Truncated);
    }
    if &buf[0..4] != PROTOCOL_MAGIC {
        return Err(ProtocolError::BadMagic);
    }
    if buf[4] != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion(buf[4]));
    }
    let tag = buf[5];
    let len = u16::from_be_bytes([buf[6], buf[7]]) as usize;
    let total = HEADER_LEN + len;
    if buf.len() < total {
        return Err(ProtocolError::Truncated);
    }
    let p = &buf[HEADER_LEN..total];
    let frame = match tag {
        TAG_HANDSHAKE => {
            if len != 22 {
                return Err(ProtocolError::InvalidPayloadLength { tag, len });
            }
            WireFrame::Handshake(Handshake22 {
                side: i16_be(p, 0),
                map_seed: i16_be(p, 2),
                game_options: i16_be(p, 4),
                aggression_inv: i16_be(p, 6),
                options_flags: i16_be(p, 8),
                rate_inv: i16_be(p, 10),
                use_this_landscape: i16_be(p, 12),
                world_idx: i16_be(p, 14),
                paint_mode: i16_be(p, 16),
                no_checking: i16_be(p, 18),
                save_checksum: i16_be(p, 20),
            })
        }
        TAG_TURN => {
            if len != 5 {
                return Err(ProtocolError::InvalidPayloadLength { tag, len });
            }
            WireFrame::Turn(TurnPacket5 {
                cmd: p[0],
                arg1: p[1],
                arg2: p[2],
                prng_lo: p[3],
                sum8: p[4],
            })
        }
        TAG_SUB7 => {
            if len != 5 {
                return Err(ProtocolError::InvalidPayloadLength { tag, len });
            }
            WireFrame::Sub7(SubCmd7 {
                options_flags: u16::from_be_bytes([p[0], p[1]]),
                target_side: p[2],
                aggression_inv: p[3],
                rate_inv: p[4],
            })
        }
        TAG_SUB8 => {
            if len != 12 {
                return Err(ProtocolError::InvalidPayloadLength { tag, len });
            }
            WireFrame::Sub8(SubCmd8 {
                game_options: u16::from_be_bytes([p[0], p[1]]),
                one_player: p[2],
                paint_mode: p[3],
                local_side: p[4],
                good_is_ai: p[5],
                evil_is_ai: p[6],
                map_action: p[7],
                surrender_side: p[8],
                saved_flag: p[9],
                one_player_dup: p[10],
                reconnect_flag: p[11],
            })
        }
        TAG_CHAT => {
            if len > MAX_CHAT_LEN || !p.is_ascii() {
                return Err(ProtocolError::InvalidChat);
            }
            let text = String::from_utf8(p.to_vec()).map_err(|_| ProtocolError::InvalidChat)?;
            WireFrame::ChatMsg(text)
        }
        other => return Err(ProtocolError::UnknownFrameTag(other)),
    };
    Ok((frame, total))
}

/// Verifies a `TurnPacket5`'s 8-bit sum checksum and checks its low PRNG byte against local state.
pub fn verify_turn_packet(
    packet: &TurnPacket5,
    expected_prng_seed: u16,
) -> Result<(), ProtocolError> {
    let expected_sum = packet
        .cmd
        .wrapping_add(packet.arg1)
        .wrapping_add(packet.arg2)
        .wrapping_add(packet.prng_lo);
    if packet.sum8 != expected_sum {
        return Err(ProtocolError::BadChecksum {
            expected: expected_sum,
            actual: packet.sum8,
        });
    }
    let expected_lo = (expected_prng_seed & 0xff) as u8;
    if packet.prng_lo != expected_lo {
        return Err(ProtocolError::Desync {
            expected_prng_lo: expected_lo,
            actual_prng_lo: packet.prng_lo,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_frame_roundtrip_and_desync_detection() {
        let frames = [
            WireFrame::Handshake(Handshake22 {
                side: 1,
                map_seed: 0x69bc,
                game_options: 0x0011,
                aggression_inv: 5,
                options_flags: 0x01ff,
                rate_inv: 3,
                use_this_landscape: 1,
                world_idx: 2,
                paint_mode: 0,
                no_checking: 0,
                save_checksum: 0x1234,
            }),
            WireFrame::Turn(TurnPacket5::new(3, 12, 34, 0xab)),
            WireFrame::Sub7(SubCmd7 {
                options_flags: 0x0155,
                target_side: 1,
                aggression_inv: 7,
                rate_inv: 4,
            }),
            WireFrame::Sub8(SubCmd8 {
                game_options: 0x001f,
                one_player: 0,
                paint_mode: 0,
                local_side: 1,
                good_is_ai: 0,
                evil_is_ai: 0,
                map_action: 2,
                surrender_side: 0xff,
                saved_flag: 0,
                one_player_dup: 0,
                reconnect_flag: 0,
            }),
            WireFrame::ChatMsg(String::from("HELLO OPENPOPULOUS")),
        ];

        let mut stream = Vec::new();
        for frame in &frames {
            let encoded = encode_frame(frame).expect("encode should succeed");
            assert_eq!(&encoded[0..4], b"OPOP");
            assert_eq!(encoded[4], 1);
            let (decoded, consumed) = decode_frame(&encoded).expect("decode should succeed");
            assert_eq!(consumed, encoded.len());
            assert_eq!(&decoded, frame);
            stream.extend_from_slice(&encoded);
        }

        // Sequential stream decoding.
        let mut cursor = 0usize;
        for frame in &frames {
            let (decoded, consumed) = decode_frame(&stream[cursor..]).unwrap();
            assert_eq!(&decoded, frame);
            cursor += consumed;
        }
        assert_eq!(cursor, stream.len());

        // Verify big-endian encoding of Sub7 options_flags and Sub8 game_options.
        let s7 = encode_frame(&frames[2]).unwrap();
        assert_eq!(&s7[8..10], &0x0155u16.to_be_bytes());
        let s8 = encode_frame(&frames[3]).unwrap();
        assert_eq!(&s8[8..10], &0x001fu16.to_be_bytes());

        // Turn packet verification.
        let pkt = TurnPacket5::from_command(Command::Earthquake { x: 12, y: 34 }, 0x12ab);
        assert_eq!(verify_turn_packet(&pkt, 0x12ab), Ok(()));
        assert!(matches!(
            verify_turn_packet(&pkt, 0x12ac),
            Err(ProtocolError::Desync {
                expected_prng_lo: 0xac,
                actual_prng_lo: 0xab
            })
        ));
        let mut bad_sum = pkt;
        bad_sum.sum8 ^= 1;
        assert!(matches!(
            verify_turn_packet(&bad_sum, 0x12ab),
            Err(ProtocolError::BadChecksum { .. })
        ));

        // Invalid header & chat cases.
        assert_eq!(decode_frame(&[0u8; 4]), Err(ProtocolError::Truncated));
        let mut bad_ver = s7.clone();
        bad_ver[4] = 9;
        assert_eq!(decode_frame(&bad_ver), Err(ProtocolError::UnsupportedVersion(9)));
        let mut bad_magic = s7.clone();
        bad_magic[0] = b'X';
        assert_eq!(decode_frame(&bad_magic), Err(ProtocolError::BadMagic));
        let mut bad_tag = s7.clone();
        bad_tag[5] = 99;
        assert_eq!(decode_frame(&bad_tag), Err(ProtocolError::UnknownFrameTag(99)));
        let mut bad_len = s7;
        bad_len[7] = 4;
        assert_eq!(
            decode_frame(&bad_len),
            Err(ProtocolError::InvalidPayloadLength { tag: 3, len: 4 })
        );
        assert_eq!(
            encode_frame(&WireFrame::ChatMsg("A".repeat(101))),
            Err(ProtocolError::InvalidChat)
        );
        assert_eq!(
            encode_frame(&WireFrame::ChatMsg(String::from("héllo"))),
            Err(ProtocolError::InvalidChat)
        );
    }
}
