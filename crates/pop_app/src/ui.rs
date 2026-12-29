use std::fs;
use std::io;
use std::path::Path;

use pop_assets::planar::{clean_room_fallback_font, Surface};
use pop_assets::AssetPack;
use pop_sim::gam::{sanitize_save_name, GamError};
use pop_sim::progression::{deity_rank_name, level_record_for_id};
use pop_sim::protocol::MAX_CHAT_LEN;
use pop_sim::types::{
    GameOptions, LevelRecord, PlayerPerm, Side, EF_RUINS, EF_SETTLEMENT, EF_WALKER, ENTITY_CAP,
};
use pop_sim::world_names::{display_world_name, parse_world_input, WorldInput};
use pop_sim::GameState;

use crate::framebuffer::Framebuffer;

pub const DEFAULT_MP_PORT: u16 = 19890;
const CHAT_WRAP_COLS: usize = 28;
const SAVE_LIST_ROWS: usize = 6;
const MAX_WORLD_INPUT_LEN: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    const fn contains(self, px: i16, py: i16) -> bool {
        let x = px as i32;
        let y = py as i32;
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiKey {
    Char(char),
    Backspace,
    Delete,
    Enter,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Tab,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiEvent {
    MouseMove { x: i16, y: i16 },
    MouseDown { x: i16, y: i16, button: MouseButton },
    KeyDown(UiKey),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Campaign {
    #[default]
    Original,
    PromisedLands,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MpField {
    Port,
    Address,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModalDialog {
    GameSetup {
        conquest_mode: bool,
    },
    GameOptions {
        read_only: bool,
    },
    PlayerOptions {
        side: Side,
        read_only: bool,
    },
    WorldToConquer {
        input: String,
        campaign: Campaign,
        selected_conquest_id: Option<u16>,
        custom_seed: Option<u16>,
        error: Option<String>,
    },
    SaveLoad {
        saving: bool,
        input: String,
        files: Vec<String>,
        scroll: usize,
        error: Option<String>,
    },
    GameStats {
        won: bool,
        final_score: i32,
        battles_won_you: i16,
        battles_won_him: i16,
        knights: u16,
        towns: u16,
        castles: u16,
        next_conquest_id: u16,
        conquered_all: bool,
    },
    MultiplayerSetup {
        hosting: bool,
        port: String,
        address: String,
        editing_field: MpField,
        side: Side,
        use_saved: bool,
        error: Option<String>,
    },
    ChatModal {
        input: String,
        history: Vec<(Side, String)>,
    },
    MissingAssetsScreen {
        summary: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAction {
    None,
    Close,
    OpenDialog(ModalDialog),
    ResumePlay,
    TogglePaintMode,
    SetLocalSide(Side),
    SetModeOnePlayer,
    SetModeTwoPlayers,
    SetMatchup { human_vs_ai: bool },
    StartConquest { conquest_id: u16, campaign: Campaign },
    StartCustom { seed: u16, world_idx: u16 },
    NextMap,
    RestartMap,
    Surrender,
    GameOptionsChanged(GameOptions),
    PlayerOptionsChanged {
        side: Side,
        options_flags: PlayerPerm,
        aggression_inv: i16,
        rate_inv: i16,
    },
    SaveGame { name: String },
    LoadGame { name: String },
    ProceedToVictory {
        next_conquest_id: u16,
        conquered_all: bool,
        score: i32,
    },
    TryAgain,
    NewGame,
    ConnectHost {
        port: u16,
        side: Side,
        use_saved: bool,
    },
    ConnectJoin {
        address: String,
        side: Side,
        use_saved: bool,
    },
    SendChat(String),
}

// Single-source-of-truth dialog layout rectangles.
const SETUP_ONE_PLAYER: Rect = Rect::new(22, 36, 134, 13);
const SETUP_TWO_PLAYERS: Rect = Rect::new(164, 36, 134, 13);
const SETUP_PLAY_GAME: Rect = Rect::new(22, 51, 134, 13);
const SETUP_PAINT_MAP: Rect = Rect::new(164, 51, 134, 13);
const SETUP_GOOD: Rect = Rect::new(22, 66, 134, 13);
const SETUP_EVIL: Rect = Rect::new(164, 66, 134, 13);
const SETUP_HUMAN_VS_AI: Rect = Rect::new(22, 81, 134, 13);
const SETUP_AI_VS_AI: Rect = Rect::new(164, 81, 134, 13);
const SETUP_CONQUEST: Rect = Rect::new(22, 96, 134, 13);
const SETUP_CUSTOM: Rect = Rect::new(164, 96, 134, 13);
const SETUP_GAME_OPTIONS: Rect = Rect::new(22, 111, 134, 13);
const SETUP_RESTART: Rect = Rect::new(164, 111, 134, 13);
const SETUP_SAVE: Rect = Rect::new(22, 126, 134, 13);
const SETUP_LOAD: Rect = Rect::new(164, 126, 134, 13);
const SETUP_NEXT_MAP: Rect = Rect::new(22, 141, 134, 13);
const SETUP_SURRENDER: Rect = Rect::new(164, 141, 134, 13);
const SETUP_CLOSE: Rect = Rect::new(120, 160, 80, 16);

const GAME_OPTS_ROWS: [(GameOptions, &str, &str, Rect); 5] = [
    (
        GameOptions::WATER_IS_FATAL,
        "WATER HARMFUL",
        "WATER FATAL",
        Rect::new(34, 44, 252, 16),
    ),
    (
        GameOptions::SWAMPS_BOTTOMLESS,
        "SWAMPS SHALLOW",
        "SWAMPS BOTTOMLESS",
        Rect::new(34, 64, 252, 16),
    ),
    (
        GameOptions::CANNOT_BUILD,
        "CAN BUILD",
        "CANNOT BUILD",
        Rect::new(34, 84, 252, 16),
    ),
    (
        GameOptions::ONLY_BUILD_UP,
        "BUILD UP+DOWN",
        "BUILD ONLY UP",
        Rect::new(34, 104, 252, 16),
    ),
    (
        GameOptions::BUILD_NEAR_TOWNS,
        "BUILD NEAR PEOPLE",
        "BUILD NEAR TOWNS",
        Rect::new(34, 124, 252, 16),
    ),
];
const GAME_OPTS_DONE: Rect = Rect::new(120, 152, 80, 16);

const PLAYER_PERM_ROWS: [(PlayerPerm, &str, Rect); 9] = [
    (PlayerPerm::MODIFY_LAND, "MODIFY LAND", Rect::new(24, 38, 132, 13)),
    (PlayerPerm::ATTACK_TOWNS, "ATTACK TOWNS", Rect::new(24, 54, 132, 13)),
    (PlayerPerm::ATTACK_LEADER, "ATTACK LEADER", Rect::new(24, 70, 132, 13)),
    (PlayerPerm::EARTHQUAKE, "EARTHQUAKE", Rect::new(24, 86, 132, 13)),
    (PlayerPerm::SWAMP, "SWAMP", Rect::new(24, 102, 132, 13)),
    (PlayerPerm::KNIGHT, "KNIGHT", Rect::new(164, 38, 132, 13)),
    (PlayerPerm::VOLCANO, "VOLCANO", Rect::new(164, 54, 132, 13)),
    (PlayerPerm::FLOOD, "FLOOD", Rect::new(164, 70, 132, 13)),
    (PlayerPerm::ARMAGEDDON, "ARMAGEDDON", Rect::new(164, 86, 132, 13)),
];
const AGG_MINUS: Rect = Rect::new(112, 120, 18, 13);
const AGG_BAR: Rect = Rect::new(134, 121, 120, 11);
const AGG_PLUS: Rect = Rect::new(258, 120, 18, 13);
const RATE_MINUS: Rect = Rect::new(112, 138, 18, 13);
const RATE_BAR: Rect = Rect::new(134, 139, 120, 11);
const RATE_PLUS: Rect = Rect::new(258, 138, 18, 13);
const PLAYER_OPTS_DONE: Rect = Rect::new(120, 162, 80, 16);

const WTC_INPUT: Rect = Rect::new(24, 30, 176, 16);
const WTC_CAMPAIGN: Rect = Rect::new(208, 30, 88, 16);
const WTC_START: Rect = Rect::new(22, 158, 92, 18);
const WTC_NEW: Rect = Rect::new(122, 158, 80, 18);
const WTC_CANCEL: Rect = Rect::new(210, 158, 84, 18);

const SL_LIST: Rect = Rect::new(36, 36, 224, 72);
const SL_UP: Rect = Rect::new(264, 36, 22, 34);
const SL_DOWN: Rect = Rect::new(264, 74, 22, 34);
const SL_INPUT: Rect = Rect::new(36, 114, 248, 16);
const SL_CONFIRM: Rect = Rect::new(48, 152, 96, 18);
const SL_CANCEL: Rect = Rect::new(176, 152, 96, 18);

const STATS_LEFT_BTN: Rect = Rect::new(40, 144, 116, 18);
const STATS_RIGHT_BTN: Rect = Rect::new(172, 144, 104, 18);

const MP_HOST: Rect = Rect::new(28, 40, 124, 16);
const MP_JOIN: Rect = Rect::new(168, 40, 124, 16);
const MP_FIELD: Rect = Rect::new(82, 64, 210, 16);
const MP_GOOD: Rect = Rect::new(28, 88, 124, 16);
const MP_EVIL: Rect = Rect::new(168, 88, 124, 16);
const MP_THIS_LAND: Rect = Rect::new(28, 110, 124, 16);
const MP_SAVED_LAND: Rect = Rect::new(168, 110, 124, 16);
const MP_CONNECT: Rect = Rect::new(44, 148, 108, 18);
const MP_CANCEL: Rect = Rect::new(176, 148, 100, 18);

const CHAT_INPUT: Rect = Rect::new(34, 130, 252, 16);
const CHAT_SEND: Rect = Rect::new(56, 152, 88, 18);
const CHAT_CANCEL: Rect = Rect::new(176, 152, 88, 18);

/// Lists `*.GAM` files (case-insensitive) inside `dir`, sorted alphabetically.
pub fn list_gam_files(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_file() {
                return None;
            }
            let name = p.file_name()?.to_str()?.to_string();
            let lower = name.to_ascii_lowercase();
            lower.ends_with(".gam").then_some(name)
        })
        .collect();
    files.sort_by_key(|a| a.to_ascii_lowercase());
    files
}

/// Ensures `saves_dir` exists on disk before writing a `.GAM` file.
pub fn ensure_saves_dir(saves_dir: &Path) -> io::Result<()> {
    fs::create_dir_all(saves_dir)
}

/// Validates and normalizes a `.GAM` filename entered by the user (rejecting traversal/invalid chars).
pub fn validate_save_filename(raw: &str) -> Result<String, GamError> {
    let trimmed = raw.trim();
    let sanitized = sanitize_save_name(trimmed)?;
    if sanitized.to_ascii_lowercase().ends_with(".gam") {
        Ok(sanitized)
    } else {
        let with_ext = format!("{sanitized}.GAM");
        sanitize_save_name(&with_ext)
    }
}

fn char_prefix(s: &str, max_chars: usize) -> &str {
    s.char_indices()
        .nth(max_chars)
        .map_or(s, |(idx, _)| &s[..idx])
}

fn char_suffix(s: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    s.char_indices()
        .rev()
        .nth(max_chars - 1)
        .map_or(s, |(idx, _)| &s[idx..])
}

/// Word-wraps text to at most `cols` Unicode scalar values per line without splitting UTF-8 codepoints.
pub fn wrap_text(text: &str, cols: usize) -> Vec<String> {
    if cols == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for para in text.split('\n') {
        if para.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut cur_chars = 0usize;
        for word in para.split_whitespace() {
            let word_chars = word.chars().count();
            if cur.is_empty() {
                let mut rest = word;
                while rest.chars().count() > cols {
                    let chunk = char_prefix(rest, cols);
                    out.push(chunk.to_string());
                    rest = &rest[chunk.len()..];
                }
                cur.push_str(rest);
                cur_chars = rest.chars().count();
            } else if cur_chars + 1 + word_chars <= cols {
                cur.push(' ');
                cur.push_str(word);
                cur_chars += 1 + word_chars;
            } else {
                out.push(cur);
                cur = String::new();
                let mut rest = word;
                while rest.chars().count() > cols {
                    let chunk = char_prefix(rest, cols);
                    out.push(chunk.to_string());
                    rest = &rest[chunk.len()..];
                }
                cur.push_str(rest);
                cur_chars = rest.chars().count();
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    out
}

impl ModalDialog {
    pub fn game_setup(conquest_mode: bool) -> Self {
        Self::GameSetup { conquest_mode }
    }

    pub fn game_options(read_only: bool) -> Self {
        Self::GameOptions { read_only }
    }

    pub fn player_options(side: Side, read_only: bool) -> Self {
        Self::PlayerOptions { side, read_only }
    }

    pub fn world_to_conquer(initial_conquest_id: u16, campaign: Campaign) -> Self {
        let name = display_world_name(initial_conquest_id);
        Self::WorldToConquer {
            input: name,
            campaign,
            selected_conquest_id: Some(initial_conquest_id),
            custom_seed: None,
            error: None,
        }
    }

    pub fn save_load(saving: bool, saves_dir: &Path) -> Self {
        Self::SaveLoad {
            saving,
            input: String::new(),
            files: list_gam_files(saves_dir),
            scroll: 0,
            error: None,
        }
    }

    pub fn game_stats(
        state: &GameState,
        won: bool,
        final_score: i32,
        next_conquest_id: u16,
        conquered_all: bool,
    ) -> Self {
        let local = state.local_side;
        let enemy = local.opposite();
        let mut knights = 0u16;
        let mut towns = 0u16;
        let mut castles = 0u16;
        for e in state.entities.iter().take(ENTITY_CAP) {
            if e.flags == 0 || (e.flags & EF_RUINS) != 0 || e.owner != local {
                continue;
            }
            if (e.flags & EF_SETTLEMENT) != 0 {
                let obj = state
                    .terrain
                    .tile_object
                    .get(e.tile_idx as usize)
                    .copied()
                    .unwrap_or(0);
                if obj == 0x2a {
                    castles = castles.saturating_add(1);
                } else {
                    towns = towns.saturating_add(1);
                }
            } else if (e.flags & EF_WALKER) != 0 && e.knight_target != 0 {
                knights = knights.saturating_add(1);
            }
        }
        Self::GameStats {
            won,
            final_score,
            battles_won_you: state.battles_won[local.index()],
            battles_won_him: state.battles_won[enemy.index()],
            knights,
            towns,
            castles,
            next_conquest_id,
            conquered_all,
        }
    }

    pub fn multiplayer_setup(side: Side) -> Self {
        Self::MultiplayerSetup {
            hosting: true,
            port: DEFAULT_MP_PORT.to_string(),
            address: format!("127.0.0.1:{DEFAULT_MP_PORT}"),
            editing_field: MpField::Port,
            side,
            use_saved: false,
            error: None,
        }
    }

    pub fn chat_modal(history: Vec<(Side, String)>) -> Self {
        Self::ChatModal {
            input: String::new(),
            history,
        }
    }

    pub fn missing_assets(summary: impl Into<String>) -> Self {
        Self::MissingAssetsScreen {
            summary: summary.into(),
        }
    }

    pub fn handle_event(
        &mut self,
        event: UiEvent,
        state: &mut GameState,
        assets: &AssetPack,
    ) -> UiAction {
        match event {
            UiEvent::MouseMove { .. } => UiAction::None,
            UiEvent::KeyDown(UiKey::Escape) => match self {
                Self::MissingAssetsScreen { .. } => UiAction::None,
                _ => UiAction::Close,
            },
            _ => match self {
                Self::GameSetup { conquest_mode } => {
                    handle_game_setup(*conquest_mode, event, state, assets)
                }
                Self::GameOptions { read_only } => handle_game_options(*read_only, event, state),
                Self::PlayerOptions { side, read_only } => {
                    handle_player_options(*side, *read_only, event, state)
                }
                Self::WorldToConquer {
                    input,
                    campaign,
                    selected_conquest_id,
                    custom_seed,
                    error,
                } => handle_world_to_conquer(
                    input,
                    campaign,
                    selected_conquest_id,
                    custom_seed,
                    error,
                    event,
                    assets,
                ),
                Self::SaveLoad {
                    saving,
                    input,
                    files,
                    scroll,
                    error,
                } => handle_save_load(*saving, input, files, scroll, error, event),
                Self::GameStats {
                    won,
                    final_score,
                    next_conquest_id,
                    conquered_all,
                    ..
                } => handle_game_stats(*won, *final_score, *next_conquest_id, *conquered_all, event),
                Self::MultiplayerSetup {
                    hosting,
                    port,
                    address,
                    editing_field,
                    side,
                    use_saved,
                    error,
                } => handle_multiplayer_setup(
                    hosting,
                    port,
                    address,
                    editing_field,
                    side,
                    use_saved,
                    error,
                    event,
                ),
                Self::ChatModal { input, .. } => handle_chat(input, event),
                Self::MissingAssetsScreen { .. } => UiAction::None,
            },
        }
    }

    pub fn render(&self, fb: &mut Framebuffer, state: &GameState, assets: &AssetPack) {
        fb.palette = assets.gameplay_palette.clone();
        let font = active_font(assets);
        match self {
            Self::GameSetup { conquest_mode } => render_game_setup(fb, &font, state, *conquest_mode),
            Self::GameOptions { read_only } => render_game_options(fb, &font, state, *read_only),
            Self::PlayerOptions { side, read_only } => {
                render_player_options(fb, &font, assets, state, *side, *read_only)
            }
            Self::WorldToConquer {
                input,
                campaign,
                selected_conquest_id,
                custom_seed,
                error,
            } => render_world_to_conquer(
                fb,
                &font,
                assets,
                input,
                *campaign,
                *selected_conquest_id,
                *custom_seed,
                error.as_deref(),
            ),
            Self::SaveLoad {
                saving,
                input,
                files,
                scroll,
                error,
            } => render_save_load(fb, &font, *saving, input, files, *scroll, error.as_deref()),
            Self::GameStats {
                won,
                final_score,
                battles_won_you,
                battles_won_him,
                knights,
                towns,
                castles,
                ..
            } => render_game_stats(
                fb,
                &font,
                *won,
                *final_score,
                *battles_won_you,
                *battles_won_him,
                *knights,
                *towns,
                *castles,
            ),
            Self::MultiplayerSetup {
                hosting,
                port,
                address,
                side,
                use_saved,
                error,
                ..
            } => render_multiplayer_setup(
                fb,
                &font,
                *hosting,
                port,
                address,
                *side,
                *use_saved,
                error.as_deref(),
            ),
            Self::ChatModal { input, history } => render_chat(fb, &font, input, history),
            Self::MissingAssetsScreen { summary } => render_missing_assets(fb, &font, summary),
        }
    }
}

fn handle_game_setup(
    conquest_mode: bool,
    event: UiEvent,
    state: &mut GameState,
    assets: &AssetPack,
) -> UiAction {
    let UiEvent::MouseDown {
        x,
        y,
        button: MouseButton::Left,
    } = event
    else {
        return UiAction::None;
    };

    if SETUP_ONE_PLAYER.contains(x, y) {
        state.switch_to_one_player();
        UiAction::SetModeOnePlayer
    } else if SETUP_TWO_PLAYERS.contains(x, y) {
        UiAction::OpenDialog(ModalDialog::multiplayer_setup(state.local_side))
    } else if SETUP_PLAY_GAME.contains(x, y) {
        state.paint_mode = false;
        UiAction::ResumePlay
    } else if SETUP_PAINT_MAP.contains(x, y) {
        state.paint_mode = true;
        UiAction::TogglePaintMode
    } else if SETUP_GOOD.contains(x, y) {
        set_local_side(state, Side::Good)
    } else if SETUP_EVIL.contains(x, y) {
        set_local_side(state, Side::Evil)
    } else if SETUP_HUMAN_VS_AI.contains(x, y) {
        let local = state.local_side.index();
        let enemy = state.local_side.opposite().index();
        state.one_player = true;
        state.players[local].is_ai = false;
        state.players[enemy].is_ai = true;
        UiAction::SetMatchup { human_vs_ai: true }
    } else if SETUP_AI_VS_AI.contains(x, y) {
        state.one_player = true;
        state.players[Side::Good.index()].is_ai = true;
        state.players[Side::Evil.index()].is_ai = true;
        UiAction::SetMatchup { human_vs_ai: false }
    } else if SETUP_CONQUEST.contains(x, y) {
        UiAction::OpenDialog(ModalDialog::world_to_conquer(
            state.conquest_id,
            Campaign::Original,
        ))
    } else if SETUP_CUSTOM.contains(x, y) {
        let world_count = assets.worlds.len().max(1) as u16;
        UiAction::StartCustom {
            seed: state.map_seed,
            world_idx: (state.world_idx + 1) % world_count,
        }
    } else if SETUP_GAME_OPTIONS.contains(x, y) {
        UiAction::OpenDialog(ModalDialog::game_options(conquest_mode))
    } else if SETUP_RESTART.contains(x, y) {
        UiAction::RestartMap
    } else if SETUP_SAVE.contains(x, y) {
        UiAction::OpenDialog(ModalDialog::save_load(true, Path::new("saves")))
    } else if SETUP_LOAD.contains(x, y) {
        UiAction::OpenDialog(ModalDialog::save_load(false, Path::new("saves")))
    } else if SETUP_NEXT_MAP.contains(x, y) {
        UiAction::NextMap
    } else if SETUP_SURRENDER.contains(x, y) {
        state.surrender_side = Some(state.local_side);
        UiAction::Surrender
    } else if SETUP_CLOSE.contains(x, y) {
        UiAction::Close
    } else {
        UiAction::None
    }
}

fn set_local_side(state: &mut GameState, new_side: Side) -> UiAction {
    state.local_side = new_side;
    if state.one_player && !(state.players[0].is_ai && state.players[1].is_ai) {
        state.players[new_side.index()].is_ai = false;
        state.players[new_side.opposite().index()].is_ai = true;
    }
    UiAction::SetLocalSide(new_side)
}

fn handle_game_options(read_only: bool, event: UiEvent, state: &mut GameState) -> UiAction {
    let UiEvent::MouseDown {
        x,
        y,
        button: MouseButton::Left,
    } = event
    else {
        return UiAction::None;
    };
    if GAME_OPTS_DONE.contains(x, y) {
        return UiAction::Close;
    }
    if read_only {
        return UiAction::None;
    }
    for (flag, _, _, rect) in GAME_OPTS_ROWS {
        if rect.contains(x, y) {
            let enabled = !state.game_options.contains(flag);
            state.game_options = state.game_options.with(flag, enabled);
            return UiAction::GameOptionsChanged(state.game_options);
        }
    }
    UiAction::None
}

fn handle_player_options(
    side: Side,
    read_only: bool,
    event: UiEvent,
    state: &mut GameState,
) -> UiAction {
    let UiEvent::MouseDown {
        x,
        y,
        button: MouseButton::Left,
    } = event
    else {
        return UiAction::None;
    };
    if PLAYER_OPTS_DONE.contains(x, y) {
        return UiAction::Close;
    }
    if read_only {
        return UiAction::None;
    }

    let p = &mut state.players[side.index()];
    for (bit, _, rect) in PLAYER_PERM_ROWS {
        if rect.contains(x, y) {
            let enabled = !p.options_flags.contains(bit);
            p.options_flags = p.options_flags.with(bit, enabled);
            return UiAction::PlayerOptionsChanged {
                side,
                options_flags: p.options_flags,
                aggression_inv: p.aggression_inv,
                rate_inv: p.rate_inv,
            };
        }
    }

    let changed = if AGG_MINUS.contains(x, y) {
        p.aggression_inv = (p.aggression_inv + 1).clamp(1, 10);
        true
    } else if AGG_PLUS.contains(x, y) {
        p.aggression_inv = (p.aggression_inv - 1).clamp(1, 10);
        true
    } else if AGG_BAR.contains(x, y) {
        let rel = ((x as i32 - AGG_BAR.x) * 10 / AGG_BAR.w).clamp(0, 9);
        p.aggression_inv = (10 - rel) as i16;
        true
    } else if RATE_MINUS.contains(x, y) {
        p.rate_inv = (p.rate_inv + 1).clamp(1, 10);
        true
    } else if RATE_PLUS.contains(x, y) {
        p.rate_inv = (p.rate_inv - 1).clamp(1, 10);
        true
    } else if RATE_BAR.contains(x, y) {
        let rel = ((x as i32 - RATE_BAR.x) * 10 / RATE_BAR.w).clamp(0, 9);
        p.rate_inv = (10 - rel) as i16;
        true
    } else {
        false
    };

    if changed {
        UiAction::PlayerOptionsChanged {
            side,
            options_flags: p.options_flags,
            aggression_inv: p.aggression_inv,
            rate_inv: p.rate_inv,
        }
    } else {
        UiAction::None
    }
}

fn update_world_selection(
    input: &str,
    selected_conquest_id: &mut Option<u16>,
    custom_seed: &mut Option<u16>,
    error: &mut Option<String>,
) {
    *error = None;
    match parse_world_input(input) {
        WorldInput::Conquest(id) => {
            *selected_conquest_id = Some(id);
            *custom_seed = None;
        }
        WorldInput::CustomSeed(seed) => {
            *selected_conquest_id = None;
            *custom_seed = Some(seed);
        }
        WorldInput::Invalid => {
            *selected_conquest_id = None;
            *custom_seed = None;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_world_to_conquer(
    input: &mut String,
    campaign: &mut Campaign,
    selected_conquest_id: &mut Option<u16>,
    custom_seed: &mut Option<u16>,
    error: &mut Option<String>,
    event: UiEvent,
    assets: &AssetPack,
) -> UiAction {
    let has_promised = !assets.levels_promised.is_empty();
    let toggle_campaign = |c: &mut Campaign| {
        if has_promised {
            *c = match *c {
                Campaign::Original => Campaign::PromisedLands,
                Campaign::PromisedLands => Campaign::Original,
            };
        }
    };
    let submit = |input: &str,
                  campaign: Campaign,
                  error: &mut Option<String>|
     -> UiAction {
        match parse_world_input(input) {
            WorldInput::Conquest(id) => UiAction::StartConquest {
                conquest_id: id,
                campaign,
            },
            WorldInput::CustomSeed(seed) => UiAction::StartCustom { seed, world_idx: 0 },
            WorldInput::Invalid => {
                *error = Some(String::from("NO SUCH WORLD"));
                UiAction::None
            }
        }
    };

    match event {
        UiEvent::KeyDown(UiKey::Char(ch)) => {
            if ch.is_ascii_alphanumeric() && input.len() < MAX_WORLD_INPUT_LEN {
                input.push(ch.to_ascii_uppercase());
                update_world_selection(input, selected_conquest_id, custom_seed, error);
            }
            UiAction::None
        }
        UiEvent::KeyDown(UiKey::Backspace | UiKey::Delete) => {
            input.pop();
            update_world_selection(input, selected_conquest_id, custom_seed, error);
            UiAction::None
        }
        UiEvent::KeyDown(UiKey::Tab) => {
            toggle_campaign(campaign);
            UiAction::None
        }
        UiEvent::KeyDown(UiKey::Enter) => submit(input, *campaign, error),
        UiEvent::MouseDown {
            x,
            y,
            button: MouseButton::Left,
        } => {
            if WTC_CAMPAIGN.contains(x, y) {
                toggle_campaign(campaign);
                UiAction::None
            } else if WTC_START.contains(x, y) {
                submit(input, *campaign, error)
            } else if WTC_NEW.contains(x, y) {
                UiAction::StartConquest {
                    conquest_id: 0,
                    campaign: *campaign,
                }
            } else if WTC_CANCEL.contains(x, y) {
                UiAction::Close
            } else {
                UiAction::None
            }
        }
        _ => UiAction::None,
    }
}

fn handle_save_load(
    saving: bool,
    input: &mut String,
    files: &[String],
    scroll: &mut usize,
    error: &mut Option<String>,
    event: UiEvent,
) -> UiAction {
    let err_msg = if saving {
        "ERROR IN SAVING"
    } else {
        "ERROR IN LOADING"
    };
    let submit = |input: &str, error: &mut Option<String>| -> UiAction {
        match validate_save_filename(input) {
            Ok(name) => {
                *error = None;
                if saving {
                    UiAction::SaveGame { name }
                } else {
                    UiAction::LoadGame { name }
                }
            }
            Err(_) => {
                *error = Some(String::from(err_msg));
                UiAction::None
            }
        }
    };

    match event {
        UiEvent::KeyDown(UiKey::Char(ch)) => {
            if ch.is_ascii() && !ch.is_ascii_control() && input.len() < 48 {
                input.push(ch);
                *error = None;
            }
            UiAction::None
        }
        UiEvent::KeyDown(UiKey::Backspace | UiKey::Delete) => {
            input.pop();
            *error = None;
            UiAction::None
        }
        UiEvent::KeyDown(UiKey::Up) => {
            *scroll = scroll.saturating_sub(1);
            UiAction::None
        }
        UiEvent::KeyDown(UiKey::Down) => {
            if *scroll + SAVE_LIST_ROWS < files.len() {
                *scroll += 1;
            }
            UiAction::None
        }
        UiEvent::KeyDown(UiKey::Enter) => submit(input, error),
        UiEvent::MouseDown {
            x,
            y,
            button: MouseButton::Left,
        } => {
            if SL_UP.contains(x, y) {
                *scroll = scroll.saturating_sub(1);
                UiAction::None
            } else if SL_DOWN.contains(x, y) {
                if *scroll + SAVE_LIST_ROWS < files.len() {
                    *scroll += 1;
                }
                UiAction::None
            } else if SL_LIST.contains(x, y) {
                let row = ((y as i32 - SL_LIST.y) / 12) as usize;
                if let Some(name) = files.get(*scroll + row) {
                    *input = name.clone();
                    *error = None;
                }
                UiAction::None
            } else if SL_CONFIRM.contains(x, y) {
                submit(input, error)
            } else if SL_CANCEL.contains(x, y) {
                UiAction::Close
            } else {
                UiAction::None
            }
        }
        _ => UiAction::None,
    }
}

fn handle_game_stats(
    won: bool,
    final_score: i32,
    next_conquest_id: u16,
    conquered_all: bool,
    event: UiEvent,
) -> UiAction {
    match event {
        UiEvent::KeyDown(UiKey::Enter) => {
            if won {
                UiAction::ProceedToVictory {
                    next_conquest_id,
                    conquered_all,
                    score: final_score,
                }
            } else {
                UiAction::TryAgain
            }
        }
        UiEvent::MouseDown {
            x,
            y,
            button: MouseButton::Left,
        } => {
            if STATS_LEFT_BTN.contains(x, y) {
                if won {
                    UiAction::ProceedToVictory {
                        next_conquest_id,
                        conquered_all,
                        score: final_score,
                    }
                } else {
                    UiAction::TryAgain
                }
            } else if STATS_RIGHT_BTN.contains(x, y) {
                UiAction::NewGame
            } else {
                UiAction::None
            }
        }
        _ => UiAction::None,
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_multiplayer_setup(
    hosting: &mut bool,
    port: &mut String,
    address: &mut String,
    editing_field: &mut MpField,
    side: &mut Side,
    use_saved: &mut bool,
    error: &mut Option<String>,
    event: UiEvent,
) -> UiAction {
    let submit = |hosting: bool,
                  port: &str,
                  address: &str,
                  side: Side,
                  use_saved: bool,
                  error: &mut Option<String>|
     -> UiAction {
        if hosting {
            match port.trim().parse::<u16>() {
                Ok(p) if p > 0 => {
                    *error = None;
                    UiAction::ConnectHost {
                        port: p,
                        side,
                        use_saved,
                    }
                }
                _ => {
                    *error = Some(String::from("INVALID PORT"));
                    UiAction::None
                }
            }
        } else {
            let trimmed = address.trim();
            let valid = trimmed
                .rsplit_once(':')
                .is_some_and(|(h, p)| !h.is_empty() && p.parse::<u16>().is_ok_and(|n| n > 0));
            if valid {
                *error = None;
                UiAction::ConnectJoin {
                    address: trimmed.to_string(),
                    side,
                    use_saved,
                }
            } else {
                *error = Some(String::from("USE HOST:PORT"));
                UiAction::None
            }
        }
    };

    match event {
        UiEvent::KeyDown(UiKey::Tab) => {
            *hosting = !*hosting;
            *editing_field = if *hosting {
                MpField::Port
            } else {
                MpField::Address
            };
            *error = None;
            UiAction::None
        }
        UiEvent::KeyDown(UiKey::Char(ch)) => {
            if *editing_field == MpField::Port {
                if ch.is_ascii_digit() && port.len() < 5 {
                    port.push(ch);
                }
            } else if ch.is_ascii() && !ch.is_ascii_control() && address.len() < 32 {
                address.push(ch);
            }
            *error = None;
            UiAction::None
        }
        UiEvent::KeyDown(UiKey::Backspace | UiKey::Delete) => {
            if *editing_field == MpField::Port {
                port.pop();
            } else {
                address.pop();
            }
            *error = None;
            UiAction::None
        }
        UiEvent::KeyDown(UiKey::Enter) => submit(*hosting, port, address, *side, *use_saved, error),
        UiEvent::MouseDown {
            x,
            y,
            button: MouseButton::Left,
        } => {
            if MP_HOST.contains(x, y) {
                *hosting = true;
                *editing_field = MpField::Port;
                *error = None;
                UiAction::None
            } else if MP_JOIN.contains(x, y) {
                *hosting = false;
                *editing_field = MpField::Address;
                *error = None;
                UiAction::None
            } else if MP_GOOD.contains(x, y) {
                *side = Side::Good;
                UiAction::None
            } else if MP_EVIL.contains(x, y) {
                *side = Side::Evil;
                UiAction::None
            } else if MP_THIS_LAND.contains(x, y) {
                *use_saved = false;
                UiAction::None
            } else if MP_SAVED_LAND.contains(x, y) {
                *use_saved = true;
                UiAction::None
            } else if MP_CONNECT.contains(x, y) {
                submit(*hosting, port, address, *side, *use_saved, error)
            } else if MP_CANCEL.contains(x, y) {
                UiAction::Close
            } else {
                UiAction::None
            }
        }
        _ => UiAction::None,
    }
}

fn handle_chat(input: &mut String, event: UiEvent) -> UiAction {
    match event {
        UiEvent::KeyDown(UiKey::Char(ch)) => {
            if ch.is_ascii() && !ch.is_ascii_control() && input.len() < MAX_CHAT_LEN {
                input.push(ch);
            }
            UiAction::None
        }
        UiEvent::KeyDown(UiKey::Backspace | UiKey::Delete) => {
            input.pop();
            UiAction::None
        }
        UiEvent::KeyDown(UiKey::Enter) => {
            let msg = std::mem::take(input);
            if msg.is_empty() {
                UiAction::Close
            } else {
                UiAction::SendChat(msg)
            }
        }
        UiEvent::MouseDown {
            x,
            y,
            button: MouseButton::Left,
        } => {
            if CHAT_SEND.contains(x, y) {
                let msg = std::mem::take(input);
                if msg.is_empty() {
                    UiAction::None
                } else {
                    UiAction::SendChat(msg)
                }
            } else if CHAT_CANCEL.contains(x, y) {
                UiAction::Close
            } else {
                UiAction::None
            }
        }
        _ => UiAction::None,
    }
}

// ---------- Rendering helpers ----------

fn active_font(assets: &AssetPack) -> Vec<Surface> {
    if assets.font.is_empty() {
        clean_room_fallback_font()
    } else {
        assets.font.clone()
    }
}

fn draw_stone_panel(fb: &mut Framebuffer, x: i32, y: i32, w: i32, h: i32) {
    fb.draw_rect(x, y, w, h, 1);
    fb.draw_rect_outline(x, y, w, h, 0);
    if w > 2 && h > 2 {
        fb.draw_rect_outline(x + 1, y + 1, w - 2, h - 2, 3);
        fb.draw_rect(x + 1, y + 1, w - 2, 1, 5);
        fb.draw_rect(x + 1, y + 1, 1, h - 2, 4);
        fb.draw_rect(x + 1, y + h - 2, w - 2, 1, 2);
        fb.draw_rect(x + w - 2, y + 1, 1, h - 2, 2);
    }
    if w > 6 && h > 6 {
        fb.draw_rect_outline(x + 3, y + 3, w - 6, h - 6, 0);
    }
}

fn draw_button(
    fb: &mut Framebuffer,
    font: &[Surface],
    rect: Rect,
    label: &str,
    active: bool,
    disabled: bool,
) {
    let fill = if disabled {
        1
    } else if active {
        3
    } else {
        2
    };
    fb.draw_rect(rect.x, rect.y, rect.w, rect.h, fill);
    fb.draw_rect_outline(rect.x, rect.y, rect.w, rect.h, 0);
    if !disabled {
        let hi = if active { 10 } else { 4 };
        fb.draw_rect(rect.x + 1, rect.y + 1, rect.w - 2, 1, hi);
        fb.draw_rect(rect.x + 1, rect.y + 1, 1, rect.h - 2, hi);
    }
    let text_col = if disabled {
        3
    } else if active {
        10
    } else {
        5
    };
    let tx = rect.x + (rect.w - label.len() as i32 * 8) / 2;
    let ty = rect.y + (rect.h - 8) / 2;
    fb.draw_text(font, tx, ty, label, Some(text_col));
}

fn draw_centered_text(fb: &mut Framebuffer, font: &[Surface], y: i32, text: &str, color: u8) {
    let x = (320 - text.len() as i32 * 8) / 2;
    fb.draw_text(font, x, y, text, Some(color));
}

fn draw_input_box(fb: &mut Framebuffer, font: &[Surface], rect: Rect, text: &str, max_chars: usize) {
    fb.draw_rect(rect.x, rect.y, rect.w, rect.h, 0);
    fb.draw_rect_outline(rect.x, rect.y, rect.w, rect.h, 4);
    let shown = if max_chars <= 1 {
        ""
    } else {
        char_suffix(text, max_chars - 1)
    };
    let display = format!("{shown}_");
    fb.draw_text(font, rect.x + 4, rect.y + (rect.h - 8) / 2, &display, Some(10));
}

fn render_game_setup(fb: &mut Framebuffer, font: &[Surface], state: &GameState, conquest_mode: bool) {
    draw_stone_panel(fb, 16, 10, 288, 178);
    draw_centered_text(fb, font, 19, "GAME SETUP", 10);

    let both_ai = state.players[0].is_ai && state.players[1].is_ai;
    draw_button(fb, font, SETUP_ONE_PLAYER, "ONE PLAYER", state.one_player, false);
    draw_button(fb, font, SETUP_TWO_PLAYERS, "TWO PLAYERS", !state.one_player, false);
    draw_button(fb, font, SETUP_PLAY_GAME, "PLAY GAME", !state.paint_mode, false);
    draw_button(fb, font, SETUP_PAINT_MAP, "PAINT MAP", state.paint_mode, false);
    draw_button(fb, font, SETUP_GOOD, "GOOD", state.local_side == Side::Good, false);
    draw_button(fb, font, SETUP_EVIL, "EVIL", state.local_side == Side::Evil, false);
    draw_button(fb, font, SETUP_HUMAN_VS_AI, "HUMAN VS AI", !both_ai && state.one_player, false);
    draw_button(fb, font, SETUP_AI_VS_AI, "AI VS AI", both_ai, false);
    draw_button(fb, font, SETUP_CONQUEST, "CONQUEST", conquest_mode, false);
    draw_button(fb, font, SETUP_CUSTOM, "CUSTOM GAME", !conquest_mode, false);
    draw_button(fb, font, SETUP_GAME_OPTIONS, "GAME OPTIONS", false, false);
    draw_button(fb, font, SETUP_RESTART, "RESTART MAP", false, false);
    draw_button(fb, font, SETUP_SAVE, "SAVE A GAME", false, false);
    draw_button(fb, font, SETUP_LOAD, "LOAD A GAME", false, false);
    draw_button(fb, font, SETUP_NEXT_MAP, "NEXT MAP", false, false);
    draw_button(fb, font, SETUP_SURRENDER, "SURRENDER GAME", false, false);
    draw_button(fb, font, SETUP_CLOSE, "CLOSE", false, false);
}

fn render_game_options(fb: &mut Framebuffer, font: &[Surface], state: &GameState, read_only: bool) {
    draw_stone_panel(fb, 20, 20, 280, 160);
    let title = if read_only {
        "GAME OPTIONS (LOCK)"
    } else {
        "SET GAME OPTIONS"
    };
    draw_centered_text(fb, font, 28, title, 10);

    for (flag, off_label, on_label, rect) in GAME_OPTS_ROWS {
        let on = state.game_options.contains(flag);
        draw_button(
            fb,
            font,
            rect,
            if on { on_label } else { off_label },
            on,
            read_only,
        );
    }
    draw_button(fb, font, GAME_OPTS_DONE, "DONE", false, false);
}

#[derive(Clone, Copy)]
struct SliderRects {
    minus: Rect,
    bar: Rect,
    plus: Rect,
}

fn render_slider(
    fb: &mut Framebuffer,
    font: &[Surface],
    label: &str,
    y: i32,
    rects: SliderRects,
    inv_val: i16,
    disabled: bool,
) {
    fb.draw_text(font, 24, y + 2, label, Some(5));
    draw_button(fb, font, rects.minus, "-", false, disabled);
    fb.draw_rect(rects.bar.x, rects.bar.y, rects.bar.w, rects.bar.h, 0);
    fb.draw_rect_outline(rects.bar.x, rects.bar.y, rects.bar.w, rects.bar.h, 4);
    let level = (11 - inv_val.clamp(1, 10)) as i32;
    let fill_w = (level * (rects.bar.w - 2)) / 10;
    fb.draw_rect(
        rects.bar.x + 1,
        rects.bar.y + 1,
        fill_w,
        rects.bar.h - 2,
        if disabled { 3 } else { 11 },
    );
    draw_button(fb, font, rects.plus, "+", false, disabled);
}

fn render_player_options(
    fb: &mut Framebuffer,
    font: &[Surface],
    assets: &AssetPack,
    state: &GameState,
    side: Side,
    read_only: bool,
) {
    draw_stone_panel(fb, 14, 10, 292, 180);
    if let Some(icon) = assets.icons.get(side.index()) {
        fb.blit_surface(icon, 24, 16);
    }
    let title = match (side, read_only) {
        (Side::Good, false) => "OPTIONS FOR GOOD",
        (Side::Evil, false) => "OPTIONS FOR EVIL",
        (Side::Good, true) => "GOOD OPTIONS (LOCK)",
        (Side::Evil, true) => "EVIL OPTIONS (LOCK)",
    };
    draw_centered_text(fb, font, 19, title, if side == Side::Good { 15 } else { 8 });

    let p = &state.players[side.index()];
    for (bit, label, rect) in PLAYER_PERM_ROWS {
        let on = p.options_flags.contains(bit);
        draw_button(fb, font, rect, label, on, read_only);
    }
    render_slider(
        fb,
        font,
        "AGGRESSION",
        120,
        SliderRects {
            minus: AGG_MINUS,
            bar: AGG_BAR,
            plus: AGG_PLUS,
        },
        p.aggression_inv,
        read_only,
    );
    render_slider(
        fb,
        font,
        "RATE",
        138,
        SliderRects {
            minus: RATE_MINUS,
            bar: RATE_BAR,
            plus: RATE_PLUS,
        },
        p.rate_inv,
        read_only,
    );
    draw_button(fb, font, PLAYER_OPTS_DONE, "DONE", false, false);
}

fn format_spell_flags(bits: u8) -> String {
    const NAMES: [(u8, &str); 6] = [
        (0x01, "EQ"),
        (0x02, "SW"),
        (0x04, "KN"),
        (0x08, "VO"),
        (0x10, "FL"),
        (0x20, "AR"),
    ];
    let mut parts = Vec::new();
    for (mask, code) in NAMES {
        if (bits & mask) != 0 {
            parts.push(code);
        }
    }
    if parts.is_empty() {
        String::from("NONE")
    } else {
        parts.join(" ")
    }
}

fn active_campaign_levels(assets: &AssetPack, campaign: Campaign) -> &[LevelRecord] {
    match campaign {
        Campaign::PromisedLands if !assets.levels_promised.is_empty() => &assets.levels_promised,
        _ => &assets.levels_original,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_world_to_conquer(
    fb: &mut Framebuffer,
    font: &[Surface],
    assets: &AssetPack,
    input: &str,
    campaign: Campaign,
    selected_conquest_id: Option<u16>,
    custom_seed: Option<u16>,
    error: Option<&str>,
) {
    draw_stone_panel(fb, 12, 8, 296, 184);
    draw_centered_text(fb, font, 16, "WORLD TO CONQUER", 10);
    draw_input_box(fb, font, WTC_INPUT, input, 20);

    let has_promised = !assets.levels_promised.is_empty();
    let camp_label = match campaign {
        Campaign::Original => "ORIGINAL",
        Campaign::PromisedLands => "PROMISED",
    };
    draw_button(
        fb,
        font,
        WTC_CAMPAIGN,
        camp_label,
        campaign == Campaign::PromisedLands,
        !has_promised,
    );

    if let Some(err) = error {
        fb.draw_text(font, 24, 58, err, Some(8));
    } else if let Some(id) = selected_conquest_id {
        let records = active_campaign_levels(assets, campaign);
        let rec = level_record_for_id(records, id);
        let world_name = assets
            .worlds
            .get(rec.world_idx as usize)
            .map(|w| w.params.name.as_str())
            .unwrap_or("GRASSY PLAINS");
        let opts = GameOptions(rec.game_options as u16);
        let rule_w = if opts.contains(GameOptions::WATER_IS_FATAL) {
            "FATAL"
        } else {
            "HARM"
        };
        let rule_s = if opts.contains(GameOptions::SWAMPS_BOTTOMLESS) {
            "DEEP"
        } else {
            "SHAL"
        };
        let rule_b = if opts.contains(GameOptions::CANNOT_BUILD) {
            "NO"
        } else if opts.contains(GameOptions::ONLY_BUILD_UP) {
            "UP"
        } else {
            "OK"
        };
        fb.draw_text(
            font,
            24,
            54,
            &format!("#{} {}", id / 5, display_world_name(id)),
            Some(10),
        );
        fb.draw_text(font, 24, 66, &format!("LAND: {world_name}"), Some(5));
        fb.draw_text(font, 24, 78, &format!("RANK: {}", deity_rank_name(id)), Some(11));
        fb.draw_text(
            font,
            24,
            90,
            &format!(
                "REACTIONS: AGG {} RATE {}",
                rec.evil_aggression_inv, rec.evil_rate_inv
            ),
            Some(5),
        );
        fb.draw_text(
            font,
            24,
            102,
            &format!("RULES: W:{rule_w} S:{rule_s} B:{rule_b}"),
            Some(5),
        );
        fb.draw_text(
            font,
            24,
            116,
            &format!("GOOD: {}", format_spell_flags(rec.good_6bit_powers)),
            Some(15),
        );
        fb.draw_text(
            font,
            24,
            128,
            &format!("EVIL: {}", format_spell_flags(rec.evil_6bit_powers)),
            Some(8),
        );
    } else if let Some(seed) = custom_seed {
        fb.draw_text(font, 24, 60, &format!("CUSTOM SEED: {seed}"), Some(11));
    } else {
        fb.draw_text(font, 24, 60, "ENTER WORLD OR SEED", Some(4));
    }

    draw_button(fb, font, WTC_START, "START GAME", false, false);
    draw_button(fb, font, WTC_NEW, "NEW GAME", false, false);
    draw_button(fb, font, WTC_CANCEL, "CANCEL", false, false);
}

fn render_save_load(
    fb: &mut Framebuffer,
    font: &[Surface],
    saving: bool,
    input: &str,
    files: &[String],
    scroll: usize,
    error: Option<&str>,
) {
    draw_stone_panel(fb, 24, 14, 272, 172);
    draw_centered_text(
        fb,
        font,
        22,
        if saving { "SAVE GAME" } else { "LOAD GAME" },
        10,
    );

    fb.draw_rect(SL_LIST.x, SL_LIST.y, SL_LIST.w, SL_LIST.h, 0);
    fb.draw_rect_outline(SL_LIST.x, SL_LIST.y, SL_LIST.w, SL_LIST.h, 4);
    for row in 0..SAVE_LIST_ROWS {
        if let Some(name) = files.get(scroll + row) {
            let y = SL_LIST.y + row as i32 * 12 + 2;
            let selected = input.eq_ignore_ascii_case(name);
            if selected {
                fb.draw_rect(SL_LIST.x + 1, y - 1, SL_LIST.w - 2, 10, 3);
            }
            let shown = char_prefix(name, 26);
            fb.draw_text(font, SL_LIST.x + 4, y, shown, Some(if selected { 10 } else { 5 }));
        }
    }
    draw_button(fb, font, SL_UP, "U", false, scroll == 0);
    draw_button(
        fb,
        font,
        SL_DOWN,
        "D",
        false,
        scroll + SAVE_LIST_ROWS >= files.len(),
    );
    draw_input_box(fb, font, SL_INPUT, input, 29);

    if let Some(err) = error {
        draw_centered_text(fb, font, 136, err, 8);
    }
    draw_button(fb, font, SL_CONFIRM, if saving { "SAVE" } else { "LOAD" }, false, false);
    draw_button(fb, font, SL_CANCEL, "CANCEL", false, false);
}

#[allow(clippy::too_many_arguments)]
fn render_game_stats(
    fb: &mut Framebuffer,
    font: &[Surface],
    won: bool,
    final_score: i32,
    battles_won_you: i16,
    battles_won_him: i16,
    knights: u16,
    towns: u16,
    castles: u16,
) {
    draw_stone_panel(fb, 30, 22, 260, 156);
    draw_centered_text(
        fb,
        font,
        32,
        if won { "GAME WON!" } else { "GAME LOST!" },
        if won { 11 } else { 8 },
    );
    fb.draw_text(
        font,
        48,
        54,
        &format!("BATTLES WON: {battles_won_you}/{battles_won_him}"),
        Some(5),
    );
    fb.draw_text(font, 48, 70, &format!("KNIGHTS:     {knights}"), Some(5));
    fb.draw_text(font, 48, 86, &format!("TOWNS:       {towns}"), Some(5));
    fb.draw_text(font, 48, 102, &format!("CASTLES:     {castles}"), Some(5));
    fb.draw_text(font, 48, 120, &format!("YOUR SCORE:  {final_score}"), Some(10));

    draw_button(
        fb,
        font,
        STATS_LEFT_BTN,
        if won { "CONTINUE" } else { "TRY IT AGAIN" },
        false,
        false,
    );
    draw_button(fb, font, STATS_RIGHT_BTN, "NEW GAME", false, false);
}

#[allow(clippy::too_many_arguments)]
fn render_multiplayer_setup(
    fb: &mut Framebuffer,
    font: &[Surface],
    hosting: bool,
    port: &str,
    address: &str,
    side: Side,
    use_saved: bool,
    error: Option<&str>,
) {
    draw_stone_panel(fb, 16, 16, 288, 168);
    draw_centered_text(fb, font, 24, "MULTIPLAYER SETUP", 10);
    draw_button(fb, font, MP_HOST, "HOST GAME", hosting, false);
    draw_button(fb, font, MP_JOIN, "JOIN GAME", !hosting, false);

    fb.draw_text(font, 28, 68, if hosting { "PORT:" } else { "ADDR:" }, Some(5));
    let val = if hosting { port } else { address };
    draw_input_box(fb, font, MP_FIELD, val, 24);

    draw_button(fb, font, MP_GOOD, "I AM GOOD", side == Side::Good, false);
    draw_button(fb, font, MP_EVIL, "I AM EVIL", side == Side::Evil, false);
    draw_button(fb, font, MP_THIS_LAND, "THIS LAND", !use_saved, false);
    draw_button(fb, font, MP_SAVED_LAND, "SAVED LAND", use_saved, false);

    if let Some(err) = error {
        draw_centered_text(fb, font, 132, err, 8);
    }
    draw_button(fb, font, MP_CONNECT, "CONNECT ME", false, false);
    draw_button(fb, font, MP_CANCEL, "CANCEL", false, false);
}

fn render_chat(
    fb: &mut Framebuffer,
    font: &[Surface],
    input: &str,
    history: &[(Side, String)],
) {
    draw_stone_panel(fb, 24, 14, 272, 172);
    draw_centered_text(fb, font, 22, "2P CHAT", 10);
    fb.draw_rect(34, 34, 252, 92, 0);
    fb.draw_rect_outline(34, 34, 252, 92, 4);

    let mut wrapped_lines: Vec<(u8, String)> = Vec::new();
    for (sender, msg) in history {
        let color = if *sender == Side::Good { 15 } else { 8 };
        for line in wrap_text(msg, CHAT_WRAP_COLS) {
            wrapped_lines.push((color, line));
        }
    }
    let start = wrapped_lines.len().saturating_sub(10);
    for (row, (color, line)) in wrapped_lines[start..].iter().enumerate() {
        fb.draw_text(font, 38, 37 + row as i32 * 9, line, Some(*color));
    }

    draw_input_box(fb, font, CHAT_INPUT, input, 30);
    draw_button(fb, font, CHAT_SEND, "SEND", false, false);
    draw_button(fb, font, CHAT_CANCEL, "CANCEL", false, false);
}

fn render_missing_assets(fb: &mut Framebuffer, font: &[Surface], summary: &str) {
    fb.clear(0);
    draw_stone_panel(fb, 8, 8, 304, 184);
    draw_centered_text(fb, font, 20, "MISSING GAME ASSETS", 8);
    let lines = wrap_text(summary, 35);
    for (i, line) in lines.iter().take(16).enumerate() {
        fb.draw_text(font, 20, 40 + i as i32 * 9, line, Some(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pop_assets::dos::KeyBindings;
    use pop_assets::pack::{AssetDiagnostics, AssetMode, AudioAssets, PresentationAssets};
    use pop_assets::planar::{clean_room_fallback_font, Palette};
    use pop_sim::types::{Entity, LevelRecord, PlayerConfig, WorldParams};

    fn synthetic_ui_assets(with_promised: bool) -> AssetPack {
        AssetPack {
            mode: AssetMode::Hybrid,
            worlds: Vec::new(),
            gameplay_palette: Palette::amiga_gameplay(),
            icons: Vec::new(),
            font: clean_room_fallback_font(),
            font_is_fallback: true,
            levels_original: vec![LevelRecord::default(); 99],
            levels_promised: if with_promised {
                vec![LevelRecord::default(); 99]
            } else {
                Vec::new()
            },
            keys: KeyBindings::default(),
            keys_from_file: false,
            audio: AudioAssets::default(),
            presentation: PresentationAssets::default(),
            diagnostics: AssetDiagnostics::default(),
        }
    }

    fn test_state() -> GameState {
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
            0x0101,
            WorldParams::default(),
            0,
            Side::Good,
            false,
            GameOptions::BUILD_NEAR_TOWNS,
            players,
        )
    }

    #[test]
    fn world_to_conquer_and_game_setup_dialogs() {
        let assets = synthetic_ui_assets(true);
        let mut state = test_state();

        // WorldToConquer: typing "WEAVUSPERT" resolves Conquest #494 (id = 2470) & toggles campaign.
        let mut wtc = ModalDialog::world_to_conquer(0, Campaign::Original);
        if let ModalDialog::WorldToConquer { ref mut input, .. } = wtc {
            input.clear();
        }
        for ch in "WEAVUSPERT".chars() {
            let _ = wtc.handle_event(UiEvent::KeyDown(UiKey::Char(ch)), &mut state, &assets);
        }
        match &wtc {
            ModalDialog::WorldToConquer {
                selected_conquest_id,
                ..
            } => {
                assert_eq!(*selected_conquest_id, Some(2470));
            }
            _ => panic!("expected WorldToConquer"),
        }
        let action = wtc.handle_event(UiEvent::KeyDown(UiKey::Enter), &mut state, &assets);
        assert_eq!(
            action,
            UiAction::StartConquest {
                conquest_id: 2470,
                campaign: Campaign::Original,
            }
        );

        // Invalid name shows "NO SUCH WORLD".
        let mut bad_wtc = ModalDialog::world_to_conquer(0, Campaign::Original);
        if let ModalDialog::WorldToConquer { ref mut input, .. } = bad_wtc {
            *input = String::from("ZZZZZZ");
        }
        assert_eq!(
            bad_wtc.handle_event(UiEvent::KeyDown(UiKey::Enter), &mut state, &assets),
            UiAction::None
        );
        match &bad_wtc {
            ModalDialog::WorldToConquer { error, .. } => {
                assert_eq!(error.as_deref(), Some("NO SUCH WORLD"));
            }
            _ => panic!("expected WorldToConquer"),
        }

        // Promised Lands campaign toggle (Tab cycles Original <-> PromisedLands when available).
        let _ = wtc.handle_event(UiEvent::KeyDown(UiKey::Tab), &mut state, &assets);
        match &wtc {
            ModalDialog::WorldToConquer { campaign, .. } => {
                assert_eq!(*campaign, Campaign::PromisedLands);
            }
            _ => panic!("expected WorldToConquer"),
        }

        // GameOptions bit toggle updates state.game_options.
        let mut opts = ModalDialog::game_options(false);
        assert!(!state.game_options.contains(GameOptions::WATER_IS_FATAL));
        let act = opts.handle_event(
            UiEvent::MouseDown {
                x: 160,
                y: 52,
                button: MouseButton::Left,
            },
            &mut state,
            &assets,
        );
        assert!(state.game_options.contains(GameOptions::WATER_IS_FATAL));
        assert_eq!(act, UiAction::GameOptionsChanged(state.game_options));

        // Read-only GameOptions in Conquest ignores clicks.
        let mut ro_opts = ModalDialog::game_options(true);
        let before = state.game_options;
        assert_eq!(
            ro_opts.handle_event(
                UiEvent::MouseDown {
                    x: 160,
                    y: 52,
                    button: MouseButton::Left,
                },
                &mut state,
                &assets,
            ),
            UiAction::None
        );
        assert_eq!(state.game_options, before);

        // GameSetup ONE PLAYER calls state.switch_to_one_player().
        let mut setup = ModalDialog::game_setup(false);
        let act = setup.handle_event(
            UiEvent::MouseDown {
                x: 90,
                y: 44,
                button: MouseButton::Left,
            },
            &mut state,
            &assets,
        );
        assert_eq!(act, UiAction::SetModeOnePlayer);
        assert!(state.one_player);
        assert!(!state.players[Side::Good.index()].is_ai);
        assert!(state.players[Side::Evil.index()].is_ai);

        // SaveLoad rejects "../bad" with "ERROR IN SAVING".
        let mut sl = ModalDialog::save_load(true, Path::new("saves_nonexistent_test"));
        for ch in "../bad".chars() {
            let _ = sl.handle_event(UiEvent::KeyDown(UiKey::Char(ch)), &mut state, &assets);
        }
        let act = sl.handle_event(UiEvent::KeyDown(UiKey::Enter), &mut state, &assets);
        assert_eq!(act, UiAction::None);
        match &sl {
            ModalDialog::SaveLoad { error, .. } => {
                assert_eq!(error.as_deref(), Some("ERROR IN SAVING"));
            }
            _ => panic!("expected SaveLoad"),
        }

        // MissingAssetsScreen renders cleanly and lights pixels on framebuffer.
        let missing = ModalDialog::missing_assets("NO ASSETS FOUND\nUSE --dos OR --amiga");
        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());
        missing.render(&mut fb, &state, &assets);
        let lit = fb.pixels.iter().filter(|&&p| p != 0).count();
        assert!(lit > 100);
    }

    #[test]
    fn player_options_multiplayer_chat_stats_and_save_listing() {
        let assets = synthetic_ui_assets(true);
        let mut state = test_state();

        // PlayerOptions toggles permission bit and updates inverted aggression/rate sliders.
        let mut po = ModalDialog::player_options(Side::Evil, false);
        assert!(state.players[Side::Evil.index()]
            .options_flags
            .contains(PlayerPerm::MODIFY_LAND));
        let act = po.handle_event(
            UiEvent::MouseDown {
                x: 40,
                y: 44,
                button: MouseButton::Left,
            },
            &mut state,
            &assets,
        );
        assert!(matches!(act, UiAction::PlayerOptionsChanged { .. }));
        assert!(!state.players[Side::Evil.index()]
            .options_flags
            .contains(PlayerPerm::MODIFY_LAND));
        let prev_agg = state.players[Side::Evil.index()].aggression_inv;
        let _ = po.handle_event(
            UiEvent::MouseDown {
                x: AGG_PLUS.x as i16 + 2,
                y: AGG_PLUS.y as i16 + 2,
                button: MouseButton::Left,
            },
            &mut state,
            &assets,
        );
        assert_eq!(state.players[Side::Evil.index()].aggression_inv, prev_agg - 1);

        // MultiplayerSetup defaults to host port 19890 and validates join address.
        let mut mp = ModalDialog::multiplayer_setup(Side::Evil);
        assert_eq!(
            mp.handle_event(UiEvent::KeyDown(UiKey::Enter), &mut state, &assets),
            UiAction::ConnectHost {
                port: 19890,
                side: Side::Evil,
                use_saved: false,
            }
        );
        let _ = mp.handle_event(UiEvent::KeyDown(UiKey::Tab), &mut state, &assets);
        assert_eq!(
            mp.handle_event(UiEvent::KeyDown(UiKey::Enter), &mut state, &assets),
            UiAction::ConnectJoin {
                address: String::from("127.0.0.1:19890"),
                side: Side::Evil,
                use_saved: false,
            }
        );

        // ChatModal enforces 100 ASCII chars and wraps cleanly at 28 columns.
        let mut chat = ModalDialog::chat_modal(vec![(Side::Good, "A".repeat(40))]);
        for _ in 0..120 {
            let _ = chat.handle_event(UiEvent::KeyDown(UiKey::Char('X')), &mut state, &assets);
        }
        let act = chat.handle_event(UiEvent::KeyDown(UiKey::Enter), &mut state, &assets);
        match act {
            UiAction::SendChat(msg) => assert_eq!(msg.len(), MAX_CHAT_LEN),
            _ => panic!("expected SendChat"),
        }
        assert_eq!(wrap_text(&"A".repeat(40), 28).len(), 2);

        // GameStats counts knights, towns, castles.
        state.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            knight_target: 1,
            tile_idx: 10,
            ..Entity::default()
        };
        state.entities[1] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Good,
            tile_idx: 11,
            ..Entity::default()
        };
        state.terrain.tile_object[11] = 0x2a;
        let stats = ModalDialog::game_stats(&state, true, 12_345, 50, false);
        match stats {
            ModalDialog::GameStats {
                knights, castles, ..
            } => {
                assert_eq!(knights, 1);
                assert_eq!(castles, 1);
            }
            _ => panic!("expected GameStats"),
        }

        // SaveLoad lists *.GAM sorted alphabetically and ensure_saves_dir creates directory.
        let dir = std::env::temp_dir().join(format!("pop_saves_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        ensure_saves_dir(&dir).unwrap();
        fs::write(dir.join("ZETA.GAM"), b"z").unwrap();
        fs::write(dir.join("alpha.gam"), b"a").unwrap();
        fs::write(dir.join("ignore.txt"), b"x").unwrap();
        let listed = list_gam_files(&dir);
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(listed, vec!["alpha.gam", "ZETA.GAM"]);

        // Render every dialog variant without panicking.
        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());
        let dialogs = [
            ModalDialog::game_setup(false),
            ModalDialog::game_options(false),
            ModalDialog::player_options(Side::Good, false),
            ModalDialog::world_to_conquer(0, Campaign::Original),
            ModalDialog::save_load(true, Path::new("saves_nonexistent_test")),
            stats,
            mp,
            chat,
            ModalDialog::missing_assets("MISSING"),
        ];
        for dlg in &dialogs {
            dlg.render(&mut fb, &state, &assets);
        }
    }

    #[test]
    fn multibyte_utf8_rendering_and_wrapping_never_panic() {
        let assets = synthetic_ui_assets(false);
        let state = test_state();
        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());

        // Long multi-byte UTF-8 filename crossing both 26-char prefix and 28-char suffix boundaries.
        let utf8_name = "äöüß_日本語_savegame_file_éèê_0123456789.gam";
        assert!(utf8_name.chars().count() > 30);
        let sl = ModalDialog::SaveLoad {
            saving: false,
            input: utf8_name.to_string(),
            files: vec![utf8_name.to_string()],
            scroll: 0,
            error: None,
        };
        sl.render(&mut fb, &state, &assets);

        // Input box suffix slicing with multi-byte chars at exact boundary.
        let font = clean_room_fallback_font();
        draw_input_box(&mut fb, &font, SL_INPUT, utf8_name, 10);
        assert_eq!(char_suffix("aéîöü", 3), "îöü");
        assert_eq!(char_prefix("aéîöü", 3), "aéî");

        // wrap_text splits long multi-byte words on char boundaries.
        let wrapped = wrap_text(&"é".repeat(35), 10);
        assert_eq!(wrapped.len(), 4);
        assert_eq!(wrapped[0].chars().count(), 10);
        assert_eq!(wrapped[3].chars().count(), 5);
        let missing = ModalDialog::missing_assets(format!("/home/tëst/{}", "日".repeat(40)));
        missing.render(&mut fb, &state, &assets);
    }

    #[test]
    fn game_setup_side_switch_swaps_ai_flags_in_1p_human_vs_ai_only() {
        let assets = synthetic_ui_assets(false);
        let mut state = test_state();
        let mut setup = ModalDialog::game_setup(false);

        // Enter 1P Human-vs-AI as Good.
        let _ = setup.handle_event(
            UiEvent::MouseDown {
                x: SETUP_ONE_PLAYER.x as i16 + 4,
                y: SETUP_ONE_PLAYER.y as i16 + 4,
                button: MouseButton::Left,
            },
            &mut state,
            &assets,
        );
        assert!(state.one_player);
        assert!(!state.players[Side::Good.index()].is_ai);
        assert!(state.players[Side::Evil.index()].is_ai);

        // Switching to Evil keeps Evil human and sets Good AI.
        let act = setup.handle_event(
            UiEvent::MouseDown {
                x: SETUP_EVIL.x as i16 + 4,
                y: SETUP_EVIL.y as i16 + 4,
                button: MouseButton::Left,
            },
            &mut state,
            &assets,
        );
        assert_eq!(act, UiAction::SetLocalSide(Side::Evil));
        assert_eq!(state.local_side, Side::Evil);
        assert!(state.players[Side::Good.index()].is_ai);
        assert!(!state.players[Side::Evil.index()].is_ai);

        // Switching back to Good restores Good human and Evil AI.
        let _ = setup.handle_event(
            UiEvent::MouseDown {
                x: SETUP_GOOD.x as i16 + 4,
                y: SETUP_GOOD.y as i16 + 4,
                button: MouseButton::Left,
            },
            &mut state,
            &assets,
        );
        assert!(!state.players[Side::Good.index()].is_ai);
        assert!(state.players[Side::Evil.index()].is_ai);

        // AI-vs-AI stays both AI when switching side.
        let _ = setup.handle_event(
            UiEvent::MouseDown {
                x: SETUP_AI_VS_AI.x as i16 + 4,
                y: SETUP_AI_VS_AI.y as i16 + 4,
                button: MouseButton::Left,
            },
            &mut state,
            &assets,
        );
        let _ = setup.handle_event(
            UiEvent::MouseDown {
                x: SETUP_EVIL.x as i16 + 4,
                y: SETUP_EVIL.y as i16 + 4,
                button: MouseButton::Left,
            },
            &mut state,
            &assets,
        );
        assert!(state.players[Side::Good.index()].is_ai);
        assert!(state.players[Side::Evil.index()].is_ai);
    }
}
