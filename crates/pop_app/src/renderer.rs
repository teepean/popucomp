use pop_assets::pack::WorldAssets;
use pop_assets::planar::Surface;
use pop_assets::AssetPack;
use pop_sim::types::{
    Entity, GameOptions, PlayerPerm, Side, EF_BATTLE, EF_BLOCKED, EF_CHEER, EF_DROWN, EF_RUINS,
    EF_SETTLEMENT, EF_STUCK, EF_WALKER, ENTITY_CAP, MANA_THRESHOLDS, MAP_SIZE, PHENOM_SLOT_0,
    TILE_COUNT, VERTEX_GRID,
};
use pop_sim::entities::offset_tile;
use pop_sim::GameState;

use crate::framebuffer::Framebuffer;

pub const VIEWPORT_MIN_X: i32 = 64;
pub const VIEWPORT_MIN_Y: i32 = 0;
pub const VIEWPORT_MAX_X: i32 = 320;
pub const VIEWPORT_MAX_Y: i32 = 200;

const MAX_DRAW_QUEUE: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CursorSprite {
    Query,
    GoodHand,
    EvilHand,
    GoodMagnet,
    EvilMagnet,
    SkullWait,
    Swamp,
    PointerArrow,
}

impl CursorSprite {
    pub const fn sprite_index(self) -> usize {
        match self {
            Self::Query => 0x44,
            Self::GoodHand => 0x4e,
            Self::EvilHand => 0x4f,
            Self::GoodMagnet => 0x50,
            Self::EvilMagnet => 0x51,
            Self::SkullWait => 0x52,
            Self::Swamp => 0x53,
            Self::PointerArrow => 0x81,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HudAction {
    Flood,
    Armageddon,
    Volcano,
    Earthquake,
    CreateKnight,
    SwampTool,
    ScrollDir { dx: i8, dy: i8 },
    JumpQueried,
    SetBehaviorMode(u8),
    ToolQuery,
    ToolRaiseLower,
    ToolMagnet,
    JumpLeaderOrMagnet,
    CycleFights,
    CycleKnightsOrSettlements,
    DeityOptions,
    ToggleMusic,
    ToggleSfx,
    GameSetup,
    TogglePause,
    Chat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HudButton {
    pub x: i16,
    pub y: i16,
    pub action: HudAction,
}

impl HudButton {
    pub const fn center(self) -> (i16, i16) {
        (self.x + 16, self.y + 8)
    }
}

/// All 31 rotated 32x16 diamond buttons from DOS §6.5:
/// 25 bottom-left buttons (6 disasters + 9 compass incl. center JumpQueried + 4 modes + 3 tools + 3 jumps)
/// plus 6 bottom-right panel buttons.
pub const HUD_BUTTONS: [HudButton; 31] = [
    // Bottom-left diamond toolbar: x = (col - row) * 16, y = 120 + (col + row) * 8.
    // Disasters (6)
    HudButton { x: 0, y: 120, action: HudAction::Flood },
    HudButton { x: 16, y: 128, action: HudAction::Armageddon },
    HudButton { x: 0, y: 136, action: HudAction::Volcano },
    HudButton { x: 32, y: 136, action: HudAction::Earthquake },
    HudButton { x: 16, y: 144, action: HudAction::CreateKnight },
    HudButton { x: 0, y: 152, action: HudAction::SwampTool },
    // Compass 3x3 (8 scroll arrows + center JumpQueried)
    HudButton { x: 48, y: 144, action: HudAction::ScrollDir { dx: -1, dy: -1 } },
    HudButton { x: 64, y: 152, action: HudAction::ScrollDir { dx: 0, dy: -1 } },
    HudButton { x: 80, y: 160, action: HudAction::ScrollDir { dx: 1, dy: -1 } },
    HudButton { x: 32, y: 152, action: HudAction::ScrollDir { dx: -1, dy: 0 } },
    HudButton { x: 48, y: 160, action: HudAction::JumpQueried },
    HudButton { x: 64, y: 168, action: HudAction::ScrollDir { dx: 1, dy: 0 } },
    HudButton { x: 16, y: 160, action: HudAction::ScrollDir { dx: -1, dy: 1 } },
    HudButton { x: 32, y: 168, action: HudAction::ScrollDir { dx: 0, dy: 1 } },
    HudButton { x: 48, y: 176, action: HudAction::ScrollDir { dx: 1, dy: 1 } },
    // Behavior modes (4)
    HudButton { x: 0, y: 168, action: HudAction::SetBehaviorMode(0) },
    HudButton { x: 16, y: 176, action: HudAction::SetBehaviorMode(1) },
    HudButton { x: 32, y: 184, action: HudAction::SetBehaviorMode(2) },
    HudButton { x: 0, y: 184, action: HudAction::SetBehaviorMode(3) },
    // Tools (3)
    HudButton { x: 96, y: 168, action: HudAction::ToolQuery },
    HudButton { x: 80, y: 176, action: HudAction::ToolRaiseLower },
    HudButton { x: 64, y: 184, action: HudAction::ToolMagnet },
    // Jump shortcuts (3)
    HudButton { x: 112, y: 176, action: HudAction::JumpLeaderOrMagnet },
    HudButton { x: 96, y: 184, action: HudAction::CycleFights },
    HudButton { x: 128, y: 184, action: HudAction::CycleKnightsOrSettlements },
    // Bottom-right panel: x = 288 + (col - row) * 16, y = 152 + (col + row) * 8 (6)
    HudButton { x: 288, y: 152, action: HudAction::DeityOptions },
    HudButton { x: 240, y: 176, action: HudAction::ToggleMusic },
    HudButton { x: 224, y: 184, action: HudAction::ToggleSfx },
    HudButton { x: 288, y: 168, action: HudAction::GameSetup },
    HudButton { x: 256, y: 184, action: HudAction::TogglePause },
    HudButton { x: 288, y: 184, action: HudAction::Chat },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HudUiState {
    pub cam_x: u8,
    pub cam_y: u8,
    pub mouse_x: i16,
    pub mouse_y: i16,
    pub show_cursor: bool,
    pub cursor: CursorSprite,
    pub swamp_cursor_active: bool,
    pub shake_frames: u8,
    pub music_enabled: bool,
    pub sfx_enabled: bool,
    pub kbd_cursor: Option<(u8, u8)>,
}

impl Default for HudUiState {
    fn default() -> Self {
        Self {
            cam_x: 0,
            cam_y: 0,
            mouse_x: 160,
            mouse_y: 100,
            show_cursor: true,
            cursor: CursorSprite::GoodHand,
            swamp_cursor_active: false,
            shake_frames: 0,
            music_enabled: true,
            sfx_enabled: true,
            kbd_cursor: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderReport {
    pub visible_own_flags: u8,
    pub visible_sfx_flags: u8,
    pub hovered_vertex: Option<(u8, u8)>,
    pub hovered_build_blocked: bool,
    pub drawn_entities: u16,
    pub drawn_cliff_skirts: u16,
}

#[derive(Clone, Copy)]
enum DrawPayload {
    Sprite { id: usize, x: i32, y: i32 },
    Monster { frame: usize, x: i32, y: i32 },
}

#[derive(Default)]
pub struct Renderer {
    draw_queue: Vec<DrawPayload>,
}

#[inline]
fn pop_bar_height(pop: i32) -> i32 {
    if pop <= 0 {
        0
    } else if pop >= 51_601 {
        32
    } else {
        (1 + (pop as i64 * 31) / 50_000).min(32) as i32
    }
}

/// Computes `(left_bar, right_bar)` as `(height_0_to_16, color_index)` for the Query Shield.
/// Fixes Amiga `0x1213c` bug by dividing `(strength % 1024) / 64` when `strength > 4096`.
pub fn query_shield_bars(state: &GameState, entity_idx_1based: u16) -> Option<((i32, u8), (i32, u8))> {
    if entity_idx_1based == 0 || entity_idx_1based as usize > ENTITY_CAP {
        return None;
    }
    let e = &state.entities[entity_idx_1based as usize - 1];
    if e.flags == 0 || (e.flags & EF_RUINS) != 0 {
        return None;
    }
    if (e.flags & EF_BATTLE) != 0 {
        let mut good_hp = 0i32;
        let mut evil_hp = 0i32;
        let add_hp = |owner: Side, hp: i16, g: &mut i32, b: &mut i32| {
            let v = hp.max(0) as i32;
            match owner {
                Side::Good => *g += v,
                Side::Evil => *b += v,
            }
        };
        add_hp(e.owner, e.strength, &mut good_hp, &mut evil_hp);
        if (1..=ENTITY_CAP as i16).contains(&e.aux) {
            let opp = &state.entities[e.aux as usize - 1];
            if opp.flags != 0 && (opp.flags & EF_BATTLE) != 0 && opp.owner != e.owner {
                add_hp(opp.owner, opp.strength, &mut good_hp, &mut evil_hp);
            }
        }
        let total = good_hp + evil_hp;
        if total <= 0 {
            return Some(((0, 15), (0, 8)));
        }
        let g_h = ((good_hp as i64 * 16) / total as i64).clamp(0, 16) as i32;
        let e_h = ((evil_hp as i64 * 16) / total as i64).clamp(0, 16) as i32;
        return Some(((g_h, 15), (e_h, 8)));
    }
    if (e.flags & EF_SETTLEMENT) != 0 {
        let tile = e.tile_idx as usize;
        let obj = if tile < TILE_COUNT {
            state.terrain.tile_object[tile]
        } else {
            0
        };
        let eval = state.terrain.eval_flatland(e.owner, e.tile_idx).score;
        let max_pop = if eval >= 3050 || obj == 0x2a {
            3050
        } else {
            eval.max(1)
        };
        let cap_h = if max_pop >= 3050 {
            16
        } else {
            ((max_pop as i32 * 16) / 305).clamp(0, 16)
        };
        let fill_h = ((e.strength.max(0) as i32 * 16) / max_pop as i32).clamp(0, 16);
        return Some(((cap_h, 10), (fill_h, 11)));
    }
    let strength = e.strength.max(0) as i32;
    if strength > 4096 {
        let left_h = (strength / 1024).clamp(0, 16);
        let right_h = ((strength % 1024) / 64).clamp(0, 16);
        Some(((left_h, 10), (right_h, 9)))
    } else {
        let left_h = (strength / 256).clamp(0, 16);
        let right_h = ((strength % 256) / 16).clamp(0, 16);
        Some(((left_h, 9), (right_h, 9)))
    }
}

/// Maps `move_delta` to `(dx_step, dy_step, dir_off)` in `0, 2, ..., 14`
/// matching the isometric screen projection (NW = up `(0, -2)`).
fn move_dir_info(move_delta: i8) -> (i32, i32, usize) {
    match move_delta {
        -65 => (0, -2, 0),  // NW (screen up)
        -64 => (2, -1, 2),  // N  (screen up-right)
        -63 => (4, 0, 4),   // NE (screen right)
        1 => (2, 1, 6),     // E  (screen down-right)
        65 => (0, 2, 8),    // SE (screen down)
        64 => (-2, 1, 10),  // S  (screen down-left)
        63 => (-4, 0, 12),  // SW (screen left)
        -1 => (-2, -1, 14), // W  (screen up-left)
        _ => (0, 0, 8),
    }
}

fn weapon_rank_icon(state: &GameState, weapon_rating: u8) -> usize {
    let mut ratings = [0i16; 10];
    ratings.copy_from_slice(&state.world.weapon_rating[1..=10]);
    ratings.sort_unstable();
    let target = weapon_rating as i16;
    let rank = ratings
        .iter()
        .position(|&r| r >= target)
        .unwrap_or(9);
    2 + rank
}

fn select_entity_sprite(
    state: &GameState,
    slot: usize,
    e: &Entity,
    is_knight: bool,
    dir_off: usize,
) -> usize {
    let parity = (state.anim_parity & 1) as usize;
    let tick = state.tick_count as usize;
    if (e.flags & EF_RUINS) != 0 {
        return 0x69 + ((tick + slot) & 3);
    }
    if (e.flags & EF_BATTLE) != 0 {
        let opp_is_knight = (1..=ENTITY_CAP as i16)
            .contains(&e.aux)
            .then(|| &state.entities[e.aux as usize - 1])
            .is_some_and(|opp| opp.knight_target != 0 && (opp.flags & EF_RUINS) == 0);
        if is_knight && opp_is_knight {
            return 0x8a + (tick & 3);
        } else if is_knight || opp_is_knight {
            let good_knight = (e.owner == Side::Good && is_knight)
                || (e.owner == Side::Evil && opp_is_knight);
            return if good_knight {
                0x82 + (tick & 3)
            } else {
                0x86 + (tick & 3)
            };
        }
        return 0x46 + parity * 2 + (tick & 1);
    }
    if (e.flags & EF_SETTLEMENT) != 0 {
        return if e.owner == Side::Good {
            0x40 + parity
        } else {
            0x42 + parity
        };
    }
    if (e.flags & EF_DROWN) != 0 {
        let base = if is_knight { 0x6d } else { 0x5d };
        return base + ((tick + slot) & 7);
    }
    if (e.flags & EF_CHEER) != 0 {
        let base = if is_knight { 0x75 } else { 0x55 };
        return base + (tick & 7);
    }
    if (e.flags & (EF_BLOCKED | EF_STUCK)) != 0 {
        let base = if is_knight { 0x7d } else { 0x65 };
        return base + (tick & 3);
    }
    let owner_base = if e.owner == Side::Good { 0x00 } else { 0x10 };
    let knight_off = if is_knight { 0x20 } else { 0x00 };
    owner_base + knight_off + dir_off + parity
}

fn active_world<'a>(assets: &'a AssetPack, state: &GameState) -> &'a WorldAssets {
    assets
        .worlds
        .get(state.world_idx as usize)
        .or_else(|| assets.worlds.first())
        .expect("AssetPack contains at least one world")
}

fn battle_opponent<'a>(state: &'a GameState, e: &Entity) -> Option<(u16, &'a Entity)> {
    if (e.flags & EF_BATTLE) == 0 || !(1..=ENTITY_CAP as i16).contains(&e.aux) {
        return None;
    }
    let opp_marker = e.aux as u16;
    let opp = &state.entities[opp_marker as usize - 1];
    (opp.flags != 0).then_some((opp_marker, opp))
}

fn minimap_terrain_color(world: &WorldAssets, terr: u8) -> u8 {
    match terr {
        0x00 | 0x10 => world.params.minimap_colors[0],
        0x2f..=0x31 => 2,
        0x35 => 13,
        0x42 => 6,
        0x1f | 0x20 => world.params.minimap_colors[15],
        other => world.params.minimap_colors[(other & 0x0f) as usize],
    }
}

fn blit_vp_sprite(fb: &mut Framebuffer, spr: &Surface, x: i32, y: i32) {
    fb.blit_surface_masked_clipped(
        spr,
        x,
        y,
        VIEWPORT_MIN_X,
        VIEWPORT_MIN_Y,
        VIEWPORT_MAX_X,
        VIEWPORT_MAX_Y,
    );
}

fn blit_monster_quads(fb: &mut Framebuffer, world: &WorldAssets, frame: usize, x: i32, y: i32) {
    if let Some(m) = world.monsters.get(frame) {
        blit_vp_sprite(fb, m, x, y);
        return;
    }
    let base = 0x92 + frame * 4;
    if base + 3 < world.sprites.len() {
        blit_vp_sprite(fb, &world.sprites[base], x, y);
        blit_vp_sprite(fb, &world.sprites[base + 1], x + 16, y);
        blit_vp_sprite(fb, &world.sprites[base + 2], x, y + 16);
        blit_vp_sprite(fb, &world.sprites[base + 3], x + 16, y + 16);
    }
}

fn cliff_skirt_surface(world: &WorldAssets, sw: bool) -> Option<&Surface> {
    let primary = if sw {
        world.cliff_skirt_sw.as_ref()
    } else {
        world.cliff_skirt_se.as_ref()
    };
    primary.filter(|s| s.has_opaque_pixel()).or_else(|| {
        let idx = if sw { 0x4c } else { 0x4d };
        world.sprites.get(idx).filter(|s| s.has_opaque_pixel())
    })
}

fn draw_hud_highlights(fb: &mut Framebuffer, state: &GameState, ui: &HudUiState) {
    let local = state.local_side.index();
    let faction = &state.factions[local];
    let perm = state.players[local].options_flags;
    let mana = faction.mana;
    let can_cast = |req_perm: PlayerPerm, min_mana: i32| -> bool {
        !state.armageddon && perm.contains(req_perm) && mana >= min_mana
    };

    for btn in HUD_BUTTONS {
        let active = match btn.action {
            HudAction::Flood => can_cast(PlayerPerm::FLOOD, MANA_THRESHOLDS[7]),
            HudAction::Armageddon => can_cast(PlayerPerm::ARMAGEDDON, MANA_THRESHOLDS[8]),
            HudAction::Volcano => can_cast(PlayerPerm::VOLCANO, MANA_THRESHOLDS[6]),
            HudAction::Earthquake => can_cast(PlayerPerm::EARTHQUAKE, MANA_THRESHOLDS[3]),
            HudAction::CreateKnight => {
                can_cast(PlayerPerm::KNIGHT, MANA_THRESHOLDS[5]) && faction.leader_idx != 0
            }
            HudAction::SwampTool => {
                ui.swamp_cursor_active || can_cast(PlayerPerm::SWAMP, MANA_THRESHOLDS[4])
            }
            HudAction::SetBehaviorMode(m) => faction.behavior_mode == m,
            HudAction::ToolQuery => (state.tool & 1) != 0,
            HudAction::ToolMagnet => {
                (state.tool & 1) == 0 && !ui.swamp_cursor_active && state.tool == 4
            }
            HudAction::ToolRaiseLower => {
                (state.tool & 1) == 0 && !ui.swamp_cursor_active && state.tool != 4
            }
            HudAction::TogglePause => state.paused,
            HudAction::ToggleMusic => ui.music_enabled,
            HudAction::ToggleSfx => ui.sfx_enabled,
            _ => false,
        };
        if active {
            fb.xor_diamond_plane0(btn.x as i32, btn.y as i32);
        }
    }
}

impl Renderer {
    pub fn new() -> Self {
        Self {
            draw_queue: Vec::with_capacity(MAX_DRAW_QUEUE),
        }
    }

    /// Renders a complete 320x200 gameplay frame into `fb` and returns visibility/debug metadata.
    pub fn render_game(
        &mut self,
        fb: &mut Framebuffer,
        state: &GameState,
        assets: &AssetPack,
        ui_state: &HudUiState,
    ) -> RenderReport {
        let world = active_world(assets, state);
        let cam_x = ui_state.cam_x.min(56) as usize;
        let cam_y = ui_state.cam_y.min(56) as usize;

        // 1. Static background frame (`qaz.pic` / `VGAQAZ.DAT`).
        if let Some(qaz) = &assets.presentation.qaz {
            fb.blit_surface(qaz, 0, 0);
        } else {
            fb.clear(0);
        }

        // 2. 64x64 isometric diamond minimap (`sx = 64 + mx - my`, `sy = (mx + my) >> 1`).
        self.render_minimap(fb, state, world, cam_x as i32, cam_y as i32);

        // 3. Diagonal mana bar marker (`0x45`), reusing `GameState::mana_bar_position`.
        let (mana_x, mana_y) = state.mana_bar_position(state.local_side);
        if let Some(spr) = world.sprites.get(0x45) {
            fb.blit_surface_masked(spr, mana_x as i32, mana_y as i32);
        }

        // 4. 8x8 isometric terrain viewport (back-to-front painter's order), queueing entities.
        self.draw_queue.clear();
        let mut visible_own_flags = 0u8;
        let mut visible_sfx_flags = 0u8;
        let mut drawn_entities = 0u16;
        let good_magnet = state.factions[Side::Good.index()].magnet_tile as usize;
        let evil_magnet = state.factions[Side::Evil.index()].magnet_tile as usize;

        for v in 0..8usize {
            for u in 0..8usize {
                let mx = cam_x + u;
                let my = cam_y + v;
                let t = my * MAP_SIZE + mx;
                let raw_terr = state.terrain.tile_terrain[t];
                let tile_id = if raw_terr == 0x00 && state.anim_parity == 0 {
                    0x10
                } else {
                    raw_terr as usize
                };
                let h = state.terrain.tile_height[t] as i32;
                let sx = 176 + 16 * (u as i32 - v as i32);
                let sy = 64 + 8 * (u as i32 + v as i32 - h);

                if let Some(tile_surf) = world.tiles.get(tile_id) {
                    blit_vp_sprite(fb, tile_surf, sx, sy);
                }

                let obj = state.terrain.tile_object[t];
                if obj != 0 {
                    if let Some(obj_surf) = world.tiles.get(obj as usize) {
                        blit_vp_sprite(fb, obj_surf, sx, sy - 8);
                    }
                }

                if t == evil_magnet {
                    if let Some(m) = world.tiles.get(0x2e) {
                        blit_vp_sprite(fb, m, sx, sy - 8);
                    }
                }
                if t == good_magnet {
                    if let Some(m) = world.tiles.get(0x2d) {
                        blit_vp_sprite(fb, m, sx, sy - 8);
                    }
                }

                let occ = state.terrain.tile_entity[t];
                if occ == 0 {
                    continue;
                }
                let slot = occ as usize - 1;
                if slot >= PHENOM_SLOT_0 && slot < state.entities.len() {
                    let e = &state.entities[slot];
                    if e.flags == 0 {
                        continue;
                    }
                    let step = (e.anim_state & 7) as i32;
                    let (dx_step, dy_step, _) = move_dir_info(e.move_delta);
                    let h1 = offset_tile(t as u16, e.move_delta as i16)
                        .map_or(h, |dest_t| state.terrain.tile_height[dest_t] as i32);
                    let ex = 184 + 16 * (u as i32 - v as i32) + step * dx_step;
                    let ey = 64 + 8 * (u as i32 + v as i32 - h - 1) + step * dy_step + (h - h1) * step;
                    let frame = (e.aux as usize).clamp(0, 12);
                    if self.draw_queue.len() < MAX_DRAW_QUEUE {
                        self.draw_queue.push(DrawPayload::Monster {
                            frame,
                            x: ex - 8,
                            y: ey - 16,
                        });
                        drawn_entities = drawn_entities.saturating_add(1);
                    }
                    continue;
                }
                if slot >= ENTITY_CAP {
                    continue;
                }
                let e = &state.entities[slot];
                if e.flags == 0 {
                    continue;
                }

                let opp = battle_opponent(state, e);
                for participant in [Some(e), opp.map(|(_, o)| o)].into_iter().flatten() {
                    if participant.owner == state.local_side {
                        visible_own_flags |= participant.flags;
                        if participant.spawned_from_tile != 0 {
                            visible_own_flags |= EF_SETTLEMENT;
                        }
                    } else {
                        visible_own_flags |= participant.flags & 0xf8;
                    }
                }
                visible_sfx_flags |= e.flags & (EF_BATTLE | EF_RUINS);

                let is_knight = e.knight_target != 0 && (e.flags & EF_RUINS) == 0;
                let (dx_step, dy_step, dir_off) = move_dir_info(e.move_delta);
                let is_stationary_special = (e.flags
                    & (EF_SETTLEMENT | EF_BATTLE | EF_BLOCKED | EF_STUCK | EF_RUINS | EF_CHEER))
                    != 0;
                let is_drowning = (e.flags & EF_DROWN) != 0 && !is_stationary_special;
                let is_walking = (e.flags & EF_WALKER) != 0 && !is_stationary_special && !is_drowning;
                let (ex, ey) = if is_walking && e.move_delta != 0 {
                    // `execute_walker_step` advances `tile_idx` to `dest` on step 0, then ticks
                    // `anim_state` from 0..=7 over 8 ticks. Interpolate smoothly from `dest - delta`
                    // (back = 8) to `dest` (back = 0) so turns, stops, and settling never jump.
                    let back = 7 - (e.anim_state & 7) as i32;
                    let h_prev = offset_tile(t as u16, -(e.move_delta as i16))
                        .map_or(h, |prev_t| state.terrain.tile_height[prev_t] as i32);
                    (
                        184 + 16 * (u as i32 - v as i32) - back * dx_step,
                        64 + 8 * (u as i32 + v as i32 - h - 1) - back * dy_step
                            + (h - h_prev) * back,
                    )
                } else if is_walking || is_drowning {
                    (
                        184 + 16 * (u as i32 - v as i32),
                        64 + 8 * (u as i32 + v as i32 - h - 1),
                    )
                } else {
                    let base_x = 192 + 16 * (u as i32 - v as i32);
                    let adj_x = if (e.flags & EF_RUINS) != 0 {
                        base_x - 8
                    } else {
                        base_x
                    };
                    (adj_x, 64 + 8 * (u as i32 + v as i32 - h - 1))
                };

                let spr_id = select_entity_sprite(state, slot, e, is_knight, dir_off);
                if self.draw_queue.len() < MAX_DRAW_QUEUE {
                    self.draw_queue.push(DrawPayload::Sprite {
                        id: spr_id,
                        x: ex,
                        y: ey,
                    });
                    drawn_entities = drawn_entities.saturating_add(1);
                }

                let marker = occ as u16;
                if state.factions[e.owner.index()].leader_idx == marker
                    && self.draw_queue.len() < MAX_DRAW_QUEUE
                {
                    let icon = if e.owner == Side::Good { 0x4a } else { 0x4b };
                    self.draw_queue.push(DrawPayload::Sprite {
                        id: icon,
                        x: ex + 8,
                        y: ey,
                    });
                }
                if let Some((opp_marker, opp_e)) = opp {
                    if opp_marker != marker
                        && state.factions[opp_e.owner.index()].leader_idx == opp_marker
                        && self.draw_queue.len() < MAX_DRAW_QUEUE
                    {
                        let icon = if opp_e.owner == Side::Good { 0x4a } else { 0x4b };
                        self.draw_queue.push(DrawPayload::Sprite {
                            id: icon,
                            x: ex + 8,
                            y: ey,
                        });
                    }
                }
                if (state.queried_entity == marker
                    || opp.is_some_and(|(opp_marker, _)| state.queried_entity == opp_marker))
                    && self.draw_queue.len() < MAX_DRAW_QUEUE
                {
                    self.draw_queue.push(DrawPayload::Sprite {
                        id: 0x44,
                        x: ex + 8,
                        y: ey,
                    });
                }
            }
        }

        // 5. Amiga 3D cut-away cliff-skirt walls (`0x4c` SW, `0x4d` SE) stacked down to sea level.
        let drawn_cliff_skirts = self.render_cliff_skirts(fb, state, world, cam_x, cam_y);

        // 6. Blit queued entities/monsters strictly clipped to viewport bounds.
        for item in &self.draw_queue {
            match *item {
                DrawPayload::Sprite { id, x, y } => {
                    if let Some(spr) = world.sprites.get(id) {
                        blit_vp_sprite(fb, spr, x, y);
                    }
                }
                DrawPayload::Monster { frame, x, y } => {
                    blit_monster_quads(fb, world, frame, x, y);
                }
            }
        }

        // 7. Hovered vertex build-restriction crosshair (`0x91`) & optional keyboard cursor.
        let hovered_vertex = Self::pick_vertex(
            ui_state.mouse_x,
            ui_state.mouse_y,
            state,
            cam_x as u8,
            cam_y as u8,
        );
        let hovered_build_blocked = hovered_vertex
            .is_some_and(|(vx, vy)| Self::is_build_blocked(state, vx, vy, visible_own_flags));

        if let Some((vx, vy)) = hovered_vertex {
            let hand_tool =
                matches!(ui_state.cursor, CursorSprite::GoodHand | CursorSprite::EvilHand);
            if hand_tool && !state.paint_mode && hovered_build_blocked {
                if let Some(cross) = world.sprites.get(0x91) {
                    let du = vx as i32 - cam_x as i32;
                    let dv = vy as i32 - cam_y as i32;
                    let vh = state.terrain.heightmap[vy as usize * VERTEX_GRID + vx as usize] as i32;
                    let sx = 192 + 16 * (du - dv);
                    let sy = 72 + 8 * (du + dv - vh);
                    blit_vp_sprite(fb, cross, sx - 8, sy - 8);
                }
            }
        }
        if let Some((kx, ky)) = ui_state.kbd_cursor {
            if kx >= cam_x as u8 && kx <= cam_x as u8 + 8 && ky >= cam_y as u8 && ky <= cam_y as u8 + 8
            {
                if let Some(cross) = world.sprites.get(0x91) {
                    let du = kx as i32 - cam_x as i32;
                    let dv = ky as i32 - cam_y as i32;
                    let vh = state.terrain.heightmap[ky as usize * VERTEX_GRID + kx as usize] as i32;
                    let sx = 192 + 16 * (du - dv);
                    let sy = 72 + 8 * (du + dv - vh);
                    blit_vp_sprite(fb, cross, sx - 8, sy - 8);
                }
            }
        }

        // 8. Query Shield & Global Population Bars (with bug fixes #8).
        self.render_query_shield(fb, state, assets, world);
        fb.draw_rect(258, 0, 4, 32, 0);
        let good_h = pop_bar_height(state.factions[Side::Good.index()].total_pop_hp);
        if good_h > 0 {
            fb.draw_rect(258, 32 - good_h, 4, good_h, 15);
        }
        fb.draw_rect(314, 0, 4, 32, 0);
        let evil_h = pop_bar_height(state.factions[Side::Evil.index()].total_pop_hp);
        if evil_h > 0 {
            fb.draw_rect(314, 32 - evil_h, 4, evil_h, 8);
        }

        // 9. XOR bitplane-0 active highlights on HUD diamond buttons.
        draw_hud_highlights(fb, state, ui_state);

        // 10. Earthquake screen shake (`±3` scanlines).
        if ui_state.shake_frames > 0 {
            let y_shift = if (ui_state.shake_frames & 1) == 0 {
                3
            } else {
                -3
            };
            fb.apply_vertical_shake(y_shift);
        }

        // 11. Hardware-equivalent cursor sprite on top (steady across shake).
        if ui_state.show_cursor {
            if let Some(cursor_spr) = world.sprites.get(ui_state.cursor.sprite_index()) {
                fb.blit_surface_masked(
                    cursor_spr,
                    ui_state.mouse_x as i32,
                    ui_state.mouse_y as i32,
                );
            }
        }

        RenderReport {
            visible_own_flags,
            visible_sfx_flags,
            hovered_vertex,
            hovered_build_blocked,
            drawn_entities,
            drawn_cliff_skirts,
        }
    }

    fn render_minimap(
        &self,
        fb: &mut Framebuffer,
        state: &GameState,
        world: &WorldAssets,
        cam_x: i32,
        cam_y: i32,
    ) {
        let parity = state.anim_parity & 1;
        for my in 0..MAP_SIZE as i32 {
            for mx in 0..MAP_SIZE as i32 {
                let t = (my * MAP_SIZE as i32 + mx) as usize;
                let sx = 64 + (mx - my);
                let sy = (mx + my) >> 1;
                let occ = state.terrain.tile_entity[t];
                let color = if occ > PHENOM_SLOT_0 as u8 {
                    if parity == 0 { 8 } else { 9 }
                } else if occ > 0 && occ as usize <= ENTITY_CAP {
                    let e = &state.entities[occ as usize - 1];
                    let opp_is_local = battle_opponent(state, e)
                        .is_some_and(|(_, opp)| opp.owner == state.local_side);
                    let visible = state.one_player || e.owner == state.local_side || opp_is_local;
                    if e.flags == 0 || (e.flags & EF_RUINS) != 0 || !visible {
                        minimap_terrain_color(world, state.terrain.tile_terrain[t])
                    } else if (e.flags & EF_BATTLE) != 0 {
                        if parity == 0 { 8 } else { 15 }
                    } else if (e.flags & EF_SETTLEMENT) != 0 {
                        if parity == 0 {
                            state.players[e.owner.index()].minimap_color
                        } else if e.owner == Side::Good {
                            15
                        } else {
                            8
                        }
                    } else if e.owner == Side::Good {
                        15
                    } else {
                        8
                    }
                } else {
                    minimap_terrain_color(world, state.terrain.tile_terrain[t])
                };
                fb.set_pixel(sx, sy, color);
            }
        }
        if let Some(crosshair) = world.sprites.get(0x54) {
            let cx = cam_x - cam_y + 61;
            let cy = (cam_x + cam_y + 6) / 2 - 3;
            fb.blit_surface_masked(crosshair, cx, cy);
        }
    }

    fn render_cliff_skirts(
        &self,
        fb: &mut Framebuffer,
        state: &GameState,
        world: &WorldAssets,
        cam_x: usize,
        cam_y: usize,
    ) -> u16 {
        let mut count = 0u16;
        if let Some(sw_skirt) = cliff_skirt_surface(world, true) {
            for u in 0..8usize {
                let hv_w =
                    state.terrain.heightmap[(cam_y + 8) * VERTEX_GRID + (cam_x + u)] as i32;
                let hv_s =
                    state.terrain.heightmap[(cam_y + 8) * VERTEX_GRID + (cam_x + u + 1)] as i32;
                let edge_h = hv_w.min(hv_s);
                if edge_h <= 0 {
                    continue;
                }
                let sx = 176 + 16 * (u as i32 - 7);
                let sy_base = 64 + 8 * (u as i32 + 7 - edge_h) + 16;
                for k in 0..edge_h {
                    blit_vp_sprite(fb, sw_skirt, sx, sy_base + k * 8);
                    count = count.saturating_add(1);
                }
            }
        }
        if let Some(se_skirt) = cliff_skirt_surface(world, false) {
            for v in 0..8usize {
                let hv_e =
                    state.terrain.heightmap[(cam_y + v) * VERTEX_GRID + (cam_x + 8)] as i32;
                let hv_s =
                    state.terrain.heightmap[(cam_y + v + 1) * VERTEX_GRID + (cam_x + 8)] as i32;
                let edge_h = hv_e.min(hv_s);
                if edge_h <= 0 {
                    continue;
                }
                let sx = 176 + 16 * (7 - v as i32) + 16;
                let sy_base = 64 + 8 * (7 + v as i32 - edge_h) + 16;
                for k in 0..edge_h {
                    blit_vp_sprite(fb, se_skirt, sx, sy_base + k * 8);
                    count = count.saturating_add(1);
                }
            }
        }
        count
    }

    fn render_query_shield(
        &self,
        fb: &mut Framebuffer,
        state: &GameState,
        assets: &AssetPack,
        world: &WorldAssets,
    ) {
        let q = state.queried_entity;
        let Some(((left_h, left_col), (right_h, right_col))) = query_shield_bars(state, q) else {
            return;
        };
        let slot = q as usize - 1;
        let e = &state.entities[slot];

        // Top-left quadrant: faction emblem (`icons[0/1]`), aligned to qaz.pic (271..=286, 3..=18).
        let emblem_idx = if e.owner == Side::Good { 0 } else { 1 };
        if let Some(icon) = assets.icons.get(emblem_idx) {
            fb.blit_surface(icon, 271, 3);
        }
        // Top-right quadrant: weapon rank (`icons[2..=11]`), aligned to qaz.pic (289..=304, 3..=18).
        let weapon_idx = weapon_rank_icon(state, e.weapon_rating);
        if let Some(icon) = assets.icons.get(weapon_idx) {
            fb.blit_surface(icon, 289, 3);
        }
        // Bottom-left quadrant: unit/flag/battle sprite, aligned to qaz.pic (271..=286, 21..=36).
        let is_knight = e.knight_target != 0 && (e.flags & EF_RUINS) == 0;
        let (_, _, dir_off) = move_dir_info(e.move_delta);
        let spr_id = select_entity_sprite(state, slot, e, is_knight, dir_off);
        if let Some(spr) = world.sprites.get(spr_id) {
            fb.blit_surface_masked(spr, 271, 21);
        }
        // Bottom-right quadrant: dual 16-px bars at x=290..=293 and x=298..=301, y_bottom=37.
        if left_h > 0 {
            fb.draw_rect(290, 38 - left_h, 4, left_h, left_col);
        }
        if right_h > 0 {
            fb.draw_rect(298, 38 - right_h, 4, right_h, right_col);
        }
    }

    /// Exact frontmost diagonal-column vertex picker (`POPULOUS_DOS_SPEC.md` §6.3).
    pub fn pick_vertex(
        mouse_x: i16,
        mouse_y: i16,
        state: &GameState,
        cam_x: u8,
        cam_y: u8,
    ) -> Option<(u8, u8)> {
        let mx = mouse_x as i32;
        let my = mouse_y as i32;
        if !(VIEWPORT_MIN_X..VIEWPORT_MAX_X).contains(&mx)
            || !(VIEWPORT_MIN_Y..VIEWPORT_MAX_Y).contains(&my)
        {
            return None;
        }
        let u_iso = (mx >> 1) + my - 32;
        let v_iso = my - (mx >> 1) + 32;
        if !(62..=266).contains(&u_iso) || !(-64..=136).contains(&v_iso) {
            return None;
        }
        let col = (mx - 56) >> 4;
        if !(0..=16).contains(&col) {
            return None;
        }
        let cx = cam_x.min(56) as i32;
        let cy = cam_y.min(56) as i32;
        let (mut du, mut dv) = if col <= 8 { (0, 8 - col) } else { (col - 8, 0) };
        let mut picked: Option<(u8, u8)> = None;
        while du <= 8 && dv <= 8 {
            let vx = cx + du;
            let vy = cy + dv;
            let vh = state.terrain.heightmap[vy as usize * VERTEX_GRID + vx as usize] as i32;
            let y_scr = 72 + 8 * (du + dv - vh);
            if y_scr <= my + 4 {
                picked = Some((vx as u8, vy as u8));
            }
            du += 1;
            dv += 1;
        }
        picked
    }

    /// Hit-tests `(mouse_x, mouse_y)` against all 31 rotated 32x16 HUD diamond buttons.
    pub fn hit_test_hud(mouse_x: i16, mouse_y: i16) -> Option<HudAction> {
        let mx = mouse_x as i32;
        let my = mouse_y as i32;
        for btn in HUD_BUTTONS {
            let (cx, cy) = btn.center();
            let dx = (mx - cx as i32).abs();
            let dy = (my - cy as i32).abs();
            if dx + 2 * dy < 16 {
                return Some(btn.action);
            }
        }
        None
    }

    /// Inverse minimap hit-test (`sx in 1..=127, sy in 0..=63`) returning map tile `(mx, my)`.
    pub fn hit_test_minimap(mouse_x: i16, mouse_y: i16) -> Option<(u8, u8)> {
        let mx = mouse_x as i32;
        let my = mouse_y as i32;
        if !(1..=127).contains(&mx) || !(0..=63).contains(&my) {
            return None;
        }
        let u = my + (mx >> 1) - 32;
        let v = my - (mx >> 1) + 32;
        if (0..MAP_SIZE as i32).contains(&u) && (0..MAP_SIZE as i32).contains(&v) {
            Some((u as u8, v as u8))
        } else {
            None
        }
    }

    /// Build restriction check for Raise/Lower (`POPULOUS_DOS_SPEC.md` §6.3).
    pub fn is_build_blocked(
        state: &GameState,
        vx: u8,
        vy: u8,
        visible_own_flags: u8,
    ) -> bool {
        if visible_own_flags == 0 || state.game_options.contains(GameOptions::CANNOT_BUILD) {
            return true;
        }
        let v_idx = (vy.min(64) as usize) * VERTEX_GRID + vx.min(64) as usize;
        let hv = state.terrain.heightmap[v_idx];
        hv > 0
            && state.game_options.contains(GameOptions::BUILD_NEAR_TOWNS)
            && (visible_own_flags & EF_SETTLEMENT) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framebuffer::FB_HEIGHT;
    use pop_assets::dos::KeyBindings;
    use pop_assets::pack::{
        AssetDiagnostics, AssetLoadConfig, AssetMode, AudioAssets, PresentationAssets, TilePref,
        WorldAssets, WorldVisualSource,
    };
    use pop_assets::planar::{Palette, Surface};
    use pop_sim::types::{
        Entity, GameOptions, Side, WorldParams, EF_BATTLE, EF_RUINS, EF_SETTLEMENT, EF_WALKER,
        VERTEX_GRID,
    };
    use std::path::PathBuf;

    fn make_synthetic_assets() -> AssetPack {
        let mut tiles: Vec<Surface> = (0..67).map(|_| Surface::solid(32, 24, 12)).collect();
        tiles[0] = Surface::solid(32, 24, 14);
        tiles[0x10] = Surface::solid(32, 24, 14);
        let mut sprites: Vec<Surface> = (0..198).map(|_| Surface::solid(16, 16, 5)).collect();
        let skirt_sw = Surface::solid(16, 16, 6);
        let skirt_se = Surface::solid(16, 16, 7);
        sprites[0x4c] = skirt_sw.clone();
        sprites[0x4d] = skirt_se.clone();
        sprites[0x4e] = Surface::solid(16, 16, 13);
        sprites[0x54] = Surface::solid(16, 16, 10);
        sprites[0x91] = Surface::solid(16, 16, 9);
        let icons: Vec<Surface> = (0..12)
            .map(|i| Surface::solid(16, 16, (i % 15) as u8))
            .collect();
        let monsters: Vec<Surface> = (0..13).map(|_| Surface::solid(32, 32, 8)).collect();

        AssetPack {
            mode: AssetMode::Hybrid,
            worlds: vec![WorldAssets {
                params: WorldParams::default(),
                tiles,
                tiles_source: WorldVisualSource::Amiga,
                sprites,
                cliff_skirt_sw: Some(skirt_sw),
                cliff_skirt_se: Some(skirt_se),
                monsters,
            }],
            gameplay_palette: Palette::amiga_gameplay(),
            icons,
            font: Vec::new(),
            font_is_fallback: true,
            levels_original: Vec::new(),
            levels_promised: Vec::new(),
            keys: KeyBindings::default(),
            keys_from_file: false,
            audio: AudioAssets::default(),
            presentation: PresentationAssets {
                qaz: Some(Surface::solid(320, 200, 0)),
                ..PresentationAssets::default()
            },
            diagnostics: AssetDiagnostics::default(),
        }
    }

    fn flat_empty_state() -> GameState {
        let mut state = GameState::new_tutorial(WorldParams::default());
        state.terrain.clear();
        for e in &mut state.entities {
            *e = Entity::default();
        }
        state.entity_count = 0;
        state.factions[0].total_pop_hp = 0;
        state.factions[1].total_pop_hp = 0;
        state.factions[0].leader_idx = 0;
        state.factions[1].leader_idx = 0;
        state.queried_entity = 0;
        state
    }

    #[test]
    fn query_shield_and_evil_zero_pop_bar() {
        let assets = make_synthetic_assets();
        let mut state = flat_empty_state();
        state.factions[Side::Good.index()].total_pop_hp = 50_000;
        state.factions[Side::Evil.index()].total_pop_hp = 0;

        // Place queried walker with strength = 5120 (> 4096).
        // Left bar: 5120 / 1024 = 5 (color 10); Right bar: (5120 % 1024) / 64 = 0 (NOT 16!).
        state.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            weapon_rating: 1,
            strength: 5120,
            tile_idx: 2 * 64 + 2,
            ..Entity::default()
        };
        state.entity_count = 1;
        state.terrain.tile_entity[2 * 64 + 2] = 1;
        state.queried_entity = 1;

        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());
        let mut renderer = Renderer::new();
        let ui = HudUiState {
            show_cursor: false,
            ..HudUiState::default()
        };
        renderer.render_game(&mut fb, &state, &assets, &ui);

        // Good bar (258..=261) is full height 32 in color 15.
        for x in 258..=261 {
            for y in 0..32 {
                assert_eq!(fb.get_pixel(x, y), Some(15), "good bar ({x},{y})");
            }
        }
        // Evil bar (314..=317) MUST remain background (0) when Evil pop == 0 (bug fix #8).
        for x in 314..=317 {
            for y in 0..32 {
                assert_eq!(fb.get_pixel(x, y), Some(0), "evil zero-pop bar ({x},{y})");
            }
        }

        // Query Shield left bar (290..=293): height 5 -> y = 33..=37 color 10.
        for x in 290..=293 {
            for y in 22..33 {
                assert_eq!(fb.get_pixel(x, y), Some(0), "qs left empty ({x},{y})");
            }
            for y in 33..=37 {
                assert_eq!(fb.get_pixel(x, y), Some(10), "qs left filled ({x},{y})");
            }
        }
        // Query Shield right bar (298..=301): (5120 % 1024) / 64 == 0 -> all background (0).
        for x in 298..=301 {
            for y in 22..=37 {
                assert_eq!(fb.get_pixel(x, y), Some(0), "qs right >4096 bug ({x},{y})");
            }
        }

        // Also test non-zero remainder: 5120 + 256 = 5376 -> left 5, right 4 (color 9).
        state.entities[0].strength = 5376;
        renderer.render_game(&mut fb, &state, &assets, &ui);
        for x in 298..=301 {
            for y in 22..34 {
                assert_eq!(fb.get_pixel(x, y), Some(0), "qs right 5376 empty ({x},{y})");
            }
            for y in 34..=37 {
                assert_eq!(fb.get_pixel(x, y), Some(9), "qs right 5376 filled ({x},{y})");
            }
        }
    }

    #[test]
    fn west_edge_walker_clips_cleanly() {
        let assets = make_synthetic_assets();
        let mut state = flat_empty_state();
        // Walker entering u=0, v=6 from the SW (move_delta=-63, NE dx_step=+4) at anim_state=0
        // (back=7) => sx = 184 - 96 - 28 = 60 (< 64), spanning x = 60..76 so columns 60..64 clip cleanly.
        let tile = 6 * 64;
        state.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            strength: 100,
            tile_idx: tile,
            move_delta: -63,
            anim_state: 0,
            ..Entity::default()
        };
        state.entity_count = 1;
        state.terrain.tile_entity[tile as usize] = 1;

        let mut base_fb = Framebuffer::new(assets.gameplay_palette.clone());
        let mut walk_fb = Framebuffer::new(assets.gameplay_palette.clone());
        let mut renderer = Renderer::new();
        let ui = HudUiState {
            show_cursor: false,
            ..HudUiState::default()
        };

        let mut empty_state = flat_empty_state();
        empty_state.factions = state.factions;
        renderer.render_game(&mut base_fb, &empty_state, &assets, &ui);
        renderer.render_game(&mut walk_fb, &state, &assets, &ui);

        // Minimap dot for (mx=0, my=6) legitimately plots at (58, 3); no other pixel in 0..64 may change.
        for y in 0..FB_HEIGHT as i32 {
            for x in 0..VIEWPORT_MIN_X {
                if (x, y) == (58, 3) {
                    assert_eq!(walk_fb.get_pixel(x, y), Some(15));
                    continue;
                }
                assert_eq!(
                    walk_fb.get_pixel(x, y),
                    base_fb.get_pixel(x, y),
                    "west walker corrupted HUD pixel ({x},{y})"
                );
            }
        }
        // Visible right slice of the clipped walker (x >= 64) still renders.
        assert_eq!(walk_fb.get_pixel(64, 104), Some(5));
    }

    #[test]
    fn cliff_skirts_draw_along_se_sw_edges() {
        let assets = make_synthetic_assets();
        let mut state = flat_empty_state();
        // Raise entire visible 8x8 plateau (0..=8, 0..=8) to height 3.
        for vy in 0..=8 {
            for vx in 0..=8 {
                state.terrain.heightmap[vy * VERTEX_GRID + vx] = 3;
            }
        }
        state.terrain.compile_tiles(0, 0, 8, 8);

        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());
        let mut renderer = Renderer::new();
        let ui = HudUiState {
            show_cursor: false,
            ..HudUiState::default()
        };
        let report = renderer.render_game(&mut fb, &state, &assets, &ui);
        assert!(report.drawn_cliff_skirts >= 16);

        // Below SW front edge tile (u=0, v=7, h=3): sx=64, sy=64+8*(7-3)=96 -> skirt color 6 down to sea level.
        let sw_hits = (112..144)
            .filter(|&y| fb.get_pixel(72, y) == Some(6))
            .count();
        assert!(sw_hits >= 16, "expected SW cliff skirt pixels, got {sw_hits}");

        // Below SE front edge tile (u=7, v=0, h=3): sx=288, sy=64+8*(7-3)=96 -> skirt color 7 at x=312 down to sea level.
        let se_hits = (112..144)
            .filter(|&y| fb.get_pixel(312, y) == Some(7))
            .count();
        assert!(se_hits >= 16, "expected SE cliff skirt pixels, got {se_hits}");
    }

    #[test]
    fn vertex_picker_and_hud_diamond_hit_test() {
        let mut state = flat_empty_state();
        assert_eq!(Renderer::pick_vertex(192, 136, &state, 0, 0), Some((4, 4)));
        assert_eq!(Renderer::pick_vertex(192, 136, &state, 12, 20), Some((16, 24)));
        assert_eq!(Renderer::pick_vertex(40, 136, &state, 0, 0), None);

        // Raising frontmost vertex (5,5) to height 2 pulls it to y=136, overriding (4,4).
        state.terrain.heightmap[5 * VERTEX_GRID + 5] = 2;
        assert_eq!(Renderer::pick_vertex(192, 136, &state, 0, 0), Some((5, 5)));

        // Every HUD diamond center hits its exact HudAction.
        for btn in HUD_BUTTONS {
            let (cx, cy) = btn.center();
            assert_eq!(
                Renderer::hit_test_hud(cx, cy),
                Some(btn.action),
                "button at ({},{}) center ({cx},{cy})",
                btn.x,
                btn.y
            );
        }
        assert_eq!(Renderer::hit_test_hud(192, 190), None);

        // Minimap inverse matches forward projection.
        for (mx, my) in [(0u8, 0u8), (32, 32), (10, 50), (63, 63)] {
            let sx = 64 + (mx as i16 - my as i16);
            let sy = (mx as i16 + my as i16) >> 1;
            assert_eq!(Renderer::hit_test_minimap(sx, sy), Some((mx, my)));
        }
        assert_eq!(Renderer::hit_test_minimap(0, 0), None);
    }

    #[test]
    fn visible_sfx_flags_and_build_restrictions_match_spec() {
        let assets = make_synthetic_assets();
        let mut state = flat_empty_state();
        state.entities[0] = Entity {
            flags: EF_WALKER | EF_BATTLE,
            owner: Side::Good,
            strength: 50,
            tile_idx: 2 * 64 + 2,
            ..Entity::default()
        };
        state.entities[1] = Entity {
            flags: EF_RUINS,
            owner: Side::Evil,
            strength: 1,
            tile_idx: 3 * 64 + 3,
            ..Entity::default()
        };
        state.entity_count = 2;
        state.terrain.tile_entity[2 * 64 + 2] = 1;
        state.terrain.tile_entity[3 * 64 + 3] = 2;

        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());
        let mut renderer = Renderer::new();
        let report = renderer.render_game(&mut fb, &state, &assets, &HudUiState::default());
        assert_eq!(report.visible_sfx_flags, EF_BATTLE | EF_RUINS);
        assert_eq!(report.drawn_entities, 2);

        state.game_options = GameOptions::BUILD_NEAR_TOWNS;
        assert!(Renderer::is_build_blocked(&state, 4, 4, 0));
        assert!(!Renderer::is_build_blocked(&state, 4, 4, EF_WALKER));
        state.terrain.heightmap[4 * VERTEX_GRID + 4] = 1;
        assert!(Renderer::is_build_blocked(&state, 4, 4, EF_WALKER));
        assert!(!Renderer::is_build_blocked(&state, 4, 4, EF_SETTLEMENT));
        state.game_options = GameOptions::CANNOT_BUILD;
        assert!(Renderer::is_build_blocked(&state, 4, 4, EF_SETTLEMENT));
    }

    #[test]
    fn earthquake_shake_shifts_rows_without_shifting_cursor() {
        let assets = make_synthetic_assets();
        let mut state = flat_empty_state();
        state.factions[Side::Good.index()].total_pop_hp = 50_000;

        let mut fb_steady = Framebuffer::new(assets.gameplay_palette.clone());
        let mut fb_shake = Framebuffer::new(assets.gameplay_palette.clone());
        let mut renderer = Renderer::new();

        renderer.render_game(
            &mut fb_steady,
            &state,
            &assets,
            &HudUiState {
                mouse_x: 10,
                mouse_y: 10,
                show_cursor: true,
                cursor: CursorSprite::GoodHand,
                shake_frames: 0,
                ..HudUiState::default()
            },
        );
        renderer.render_game(
            &mut fb_shake,
            &state,
            &assets,
            &HudUiState {
                mouse_x: 10,
                mouse_y: 10,
                show_cursor: true,
                cursor: CursorSprite::GoodHand,
                shake_frames: 2, // even -> +3 row shift
                ..HudUiState::default()
            },
        );
        // Good pop bar shifted down 3 rows (rows 0..3 become 0, row 3 becomes 15).
        assert_eq!(fb_steady.get_pixel(258, 0), Some(15));
        assert_eq!(fb_shake.get_pixel(258, 0), Some(0));
        assert_eq!(fb_shake.get_pixel(258, 3), Some(15));
        // Cursor stayed anchored at (10, 10) with color 13.
        assert_eq!(fb_shake.get_pixel(10, 10), Some(13));
    }

    #[test]
    fn hybrid_local_assets_render_smoke() {
        let ws = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let dos_dir = ws.join("DATA");
        let adf_path = ws
            .join("Populous-Populous-The-Promised-Lands_Amiga_EN")
            .join("Populous & Populous - The Promised Lands.adf");
        if !dos_dir.exists() || !adf_path.exists() {
            return;
        }
        let pack = AssetPack::load(&AssetLoadConfig {
            amiga_paths: vec![adf_path],
            dos_path: Some(dos_dir),
            tile_pref: TilePref::Amiga,
        })
        .expect("load Hybrid AssetPack");

        let mut state = GameState::new_tutorial(pack.worlds[0].params.clone());
        let mut fb = Framebuffer::new(pack.gameplay_palette.clone());
        let mut renderer = Renderer::new();
        // Center camera near the first entity or raised land.
        let (cam_x, cam_y) = if state.entity_count > 0 {
            let t = state.entities[0].tile_idx;
            (
                ((t % 64) as i16 - 3).clamp(0, 56) as u8,
                ((t / 64) as i16 - 3).clamp(0, 56) as u8,
            )
        } else {
            (24, 24)
        };
        let ui = HudUiState {
            cam_x,
            cam_y,
            ..HudUiState::default()
        };
        let report = renderer.render_game(&mut fb, &state, &pack, &ui);
        assert!(report.drawn_entities > 0);
        // Verify cliff skirt bounding boxes so alignment stays exact.
        let sw = pack.worlds[0].cliff_skirt_sw.as_ref().unwrap();
        let se = pack.worlds[0].cliff_skirt_se.as_ref().unwrap();
        assert!(sw.has_opaque_pixel());
        assert!(se.has_opaque_pixel());
        let mut rgba = vec![0u8; 320 * 200 * 4];
        fb.to_rgba8888(&mut rgba);
        assert_eq!(rgba.len(), 320 * 200 * 4);
        // Also step 5 ticks and render again cleanly.
        state.visible_sfx_flags = report.visible_sfx_flags;
        for _ in 0..5 {
            let _ = state.step_tick();
        }
        let _ = renderer.render_game(&mut fb, &state, &pack, &ui);
    }

    #[test]
    fn minimap_hides_enemies_in_2p_mode_except_battles_with_own_units() {
        let assets = make_synthetic_assets();
        let mut state = flat_empty_state();
        state.one_player = false;
        state.local_side = Side::Good;
        state.anim_parity = 0;

        // Slot 0: own Good walker at (10, 10) -> minimap (64, 10).
        state.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            strength: 50,
            tile_idx: 10 * 64 + 10,
            ..Entity::default()
        };
        state.terrain.tile_entity[10 * 64 + 10] = 1;

        // Slot 1: enemy Evil walker at (20, 10) -> minimap (74, 15).
        state.entities[1] = Entity {
            flags: EF_WALKER,
            owner: Side::Evil,
            strength: 50,
            tile_idx: 10 * 64 + 20,
            ..Entity::default()
        };
        state.terrain.tile_entity[10 * 64 + 20] = 2;

        // Slot 2: enemy Evil settlement at (14, 10) -> minimap (68, 12).
        state.entities[2] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Evil,
            strength: 100,
            tile_idx: 10 * 64 + 14,
            ..Entity::default()
        };
        state.terrain.tile_entity[10 * 64 + 14] = 3;

        // Slot 3: enemy Evil defender in battle at (30, 10) -> minimap (84, 20),
        // with aux pointing to slot 4 (own Good attacker).
        state.entities[3] = Entity {
            flags: EF_WALKER | EF_BATTLE,
            owner: Side::Evil,
            strength: 50,
            aux: 5,
            tile_idx: 10 * 64 + 30,
            ..Entity::default()
        };
        state.terrain.tile_entity[10 * 64 + 30] = 4;
        state.entities[4] = Entity {
            flags: EF_WALKER | EF_BATTLE,
            owner: Side::Good,
            strength: 50,
            aux: 4,
            tile_idx: 10 * 64 + 30,
            ..Entity::default()
        };
        state.entity_count = 5;

        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());
        let mut renderer = Renderer::new();
        // Place camera away from test tiles so synthetic solid 16x16 crosshair `0x54` doesn't cover them.
        let ui = HudUiState {
            cam_x: 50,
            cam_y: 50,
            show_cursor: false,
            ..HudUiState::default()
        };
        renderer.render_game(&mut fb, &state, &assets, &ui);

        // Own unit visible (color 15); enemy walker and settlement hidden as water (14);
        // battle involving own unit remains visible (color 8 on anim_parity 0).
        assert_eq!(fb.get_pixel(64, 10), Some(15));
        assert_eq!(fb.get_pixel(74, 15), Some(14));
        assert_eq!(fb.get_pixel(68, 12), Some(14));
        assert_eq!(fb.get_pixel(84, 20), Some(8));

        // In 1P mode, enemy dots render normally.
        state.one_player = true;
        renderer.render_game(&mut fb, &state, &assets, &ui);
        assert_eq!(fb.get_pixel(74, 15), Some(8));
        assert_eq!(fb.get_pixel(68, 12), Some(state.players[Side::Evil.index()].minimap_color));
    }

    #[test]
    fn battle_attacker_retains_leader_query_badges_and_own_flags() {
        let mut assets = make_synthetic_assets();
        assets.worlds[0].sprites[0x4a] = Surface::solid(16, 16, 10); // Good Leader Ankh
        assets.worlds[0].sprites[0x44] = Surface::solid(16, 16, 11); // Query shield

        let mut state = flat_empty_state();
        state.local_side = Side::Good;
        let t = 3 * 64 + 3; // u=3, v=3, h=0 -> ex=192, ey=64+8*(6-1)=104

        // Slot 0 (marker 1): attacking Good Leader with spawned_from_tile != 0.
        state.entities[0] = Entity {
            flags: EF_WALKER | EF_BATTLE,
            owner: Side::Good,
            strength: 100,
            aux: 2,
            tile_idx: t,
            spawned_from_tile: 1,
            ..Entity::default()
        };
        // Slot 1 (marker 2): defending Evil walker occupying tile_entity[t].
        state.entities[1] = Entity {
            flags: EF_WALKER | EF_BATTLE,
            owner: Side::Evil,
            strength: 80,
            aux: 1,
            tile_idx: t,
            ..Entity::default()
        };
        state.terrain.tile_entity[t as usize] = 2;
        state.entity_count = 2;
        state.factions[Side::Good.index()].leader_idx = 1;

        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());
        let mut renderer = Renderer::new();
        let ui = HudUiState {
            show_cursor: false,
            ..HudUiState::default()
        };
        let report = renderer.render_game(&mut fb, &state, &assets, &ui);
        assert_ne!(report.visible_own_flags & EF_WALKER, 0);
        assert_ne!(report.visible_own_flags & EF_SETTLEMENT, 0);
        assert_eq!(fb.get_pixel(200, 104), Some(10), "attacking leader badge missing");

        // Now clear leader and query the attacking unit instead.
        state.factions[Side::Good.index()].leader_idx = 0;
        state.queried_entity = 1;
        renderer.render_game(&mut fb, &state, &assets, &ui);
        assert_eq!(fb.get_pixel(200, 104), Some(11), "attacking query badge missing");
    }

    #[test]
    fn west_edge_slope_interpolation_does_not_wrap_x() {
        let assets = make_synthetic_assets();
        let t = 2 * 64; // mx=0, my=2
        let wrapped_t = 64 + 63; // (63, 1), what (t - 1) would wrap to

        let make_walker_state = |wrapped_h: u8| {
            let mut s = flat_empty_state();
            s.terrain.tile_height[wrapped_t] = wrapped_h;
            s.entities[0] = Entity {
                flags: EF_WALKER,
                owner: Side::Good,
                strength: 50,
                tile_idx: t,
                move_delta: 1,
                anim_state: 0,
                ..Entity::default()
            };
            s.terrain.tile_entity[t as usize] = 1;
            s.entity_count = 1;
            s
        };

        let ui = HudUiState {
            show_cursor: false,
            ..HudUiState::default()
        };
        let mut renderer = Renderer::new();
        let mut fb_flat = Framebuffer::new(assets.gameplay_palette.clone());
        let mut fb_east = Framebuffer::new(assets.gameplay_palette.clone());
        renderer.render_game(&mut fb_flat, &make_walker_state(0), &assets, &ui);
        renderer.render_game(&mut fb_east, &make_walker_state(6), &assets, &ui);
        assert_eq!(
            fb_east.pixels, fb_flat.pixels,
            "west-edge walker wrapped across X to sample (63, 1)"
        );

        let make_phenom_state = |wrapped_h: u8| {
            let mut s = flat_empty_state();
            s.terrain.tile_height[wrapped_t] = wrapped_h;
            s.entities[PHENOM_SLOT_0] = Entity {
                flags: EF_WALKER,
                tile_idx: t,
                move_delta: -1,
                anim_state: 7,
                aux: 0,
                ..Entity::default()
            };
            s.terrain.tile_entity[t as usize] = (PHENOM_SLOT_0 + 1) as u8;
            s
        };
        renderer.render_game(&mut fb_flat, &make_phenom_state(0), &assets, &ui);
        renderer.render_game(&mut fb_east, &make_phenom_state(6), &assets, &ui);
        assert_eq!(
            fb_east.pixels, fb_flat.pixels,
            "west-edge phenomenon wrapped across X to sample (63, 1)"
        );
    }

    #[test]
    fn walker_turn_and_slope_interpolate_smoothly_without_jumping() {
        let mut assets = make_synthetic_assets();
        // Mark sprite top-left pixel with distinct color 13 so we can read exact (ex, ey).
        for s in &mut assets.worlds[0].sprites[0..16] {
            let mut m = Surface::transparent(16, 16);
            m.set(0, 0, 13);
            *s = m;
        }
        let find_marker = |fb: &Framebuffer| -> (i32, i32) {
            for y in VIEWPORT_MIN_Y..VIEWPORT_MAX_Y {
                for x in VIEWPORT_MIN_X..VIEWPORT_MAX_X {
                    if fb.get_pixel(x, y) == Some(13) {
                        return (x, y);
                    }
                }
            }
            panic!("walker marker pixel not found in viewport");
        };

        let mut state = flat_empty_state();
        let tile_a: u16 = 3 * 64 + 3; // u=3, v=3, h=1 -> center (184, 96)
        let tile_b: u16 = 3 * 64 + 4; // u=4, v=3, h=2 (uphill!) -> center (200, 96)
        let tile_c: u16 = 4 * 64 + 4; // u=4, v=4, h=1 (downhill!) -> center (184, 112)
        state.terrain.tile_height[tile_a as usize] = 1;
        state.terrain.tile_height[tile_b as usize] = 2;
        state.terrain.tile_height[tile_c as usize] = 1;

        let ui = HudUiState {
            show_cursor: false,
            ..HudUiState::default()
        };
        let mut renderer = Renderer::new();
        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());

        // Step 1: Walker moves East uphill from A -> B across anim_state 0..=7.
        state.terrain.tile_entity[tile_b as usize] = 1;
        state.entity_count = 1;
        let mut prev_pos = (184, 96); // exact tile A center
        for anim in 0..=7u8 {
            state.entities[0] = Entity {
                flags: EF_WALKER,
                owner: Side::Good,
                strength: 50,
                tile_idx: tile_b,
                move_delta: 1,
                anim_state: anim,
                ..Entity::default()
            };
            renderer.render_game(&mut fb, &state, &assets, &ui);
            let pos = find_marker(&fb);
            assert_eq!(pos.0 - prev_pos.0, 2, "East step {anim} dx");
            // Uphill +1 height cancels +1 dy_step -> steady y = 96.
            assert_eq!(pos.1 - prev_pos.1, 0, "East uphill step {anim} dy");
            prev_pos = pos;
        }
        assert_eq!(prev_pos, (200, 96), "arrived smoothly at tile B");

        // Step 2: Walker turns 90 deg South downhill from B -> C (anim_state = 0).
        // Must advance only (-2, +2) from B — zero teleport!
        state.terrain.tile_entity[tile_b as usize] = 0;
        state.terrain.tile_entity[tile_c as usize] = 1;
        state.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            strength: 50,
            tile_idx: tile_c,
            move_delta: 64,
            anim_state: 0,
            ..Entity::default()
        };
        renderer.render_game(&mut fb, &state, &assets, &ui);
        let turn_pos = find_marker(&fb);
        assert_eq!(turn_pos, (198, 98), "90-degree turn must not jump");

        // Step 3: Drowning entity stays on its water tile without backward walk offset.
        state.entities[0].flags = EF_WALKER | EF_DROWN;
        renderer.render_game(&mut fb, &state, &assets, &ui);
        // Mark drowning sprite 0x5d..=0x64 with color 13 too, or verify tile_c position directly:
        // (Drowning sprite is solid color 5; confirm draw_queue placed it at tile_c center (184, 112).)
        assert!(matches!(
            renderer.draw_queue.first(),
            Some(DrawPayload::Sprite { x: 184, y: 112, .. })
        ));
    }
}
