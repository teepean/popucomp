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
use pop_sim::ai::HUMAN_FLATTEN_OFFSETS;
use pop_sim::gam::{compute_gam_checksum, load_gam, save_dos_gam};
use pop_sim::progression::{advance_conquest, compute_final_score};
use pop_sim::protocol::{Handshake22, SubCmd7, SubCmd8, TurnPacket5};
use pop_sim::types::{
    Command, GameOptions, LevelRecord, PlayerConfig, PlayerPerm, Side, SimEvent, WorldParams,
    EF_SETTLEMENT, ENTITY_CAP, MAP_SIZE, TILE_COUNT, VERTEX_GRID,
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

    // 2. Intro diorama (180 VBI ticks at 50 Hz = 60 bounce steps).
    intro.enter_diorama();
    for _ in 0..180 {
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
        self.reset_transient_map_state();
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
        self.reset_transient_map_state();
        self.mode = AppMode::Playing;
        self.modal = None;
        center_camera_on_start(&self.state, &mut self.hud_ui);
        self.audio.send(AudioCommand::StartGameMusic);
        self.set_banner(format!("CONNECTING {addr}"), 60.0);
        Ok(())
    }

    fn reset_transient_map_state(&mut self) {
        self.hud_ui.shake_frames = 0;
        self.hud_ui.swamp_cursor_active = false;
        self.input.raise_burst_remaining = 0;
        self.last_report.visible_sfx_flags = 0;
        self.sim_accum = 0.0;
        self.vbi_accum = 0.0;
        self.mp_auto_flatten_target = 0;
        self.local_cmd_queue.clear();
    }

    fn disconnect_net_for_local_map(&mut self) -> bool {
        self.local_cmd_queue.clear();
        self.mp_auto_flatten_target = 0;
        if let Some(mut session) = self.net.take() {
            session.lockstep.close();
            true
        } else {
            false
        }
    }

    fn apply_handshake(
        &mut self,
        local_hs: Handshake22,
        is_host: bool,
        remote_hs: Handshake22,
    ) -> Result<(), NetError> {
        let local_saved = local_hs.use_this_landscape != 0;
        let remote_saved = remote_hs.use_this_landscape != 0;
        if local_saved != remote_saved {
            return Err(NetError::HandshakeMismatch(String::from(
                "landscape mode mismatch (saved vs fresh)",
            )));
        }

        let local_side = if is_host {
            Side::from_u8(local_hs.side.max(0) as u8)
        } else {
            Side::from_u8(remote_hs.side.max(0) as u8).opposite()
        };

        if local_saved {
            if local_hs.save_checksum != remote_hs.save_checksum {
                return Err(NetError::HandshakeMismatch(String::from(
                    "save checksum mismatch",
                )));
            }
            // Both peers verified identical saved landscapes: preserve loaded GameState on both.
            self.state.local_side = local_side;
            self.state.one_player = false;
            self.state.players[0].is_ai = false;
            self.state.players[1].is_ai = false;
            self.state.paused = false;
            return Ok(());
        }

        // Fresh map: host's Handshake22 is authoritative for map seed, world, and initial rules.
        let auth_hs = if is_host { local_hs } else { remote_hs };
        let world_idx = (auth_hs.world_idx.max(0) as usize) % self.worlds.len().max(1);
        let world = self.worlds.get(world_idx).cloned().unwrap_or_default();
        let player_cfg = PlayerConfig {
            is_ai: false,
            aggression_inv: auth_hs.aggression_inv.clamp(1, 10),
            rate_inv: auth_hs.rate_inv.clamp(1, 10),
            options_flags: PlayerPerm(auth_hs.options_flags as u16),
            ..PlayerConfig::default()
        };
        let players = [player_cfg, player_cfg];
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
        self.reset_transient_map_state();
        Ok(())
    }

    fn handle_net_error(&mut self, err: NetError) {
        let banner = err.banner();
        eprintln!("net error: {err}");
        let _ = self.disconnect_net_for_local_map();
        self.state.switch_to_one_player();
        self.state.paused = true;
        self.set_banner(banner, BANNER_DURATION_SECS);
    }

    fn apply_remote_sub8(&mut self, s8: &SubCmd8) {
        apply_sub8_to_state(&mut self.state, s8);
        if self.state.surrender_side.is_some() && self.state.game_over.is_none() {
            self.state.paused = false;
            self.state.paint_mode = false;
        }
        if self.state.one_player && self.net.is_some() {
            let _ = self.disconnect_net_for_local_map();
            self.state.switch_to_one_player();
            self.state.paused = true;
            self.set_banner("PEER SWITCHED TO 1P", BANNER_DURATION_SECS);
        }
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
            if let Err(err) = self.apply_handshake(local_hs, is_host, remote_hs) {
                self.handle_net_error(err);
                return;
            }
            center_camera_on_start(&self.state, &mut self.hud_ui);
            self.set_banner("CONNECTED - 2P LOCKSTEP", 3.0);
        }

        for s7 in rx_sub7 {
            apply_sub7_to_state(&mut self.state, &s7);
        }
        for s8 in rx_sub8 {
            self.apply_remote_sub8(&s8);
            if self.net.is_none() {
                break;
            }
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
            let blocked = !self.state.paint_mode
                && matches!(cmd, Command::RaiseLand { x, y } if Renderer::is_build_blocked(
                    &self.state,
                    x,
                    y,
                    self.last_report.visible_own_flags,
                ));
            if blocked {
                self.input.raise_burst_remaining = 0;
            } else {
                return cmd;
            }
        }
        if self.mp_auto_flatten_target != 0 && self.net.is_some() {
            if let Some(cmd) = next_mp_auto_flatten_cmd(&self.state, self.mp_auto_flatten_target) {
                return cmd;
            }
            self.mp_auto_flatten_target = 0;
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
                let blocked = !self.state.paint_mode
                    && matches!(cmd, Command::RaiseLand { x, y } if Renderer::is_build_blocked(
                        &self.state,
                        x,
                        y,
                        self.last_report.visible_own_flags,
                    ));
                if blocked {
                    self.input.raise_burst_remaining = 0;
                } else {
                    self.state.queue_command(self.state.local_side, cmd);
                }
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
                self.reset_transient_map_state();
                self.mode = AppMode::Playing;
                self.modal = None;
                center_camera_on_start(&self.state, &mut self.hud_ui);
                self.audio.send(AudioCommand::StartGameMusic);
            }
            IntroOutcome::StartConquest => {
                self.conquest_mode = true;
                let recs = campaign_records(&self.assets, self.campaign);
                self.state = GameState::new_conquest(0, recs, &self.worlds, Side::Good);
                self.reset_transient_map_state();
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
                self.reset_transient_map_state();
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
                let _ = self.disconnect_net_for_local_map();
                self.campaign = campaign;
                self.conquest_mode = true;
                let recs = campaign_records(&self.assets, campaign);
                self.state =
                    GameState::new_conquest(conquest_id, recs, &self.worlds, self.state.local_side);
                self.reset_transient_map_state();
                self.modal = None;
                self.mode = AppMode::Playing;
                center_camera_on_start(&self.state, &mut self.hud_ui);
            }
            UiAction::StartCustom { seed, world_idx } => {
                let was_connected = self.disconnect_net_for_local_map();
                if was_connected {
                    self.state.switch_to_one_player();
                }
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
                self.reset_transient_map_state();
                self.modal = None;
                self.mode = AppMode::Playing;
                center_camera_on_start(&self.state, &mut self.hud_ui);
            }
            UiAction::NextMap => {
                let was_connected = self.disconnect_net_for_local_map();
                if was_connected {
                    self.state.switch_to_one_player();
                }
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
                self.reset_transient_map_state();
                self.modal = None;
                center_camera_on_start(&self.state, &mut self.hud_ui);
            }
            UiAction::RestartMap | UiAction::TryAgain => {
                let was_connected = self.disconnect_net_for_local_map();
                if was_connected {
                    self.state.switch_to_one_player();
                }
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
                self.reset_transient_map_state();
                self.modal = None;
                center_camera_on_start(&self.state, &mut self.hud_ui);
            }
            UiAction::Surrender => {
                self.state.paused = false;
                self.state.paint_mode = false;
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
                        let was_connected = self.disconnect_net_for_local_map();
                        self.state = loaded;
                        if was_connected || !self.state.one_player {
                            self.state.switch_to_one_player();
                        }
                        self.reset_transient_map_state();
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
                self.reset_transient_map_state();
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
                if !self.state.paint_mode {
                    if let Command::RaiseLand { x, y } | Command::LowerLand { x, y } = cmd {
                        if Renderer::is_build_blocked(
                            &self.state,
                            x,
                            y,
                            self.last_report.visible_own_flags,
                        ) {
                            return;
                        }
                    }
                }
                const MAX_LOCAL_CMD_QUEUE: usize = 8;
                if self.net.is_some() {
                    if self.local_cmd_queue.len() < MAX_LOCAL_CMD_QUEUE {
                        self.local_cmd_queue.push_back(cmd);
                    }
                } else if matches!(cmd, Command::TogglePause) {
                    // Instant responsive pause in 1P mode.
                    self.state.paused = !self.state.paused;
                    self.state.anim_parity = 0;
                } else if self.local_cmd_queue.len() < MAX_LOCAL_CMD_QUEUE {
                    self.local_cmd_queue.push_back(cmd);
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
                            let out = self.intro.handle_click_for_assets(fx, fy, &self.assets);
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
        let _ = self.disconnect_net_for_local_map();
        self.reset_transient_map_state();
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
                self.vbi_accum += dt;
                let vbi_period = 1.0 / VBI_HZ;
                let mut steps = 0usize;
                while self.vbi_accum >= vbi_period && steps < 4 {
                    self.vbi_accum -= vbi_period;
                    self.intro.tick(&self.assets);
                    if let Some(ev) = self.intro.take_music_event() {
                        self.dispatch_intro_music(ev);
                    }
                    steps += 1;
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

        let modal_open = self.modal.is_some();
        match self.mode {
            AppMode::Intro => {
                let intro_mouse = if modal_open {
                    None
                } else {
                    Some((self.hud_ui.mouse_x, self.hud_ui.mouse_y))
                };
                self.intro.render(fb, &self.assets, intro_mouse);
            }
            AppMode::Playing => {
                fb.palette = self.assets.gameplay_palette.clone();
                let prev_show = self.hud_ui.show_cursor;
                if modal_open {
                    self.hud_ui.show_cursor = false;
                }
                self.last_report =
                    self.renderer
                        .render_game(fb, &self.state, &self.assets, &self.hud_ui);
                self.hud_ui.show_cursor = prev_show;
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
            let (shown, char_count) = truncate_banner(msg, 36);
            let text_w = (char_count * 8) as i32;
            let bw = (text_w + 12).min(FB_WIDTH as i32 - 8);
            let bx = (FB_WIDTH as i32 - bw) / 2;
            fb.draw_rect(bx, 4, bw, 14, 0);
            fb.draw_rect_outline(bx, 4, bw, 14, 5);
            let tx = bx + (bw - text_w) / 2;
            fb.draw_text(&font, tx, 7, shown, Some(10));
        }

        if self.hud_ui.show_cursor && (modal_open || self.mode == AppMode::Victory) {
            draw_overlay_cursor(
                fb,
                &self.assets,
                &self.state,
                self.hud_ui.mouse_x as i32,
                self.hud_ui.mouse_y as i32,
            );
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

fn truncate_banner(msg: &str, max_chars: usize) -> (&str, usize) {
    match msg.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => (&msg[..byte_idx], max_chars),
        None => (msg, msg.chars().count()),
    }
}

fn draw_overlay_cursor(
    fb: &mut Framebuffer,
    assets: &AssetPack,
    state: &GameState,
    mx: i32,
    my: i32,
) {
    let world = assets
        .worlds
        .get(state.world_idx as usize)
        .or_else(|| assets.worlds.first());
    if let Some(w) = world {
        if let Some(arrow) = w.sprites.get(0x81).filter(|s| s.has_opaque_pixel()) {
            fb.blit_surface_masked(arrow, mx, my);
            return;
        }
        let hand_idx = if state.local_side == Side::Good {
            0x4e
        } else {
            0x4f
        };
        if let Some(hand) = w.sprites.get(hand_idx).filter(|s| s.has_opaque_pixel()) {
            fb.blit_surface_masked(hand, mx, my);
            return;
        }
    }
    for i in 0..7 {
        fb.set_pixel(mx + i, my + i, 5);
        fb.set_pixel(mx + i, my, 5);
        fb.set_pixel(mx, my + i, 5);
    }
}

/// Computes the next lockstep-safe `RaiseLand`/`LowerLand` command for 2P human auto-flatten.
/// Skips `0x2f` rock tiles (which `Command::LowerLand` alone does not clear above sea level)
/// and sea-level swamp/scorched tiles so 2P auto-flatten never loops indefinitely.
fn next_mp_auto_flatten_cmd(state: &GameState, target_entity: u16) -> Option<Command> {
    let tid = target_entity as usize;
    if tid == 0 || tid > ENTITY_CAP {
        return None;
    }
    let e = state.entities[tid - 1];
    let local = state.local_side;
    if e.owner != local
        || e.flags != EF_SETTLEMENT
        || !state.players[local.index()]
            .options_flags
            .contains(PlayerPerm::MODIFY_LAND)
        || state.game_options.contains(GameOptions::CANNOT_BUILD)
        || e.tile_idx as usize >= TILE_COUNT
    {
        return None;
    }

    let cx = (e.tile_idx & 63) as i16;
    let cy = (e.tile_idx >> 6) as i16;
    let target_h = state.terrain.heightmap[cy as usize * VERTEX_GRID + cx as usize];
    let only_up = state.game_options.contains(GameOptions::ONLY_BUILD_UP);

    for &(dx, dy) in &HUMAN_FLATTEN_OFFSETS {
        let vx = cx + dx;
        let vy = cy + dy;
        if !(0..=64).contains(&vx) || !(0..=64).contains(&vy) {
            continue;
        }
        let tile_terr = if vx < 64 && vy < 64 {
            state.terrain.tile_terrain[vy as usize * MAP_SIZE + vx as usize]
        } else {
            0
        };
        if tile_terr == 0x2f {
            continue;
        }
        let vh = state.terrain.heightmap[vy as usize * VERTEX_GRID + vx as usize];
        if target_h > vh {
            return Some(Command::RaiseLand {
                x: vx as u8,
                y: vy as u8,
            });
        }
        if !only_up
            && (vh > target_h || ((tile_terr == 0x35 || tile_terr == 0x42) && vh > 0))
        {
            return Some(Command::LowerLand {
                x: vx as u8,
                y: vy as u8,
            });
        }
    }
    None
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

#[cfg(test)]
mod tests {
    use super::*;
    use pop_sim::types::Entity;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    fn make_test_app() -> App {
        let assets = missing_assets_fallback_pack(AssetDiagnostics::default());
        let saves_dir =
            std::env::temp_dir().join(format!("pop_app_main_test_{}", std::process::id()));
        App::new(assets, saves_dir, AudioHandle::noop(), false)
    }

    fn attach_dummy_net(app: &mut App) {
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        let lockstep = TcpLockstep::host_addr(bind_addr).expect("bind dummy");
        let local_hs = handshake_from_state(&app.state, false, 0);
        app.state.one_player = false;
        app.state.players[0].is_ai = false;
        app.state.players[1].is_ai = false;
        app.net = Some(NetSession {
            lockstep,
            is_host: true,
            handshake_done: true,
            local_hs,
            pending_remote_cmd: None,
            turn_sent_for_tick: false,
            turn_wait_started: None,
        });
    }

    #[test]
    fn handshake_validates_fresh_and_saved_landscapes_and_propagates_rules() {
        // 1. Fresh-map handshake propagates host's options_flags, aggression_inv, rate_inv.
        let mut host = make_test_app();
        let mut client = make_test_app();
        let host_hs = Handshake22 {
            side: Side::Evil as i16,
            map_seed: 0x3344,
            game_options: GameOptions::WATER_IS_FATAL.bits() as i16,
            aggression_inv: 3,
            options_flags: 0x0155,
            rate_inv: 2,
            use_this_landscape: 0,
            world_idx: 0,
            paint_mode: 1,
            no_checking: 0,
            save_checksum: 0,
        };
        let client_hs = Handshake22 {
            side: Side::Good as i16,
            map_seed: 0x1111,
            game_options: 0,
            aggression_inv: 9,
            options_flags: 0x01ff,
            rate_inv: 8,
            use_this_landscape: 0,
            world_idx: 0,
            paint_mode: 0,
            no_checking: 0,
            save_checksum: 0,
        };
        host.apply_handshake(host_hs, true, client_hs)
            .expect("host fresh handshake");
        client
            .apply_handshake(client_hs, false, host_hs)
            .expect("client fresh handshake");
        assert_eq!(host.state.map_seed, 0x3344);
        assert_eq!(client.state.map_seed, 0x3344);
        assert_eq!(host.state.prng.seed, client.state.prng.seed);
        assert_eq!(host.state.terrain.heightmap, client.state.terrain.heightmap);
        assert!(host.state.paint_mode);
        assert!(client.state.paint_mode);
        for p in &client.state.players {
            assert_eq!(p.options_flags, PlayerPerm(0x0155));
            assert_eq!(p.aggression_inv, 3);
            assert_eq!(p.rate_inv, 2);
            assert!(!p.is_ai);
        }
        assert_eq!(host.state.players[0].options_flags, PlayerPerm(0x0155));
        assert_eq!(host.state.local_side, Side::Evil);
        assert_eq!(client.state.local_side, Side::Good);

        // 2. Mode mismatch (saved vs fresh) is rejected cleanly.
        let mut mismatch_hs = client_hs;
        mismatch_hs.use_this_landscape = 1;
        assert!(matches!(
            host.apply_handshake(host_hs, true, mismatch_hs),
            Err(NetError::HandshakeMismatch(_))
        ));

        // 3. Saved-landscape handshake rejects checksum mismatch and preserves client's state when matching.
        let mut saved_host = make_test_app();
        let mut saved_client = make_test_app();
        saved_host.state.terrain.heightmap[10 * VERTEX_GRID + 10] = 5;
        saved_host.state.score = 12_345;
        saved_client.state.terrain.heightmap[10 * VERTEX_GRID + 10] = 5;
        saved_client.state.score = 12_345;
        let expected_h = saved_client.state.terrain.heightmap;
        let expected_seed = saved_client.state.prng.seed;
        let csum = compute_gam_checksum(&saved_host.state, false);
        let sh_hs = handshake_from_state(&saved_host.state, true, csum);
        let sc_hs = handshake_from_state(&saved_client.state, true, csum);

        let mut bad_sc_hs = sc_hs;
        bad_sc_hs.save_checksum = bad_sc_hs.save_checksum.wrapping_add(1);
        assert!(matches!(
            saved_host.apply_handshake(sh_hs, true, bad_sc_hs),
            Err(NetError::HandshakeMismatch(_))
        ));

        saved_host
            .apply_handshake(sh_hs, true, sc_hs)
            .expect("host saved handshake");
        saved_client
            .apply_handshake(sc_hs, false, sh_hs)
            .expect("client saved handshake");
        assert_eq!(saved_client.state.terrain.heightmap, expected_h);
        assert_eq!(saved_client.state.score, 12_345);
        assert_eq!(saved_client.state.prng.seed, expected_seed);
        assert!(!saved_client.state.one_player);
        assert!(!saved_client.state.players[0].is_ai);
        assert!(!saved_client.state.players[1].is_ai);
    }

    #[test]
    fn mp_auto_flatten_does_not_loop_on_0x2f_rock() {
        let mut app = make_test_app();
        attach_dummy_net(&mut app);
        app.state.local_side = Side::Good;
        app.state.terrain.clear();
        for vy in 8..=13 {
            for vx in 8..=13 {
                app.state.terrain.heightmap[vy * VERTEX_GRID + vx] = 2;
            }
        }
        app.state.terrain.compile_tiles(0, 0, 63, 63);
        let tile = 10 * MAP_SIZE + 10;
        app.state.entities[0] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Good,
            strength: 100,
            tile_idx: tile as u16,
            ..Entity::default()
        };
        app.state.terrain.tile_entity[tile] = 1;
        app.state.entity_count = 1;
        // Place a 0x2f rock at offset (-1, -1) with a higher height to ensure it is skipped, not looped.
        let rock_tile = 9 * MAP_SIZE + 9;
        app.state.terrain.tile_terrain[rock_tile] = 0x2f;
        app.state.terrain.heightmap[9 * VERTEX_GRID + 9] = 4;

        app.mp_auto_flatten_target = 1;
        let cmd = app.next_local_command();
        assert_eq!(cmd, Command::None);
        assert_eq!(app.mp_auto_flatten_target, 0);
        // Also ensure rock tile was not mutated.
        assert_eq!(app.state.terrain.tile_terrain[rock_tile], 0x2f);
        let _ = app.disconnect_net_for_local_map();
    }

    #[test]
    fn map_replacement_actions_disconnect_active_net_session() {
        let mut app = make_test_app();
        let save_dir = app.saves_dir.clone();
        fs::create_dir_all(&save_dir).expect("mkdir saves");
        let gam_bytes = save_dos_gam(&app.state);
        fs::write(save_dir.join("TEST.GAM"), &gam_bytes).expect("write gam");

        let actions = [
            UiAction::StartConquest {
                conquest_id: 0,
                campaign: Campaign::Original,
            },
            UiAction::StartCustom {
                seed: 0x2222,
                world_idx: 0,
            },
            UiAction::NextMap,
            UiAction::RestartMap,
            UiAction::TryAgain,
            UiAction::LoadGame {
                name: String::from("TEST.GAM"),
            },
        ];

        for action in actions {
            attach_dummy_net(&mut app);
            assert!(app.net.is_some());
            app.handle_ui_action(action);
            assert!(app.net.is_none(), "expected net closed after map transition");
            assert!(app.state.one_player, "expected one_player after map transition");
        }
        let _ = fs::remove_dir_all(&save_dir);
    }

    #[test]
    fn remote_sub8_one_player_disconnects_net_and_pauses() {
        let mut app = make_test_app();
        attach_dummy_net(&mut app);
        app.state.paused = false;
        let s8 = SubCmd8 {
            game_options: app.state.game_options.bits(),
            one_player: 1,
            paint_mode: 0,
            local_side: app.state.local_side.opposite() as u8,
            good_is_ai: 0,
            evil_is_ai: 0,
            map_action: 0,
            surrender_side: 0xff,
            saved_flag: 0,
            one_player_dup: 1,
            reconnect_flag: 0,
        };
        app.apply_remote_sub8(&s8);
        assert!(app.net.is_none());
        assert!(app.state.one_player);
        assert!(app.state.paused);
        assert!(!app.state.players[app.state.local_side.index()].is_ai);
        assert!(app.state.players[app.state.local_side.opposite().index()].is_ai);
        assert_eq!(
            app.banner.as_ref().map(|(m, _)| m.as_str()),
            Some("PEER SWITCHED TO 1P")
        );
    }

    #[test]
    fn surrender_while_paused_or_painting_triggers_game_ended() {
        for (paused, paint_mode) in [(true, false), (false, true), (true, true)] {
            let mut app = make_test_app();
            app.mode = AppMode::Playing;
            app.state.paused = paused;
            app.state.paint_mode = paint_mode;
            app.state.surrender_side = Some(app.state.local_side);
            app.handle_ui_action(UiAction::Surrender);
            assert!(!app.state.paused);
            assert!(!app.state.paint_mode);
            app.step_simulation_if_ready();
            assert_eq!(
                app.state.game_over,
                Some(app.state.local_side.opposite())
            );
            assert!(matches!(app.modal, Some(ModalDialog::GameStats { won: false, .. })));
        }

        // Also verify remote SubCmd8 surrender clears paused/paint_mode and ends the game.
        let mut app = make_test_app();
        app.mode = AppMode::Playing;
        app.state.paused = true;
        app.state.paint_mode = true;
        let s8 = SubCmd8 {
            game_options: app.state.game_options.bits(),
            one_player: 0,
            paint_mode: 1,
            local_side: app.state.local_side.opposite() as u8,
            good_is_ai: 0,
            evil_is_ai: 0,
            map_action: 0,
            surrender_side: app.state.local_side.opposite() as u8,
            saved_flag: 0,
            one_player_dup: 0,
            reconnect_flag: 0,
        };
        app.apply_remote_sub8(&s8);
        assert!(!app.state.paused);
        assert!(!app.state.paint_mode);
        app.run_single_sim_tick();
        assert_eq!(app.state.game_over, Some(app.state.local_side));
    }

    #[test]
    fn map_transitions_reset_transient_ui_and_input_state() {
        let dirty = |app: &mut App| {
            app.hud_ui.shake_frames = 7;
            app.hud_ui.swamp_cursor_active = true;
            app.input.raise_burst_remaining = 3;
            app.last_report.visible_sfx_flags = 0x0f;
            app.sim_accum = 0.25;
            app.mp_auto_flatten_target = 42;
            app.local_cmd_queue.push_back(Command::TogglePause);
        };
        let assert_clean = |app: &App| {
            assert_eq!(app.hud_ui.shake_frames, 0);
            assert!(!app.hud_ui.swamp_cursor_active);
            assert_eq!(app.input.raise_burst_remaining, 0);
            assert_eq!(app.last_report.visible_sfx_flags, 0);
            assert_eq!(app.sim_accum, 0.0);
            assert_eq!(app.mp_auto_flatten_target, 0);
            assert!(app.local_cmd_queue.is_empty());
        };

        let mut app = make_test_app();
        dirty(&mut app);
        app.handle_intro_outcome(IntroOutcome::StartTutorial);
        assert_clean(&app);

        dirty(&mut app);
        app.handle_ui_action(UiAction::RestartMap);
        assert_clean(&app);

        dirty(&mut app);
        app.handle_ui_action(UiAction::NextMap);
        assert_clean(&app);

        dirty(&mut app);
        app.handle_ui_action(UiAction::ProceedToVictory {
            next_conquest_id: 250,
            conquered_all: true,
            score: 1000,
        });
        assert_clean(&app);

        dirty(&mut app);
        app.finish_victory();
        assert_eq!(app.mode, AppMode::Intro);
        assert_clean(&app);
    }

    #[test]
    fn truncate_banner_respects_utf8_char_boundaries() {
        // 35 ASCII chars + 'é' (2 bytes) + 'ü' (2 bytes) + '!' = 38 chars.
        let s = format!("{}éü!", "a".repeat(35));
        let (shown, count) = truncate_banner(&s, 36);
        assert_eq!(count, 36);
        assert_eq!(shown, format!("{}é", "a".repeat(35)));

        // Multi-byte chars straddling byte 36 (12 x 4-byte emoji = 12 chars, 48 bytes).
        let emoji = "🎮".repeat(12);
        let (shown_emoji, emoji_count) = truncate_banner(&emoji, 36);
        assert_eq!(emoji_count, 12);
        assert_eq!(shown_emoji, emoji);
        // Should also render without panicking.
        let mut app = make_test_app();
        app.set_banner(format!("{}éü!", "ä".repeat(35)), 5.0);
        let mut fb = Framebuffer::new(app.assets.gameplay_palette.clone());
        app.render(&mut fb);
    }

    #[test]
    fn intro_update_paces_at_50hz_vbi() {
        use pop_assets::amiga::{HubbardSongData, IntroActorInit, IntroBinaryData};
        use pop_assets::planar::Surface;

        let mut app = make_test_app();
        // Attach minimal IntroBinaryData so TITLE_IDLE_TICKS triggers diorama transition.
        app.assets.presentation.intro = Some(IntroBinaryData {
            map_terrain: [0x0f; 100],
            map_object: [0; 100],
            map_height: [0; 100],
            actors: vec![
                IntroActorInit {
                    flags: 0,
                    pc: 0,
                    step: 0,
                    move_delta: 0,
                    tile: 0,
                    dir_or_state: 0,
                    sprite_base: 0,
                };
                16
            ],
            actor_sprite_table: vec![0; 92],
            actor_build_table: vec![0x21; 30],
            letter_indices: [0; 8],
            banner_sprites: vec![Surface::solid(16, 32, 10); 8],
            god_good: Surface::solid(64, 64, 15),
            god_evil: Surface::solid(64, 64, 8),
            dither_masks: [0; 22],
            scripts: vec![vec![0xff]; 16],
            credits: vec!["TEST".into()],
            hubbard: HubbardSongData {
                speed: 9,
                semitone_table: [1024; 49],
                synth_buf_offsets: [0; 3],
                instruments: Vec::new(),
                vibrato_table: Vec::new(),
                orders: [Vec::new(), Vec::new(), Vec::new(), Vec::new()],
                patterns: Vec::new(),
            },
        });

        // 9.5 seconds at 60 Hz should NOT enter diorama yet (TITLE_IDLE_TICKS = 500 @ 50 Hz = 10.0 s).
        for _ in 0..570 {
            app.update(1.0 / 60.0);
        }
        assert!(!app.intro.is_diorama());

        // Advancing another 0.6 seconds crosses 10.0 s and enters diorama.
        for _ in 0..36 {
            app.update(1.0 / 60.0);
        }
        assert!(app.intro.is_diorama());
    }

    #[test]
    fn raise_lower_respects_build_blocked_and_buffers_rapid_1p_clicks() {
        use pop_sim::types::EF_SETTLEMENT;

        let mut app = make_test_app();
        app.mode = AppMode::Playing;
        app.state.terrain.clear();
        app.state.factions[0].mana = 10_000;

        // 1. No visible own units -> RaiseLand is blocked when not in paint_mode.
        app.last_report.visible_own_flags = 0;
        app.handle_input_action(InputAction::Command(Command::RaiseLand { x: 10, y: 10 }));
        assert!(app.local_cmd_queue.is_empty());

        // 2. Paint mode bypasses build restrictions.
        app.state.paint_mode = true;
        app.handle_input_action(InputAction::Command(Command::RaiseLand { x: 10, y: 10 }));
        assert_eq!(app.local_cmd_queue.len(), 1);
        app.local_cmd_queue.clear();
        app.state.paint_mode = false;

        // 3. With visible own settlement, two rapid clicks buffer cleanly and execute on consecutive ticks.
        app.last_report.visible_own_flags = EF_SETTLEMENT;
        let vidx = 10 * VERTEX_GRID + 10;
        assert_eq!(app.state.terrain.heightmap[vidx], 0);
        app.handle_input_action(InputAction::Command(Command::RaiseLand { x: 10, y: 10 }));
        app.handle_input_action(InputAction::Command(Command::RaiseLand { x: 10, y: 10 }));
        assert_eq!(app.local_cmd_queue.len(), 2);

        app.step_simulation_if_ready();
        assert_eq!(app.state.terrain.heightmap[vidx], 1);
        app.step_simulation_if_ready();
        assert_eq!(app.state.terrain.heightmap[vidx], 2);
        assert!(app.local_cmd_queue.is_empty());
    }

    #[test]
    fn modal_renders_mouse_cursor_on_top_of_dialog() {
        use pop_assets::pack::{WorldAssets, WorldVisualSource};
        use pop_assets::planar::Surface;

        let mut app = make_test_app();
        app.assets.worlds.push(WorldAssets {
            params: WorldParams::default(),
            tiles: vec![Surface::solid(32, 24, 12); 67],
            tiles_source: WorldVisualSource::Dos,
            sprites: vec![Surface::transparent(16, 16); 198],
            cliff_skirt_sw: None,
            cliff_skirt_se: None,
            monsters: Vec::new(),
        });
        app.mode = AppMode::Playing;
        app.modal = Some(ModalDialog::game_setup(false));
        app.hud_ui.mouse_x = 120;
        app.hud_ui.mouse_y = 90;

        // 1. With Amiga menu pointer sprite 0x81 present, cursor draws on top of modal.
        let mut arrow = Surface::transparent(16, 16);
        arrow.set(0, 0, 15);
        app.assets.worlds[0].sprites[0x81] = arrow;
        let mut fb = Framebuffer::new(app.assets.gameplay_palette.clone());
        app.render(&mut fb);
        assert_eq!(fb.get_pixel(120, 90), Some(15));

        // 2. When 0x81 is blank (DOS-only), falls back to local faction hand sprite (0x4e).
        app.assets.worlds[0].sprites[0x81] = Surface::transparent(16, 16);
        let mut hand = Surface::transparent(16, 16);
        hand.set(0, 0, 11);
        app.assets.worlds[0].sprites[0x4e] = hand;
        app.render(&mut fb);
        assert_eq!(fb.get_pixel(120, 90), Some(11));
    }
}
