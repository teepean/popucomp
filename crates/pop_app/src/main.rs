use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use pop_app::audio::{AudioCommand, AudioEngine, AudioHandle, SdlAudioOutput, VBI_HZ};
use pop_app::framebuffer::{Framebuffer, FB_HEIGHT, FB_WIDTH};
use pop_app::input::{
    compute_letterbox_rect, map_window_to_fb, sync_cursor_sprite, InputAction, InputEvent,
    InputMapper,
};
use pop_app::intro::{IntroController, IntroMusicEvent, IntroOutcome};
use pop_app::net::{
    apply_sub7_to_state, apply_sub8_to_state, handshake_from_state, NetError, TcpLockstep,
};
use pop_app::renderer::{HudUiState, RenderReport, Renderer};
use pop_app::ui::{ensure_saves_dir, Campaign, ModalDialog, MouseButton, UiAction, UiEvent, UiKey};
use pop_app::victory::{VictoryController, VictoryOutcome};
use pop_assets::dos::KeyBindings;
use pop_assets::pack::{
    AssetDiagnostics, AssetLoadConfig, AssetMode, AssetPack, AudioAssets, PresentationAssets,
    TilePref,
};
use pop_assets::planar::{clean_room_fallback_font, Palette};
use pop_sim::ai::{flatten_settlement_step, HUMAN_FLATTEN_OFFSETS};
use pop_sim::gam::{compute_gam_checksum, load_gam, save_dos_gam};
use pop_sim::progression::{advance_conquest, compute_final_score};
use pop_sim::protocol::{Handshake22, SubCmd7, SubCmd8, TurnPacket5};
use pop_sim::types::{
    Command, GameOptions, LevelRecord, PlayerConfig, Side, SimEvent, WorldParams, EF_SETTLEMENT,
    ENTITY_CAP,
};
use pop_sim::GameState;
use sdl3::event::Event;
use sdl3::keyboard::{Mod, Scancode};
use sdl3::mouse::MouseButton as SdlMouseButton;
use sdl3::pixels::{Color, PixelFormat};
use sdl3::render::{FRect, ScaleMode};
use sdl3::video::FullscreenType;

const TARGET_FRAME_DURATION: Duration = Duration::from_nanos(16_666_667); // ~60 Hz
const MAX_DT_SECS: f64 = 0.1;
const WINDOW_INITIAL_W: u32 = 960;
const WINDOW_INITIAL_H: u32 = 600;
const BANNER_DURATION_SECS: f64 = 5.0;

#[derive(Debug)]
struct CliConfig {
    amiga_paths: Vec<PathBuf>,
    dos_path: Option<PathBuf>,
    saves_dir: PathBuf,
    tile_pref: TilePref,
    host_port: Option<u16>,
    connect_addr: Option<String>,
    headless_verify: Option<PathBuf>,
    show_help: bool,
}

impl Default for CliConfig {
    fn default() -> Self {
        Self {
            amiga_paths: Vec::new(),
            dos_path: None,
            saves_dir: PathBuf::from("saves"),
            tile_pref: TilePref::Amiga,
            host_port: None,
            connect_addr: None,
            headless_verify: None,
            show_help: false,
        }
    }
}

fn print_help() {
    println!(
        "popucomp (OpenPopulous)\n\
         Usage: popucomp [OPTIONS]\n\n\
         Options:\n\
           --amiga <path>             Amiga ADF or extracted data directory (repeatable)\n\
           --dos <path>               DOS DATA directory\n\
           --saves <dir>              Save game directory (default: saves)\n\
           --tiles amiga|dos          Preferred tile source in Hybrid mode (default: amiga)\n\
           --host <port>              Host a 2-player TCP lockstep session\n\
           --connect <host:port>      Connect to a 2-player TCP lockstep host\n\
           --headless-verify <dir>    Render title/intro/gameplay/victory PPMs and exit\n\
           -h, --help                 Show this help message"
    );
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<CliConfig, String> {
    let mut cfg = CliConfig::default();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                cfg.show_help = true;
                return Ok(cfg);
            }
            "--amiga" => {
                let val = iter
                    .next()
                    .ok_or_else(|| String::from("--amiga requires a path"))?;
                cfg.amiga_paths.push(PathBuf::from(val));
            }
            "--dos" => {
                let val = iter
                    .next()
                    .ok_or_else(|| String::from("--dos requires a path"))?;
                cfg.dos_path = Some(PathBuf::from(val));
            }
            "--saves" => {
                let val = iter
                    .next()
                    .ok_or_else(|| String::from("--saves requires a directory"))?;
                cfg.saves_dir = PathBuf::from(val);
            }
            "--tiles" => {
                let val = iter
                    .next()
                    .ok_or_else(|| String::from("--tiles requires 'amiga' or 'dos'"))?;
                cfg.tile_pref = match val.to_ascii_lowercase().as_str() {
                    "amiga" => TilePref::Amiga,
                    "dos" => TilePref::Dos,
                    other => {
                        return Err(format!(
                            "invalid --tiles value '{other}' (expected 'amiga' or 'dos')"
                        ));
                    }
                };
            }
            "--host" => {
                let val = iter
                    .next()
                    .ok_or_else(|| String::from("--host requires a port"))?;
                let port = val
                    .parse::<u16>()
                    .map_err(|_| format!("invalid --host port '{val}'"))?;
                if port == 0 {
                    return Err(String::from("--host port must be 1..=65535"));
                }
                cfg.host_port = Some(port);
            }
            "--connect" => {
                let val = iter
                    .next()
                    .ok_or_else(|| String::from("--connect requires host:port"))?;
                cfg.connect_addr = Some(val);
            }
            "--headless-verify" => {
                let val = iter
                    .next()
                    .ok_or_else(|| String::from("--headless-verify requires an output directory"))?;
                cfg.headless_verify = Some(PathBuf::from(val));
            }
            other => {
                return Err(format!("unknown argument '{other}' (try --help)"));
            }
        }
    }
    if cfg.host_port.is_some() && cfg.connect_addr.is_some() {
        return Err(String::from("--host and --connect are mutually exclusive"));
    }
    Ok(cfg)
}

fn load_assets(cli: &CliConfig) -> Result<AssetPack, AssetDiagnostics> {
    let load_cfg = if cli.amiga_paths.is_empty() && cli.dos_path.is_none() {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let mut discovered = AssetPack::auto_discover(&cwd);
        discovered.tile_pref = cli.tile_pref;
        discovered
    } else {
        AssetLoadConfig {
            amiga_paths: cli.amiga_paths.clone(),
            dos_path: cli.dos_path.clone(),
            tile_pref: cli.tile_pref,
        }
    };
    AssetPack::load(&load_cfg)
}

fn missing_assets_fallback_pack(diag: AssetDiagnostics) -> AssetPack {
    AssetPack {
        mode: AssetMode::DosOnly,
        worlds: Vec::new(),
        gameplay_palette: Palette::amiga_gameplay(),
        icons: Vec::new(),
        font: clean_room_fallback_font(),
        font_is_fallback: true,
        levels_original: Vec::new(),
        levels_promised: Vec::new(),
        keys: KeyBindings::default(),
        keys_from_file: false,
        audio: AudioAssets::default(),
        presentation: PresentationAssets::default(),
        diagnostics: diag,
    }
}

fn world_params_list(assets: &AssetPack) -> Vec<WorldParams> {
    assets.worlds.iter().map(|w| w.params.clone()).collect()
}

fn first_world_params(assets: &AssetPack) -> WorldParams {
    assets
        .worlds
        .first()
        .map(|w| w.params.clone())
        .unwrap_or_default()
}

fn campaign_records(assets: &AssetPack, campaign: Campaign) -> &[LevelRecord] {
    match campaign {
        Campaign::Original => &assets.levels_original,
        Campaign::PromisedLands if !assets.levels_promised.is_empty() => &assets.levels_promised,
        Campaign::PromisedLands => &assets.levels_original,
    }
}

fn center_camera_on_start(state: &GameState, ui: &mut HudUiState) {
    let local = state.local_side;
    let f = &state.factions[local.index()];
    let tile = if f.leader_idx != 0 && (f.leader_idx as usize) <= ENTITY_CAP {
        Some(state.entities[f.leader_idx as usize - 1].tile_idx)
    } else {
        state
            .entities
            .iter()
            .take(ENTITY_CAP)
            .find(|e| e.flags != 0 && (e.flags & EF_SETTLEMENT) != 0 && e.owner == local)
            .map(|e| e.tile_idx)
            .or(Some(f.magnet_tile))
    };
    if let Some(t) = tile {
        let mx = (t & 63) as u8;
        let my = (t >> 6).min(63) as u8;
        ui.cam_x = mx.saturating_sub(4).min(56);
        ui.cam_y = my.saturating_sub(4).min(56);
    }
}

fn run_headless_verify(out_dir: &Path, assets: &AssetPack) -> Result<(), String> {
    fs::create_dir_all(out_dir)
        .map_err(|e| format!("failed to create {}: {e}", out_dir.display()))?;

    let mut fb = Framebuffer::new(assets.gameplay_palette.clone());

    // 1. Title screen.
    let mut intro = IntroController::new();
    intro.render(&mut fb, assets, Some((160, 100)));
    let title_path = out_dir.join("title.ppm");
    fb.write_ppm(&title_path)
        .map_err(|e| format!("write {}: {e}", title_path.display()))?;

    // 2. Intro diorama (60 frames).
    intro.enter_diorama();
    for _ in 0..60 {
        intro.tick(assets);
    }
    intro.render(&mut fb, assets, Some((160, 100)));
    let intro_path = out_dir.join("intro.ppm");
    fb.write_ppm(&intro_path)
        .map_err(|e| format!("write {}: {e}", intro_path.display()))?;

    // 3. Gameplay (Tutorial stepped 20 ticks with visible_sfx_flags synced).
    let mut state = GameState::new_tutorial(first_world_params(assets));
    let mut ui = HudUiState::default();
    center_camera_on_start(&state, &mut ui);
    let mut renderer = Renderer::new();
    fb.palette = assets.gameplay_palette.clone();
    let mut report = renderer.render_game(&mut fb, &state, assets, &ui);
    for _ in 0..20 {
        state.visible_sfx_flags = report.visible_sfx_flags;
        let _ = state.step_tick();
        report = renderer.render_game(&mut fb, &state, assets, &ui);
    }
    let gameplay_path = out_dir.join("gameplay.ppm");
    fb.write_ppm(&gameplay_path)
        .map_err(|e| format!("write {}: {e}", gameplay_path.display()))?;

    // 4. Victory screen (8 frames with speech playing).
    let mut victory = VictoryController::new(2465, 0, true, 50_000);
    let _ = victory.take_speech_sequence();
    for _ in 0..8 {
        victory.tick(true);
    }
    victory.render(&mut fb, assets);
    let victory_path = out_dir.join("victory.ppm");
    fb.write_ppm(&victory_path)
        .map_err(|e| format!("write {}: {e}", victory_path.display()))?;

    println!("headless-verify OK: {}", assets.summary());
    println!(
        "  wrote {} ({}x{}), {} ({}x{}), {} ({}x{}), {} ({}x{})",
        title_path.display(),
        FB_WIDTH,
        FB_HEIGHT,
        intro_path.display(),
        FB_WIDTH,
        FB_HEIGHT,
        gameplay_path.display(),
        FB_WIDTH,
        FB_HEIGHT,
        victory_path.display(),
        FB_WIDTH,
        FB_HEIGHT
    );
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppMode {
    Intro,
    Playing,
    Victory,
}

struct NetSession {
    lockstep: TcpLockstep,
    is_host: bool,
    handshake_done: bool,
    local_hs: Handshake22,
    pending_remote_cmd: Option<Command>,
    turn_sent_for_tick: bool,
    turn_wait_started: Option<Instant>,
}

struct App {
    assets: AssetPack,
    worlds: Vec<WorldParams>,
    saves_dir: PathBuf,
    mode: AppMode,
    conquest_mode: bool,
    campaign: Campaign,
    state: GameState,
    hud_ui: HudUiState,
    intro: IntroController,
    victory: Option<VictoryController>,
    renderer: Renderer,
    input: InputMapper,
    modal: Option<ModalDialog>,
    chat_history: Vec<(Side, String)>,
    last_report: RenderReport,
    audio: AudioHandle,
    net: Option<NetSession>,
    local_cmd_queue: VecDeque<Command>,
    mp_auto_flatten_target: u16,
    banner: Option<(String, f64)>,
    screenshot_counter: u32,
    missing_assets_fatal: bool,
    running: bool,
    toggle_fullscreen_req: bool,
    screenshot_req: bool,
    sim_accum: f64,
    vbi_accum: f64,
}

impl App {
    fn new(
        assets: AssetPack,
        saves_dir: PathBuf,
        audio: AudioHandle,
        missing_assets_fatal: bool,
    ) -> Self {
        let worlds = world_params_list(&assets);
        let bindings = assets.keys.clone();
        let initial_world = worlds.first().cloned().unwrap_or_default();
        let state = GameState::new_tutorial(initial_world);
        let modal = missing_assets_fatal
            .then(|| ModalDialog::missing_assets(assets.diagnostics.summary()));
        Self {
            assets,
            worlds,
            saves_dir,
            mode: AppMode::Intro,
            conquest_mode: false,
            campaign: Campaign::Original,
            state,
            hud_ui: HudUiState::default(),
            intro: IntroController::new(),
            victory: None,
            renderer: Renderer::new(),
            input: InputMapper::new(bindings),
            modal,
            chat_history: Vec::new(),
            last_report: RenderReport::default(),
            audio,
            net: None,
            local_cmd_queue: VecDeque::new(),
            mp_auto_flatten_target: 0,
            banner: None,
            screenshot_counter: 0,
            missing_assets_fatal,
            running: true,
            toggle_fullscreen_req: false,
            screenshot_req: false,
            sim_accum: 0.0,
            vbi_accum: 0.0,
        }
    }

    fn set_banner(&mut self, msg: impl Into<String>, secs: f64) {
        self.banner = Some((msg.into(), secs));
    }

    fn start_host_session(&mut self, port: u16, side: Side, use_saved: bool) -> Result<(), String> {
        let mut lockstep = TcpLockstep::host(port).map_err(|e| e.to_string())?;
        lockstep.set_turn_timeout(Duration::from_secs(5));
        if !use_saved {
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
            self.state = GameState::new_custom(
                self.state.map_seed,
                first_world_params(&self.assets),
                0,
                side,
                false,
                self.state.game_options,
                players,
            );
        } else {
            self.state.local_side = side;
            self.state.one_player = false;
            self.state.players[0].is_ai = false;
            self.state.players[1].is_ai = false;
        }
        self.state.paused = false;
        self.conquest_mode = false;
        let checksum = compute_gam_checksum(&self.state, false);
        let local_hs = handshake_from_state(&self.state, use_saved, checksum);
        self.net = Some(NetSession {
            lockstep,
            is_host: true,
            handshake_done: false,
            local_hs,
            pending_remote_cmd: None,
            turn_sent_for_tick: false,
            turn_wait_started: None,
        });
        self.local_cmd_queue.clear();
        self.mp_auto_flatten_target = 0;
        self.mode = AppMode::Playing;
        self.modal = None;
        center_camera_on_start(&self.state, &mut self.hud_ui);
        self.audio.send(AudioCommand::StartGameMusic);
        self.set_banner(format!("WAITING ON PORT {port}"), 60.0);
        Ok(())
    }

    fn start_connect_session(
        &mut self,
        addr: &str,
        side: Side,
        use_saved: bool,
    ) -> Result<(), String> {
        let mut lockstep = TcpLockstep::connect(addr).map_err(|e| e.to_string())?;
        lockstep.set_turn_timeout(Duration::from_secs(5));
        self.state.local_side = side;
        self.state.one_player = false;
        self.state.players[0].is_ai = false;
        self.state.players[1].is_ai = false;
        self.state.paused = false;
        self.conquest_mode = false;
        let checksum = compute_gam_checksum(&self.state, false);
        let local_hs = handshake_from_state(&self.state, use_saved, checksum);
        self.net = Some(NetSession {
            lockstep,
            is_host: false,
            handshake_done: false,
            local_hs,
            pending_remote_cmd: None,
            turn_sent_for_tick: false,
            turn_wait_started: None,
        });
        self.local_cmd_queue.clear();
        self.mp_auto_flatten_target = 0;
        self.mode = AppMode::Playing;
        self.modal = None;
        center_camera_on_start(&self.state, &mut self.hud_ui);
        self.audio.send(AudioCommand::StartGameMusic);
        self.set_banner(format!("CONNECTING {addr}"), 60.0);
        Ok(())
    }

    fn handle_net_error(&mut self, err: NetError) {
        let banner = err.banner();
        eprintln!("net error: {err}");
        if let Some(mut session) = self.net.take() {
            session.lockstep.close();
        }
        self.local_cmd_queue.clear();
        self.mp_auto_flatten_target = 0;
        self.state.switch_to_one_player();
        self.state.paused = true;
        self.set_banner(banner, BANNER_DURATION_SECS);
    }

    fn poll_network_handshake_and_side(&mut self) {
        let mut net_err: Option<NetError> = None;
        let mut handshake_completed: Option<(Handshake22, bool, Handshake22)> = None;
        let mut rx_sub7 = Vec::new();
        let mut rx_sub8 = Vec::new();
        let mut rx_chat = Vec::new();

        if let Some(session) = self.net.as_mut() {
            if !session.handshake_done {
                match session.lockstep.poll_handshake(Some(&session.local_hs)) {
                    Ok(Some(remote_hs)) => {
                        handshake_completed =
                            Some((session.local_hs, session.is_host, remote_hs));
                        session.handshake_done = true;
                    }
                    Ok(None) => {}
                    Err(e) => net_err = Some(e),
                }
            } else {
                match session.lockstep.poll_side_channel() {
                    Ok((s7, s8, ch)) => {
                        rx_sub7 = s7;
                        rx_sub8 = s8;
                        rx_chat = ch;
                    }
                    Err(e) => net_err = Some(e),
                }
            }
        }

        if let Some(err) = net_err {
            self.handle_net_error(err);
            return;
        }

        if let Some((local_hs, is_host, remote_hs)) = handshake_completed {
            if local_hs.use_this_landscape != 0
                && remote_hs.use_this_landscape != 0
                && local_hs.save_checksum != remote_hs.save_checksum
            {
                self.handle_net_error(NetError::HandshakeMismatch(String::from(
                    "save checksum mismatch",
                )));
                return;
            }
            let auth_hs = if is_host { local_hs } else { remote_hs };
            let local_side = if is_host {
                Side::from_u8(local_hs.side.max(0) as u8)
            } else {
                Side::from_u8(remote_hs.side.max(0) as u8).opposite()
            };
            let world_idx = (auth_hs.world_idx.max(0) as usize) % self.worlds.len().max(1);
            let world = self.worlds.get(world_idx).cloned().unwrap_or_default();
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
            if auth_hs.use_this_landscape == 0 || !is_host {
                self.state = GameState::new_custom(
                    auth_hs.map_seed as u16,
                    world,
                    world_idx as u16,
                    local_side,
                    false,
                    GameOptions(auth_hs.game_options as u16),
                    players,
                );
                self.state.paint_mode = auth_hs.paint_mode != 0;
            } else {
                self.state.local_side = local_side;
                self.state.one_player = false;
                self.state.players[0].is_ai = false;
                self.state.players[1].is_ai = false;
            }
            center_camera_on_start(&self.state, &mut self.hud_ui);
            self.set_banner("CONNECTED - 2P LOCKSTEP", 3.0);
        }

        for s7 in rx_sub7 {
            apply_sub7_to_state(&mut self.state, &s7);
        }
        for s8 in rx_sub8 {
            apply_sub8_to_state(&mut self.state, &s8);
        }
        for msg in rx_chat {
            let sender = self.state.local_side.opposite();
            self.chat_history.push((sender, msg.clone()));
            if let Some(ModalDialog::ChatModal { history, .. }) = self.modal.as_mut() {
                history.push((sender, msg.clone()));
            }
            self.set_banner(format!("PEER: {msg}"), BANNER_DURATION_SECS);
        }
    }

    fn next_local_command(&mut self) -> Command {
        if let Some(cmd) = self.local_cmd_queue.pop_front() {
            return cmd;
        }
        if let Some(cmd) = self.input.take_raise_burst_cmd(&self.hud_ui) {
            return cmd;
        }
        if self.mp_auto_flatten_target != 0 && self.net.is_some() {
            let tid = self.mp_auto_flatten_target as usize;
            if tid == 0 || tid > ENTITY_CAP {
                self.mp_auto_flatten_target = 0;
            } else {
                let e = self.state.entities[tid - 1];
                if e.owner != self.state.local_side || e.flags != EF_SETTLEMENT {
                    self.mp_auto_flatten_target = 0;
                } else {
                    let mut scratch_terrain = self.state.terrain.clone();
                    let mut scratch_player = self.state.players[self.state.local_side.index()];
                    scratch_player.cmd = 0;
                    let done = flatten_settlement_step(
                        &mut scratch_terrain,
                        &mut scratch_player,
                        self.state.game_options,
                        e.tile_idx,
                        &HUMAN_FLATTEN_OFFSETS,
                    );
                    if done {
                        self.mp_auto_flatten_target = 0;
                    } else if scratch_player.cmd != 0 {
                        return Command::from_wire(
                            scratch_player.cmd,
                            scratch_player.arg1,
                            scratch_player.arg2,
                        );
                    }
                }
            }
        }
        Command::None
    }

    fn step_simulation_if_ready(&mut self) {
        if self.mode != AppMode::Playing {
            return;
        }
        let is_mp = self.net.is_some();
        if !is_mp {
            if let Some(cmd) = self.local_cmd_queue.pop_front() {
                self.state.queue_command(self.state.local_side, cmd);
            } else if let Some(cmd) = self.input.take_raise_burst_cmd(&self.hud_ui) {
                self.state.queue_command(self.state.local_side, cmd);
            }
            self.run_single_sim_tick();
            return;
        }

        // 2P TCP Lockstep tick progression (non-blocking inside the 60 Hz presentation loop).
        let handshake_done = self.net.as_ref().is_some_and(|n| n.handshake_done);
        if !handshake_done {
            return;
        }
        let expected_seed = self.state.prng.seed;
        let mut net_err: Option<NetError> = None;
        let mut ready_pair: Option<(Command, Command)> = None;

        let local_cmd = if self
            .net
            .as_ref()
            .is_some_and(|n| !n.turn_sent_for_tick)
        {
            self.next_local_command()
        } else {
            Command::None
        };

        if let Some(session) = self.net.as_mut() {
            if !session.turn_sent_for_tick {
                let pkt = TurnPacket5::from_command(local_cmd, expected_seed);
                match session.lockstep.send_turn(&pkt) {
                    Ok(()) => {
                        session.turn_sent_for_tick = true;
                        session.turn_wait_started = Some(Instant::now());
                        session.pending_remote_cmd = Some(local_cmd);
                    }
                    Err(e) => net_err = Some(e),
                }
            }
            if net_err.is_none() && session.turn_sent_for_tick {
                match session.lockstep.poll_turn(expected_seed) {
                    Ok(Some(remote_pkt)) => {
                        let remote_cmd = Command::from_wire(
                            remote_pkt.cmd,
                            remote_pkt.arg1,
                            remote_pkt.arg2,
                        );
                        let sent_local = session.pending_remote_cmd.take().unwrap_or(Command::None);
                        session.turn_sent_for_tick = false;
                        session.turn_wait_started = None;
                        ready_pair = Some((sent_local, remote_cmd));
                    }
                    Ok(None) => {
                        if let Some(started) = session.turn_wait_started {
                            if started.elapsed() >= Duration::from_secs(5) {
                                net_err = Some(NetError::Timeout);
                            }
                        }
                    }
                    Err(e) => net_err = Some(e),
                }
            }
        }

        if let Some(err) = net_err {
            self.handle_net_error(err);
            return;
        }
        if let Some((lc, rc)) = ready_pair {
            let local_side = self.state.local_side;
            let remote_side = local_side.opposite();
            self.state.queue_command(local_side, lc);
            self.state.queue_command(remote_side, rc);
            self.run_single_sim_tick();
        }
    }

    fn run_single_sim_tick(&mut self) {
        self.state.visible_sfx_flags = self.last_report.visible_sfx_flags;
        let events = self.state.step_tick();
        self.dispatch_sim_events(&events);
    }

    fn dispatch_sim_events(&mut self, events: &[SimEvent]) {
        for ev in events {
            match *ev {
                SimEvent::Sfx(id) => {
                    self.audio.send(AudioCommand::TriggerSfx(id));
                }
                SimEvent::ScreenShake { frames } => {
                    self.hud_ui.shake_frames = self.hud_ui.shake_frames.max(frames);
                }
                SimEvent::GameEnded { winner } => {
                    let local = self.state.local_side;
                    let enemy = local.opposite();
                    let won = winner == local;
                    let final_score = compute_final_score(
                        self.state.score,
                        self.state.battles_won[local.index()] as i32,
                        self.state.battles_won[enemy.index()] as i32,
                        self.state.players[local.index()].options_flags,
                        self.state.players[enemy.index()].options_flags,
                        self.state.one_player,
                        self.state.players[enemy.index()].rate_inv,
                        won,
                    );
                    let (next_id, conquered_all) = if won && self.conquest_mode {
                        advance_conquest(self.state.conquest_id, final_score)
                    } else {
                        (self.state.conquest_id, false)
                    };
                    self.state.paused = true;
                    self.modal = Some(ModalDialog::game_stats(
                        &self.state,
                        won,
                        final_score,
                        next_id,
                        conquered_all,
                    ));
                }
                SimEvent::MonsterSpawned { .. }
                | SimEvent::BattleWon { .. }
                | SimEvent::LeaderDied { .. } => {}
            }
        }
    }

    fn handle_paint_world_switch(&mut self, arg: u8) {
        if self.worlds.is_empty() {
            return;
        }
        let count = self.worlds.len();
        let cur = self.state.world_idx as usize % count;
        let next = if arg == 0 {
            (cur + count - 1) % count
        } else if arg == 1 {
            (cur + 1) % count
        } else {
            (arg.saturating_sub(10) as usize) % count
        };
        self.state.world_idx = next as u16;
        self.state.world = self.worlds[next].clone();
        self.set_banner(format!("WORLD {}: {}", next, self.state.world.name), 2.5);
    }

    fn handle_intro_outcome(&mut self, outcome: IntroOutcome) {
        match outcome {
            IntroOutcome::None => {}
            IntroOutcome::StartTutorial => {
                self.conquest_mode = false;
                self.state = GameState::new_tutorial(first_world_params(&self.assets));
                self.mode = AppMode::Playing;
                self.modal = None;
                center_camera_on_start(&self.state, &mut self.hud_ui);
                self.audio.send(AudioCommand::StartGameMusic);
            }
            IntroOutcome::StartConquest => {
                self.conquest_mode = true;
                let recs = campaign_records(&self.assets, self.campaign);
                self.state = GameState::new_conquest(0, recs, &self.worlds, Side::Good);
                self.mode = AppMode::Playing;
                self.modal = None;
                center_camera_on_start(&self.state, &mut self.hud_ui);
                self.audio.send(AudioCommand::StartGameMusic);
            }
            IntroOutcome::StartCustom => {
                self.conquest_mode = false;
                let players = [
                    PlayerConfig {
                        is_ai: false,
                        ..PlayerConfig::default()
                    },
                    PlayerConfig {
                        is_ai: true,
                        ..PlayerConfig::default()
                    },
                ];
                self.state = GameState::new_custom(
                    0x1989,
                    first_world_params(&self.assets),
                    0,
                    Side::Good,
                    true,
                    GameOptions::BUILD_NEAR_TOWNS,
                    players,
                );
                self.mode = AppMode::Playing;
                self.modal = None;
                center_camera_on_start(&self.state, &mut self.hud_ui);
                self.audio.send(AudioCommand::StartGameMusic);
            }
        }
    }

    fn handle_ui_action(&mut self, action: UiAction) {
        match action {
            UiAction::None => {}
            UiAction::Close | UiAction::ResumePlay => {
                self.modal = None;
            }
            UiAction::OpenDialog(dialog) => {
                // Ensure SaveLoad refreshes file list from configured --saves directory.
                let fixed = match dialog {
                    ModalDialog::SaveLoad { saving, .. } => {
                        ModalDialog::save_load(saving, &self.saves_dir)
                    }
                    other => other,
                };
                self.modal = Some(fixed);
            }
            UiAction::TogglePaintMode => {
                // ui.rs already sets state.paint_mode = true; do NOT double-toggle!
                self.modal = None;
            }
            UiAction::SetLocalSide(_)
            | UiAction::SetModeOnePlayer
            | UiAction::SetMatchup { .. } => {
                self.send_sub8_if_connected();
            }
            UiAction::SetModeTwoPlayers => {
                self.modal = Some(ModalDialog::multiplayer_setup(self.state.local_side));
            }
            UiAction::StartConquest {
                conquest_id,
                campaign,
            } => {
                self.campaign = campaign;
                self.conquest_mode = true;
                let recs = campaign_records(&self.assets, campaign);
                self.state =
                    GameState::new_conquest(conquest_id, recs, &self.worlds, self.state.local_side);
                self.modal = None;
                self.mode = AppMode::Playing;
                center_camera_on_start(&self.state, &mut self.hud_ui);
            }
            UiAction::StartCustom { seed, world_idx } => {
                self.conquest_mode = false;
                let idx = (world_idx as usize) % self.worlds.len().max(1);
                let world = self.worlds.get(idx).cloned().unwrap_or_default();
                let mut players = self.state.players;
                if self.state.one_player && !players[self.state.local_side.index()].is_ai {
                    players[self.state.local_side.opposite().index()].is_ai = true;
                }
                self.state = GameState::new_custom(
                    seed,
                    world,
                    idx as u16,
                    self.state.local_side,
                    self.state.one_player,
                    self.state.game_options,
                    players,
                );
                self.modal = None;
                self.mode = AppMode::Playing;
                center_camera_on_start(&self.state, &mut self.hud_ui);
            }
            UiAction::NextMap => {
                if self.conquest_mode {
                    let (next_id, _) = advance_conquest(self.state.conquest_id, self.state.score);
                    let recs = campaign_records(&self.assets, self.campaign);
                    self.state =
                        GameState::new_conquest(next_id, recs, &self.worlds, self.state.local_side);
                } else {
                    let next_seed = self.state.map_seed.wrapping_add(1);
                    let world = self
                        .worlds
                        .get(self.state.world_idx as usize)
                        .cloned()
                        .unwrap_or_default();
                    self.state = GameState::new_custom(
                        next_seed,
                        world,
                        self.state.world_idx,
                        self.state.local_side,
                        self.state.one_player,
                        self.state.game_options,
                        self.state.players,
                    );
                }
                self.modal = None;
                center_camera_on_start(&self.state, &mut self.hud_ui);
            }
            UiAction::RestartMap | UiAction::TryAgain => {
                if self.conquest_mode {
                    let recs = campaign_records(&self.assets, self.campaign);
                    self.state = GameState::new_conquest(
                        self.state.conquest_id,
                        recs,
                        &self.worlds,
                        self.state.local_side,
                    );
                } else {
                    let world = self
                        .worlds
                        .get(self.state.world_idx as usize)
                        .cloned()
                        .unwrap_or_default();
                    self.state = GameState::new_custom(
                        self.state.map_seed,
                        world,
                        self.state.world_idx,
                        self.state.local_side,
                        self.state.one_player,
                        self.state.game_options,
                        self.state.players,
                    );
                }
                self.modal = None;
                center_camera_on_start(&self.state, &mut self.hud_ui);
            }
            UiAction::Surrender => {
                self.send_sub8_if_connected();
                self.modal = None;
            }
            UiAction::GameOptionsChanged(_) => {
                self.send_sub8_if_connected();
            }
            UiAction::PlayerOptionsChanged {
                side,
                options_flags,
                aggression_inv,
                rate_inv,
            } => {
                if let Some(session) = self.net.as_mut() {
                    if let Err(e) = session.lockstep.send_sub7(&SubCmd7 {
                        options_flags: options_flags.bits(),
                        target_side: side as u8,
                        aggression_inv: aggression_inv as u8,
                        rate_inv: rate_inv as u8,
                    }) {
                        self.handle_net_error(e);
                    }
                }
            }
            UiAction::SaveGame { name } => {
                if let Err(e) = ensure_saves_dir(&self.saves_dir) {
                    if let Some(ModalDialog::SaveLoad { error, .. }) = self.modal.as_mut() {
                        *error = Some(format!("MKDIR ERR: {e}"));
                    }
                    return;
                }
                let path = self.saves_dir.join(&name);
                let bytes = save_dos_gam(&self.state);
                match fs::write(&path, &bytes) {
                    Ok(()) => {
                        self.modal = None;
                        self.set_banner(format!("SAVED {name}"), 3.0);
                    }
                    Err(_) => {
                        if let Some(ModalDialog::SaveLoad { error, .. }) = self.modal.as_mut() {
                            *error = Some(String::from("ERROR IN SAVING"));
                        }
                    }
                }
            }
            UiAction::LoadGame { name } => {
                let path = self.saves_dir.join(&name);
                match fs::read(&path).map_err(|e| e.to_string()).and_then(|b| {
                    load_gam(&b, &self.worlds).map_err(|e| e.to_string())
                }) {
                    Ok(loaded) => {
                        self.state = loaded;
                        self.modal = None;
                        self.mode = AppMode::Playing;
                        center_camera_on_start(&self.state, &mut self.hud_ui);
                        self.set_banner(format!("LOADED {name}"), 3.0);
                    }
                    Err(_) => {
                        if let Some(ModalDialog::SaveLoad { error, .. }) = self.modal.as_mut() {
                            *error = Some(String::from("ERROR IN LOADING"));
                        }
                    }
                }
            }
            UiAction::ProceedToVictory {
                next_conquest_id,
                conquered_all,
                score,
            } => {
                self.modal = None;
                let mut vc = VictoryController::new(
                    self.state.conquest_id,
                    next_conquest_id,
                    conquered_all,
                    score,
                );
                if let Some(seq) = vc.take_speech_sequence() {
                    self.audio.send(AudioCommand::SpeakVictory(seq));
                }
                self.victory = Some(vc);
                self.mode = AppMode::Victory;
            }
            UiAction::NewGame => {
                self.modal = Some(ModalDialog::world_to_conquer(0, self.campaign));
            }
            UiAction::ConnectHost {
                port,
                side,
                use_saved,
            } => {
                if let Err(e) = self.start_host_session(port, side, use_saved) {
                    if let Some(ModalDialog::MultiplayerSetup { error, .. }) = self.modal.as_mut() {
                        *error = Some(e);
                    }
                }
            }
            UiAction::ConnectJoin {
                address,
                side,
                use_saved,
            } => {
                if let Err(e) = self.start_connect_session(&address, side, use_saved) {
                    if let Some(ModalDialog::MultiplayerSetup { error, .. }) = self.modal.as_mut() {
                        *error = Some(e);
                    }
                }
            }
            UiAction::SendChat(msg) => {
                self.chat_history.push((self.state.local_side, msg.clone()));
                if let Some(session) = self.net.as_mut() {
                    if let Err(e) = session.lockstep.send_chat(&msg) {
                        self.handle_net_error(e);
                        return;
                    }
                }
                self.modal = None;
                self.set_banner(format!("YOU: {msg}"), 3.0);
            }
        }
    }

    fn send_sub8_if_connected(&mut self) {
        let Some(session) = self.net.as_mut() else {
            return;
        };
        let surrender = match self.state.surrender_side {
            Some(Side::Good) => 0,
            Some(Side::Evil) => 1,
            None => 0xff,
        };
        if let Err(e) = session.lockstep.send_sub8(&SubCmd8 {
            game_options: self.state.game_options.bits(),
            one_player: u8::from(self.state.one_player),
            paint_mode: u8::from(self.state.paint_mode),
            local_side: self.state.local_side as u8,
            good_is_ai: u8::from(self.state.players[0].is_ai),
            evil_is_ai: u8::from(self.state.players[1].is_ai),
            map_action: 0,
            surrender_side: surrender,
            saved_flag: 0,
            one_player_dup: u8::from(self.state.one_player),
            reconnect_flag: 0,
        }) {
            self.handle_net_error(e);
        }
    }

    fn handle_input_action(&mut self, action: InputAction) {
        match action {
            InputAction::None => {}
            InputAction::Command(Command::PaintSwitchWorld { arg }) => {
                self.handle_paint_world_switch(arg);
            }
            InputAction::Command(cmd) => {
                if self.net.is_some() {
                    self.local_cmd_queue.push_back(cmd);
                } else if matches!(cmd, Command::TogglePause) {
                    // Instant responsive pause in 1P mode.
                    self.state.paused = !self.state.paused;
                    self.state.anim_parity = 0;
                } else {
                    self.state.queue_command(self.state.local_side, cmd);
                }
            }
            InputAction::StartAutoFlatten { target_entity } => {
                if self.net.is_some() {
                    self.mp_auto_flatten_target = target_entity;
                } else {
                    self.state.auto_flatten_target = target_entity;
                }
            }
            InputAction::SpeedChange { .. } => {
                self.set_banner(format!("SPEED {:.1} HZ", self.input.sim_hz()), 1.5);
            }
            InputAction::Quit => {
                self.running = false;
            }
            InputAction::ToggleFullscreen => {
                self.toggle_fullscreen_req = true;
            }
            InputAction::Screenshot => {
                self.screenshot_req = true;
            }
            InputAction::ToggleMusic => {
                self.hud_ui.music_enabled = !self.hud_ui.music_enabled;
                self.audio
                    .send(AudioCommand::SetMusicEnabled(self.hud_ui.music_enabled));
            }
            InputAction::ToggleSfx => {
                self.hud_ui.sfx_enabled = !self.hud_ui.sfx_enabled;
                self.audio
                    .send(AudioCommand::SetSfxEnabled(self.hud_ui.sfx_enabled));
            }
            InputAction::OpenGameSetup => {
                self.modal = Some(ModalDialog::game_setup(self.conquest_mode));
            }
            InputAction::OpenPlayerOptions { side } => {
                let read_only = self.conquest_mode && side == self.state.local_side.opposite();
                self.modal = Some(ModalDialog::player_options(side, read_only));
            }
            InputAction::OpenChat => {
                self.modal = Some(ModalDialog::chat_modal(self.chat_history.clone()));
            }
        }
    }

    fn handle_sdl_event(&mut self, event: Event, win_size: (u32, u32), pixel_size: (u32, u32)) {
        match event {
            Event::Quit { .. } => {
                self.running = false;
            }
            Event::KeyDown {
                scancode: Some(sc),
                keymod,
                repeat,
                ..
            } => {
                if sc == Scancode::Escape
                    && keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD)
                    && !repeat
                {
                    self.running = false;
                    return;
                }
                if sc == Scancode::Return
                    && keymod.intersects(Mod::LALTMOD | Mod::RALTMOD)
                    && !repeat
                {
                    self.toggle_fullscreen_req = true;
                    return;
                }
                if sc == Scancode::F12 && !repeat {
                    self.screenshot_req = true;
                    return;
                }

                // Missing assets screen exits cleanly on Esc.
                if self.missing_assets_fatal {
                    if sc == Scancode::Escape && !repeat {
                        self.running = false;
                    }
                    return;
                }

                // Active modal captures navigation/control keys.
                if let Some(mut modal) = self.modal.take() {
                    let ui_key = match sc {
                        Scancode::Escape => Some(UiKey::Escape),
                        Scancode::Return | Scancode::KpEnter => Some(UiKey::Enter),
                        Scancode::Backspace => Some(UiKey::Backspace),
                        Scancode::Delete => Some(UiKey::Delete),
                        Scancode::Tab => Some(UiKey::Tab),
                        Scancode::Up => Some(UiKey::Up),
                        Scancode::Down => Some(UiKey::Down),
                        Scancode::Left => Some(UiKey::Left),
                        Scancode::Right => Some(UiKey::Right),
                        _ => None,
                    };
                    if let Some(k) = ui_key {
                        let action = modal.handle_event(UiEvent::KeyDown(k), &mut self.state, &self.assets);
                        self.modal = Some(modal);
                        self.handle_ui_action(action);
                    } else {
                        self.modal = Some(modal);
                    }
                    return;
                }

                // Cancel pending TCP handshake cleanly on Escape.
                if sc == Scancode::Escape
                    && !repeat
                    && self.net.as_ref().is_some_and(|n| !n.handshake_done)
                {
                    self.handle_net_error(NetError::Disconnected);
                    return;
                }

                match self.mode {
                    AppMode::Intro => {
                        if !repeat {
                            let ch = scancode_to_intro_char(sc);
                            let out = self.intro.handle_key(ch);
                            if let Some(ev) = self.intro.take_music_event() {
                                self.dispatch_intro_music(ev);
                            }
                            self.handle_intro_outcome(out);
                        }
                    }
                    AppMode::Victory => {
                        if !repeat {
                            if let Some(vc) = self.victory.as_ref() {
                                if vc.handle_key() == VictoryOutcome::Continue {
                                    self.finish_victory();
                                }
                            }
                        }
                    }
                    AppMode::Playing => {
                        let action = self.input.handle_event(
                            InputEvent::KeyDown {
                                scancode: sc,
                                keymod,
                                repeat,
                            },
                            &mut self.state,
                            &mut self.hud_ui,
                        );
                        self.handle_input_action(action);
                    }
                }
            }
            Event::TextInput { text, .. } => {
                if let Some(mut modal) = self.modal.take() {
                    let mut action = UiAction::None;
                    for ch in text.chars() {
                        if ch.is_ascii() && !ch.is_ascii_control() {
                            action = modal.handle_event(
                                UiEvent::KeyDown(UiKey::Char(ch)),
                                &mut self.state,
                                &self.assets,
                            );
                        }
                    }
                    self.modal = Some(modal);
                    self.handle_ui_action(action);
                }
            }
            Event::MouseMotion { x, y, .. } => {
                if let Some((fx, fy)) =
                    map_window_to_fb(x, y, win_size.0, win_size.1, pixel_size.0, pixel_size.1)
                {
                    self.hud_ui.mouse_x = fx;
                    self.hud_ui.mouse_y = fy;
                    if self.mode == AppMode::Playing && self.modal.is_none() {
                        let _ = self.input.handle_event(
                            InputEvent::MouseMove { x: fx, y: fy },
                            &mut self.state,
                            &mut self.hud_ui,
                        );
                    }
                }
            }
            Event::MouseButtonDown {
                mouse_btn, x, y, ..
            } => {
                let Some((fx, fy)) =
                    map_window_to_fb(x, y, win_size.0, win_size.1, pixel_size.0, pixel_size.1)
                else {
                    return;
                };
                let button = match mouse_btn {
                    SdlMouseButton::Left => MouseButton::Left,
                    SdlMouseButton::Right => MouseButton::Right,
                    _ => return,
                };
                self.hud_ui.mouse_x = fx;
                self.hud_ui.mouse_y = fy;

                if let Some(mut modal) = self.modal.take() {
                    let action = modal.handle_event(
                        UiEvent::MouseDown { x: fx, y: fy, button },
                        &mut self.state,
                        &self.assets,
                    );
                    self.modal = Some(modal);
                    self.handle_ui_action(action);
                    return;
                }

                match self.mode {
                    AppMode::Intro => {
                        if button == MouseButton::Left {
                            let out = self.intro.handle_click(fx, fy);
                            if let Some(ev) = self.intro.take_music_event() {
                                self.dispatch_intro_music(ev);
                            }
                            self.handle_intro_outcome(out);
                        }
                    }
                    AppMode::Victory => {
                        if let Some(vc) = self.victory.as_ref() {
                            if vc.handle_click() == VictoryOutcome::Continue {
                                self.finish_victory();
                            }
                        }
                    }
                    AppMode::Playing => {
                        let action = self.input.handle_event(
                            InputEvent::MouseDown { x: fx, y: fy, button },
                            &mut self.state,
                            &mut self.hud_ui,
                        );
                        self.handle_input_action(action);
                    }
                }
            }
            Event::MouseButtonUp { mouse_btn, .. } => {
                let button = match mouse_btn {
                    SdlMouseButton::Left => MouseButton::Left,
                    SdlMouseButton::Right => MouseButton::Right,
                    _ => return,
                };
                if self.mode == AppMode::Playing && self.modal.is_none() {
                    let _ = self.input.handle_event(
                        InputEvent::MouseUp { button },
                        &mut self.state,
                        &mut self.hud_ui,
                    );
                }
            }
            _ => {}
        }
    }

    fn dispatch_intro_music(&self, ev: IntroMusicEvent) {
        match ev {
            IntroMusicEvent::PlayTitleMusic => self.audio.send(AudioCommand::PlayTitleMusic),
            IntroMusicEvent::StopTitleMusic => self.audio.send(AudioCommand::StopTitleMusic),
        }
    }

    fn finish_victory(&mut self) {
        let Some(vc) = self.victory.take() else {
            return;
        };
        if vc.conquered_all {
            self.intro = IntroController::new();
            self.mode = AppMode::Intro;
            self.audio.send(AudioCommand::StopAll);
        } else {
            let recs = campaign_records(&self.assets, self.campaign);
            self.state =
                GameState::new_conquest(vc.next_conquest_id, recs, &self.worlds, self.state.local_side);
            self.mode = AppMode::Playing;
            center_camera_on_start(&self.state, &mut self.hud_ui);
            self.audio.send(AudioCommand::StartGameMusic);
        }
    }

    fn update(&mut self, dt: f64) {
        if let Some((_, ref mut rem)) = self.banner {
            *rem -= dt;
            if *rem <= 0.0 {
                self.banner = None;
            }
        }

        if self.missing_assets_fatal {
            return;
        }

        if self.net.is_some() {
            self.poll_network_handshake_and_side();
        }

        match self.mode {
            AppMode::Intro => {
                self.intro.tick(&self.assets);
                if let Some(ev) = self.intro.take_music_event() {
                    self.dispatch_intro_music(ev);
                }
            }
            AppMode::Playing => {
                let tick_period = 1.0 / self.input.sim_hz();
                self.sim_accum += dt;
                // Cap catch-up steps per presentation frame.
                let mut steps = 0usize;
                while self.sim_accum >= tick_period && steps < 4 {
                    self.sim_accum -= tick_period;
                    self.step_simulation_if_ready();
                    steps += 1;
                }
                if self.hud_ui.shake_frames > 0 {
                    self.hud_ui.shake_frames -= 1;
                }
                let waiting_peer = self.net.as_ref().is_some_and(|n| !n.handshake_done);
                sync_cursor_sprite(&self.state, &mut self.hud_ui, waiting_peer);
            }
            AppMode::Victory => {
                self.vbi_accum += dt;
                let vbi_period = 1.0 / VBI_HZ;
                while self.vbi_accum >= vbi_period {
                    self.vbi_accum -= vbi_period;
                    if let Some(vc) = self.victory.as_mut() {
                        vc.tick(self.audio.is_speech_playing());
                    }
                }
            }
        }

        let local = self.state.local_side.index();
        let enemy = self.state.local_side.opposite().index();
        self.audio.send(AudioCommand::SetHeartbeat {
            own_pop: self.state.factions[local].total_pop_hp,
            enemy_pop: self.state.factions[enemy].total_pop_hp,
            muted: self.modal.is_some() || self.state.paused || self.mode != AppMode::Playing,
        });
    }

    fn render(&mut self, fb: &mut Framebuffer) {
        if self.missing_assets_fatal {
            fb.palette = self.assets.gameplay_palette.clone();
            fb.clear(0);
            if let Some(modal) = &self.modal {
                modal.render(fb, &self.state, &self.assets);
            }
            return;
        }

        match self.mode {
            AppMode::Intro => {
                self.intro
                    .render(fb, &self.assets, Some((self.hud_ui.mouse_x, self.hud_ui.mouse_y)));
            }
            AppMode::Playing => {
                fb.palette = self.assets.gameplay_palette.clone();
                self.last_report =
                    self.renderer
                        .render_game(fb, &self.state, &self.assets, &self.hud_ui);
            }
            AppMode::Victory => {
                if let Some(vc) = &self.victory {
                    vc.render(fb, &self.assets);
                }
            }
        }

        if let Some(modal) = &self.modal {
            modal.render(fb, &self.state, &self.assets);
        }

        if let Some((ref msg, _)) = self.banner {
            let font = if self.assets.font.is_empty() {
                clean_room_fallback_font()
            } else {
                self.assets.font.clone()
            };
            let text_w = (msg.len().min(36) * 8) as i32;
            let bw = (text_w + 12).min(FB_WIDTH as i32 - 8);
            let bx = (FB_WIDTH as i32 - bw) / 2;
            fb.draw_rect(bx, 4, bw, 14, 0);
            fb.draw_rect_outline(bx, 4, bw, 14, 5);
            let shown = &msg[..msg.len().min(36)];
            let tx = bx + (bw - shown.len() as i32 * 8) / 2;
            fb.draw_text(&font, tx, 7, shown, Some(10));
        }
    }

    fn save_screenshot(&mut self, fb: &Framebuffer) {
        if let Err(e) = ensure_saves_dir(&self.saves_dir) {
            self.set_banner(format!("SHOT ERR: {e}"), 3.0);
            return;
        }
        self.screenshot_counter = self.screenshot_counter.saturating_add(1);
        let name = format!("screenshot_{:04}.ppm", self.screenshot_counter);
        let path = self.saves_dir.join(&name);
        match fb.write_ppm(&path) {
            Ok(()) => self.set_banner(format!("SHOT {name}"), 2.5),
            Err(e) => self.set_banner(format!("SHOT ERR: {e}"), 3.0),
        }
    }
}

fn scancode_to_intro_char(sc: Scancode) -> char {
    match sc {
        Scancode::_1 => '1',
        Scancode::_2 => '2',
        Scancode::_3 => '3',
        Scancode::Return => '\n',
        Scancode::Escape => '\x1b',
        _ => ' ',
    }
}

fn run_interactive(cli: CliConfig, assets: AssetPack, missing_assets: bool) -> Result<(), String> {
    let sdl = sdl3::init().map_err(|e| format!("SDL3 init failed: {e}"))?;
    let video = sdl.video().map_err(|e| format!("SDL3 video init failed: {e}"))?;
    let window = video
        .window("OpenPopulous", WINDOW_INITIAL_W, WINDOW_INITIAL_H)
        .position_centered()
        .resizable()
        .high_pixel_density()
        .build()
        .map_err(|e| format!("SDL3 window creation failed: {e}"))?;

    let mut canvas = window.into_canvas();
    let texture_creator = canvas.texture_creator();
    let mut texture = texture_creator
        .create_texture_streaming(PixelFormat::RGBA32, FB_WIDTH as u32, FB_HEIGHT as u32)
        .map_err(|e| format!("SDL3 texture creation failed: {e}"))?;
    texture.set_scale_mode(ScaleMode::Nearest);

    let _audio_output = if missing_assets {
        None
    } else {
        match sdl.audio() {
            Ok(audio_sub) => match SdlAudioOutput::open(&audio_sub, AudioEngine::from_pack(&assets))
            {
                Ok(out) => Some(out),
                Err(e) => {
                    eprintln!("warning: audio disabled ({e})");
                    None
                }
            },
            Err(e) => {
                eprintln!("warning: audio subsystem unavailable ({e})");
                None
            }
        }
    };
    let audio_handle = _audio_output
        .as_ref()
        .map_or_else(AudioHandle::noop, SdlAudioOutput::handle);

    if !missing_assets {
        sdl.mouse().show_cursor(false);
    }

    let mut app = App::new(assets, cli.saves_dir, audio_handle, missing_assets);
    if !missing_assets {
        if let Some(port) = cli.host_port {
            if let Err(e) = app.start_host_session(port, Side::Evil, false) {
                eprintln!("warning: --host {port} failed ({e})");
                app.set_banner(format!("HOST ERR: {e}"), BANNER_DURATION_SECS);
            }
        } else if let Some(ref addr) = cli.connect_addr {
            if let Err(e) = app.start_connect_session(addr, Side::Good, false) {
                eprintln!("warning: --connect {addr} failed ({e})");
                app.set_banner(format!("CONNECT ERR: {e}"), BANNER_DURATION_SECS);
            }
        }
    }

    let mut events = sdl
        .event_pump()
        .map_err(|e| format!("SDL3 event pump failed: {e}"))?;
    let mut fb = Framebuffer::new(app.assets.gameplay_palette.clone());
    let mut rgba_buf = vec![0u8; FB_WIDTH * FB_HEIGHT * 4];
    let mut text_input_active = false;
    let mut prev_tick = Instant::now();

    while app.running {
        let frame_start = Instant::now();
        let dt = frame_start
            .duration_since(prev_tick)
            .as_secs_f64()
            .min(MAX_DT_SECS);
        prev_tick = frame_start;

        let win_size = canvas.window_mut().size();
        let pixel_size = canvas.output_size().unwrap_or(win_size);

        for event in events.poll_iter() {
            app.handle_sdl_event(event, win_size, pixel_size);
        }

        let want_text_input = app.modal.is_some() && !app.missing_assets_fatal;
        if want_text_input != text_input_active {
            if want_text_input {
                video.text_input().start(canvas.window_mut());
            } else {
                video.text_input().stop(canvas.window_mut());
            }
            text_input_active = want_text_input;
        }

        if app.toggle_fullscreen_req {
            app.toggle_fullscreen_req = false;
            let is_fs = canvas.window_mut().fullscreen_state() != FullscreenType::Off;
            let _ = canvas.window_mut().set_fullscreen(!is_fs);
        }

        app.update(dt);
        app.render(&mut fb);

        if app.screenshot_req {
            app.screenshot_req = false;
            app.save_screenshot(&fb);
        }

        fb.to_rgba8888(&mut rgba_buf);
        texture
            .with_lock(None, |dst, pitch| {
                let row_bytes = FB_WIDTH * 4;
                for y in 0..FB_HEIGHT {
                    let src_off = y * row_bytes;
                    let dst_off = y * pitch;
                    dst[dst_off..dst_off + row_bytes]
                        .copy_from_slice(&rgba_buf[src_off..src_off + row_bytes]);
                }
            })
            .map_err(|e| format!("texture lock failed: {e}"))?;

        let (out_w, out_h) = canvas.output_size().unwrap_or(win_size);
        let (dx, dy, dw, dh) = compute_letterbox_rect(out_w, out_h);
        canvas.set_draw_color(Color::RGB(0, 0, 0));
        canvas.clear();
        canvas
            .copy(&texture, None, FRect::new(dx, dy, dw, dh))
            .map_err(|e| format!("canvas copy failed: {e}"))?;
        canvas.present();

        let elapsed = frame_start.elapsed();
        if elapsed < TARGET_FRAME_DURATION {
            std::thread::sleep(TARGET_FRAME_DURATION - elapsed);
        }
    }

    if text_input_active {
        video.text_input().stop(canvas.window_mut());
    }
    if let Some(mut session) = app.net.take() {
        session.lockstep.close();
    }
    app.audio.send(AudioCommand::StopAll);
    if !missing_assets {
        sdl.mouse().show_cursor(true);
    }
    Ok(())
}

fn main() {
    let cli = match parse_args(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    if cli.show_help {
        print_help();
        return;
    }

    let load_res = load_assets(&cli);
    if let Some(ref out_dir) = cli.headless_verify {
        let assets = match load_res {
            Ok(a) => a,
            Err(diag) => {
                eprintln!("{diag}");
                std::process::exit(1);
            }
        };
        if let Err(e) = run_headless_verify(out_dir, &assets) {
            eprintln!("headless-verify failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    let (assets, missing_assets) = match load_res {
        Ok(a) => {
            println!("Loaded assets: {}", a.summary());
            (a, false)
        }
        Err(diag) => {
            eprintln!("{diag}");
            (missing_assets_fallback_pack(diag), true)
        }
    };

    if let Err(e) = run_interactive(cli, assets, missing_assets) {
        eprintln!("fatal: {e}");
        std::process::exit(1);
    }
}
