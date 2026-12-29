use pop_assets::dos::KeyBindings;
use pop_sim::ai::pick_auto_flatten_settlement;
use pop_sim::types::{
    Command, Side, EF_BATTLE, EF_RUINS, EF_SETTLEMENT, ENTITY_CAP, MAP_SIZE,
};
use pop_sim::GameState;
use sdl3::keyboard::{Mod, Scancode};

use crate::framebuffer::{FB_HEIGHT, FB_WIDTH};
use crate::renderer::{CursorSprite, HudAction, HudUiState, Renderer};
use crate::ui::MouseButton;

pub const PIT_BASE_HZ: f64 = 72.826;
pub const DEFAULT_FRAME_DELAY: u32 = 12;
pub const MIN_FRAME_DELAY: u32 = 3;
pub const MAX_FRAME_DELAY: u32 = 36;
pub const MIN_SIM_HZ: f64 = 2.0;
pub const MAX_SIM_HZ: f64 = 24.0;

/// Isometric scroll/cursor deltas for `KEYS.DAT` actions `36..=43`
/// (`Up, Down, Left, Right, Home, PgUp, End, PgDn`).
const DIR_DELTAS_ISO: [(i8, i8); 8] = [
    (-1, -1),
    (1, 1),
    (-1, 1),
    (1, -1),
    (-1, 0),
    (0, -1),
    (0, 1),
    (1, 0),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InputEvent {
    KeyDown {
        scancode: Scancode,
        keymod: Mod,
        repeat: bool,
    },
    MouseMove {
        x: i16,
        y: i16,
    },
    MouseDown {
        x: i16,
        y: i16,
        button: MouseButton,
    },
    MouseUp {
        button: MouseButton,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputAction {
    None,
    Command(Command),
    StartAutoFlatten { target_entity: u16 },
    SpeedChange { delta_delay: i32 },
    Quit,
    ToggleFullscreen,
    Screenshot,
    ToggleMusic,
    ToggleSfx,
    OpenGameSetup,
    OpenPlayerOptions { side: Side },
    OpenChat,
}

#[derive(Clone, Debug)]
pub struct InputMapper {
    pub bindings: KeyBindings,
    pub frame_delay: u32,
    pub input_mode: u8,
    pub kbd_cursor: (u8, u8),
    pub minimap_cursor: (u8, u8),
    pub raise_burst_remaining: u8,
    pub cycle_knight_idx: usize,
    pub cycle_fight_idx: usize,
    pub cycle_town_idx: usize,
    pub cycle_settlement_idx: usize,
    pub cycle_onscreen_idx: usize,
}

impl InputMapper {
    pub fn new(bindings: KeyBindings) -> Self {
        Self {
            bindings,
            frame_delay: DEFAULT_FRAME_DELAY,
            input_mode: 1,
            kbd_cursor: (4, 4),
            minimap_cursor: (28, 28),
            raise_burst_remaining: 0,
            cycle_knight_idx: 0,
            cycle_fight_idx: 0,
            cycle_town_idx: 0,
            cycle_settlement_idx: 0,
            cycle_onscreen_idx: 0,
        }
    }

    pub fn sim_hz(&self) -> f64 {
        (PIT_BASE_HZ / self.frame_delay.max(1) as f64).clamp(MIN_SIM_HZ, MAX_SIM_HZ)
    }

    pub fn apply_speed_delta(&mut self, delta_delay: i32) {
        let next = self.frame_delay as i32 + delta_delay;
        self.frame_delay = next.clamp(MIN_FRAME_DELAY as i32, MAX_FRAME_DELAY as i32) as u32;
    }

    pub fn active_tile_coords(&self, ui: &HudUiState) -> (u8, u8) {
        let tx = (ui.cam_x as u16 + self.kbd_cursor.0 as u16).min(63) as u8;
        let ty = (ui.cam_y as u16 + self.kbd_cursor.1 as u16).min(63) as u8;
        (tx, ty)
    }

    pub fn take_raise_burst_cmd(&mut self, ui: &HudUiState) -> Option<Command> {
        if self.raise_burst_remaining == 0 {
            return None;
        }
        self.raise_burst_remaining -= 1;
        let (x, y) = self.active_vertex_coords(ui);
        Some(Command::RaiseLand { x, y })
    }

    fn active_vertex_coords(&self, ui: &HudUiState) -> (u8, u8) {
        let vx = (ui.cam_x as u16 + self.kbd_cursor.0 as u16).min(64) as u8;
        let vy = (ui.cam_y as u16 + self.kbd_cursor.1 as u16).min(64) as u8;
        (vx, vy)
    }

    pub fn handle_event(
        &mut self,
        event: InputEvent,
        state: &mut GameState,
        ui: &mut HudUiState,
    ) -> InputAction {
        let action = match event {
            InputEvent::MouseMove { x, y } => {
                ui.mouse_x = x.clamp(0, FB_WIDTH as i16 - 1);
                ui.mouse_y = y.clamp(0, FB_HEIGHT as i16 - 1);
                if let Some((vx, vy)) =
                    Renderer::pick_vertex(ui.mouse_x, ui.mouse_y, state, ui.cam_x, ui.cam_y)
                {
                    let lx = vx.saturating_sub(ui.cam_x).min(8);
                    let ly = vy.saturating_sub(ui.cam_y).min(8);
                    self.kbd_cursor = (lx, ly);
                }
                InputAction::None
            }
            InputEvent::MouseUp { .. } => InputAction::None,
            InputEvent::MouseDown { x, y, button } => {
                ui.mouse_x = x.clamp(0, FB_WIDTH as i16 - 1);
                ui.mouse_y = y.clamp(0, FB_HEIGHT as i16 - 1);
                self.handle_mouse_down(ui.mouse_x, ui.mouse_y, button, state, ui)
            }
            InputEvent::KeyDown {
                scancode,
                keymod,
                repeat,
            } => self.handle_key_down(scancode, keymod, repeat, state, ui),
        };
        sync_cursor_sprite(state, ui, false);
        ui.kbd_cursor = if self.input_mode == 0 {
            Some(self.active_vertex_coords(ui))
        } else {
            None
        };
        action
    }

    fn handle_mouse_down(
        &mut self,
        x: i16,
        y: i16,
        button: MouseButton,
        state: &mut GameState,
        ui: &mut HudUiState,
    ) -> InputAction {
        // 1. Minimap click jumps camera centered on target tile.
        if let Some((mx, my)) = Renderer::hit_test_minimap(x, y) {
            self.minimap_cursor = (mx, my);
            ui.cam_x = mx.saturating_sub(4).min(56);
            ui.cam_y = my.saturating_sub(4).min(56);
            return InputAction::None;
        }

        // 2. Rotated diamond HUD buttons.
        if let Some(hud) = Renderer::hit_test_hud(x, y) {
            return self.handle_hud_action(hud, button, state, ui);
        }

        // 3. Isometric 8x8 viewport click.
        let Some((vx, vy)) = Renderer::pick_vertex(x, y, state, ui.cam_x, ui.cam_y) else {
            return InputAction::None;
        };
        self.kbd_cursor = (
            vx.saturating_sub(ui.cam_x).min(8),
            vy.saturating_sub(ui.cam_y).min(8),
        );

        if state.paint_mode {
            return match button {
                MouseButton::Left => InputAction::Command(Command::RaiseLand { x: vx, y: vy }),
                MouseButton::Right => InputAction::Command(Command::LowerLand { x: vx, y: vy }),
            };
        }

        if ui.swamp_cursor_active {
            ui.swamp_cursor_active = false;
            return match button {
                MouseButton::Left => InputAction::Command(Command::Swamp {
                    x: vx.min(63),
                    y: vy.min(63),
                }),
                MouseButton::Right => InputAction::None,
            };
        }

        if (state.tool & 1) != 0 {
            if button == MouseButton::Left {
                let tx = vx.min(63) as usize;
                let ty = vy.min(63) as usize;
                let occ = state.terrain.tile_entity[ty * MAP_SIZE + tx];
                if occ > 0 && occ as usize <= ENTITY_CAP {
                    state.queried_entity = occ as u16;
                } else {
                    state.queried_entity = 0;
                }
            }
            return InputAction::None;
        }

        if state.tool == 4 {
            return if button == MouseButton::Left {
                InputAction::Command(Command::MoveMagnet {
                    x: vx.min(63),
                    y: vy.min(63),
                })
            } else {
                InputAction::None
            };
        }

        match button {
            MouseButton::Left => InputAction::Command(Command::RaiseLand { x: vx, y: vy }),
            MouseButton::Right => InputAction::Command(Command::LowerLand { x: vx, y: vy }),
        }
    }

    fn handle_hud_action(
        &mut self,
        hud: HudAction,
        button: MouseButton,
        state: &mut GameState,
        ui: &mut HudUiState,
    ) -> InputAction {
        match hud {
            HudAction::Flood => InputAction::Command(Command::Flood),
            HudAction::Armageddon => InputAction::Command(Command::Armageddon),
            HudAction::Volcano => InputAction::Command(Command::Volcano {
                x: ui.cam_x,
                y: ui.cam_y,
            }),
            HudAction::Earthquake => InputAction::Command(Command::Earthquake {
                x: ui.cam_x,
                y: ui.cam_y,
            }),
            HudAction::CreateKnight => InputAction::Command(Command::CreateKnight),
            HudAction::SwampTool => {
                ui.swamp_cursor_active = !ui.swamp_cursor_active;
                InputAction::None
            }
            HudAction::ScrollDir { dx, dy } => {
                scroll_camera(ui, dx, dy);
                InputAction::None
            }
            HudAction::JumpQueried => {
                self.jump_to_entity(state, ui, state.queried_entity);
                InputAction::None
            }
            HudAction::SetBehaviorMode(mode) => {
                InputAction::Command(Command::SetBehaviorMode { mode })
            }
            HudAction::ToolQuery => {
                state.tool = 1;
                ui.swamp_cursor_active = false;
                InputAction::None
            }
            HudAction::ToolRaiseLower => {
                state.tool = 2;
                ui.swamp_cursor_active = false;
                InputAction::None
            }
            HudAction::ToolMagnet => {
                state.tool = 4;
                ui.swamp_cursor_active = false;
                InputAction::None
            }
            HudAction::JumpLeaderOrMagnet => {
                self.jump_leader_or_magnet(state, ui);
                InputAction::None
            }
            HudAction::CycleFights => {
                self.cycle_fights(state, ui);
                InputAction::None
            }
            HudAction::CycleKnightsOrSettlements => {
                if !self.cycle_knights(state, ui) {
                    self.cycle_settlements(state, ui, false);
                }
                InputAction::None
            }
            HudAction::DeityOptions => {
                let side = if button == MouseButton::Right {
                    state.local_side.opposite()
                } else {
                    state.local_side
                };
                InputAction::OpenPlayerOptions { side }
            }
            HudAction::ToggleMusic => InputAction::ToggleMusic,
            HudAction::ToggleSfx => InputAction::ToggleSfx,
            HudAction::GameSetup => InputAction::OpenGameSetup,
            HudAction::TogglePause => InputAction::Command(Command::TogglePause),
            HudAction::Chat => InputAction::OpenChat,
        }
    }

    fn handle_key_down(
        &mut self,
        scancode: Scancode,
        keymod: Mod,
        repeat: bool,
        state: &mut GameState,
        ui: &mut HudUiState,
    ) -> InputAction {
        let mod_mask = sdl_mod_to_dos_mask(keymod);

        // Global window/utility shortcuts independent of KEYS.DAT or Paint mode.
        if scancode == Scancode::Return && (mod_mask & 0x04) != 0 && !repeat {
            return InputAction::ToggleFullscreen;
        }
        if scancode == Scancode::F12 && !repeat {
            return InputAction::Screenshot;
        }
        if scancode == Scancode::Escape && (mod_mask & 0x02) != 0 && !repeat {
            return InputAction::Quit;
        }

        let Some(xt) = sdl_scancode_to_xt(scancode) else {
            return InputAction::None;
        };

        // Paint Map mode: KEYS.DAT Table 1 + Delete (clear) + 1..9 (absolute world).
        if state.paint_mode {
            let paint_action = self.bindings.lookup(1, mod_mask, xt);
            if paint_action != 0 {
                let (tx, ty) = self.active_tile_coords(ui);
                return match paint_action {
                    1 => InputAction::Command(Command::PaintSpawn {
                        kind: 7,
                        x: tx,
                        y: ty,
                    }),
                    2 => InputAction::Command(Command::PaintSpawn {
                        kind: 9,
                        x: tx,
                        y: ty,
                    }),
                    3 => InputAction::Command(Command::PaintSpawn {
                        kind: 8,
                        x: tx,
                        y: ty,
                    }),
                    4 => InputAction::Command(Command::PaintSpawn {
                        kind: 10,
                        x: tx,
                        y: ty,
                    }),
                    5 if !repeat => InputAction::Command(Command::PaintTree { x: tx, y: ty }),
                    6 if !repeat => InputAction::Command(Command::PaintRock { x: tx, y: ty }),
                    7 => InputAction::Command(Command::PaintErase { x: tx, y: ty }),
                    8 if !repeat => InputAction::Command(Command::PaintMana {
                        side: Side::Good,
                        halve: false,
                    }),
                    9 if !repeat => InputAction::Command(Command::PaintMana {
                        side: Side::Good,
                        halve: true,
                    }),
                    10 if !repeat => InputAction::Command(Command::PaintMana {
                        side: Side::Evil,
                        halve: false,
                    }),
                    11 if !repeat => InputAction::Command(Command::PaintMana {
                        side: Side::Evil,
                        halve: true,
                    }),
                    12 if !repeat => InputAction::Command(Command::PaintMirror),
                    13 if !repeat => InputAction::Command(Command::PaintClear),
                    14 if !repeat => InputAction::Command(Command::PaintSwitchWorld { arg: 1 }),
                    15 if !repeat => InputAction::Command(Command::PaintSwitchWorld { arg: 0 }),
                    _ => InputAction::None,
                };
            }
            if !repeat && mod_mask == 0 {
                if scancode == Scancode::Delete {
                    return InputAction::Command(Command::PaintClear);
                }
                if let Some(world_num) = scancode_digit_1_to_9(scancode) {
                    return InputAction::Command(Command::PaintSwitchWorld {
                        arg: 10 + (world_num - 1),
                    });
                }
            }
        }

        // Gameplay mode: KEYS.DAT Table 0.
        let gp_action = self.bindings.lookup(0, mod_mask, xt);
        let (vx, vy) = self.active_vertex_coords(ui);
        let (tx, ty) = (vx.min(63), vy.min(63));

        match gp_action {
            // DOS §12.1: action 1 (Shift+S) = slower (+1 delay); action 2 (Alt+S) = faster (-1 delay).
            1 => {
                self.apply_speed_delta(1);
                InputAction::SpeedChange { delta_delay: 1 }
            }
            2 => {
                self.apply_speed_delta(-1);
                InputAction::SpeedChange { delta_delay: -1 }
            }
            5 if !repeat => InputAction::OpenGameSetup,
            6 if !repeat => InputAction::Command(Command::TogglePause),
            7 if !repeat => InputAction::OpenPlayerOptions {
                side: state.local_side.opposite(),
            },
            8 if !repeat => InputAction::OpenPlayerOptions {
                side: state.local_side,
            },
            9 => InputAction::Quit,
            10 if !repeat => {
                // Checks kbd_cursor/hovered vertex in both keyboard and mouse modes.
                let target = pick_auto_flatten_settlement(
                    &state.terrain,
                    &state.entities,
                    state.local_side,
                    vx as i16,
                    vy as i16,
                );
                if target != 0 {
                    InputAction::StartAutoFlatten {
                        target_entity: target,
                    }
                } else {
                    InputAction::None
                }
            }
            11 if !repeat => {
                self.raise_burst_remaining = 2;
                InputAction::Command(Command::RaiseLand { x: vx, y: vy })
            }
            12 if !repeat => InputAction::Command(Command::LowerLand { x: vx, y: vy }),
            13 if !repeat => InputAction::Command(Command::RaiseLand { x: vx, y: vy }),
            14 if !repeat => {
                let old_cam = (ui.cam_x, ui.cam_y);
                ui.cam_x = self.minimap_cursor.0.min(56);
                ui.cam_y = self.minimap_cursor.1.min(56);
                self.minimap_cursor = old_cam;
                InputAction::None
            }
            15 => InputAction::Command(Command::MoveMagnet { x: tx, y: ty }),
            16 => InputAction::Command(Command::Earthquake {
                x: tx.saturating_sub(4),
                y: ty.saturating_sub(4),
            }),
            17 => InputAction::Command(Command::Swamp { x: tx, y: ty }),
            18 => InputAction::Command(Command::CreateKnight),
            19 => InputAction::Command(Command::Volcano {
                x: tx.saturating_sub(4),
                y: ty.saturating_sub(4),
            }),
            20 => InputAction::Command(Command::Flood),
            21 => InputAction::Command(Command::Armageddon),
            22 if !repeat => {
                self.cycle_onscreen_entities(state, ui);
                InputAction::None
            }
            23 => {
                self.jump_to_entity(state, ui, state.queried_entity);
                InputAction::None
            }
            24 => {
                self.cycle_knights(state, ui);
                InputAction::None
            }
            25 => {
                self.cycle_fights(state, ui);
                InputAction::None
            }
            26 => {
                self.jump_to_tile(ui, state.factions[state.local_side.index()].magnet_tile);
                InputAction::None
            }
            27 => {
                self.jump_leader_or_magnet(state, ui);
                InputAction::None
            }
            28 => {
                self.cycle_settlements(state, ui, true);
                InputAction::None
            }
            29 => {
                self.cycle_settlements(state, ui, false);
                InputAction::None
            }
            30 => InputAction::Command(Command::SetBehaviorMode { mode: 1 }),
            31 => InputAction::Command(Command::SetBehaviorMode { mode: 2 }),
            32 => InputAction::Command(Command::SetBehaviorMode { mode: 3 }),
            33 => InputAction::Command(Command::SetBehaviorMode { mode: 0 }),
            34 if !repeat => {
                self.input_mode = match self.input_mode {
                    0 => 1,
                    1 => 2,
                    2 => 4,
                    _ => 0,
                };
                if self.input_mode == 2 {
                    state.tool = 4;
                } else if self.input_mode == 4 {
                    state.tool = 2;
                }
                InputAction::None
            }
            36..=43 => {
                let (dx, dy) = DIR_DELTAS_ISO[(gp_action - 36) as usize];
                if self.input_mode == 0 {
                    let nx = (self.kbd_cursor.0 as i16 + dx as i16).clamp(0, 8) as u8;
                    let ny = (self.kbd_cursor.1 as i16 + dy as i16).clamp(0, 8) as u8;
                    self.kbd_cursor = (nx, ny);
                } else {
                    scroll_camera(ui, dx, dy);
                }
                InputAction::None
            }
            44..=51 => {
                let (dx, dy) = DIR_DELTAS_ISO[(gp_action - 44) as usize];
                scroll_camera(ui, dx, dy);
                InputAction::None
            }
            52..=59 => {
                let (dx, dy) = DIR_DELTAS_ISO[(gp_action - 52) as usize];
                let nx = (self.minimap_cursor.0 as i16 + dx as i16).clamp(0, 63) as u8;
                let ny = (self.minimap_cursor.1 as i16 + dy as i16).clamp(0, 63) as u8;
                self.minimap_cursor = (nx, ny);
                InputAction::None
            }
            60..=67 => {
                let (dx, dy) = DIR_DELTAS_ISO[(gp_action - 60) as usize];
                let nx = (ui.cam_x as i16 + dx as i16 * 8).clamp(0, 55) as u8;
                let ny = (ui.cam_y as i16 + dy as i16 * 8).clamp(0, 55) as u8;
                ui.cam_x = nx;
                ui.cam_y = ny;
                InputAction::None
            }
            68 if !repeat => InputAction::ToggleMusic,
            69 if !repeat => InputAction::ToggleSfx,
            70 if !repeat => InputAction::OpenChat,
            _ => InputAction::None,
        }
    }

    fn jump_to_tile(&self, ui: &mut HudUiState, tile_idx: u16) {
        let mx = (tile_idx & 63) as u8;
        let my = (tile_idx >> 6).min(63) as u8;
        ui.cam_x = mx.saturating_sub(4).min(56);
        ui.cam_y = my.saturating_sub(4).min(56);
    }

    fn jump_to_entity(&self, state: &GameState, ui: &mut HudUiState, marker_1based: u16) {
        if marker_1based == 0 || marker_1based as usize > ENTITY_CAP {
            return;
        }
        let e = &state.entities[marker_1based as usize - 1];
        if e.flags != 0 && (e.flags & EF_RUINS) == 0 {
            self.jump_to_tile(ui, e.tile_idx);
        }
    }

    fn jump_leader_or_magnet(&self, state: &GameState, ui: &mut HudUiState) {
        let faction = &state.factions[state.local_side.index()];
        if faction.leader_idx != 0 {
            self.jump_to_entity(state, ui, faction.leader_idx);
        } else {
            self.jump_to_tile(ui, faction.magnet_tile);
        }
    }

    fn cycle_knights(&mut self, state: &mut GameState, ui: &mut HudUiState) -> bool {
        let mut found = Vec::new();
        for (i, e) in state.entities.iter().take(ENTITY_CAP).enumerate() {
            if e.flags != 0
                && (e.flags & EF_RUINS) == 0
                && e.owner == state.local_side
                && e.knight_target != 0
            {
                found.push((i + 1) as u16);
            }
        }
        if found.is_empty() {
            return false;
        }
        let pick = found[self.cycle_knight_idx % found.len()];
        self.cycle_knight_idx = self.cycle_knight_idx.wrapping_add(1);
        state.queried_entity = pick;
        self.jump_to_entity(state, ui, pick);
        true
    }

    fn cycle_fights(&mut self, state: &mut GameState, ui: &mut HudUiState) {
        let mut found = Vec::new();
        for (i, e) in state.entities.iter().take(ENTITY_CAP).enumerate() {
            if e.flags != 0 && (e.flags & EF_BATTLE) != 0 {
                found.push((i + 1) as u16);
            }
        }
        if found.is_empty() {
            return;
        }
        let pick = found[self.cycle_fight_idx % found.len()];
        self.cycle_fight_idx = self.cycle_fight_idx.wrapping_add(1);
        state.queried_entity = pick;
        self.jump_to_entity(state, ui, pick);
    }

    fn cycle_settlements(
        &mut self,
        state: &mut GameState,
        ui: &mut HudUiState,
        non_castle_only: bool,
    ) {
        let mut found = Vec::new();
        for (i, e) in state.entities.iter().take(ENTITY_CAP).enumerate() {
            if e.flags != 0
                && (e.flags & EF_SETTLEMENT) != 0
                && (e.flags & EF_RUINS) == 0
                && e.owner == state.local_side
            {
                if non_castle_only
                    && state
                        .terrain
                        .tile_object
                        .get(e.tile_idx as usize)
                        .copied()
                        .unwrap_or(0)
                        == 0x2a
                {
                    continue;
                }
                found.push((i + 1) as u16);
            }
        }
        if found.is_empty() {
            return;
        }
        let idx = if non_castle_only {
            let v = self.cycle_town_idx % found.len();
            self.cycle_town_idx = self.cycle_town_idx.wrapping_add(1);
            v
        } else {
            let v = self.cycle_settlement_idx % found.len();
            self.cycle_settlement_idx = self.cycle_settlement_idx.wrapping_add(1);
            v
        };
        let pick = found[idx];
        state.queried_entity = pick;
        self.jump_to_entity(state, ui, pick);
    }

    fn cycle_onscreen_entities(&mut self, state: &mut GameState, ui: &HudUiState) {
        let mut found = Vec::new();
        for v in 0..8usize {
            for u in 0..8usize {
                let mx = ui.cam_x.min(56) as usize + u;
                let my = ui.cam_y.min(56) as usize + v;
                let occ = state.terrain.tile_entity[my * MAP_SIZE + mx];
                if occ > 0 && occ as usize <= ENTITY_CAP {
                    let e = &state.entities[occ as usize - 1];
                    if e.flags != 0 && (e.flags & EF_RUINS) == 0 {
                        found.push(occ as u16);
                    }
                }
            }
        }
        if found.is_empty() {
            state.queried_entity = 0;
            return;
        }
        let pick = found[self.cycle_onscreen_idx % found.len()];
        self.cycle_onscreen_idx = self.cycle_onscreen_idx.wrapping_add(1);
        state.queried_entity = pick;
    }
}

pub fn sync_cursor_sprite(state: &GameState, ui: &mut HudUiState, waiting_peer: bool) {
    ui.cursor = if waiting_peer {
        CursorSprite::SkullWait
    } else if ui.swamp_cursor_active {
        CursorSprite::Swamp
    } else if (state.tool & 1) != 0 {
        CursorSprite::Query
    } else if state.tool == 4 {
        match state.local_side {
            Side::Good => CursorSprite::GoodMagnet,
            Side::Evil => CursorSprite::EvilMagnet,
        }
    } else {
        match state.local_side {
            Side::Good => CursorSprite::GoodHand,
            Side::Evil => CursorSprite::EvilHand,
        }
    };
}

fn scroll_camera(ui: &mut HudUiState, dx: i8, dy: i8) {
    ui.cam_x = (ui.cam_x as i16 + dx as i16).clamp(0, 56) as u8;
    ui.cam_y = (ui.cam_y as i16 + dy as i16).clamp(0, 56) as u8;
}

fn scancode_digit_1_to_9(sc: Scancode) -> Option<u8> {
    match sc {
        Scancode::_1 => Some(1),
        Scancode::_2 => Some(2),
        Scancode::_3 => Some(3),
        Scancode::_4 => Some(4),
        Scancode::_5 => Some(5),
        Scancode::_6 => Some(6),
        Scancode::_7 => Some(7),
        Scancode::_8 => Some(8),
        Scancode::_9 => Some(9),
        _ => None,
    }
}

pub fn sdl_mod_to_dos_mask(keymod: Mod) -> u8 {
    let mut mask = 0u8;
    if keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD) {
        mask |= 0x01;
    }
    if keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD) {
        mask |= 0x02;
    }
    if keymod.intersects(Mod::LALTMOD | Mod::RALTMOD) {
        mask |= 0x04;
    }
    mask
}

/// Maps SDL3 scancodes to IBM PC XT Set 1 make scancodes matching `DATA/KEYS.DAT`.
pub fn sdl_scancode_to_xt(sc: Scancode) -> Option<u8> {
    match sc {
        Scancode::Escape => Some(0x01),
        Scancode::_1 => Some(0x02),
        Scancode::_2 => Some(0x03),
        Scancode::_3 => Some(0x04),
        Scancode::_4 => Some(0x05),
        Scancode::_5 => Some(0x06),
        Scancode::_6 => Some(0x07),
        Scancode::_7 => Some(0x08),
        Scancode::_8 => Some(0x09),
        Scancode::_9 => Some(0x0a),
        Scancode::_0 => Some(0x0b),
        Scancode::Minus => Some(0x0c),
        Scancode::Equals => Some(0x0d),
        Scancode::Backspace => Some(0x0e),
        Scancode::Tab => Some(0x0f),
        Scancode::Q => Some(0x10),
        Scancode::W => Some(0x11),
        Scancode::E => Some(0x12),
        Scancode::R => Some(0x13),
        Scancode::T => Some(0x14),
        Scancode::Y => Some(0x15),
        Scancode::U => Some(0x16),
        Scancode::I => Some(0x17),
        Scancode::O => Some(0x18),
        Scancode::P => Some(0x19),
        Scancode::Return | Scancode::KpEnter => Some(0x1c),
        Scancode::A => Some(0x1e),
        Scancode::S => Some(0x1f),
        Scancode::D => Some(0x20),
        Scancode::F => Some(0x21),
        Scancode::G => Some(0x22),
        Scancode::H => Some(0x23),
        Scancode::J => Some(0x24),
        Scancode::K => Some(0x25),
        Scancode::L => Some(0x26),
        Scancode::Z => Some(0x2c),
        Scancode::X => Some(0x2d),
        Scancode::C => Some(0x2e),
        Scancode::V => Some(0x2f),
        Scancode::B => Some(0x30),
        Scancode::N => Some(0x31),
        Scancode::M => Some(0x32),
        Scancode::Slash | Scancode::KpDivide => Some(0x35),
        Scancode::KpMultiply => Some(0x37),
        Scancode::Space => Some(0x39),
        Scancode::F1 => Some(0x3b),
        Scancode::F2 => Some(0x3c),
        Scancode::F3 => Some(0x3d),
        Scancode::F4 => Some(0x3e),
        Scancode::F5 => Some(0x3f),
        Scancode::F6 => Some(0x40),
        Scancode::F7 => Some(0x41),
        Scancode::F8 => Some(0x42),
        Scancode::F9 => Some(0x43),
        Scancode::F10 => Some(0x44),
        Scancode::NumLockClear => Some(0x45),
        Scancode::Kp7 | Scancode::Home => Some(0x47),
        Scancode::Kp8 | Scancode::Up => Some(0x48),
        Scancode::Kp9 | Scancode::PageUp => Some(0x49),
        Scancode::KpMinus => Some(0x4a),
        Scancode::Kp4 | Scancode::Left => Some(0x4b),
        Scancode::Kp5 => Some(0x4c),
        Scancode::Kp6 | Scancode::Right => Some(0x4d),
        Scancode::KpPlus => Some(0x4e),
        Scancode::Kp1 | Scancode::End => Some(0x4f),
        Scancode::Kp2 | Scancode::Down => Some(0x50),
        Scancode::Kp3 | Scancode::PageDown => Some(0x51),
        Scancode::Insert => Some(0x52),
        Scancode::Delete => Some(0x53),
        Scancode::F11 => Some(0x57),
        Scancode::F12 => Some(0x58),
        _ => None,
    }
}

/// Computes the aspect-preserved 320x200 destination rect `(x, y, w, h)` inside `(dst_w, dst_h)`.
pub fn compute_letterbox_rect(dst_w: u32, dst_h: u32) -> (f32, f32, f32, f32) {
    if dst_w == 0 || dst_h == 0 {
        return (0.0, 0.0, FB_WIDTH as f32, FB_HEIGHT as f32);
    }
    let w = dst_w as f32;
    let h = dst_h as f32;
    let scale = (w / FB_WIDTH as f32).min(h / FB_HEIGHT as f32);
    let rw = FB_WIDTH as f32 * scale;
    let rh = FB_HEIGHT as f32 * scale;
    let rx = (w - rw) * 0.5;
    let ry = (h - rh) * 0.5;
    (rx, ry, rw, rh)
}

/// Maps SDL window coordinates into `[0..319] x [0..199]` through the aspect-preserved
/// letterbox rect while accounting for HiDPI drawable scaling (`pixel_w / win_w`).
pub fn map_window_to_fb(
    win_x: f32,
    win_y: f32,
    win_w: u32,
    win_h: u32,
    pixel_w: u32,
    pixel_h: u32,
) -> Option<(i16, i16)> {
    if win_w == 0 || win_h == 0 || pixel_w == 0 || pixel_h == 0 {
        return None;
    }
    let px = win_x * (pixel_w as f32 / win_w as f32);
    let py = win_y * (pixel_h as f32 / win_h as f32);
    let (rx, ry, rw, rh) = compute_letterbox_rect(pixel_w, pixel_h);
    if px < rx || py < ry || px >= rx + rw || py >= ry + rh || rw <= 0.0 || rh <= 0.0 {
        return None;
    }
    let fx = ((px - rx) * FB_WIDTH as f32 / rw) as i16;
    let fy = ((py - ry) * FB_HEIGHT as f32 / rh) as i16;
    Some((
        fx.clamp(0, FB_WIDTH as i16 - 1),
        fy.clamp(0, FB_HEIGHT as i16 - 1),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pop_sim::types::{Entity, Side, WorldParams, EF_SETTLEMENT, MAP_SIZE};

    #[test]
    fn input_mapper_handles_speed_paint_autofatten_and_quit() {
        let mut mapper = InputMapper::new(KeyBindings::default());
        let mut state = GameState::new_tutorial(WorldParams::default());
        state.one_player = true;
        state.local_side = Side::Good;
        state.players[0].is_ai = false;
        let mut ui = HudUiState::default();

        // Default speed matches DOS PIT 72.826 / 12 ≈ 6.069 Hz.
        assert!((mapper.sim_hz() - (PIT_BASE_HZ / 12.0)).abs() < 1e-6);

        // Shift+S (KEYS.DAT action 1) = slower (+1 delay); Alt+S (action 2) = faster (-1 delay).
        let slower = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::S,
                keymod: Mod::LSHIFTMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(slower, InputAction::SpeedChange { delta_delay: 1 });
        assert_eq!(mapper.frame_delay, 13);
        assert!(mapper.sim_hz() < 6.069);

        let faster = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::S,
                keymod: Mod::LALTMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(faster, InputAction::SpeedChange { delta_delay: -1 });
        assert_eq!(mapper.frame_delay, 12);

        // Speed clamps stay within [2.0, 24.0] Hz.
        for _ in 0..100 {
            mapper.apply_speed_delta(-1);
        }
        assert!(mapper.sim_hz() <= MAX_SIM_HZ && mapper.sim_hz() >= 23.0);
        for _ in 0..100 {
            mapper.apply_speed_delta(1);
        }
        assert!(mapper.sim_hz() >= MIN_SIM_HZ && mapper.sim_hz() <= 2.1);

        // Ctrl+Esc = clean quit.
        let quit = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::Escape,
                keymod: Mod::LCTRLMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(quit, InputAction::Quit);

        // Alt+Enter = fullscreen, F12 = screenshot.
        assert_eq!(
            mapper.handle_event(
                InputEvent::KeyDown {
                    scancode: Scancode::Return,
                    keymod: Mod::LALTMOD,
                    repeat: false,
                },
                &mut state,
                &mut ui,
            ),
            InputAction::ToggleFullscreen
        );
        assert_eq!(
            mapper.handle_event(
                InputEvent::KeyDown {
                    scancode: Scancode::F12,
                    keymod: Mod::NOMOD,
                    repeat: false,
                },
                &mut state,
                &mut ui,
            ),
            InputAction::Screenshot
        );

        // Human auto-flatten ('/') finds own settlement around kbd_cursor.
        state.terrain.clear();
        for e in &mut state.entities {
            *e = Entity::default();
        }
        let tile = 10 * MAP_SIZE + 10;
        state.entities[0] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Good,
            strength: 100,
            tile_idx: tile as u16,
            ..Entity::default()
        };
        state.terrain.tile_entity[tile] = 1;
        state.entity_count = 1;
        ui.cam_x = 8;
        ui.cam_y = 8;
        mapper.kbd_cursor = (2, 2);
        let af = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::Slash,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(af, InputAction::StartAutoFlatten { target_entity: 1 });

        // Paint mode keys F1..F9, Del, 1..9, =, -.
        state.paint_mode = true;
        let p_f1 = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::F1,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(
            p_f1,
            InputAction::Command(Command::PaintSpawn {
                kind: 7,
                x: 10,
                y: 10
            })
        );
        let p_f2 = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::F2,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(
            p_f2,
            InputAction::Command(Command::PaintSpawn {
                kind: 8,
                x: 10,
                y: 10
            })
        );
        let p_sf1 = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::F1,
                keymod: Mod::LSHIFTMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(
            p_sf1,
            InputAction::Command(Command::PaintSpawn {
                kind: 9,
                x: 10,
                y: 10
            })
        );
        let p_f3 = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::F3,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(
            p_f3,
            InputAction::Command(Command::PaintTree { x: 10, y: 10 })
        );
        let p_f4 = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::F4,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(
            p_f4,
            InputAction::Command(Command::PaintRock { x: 10, y: 10 })
        );
        let p_f5 = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::F5,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(
            p_f5,
            InputAction::Command(Command::PaintErase { x: 10, y: 10 })
        );
        let p_f6 = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::F6,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(
            p_f6,
            InputAction::Command(Command::PaintMana {
                side: Side::Good,
                halve: false
            })
        );
        let p_f7 = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::F7,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(
            p_f7,
            InputAction::Command(Command::PaintMana {
                side: Side::Evil,
                halve: false
            })
        );
        let p_f8 = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::F8,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(p_f8, InputAction::Command(Command::PaintMirror));
        let p_f9 = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::F9,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(p_f9, InputAction::Command(Command::PaintClear));
        let p_del = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::Delete,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(p_del, InputAction::Command(Command::PaintClear));
        let p_1 = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::_1,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(p_1, InputAction::Command(Command::PaintSwitchWorld { arg: 10 }));
        let p_9 = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::_9,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(p_9, InputAction::Command(Command::PaintSwitchWorld { arg: 18 }));
        let p_eq = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::Equals,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(p_eq, InputAction::Command(Command::PaintSwitchWorld { arg: 1 }));
        let p_min = mapper.handle_event(
            InputEvent::KeyDown {
                scancode: Scancode::Minus,
                keymod: Mod::NOMOD,
                repeat: false,
            },
            &mut state,
            &mut ui,
        );
        assert_eq!(p_min, InputAction::Command(Command::PaintSwitchWorld { arg: 0 }));

        // HiDPI letterbox mapping (960x600 window, 1920x1200 drawable pixels -> exact 6x scale).
        assert_eq!(map_window_to_fb(480.0, 300.0, 960, 600, 1920, 1200), Some((160, 100)));
        // Pillarboxed 1280x600 window -> 960x600 active rect centered at x=160..1120.
        assert_eq!(map_window_to_fb(100.0, 300.0, 1280, 600, 1280, 600), None);
        assert_eq!(map_window_to_fb(160.0, 0.0, 1280, 600, 1280, 600), Some((0, 0)));
    }
}
