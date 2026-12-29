use pop_assets::amiga::IntroBinaryData;
use pop_assets::pack::AssetMode;
use pop_assets::planar::{clean_room_fallback_font, Palette, Surface, TRANSPARENT};
use pop_assets::AssetPack;

use crate::framebuffer::{Framebuffer, FB_HEIGHT, FB_WIDTH};

pub const TITLE_IDLE_TICKS: u32 = 500;
const BOUNCE_FRAME_DIV: u32 = 3;
const BANNER_HOLD_TICKS: u32 = 90;
const VM_FRAME_DIV: u32 = 6;
const CREDITS_LINE_STEP: i32 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntroOutcome {
    None,
    StartTutorial,
    StartConquest,
    StartCustom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntroMusicEvent {
    PlayTitleMusic,
    StopTitleMusic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ActorRuntime {
    role: i16,
    pc: usize,
    walk_step: i16,
    move_delta: i16,
    tile: i16,
    dir_or_state: i16,
    sprite_base: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ActorDraw {
    tile: i16,
    move_delta: i16,
    sprite_id: i16,
    walk_step: i16,
    fixed_flag: i16,
}

#[derive(Clone, Debug)]
enum DioramaStage {
    IslandDrop {
        y: [i16; 100],
        vel: [i16; 100],
        bounce_div: u32,
    },
    BannerDrop {
        y: [i16; 18],
        vel: [i16; 18],
        hold_ticks: u32,
        bounce_div: u32,
    },
    BannerExit {
        y: [i16; 18],
        vel: [i16; 18],
        bounce_div: u32,
    },
    ScriptedBattle {
        actors: [ActorRuntime; 16],
        draws: Vec<ActorDraw>,
        overlays: [u8; 100],
        global_counter: i32,
        good_portrait_step: u8,
        evil_portrait_step: u8,
        good_portrait_done: bool,
        evil_portrait_done: bool,
        anim_parity: u8,
        credits_scroll: i32,
        frame_div: u32,
    },
}

#[derive(Clone, Debug)]
enum IntroPhase {
    TitleMenu { idle_ticks: u32 },
    Diorama(Box<DioramaStage>),
}

/// Pure-Rust controller for the Amiga `load.pic` title screen (with DOS-only fallback)
/// and the 3-phase animated 10x10 bouncing-island intro diorama (`POPULOUS_AMIGA_SPEC.md` §§2.1-2.2, §8.2).
pub struct IntroController {
    phase: IntroPhase,
    pending_music: Option<IntroMusicEvent>,
    prng_state: u32,
}

impl Default for IntroController {
    fn default() -> Self {
        Self::new()
    }
}

impl IntroController {
    pub fn new() -> Self {
        Self {
            phase: IntroPhase::TitleMenu { idle_ticks: 0 },
            pending_music: None,
            prng_state: 0x1989_0601,
        }
    }

    pub fn is_diorama(&self) -> bool {
        matches!(self.phase, IntroPhase::Diorama(_))
    }

    pub fn take_music_event(&mut self) -> Option<IntroMusicEvent> {
        self.pending_music.take()
    }

    pub fn enter_diorama(&mut self) {
        let mut y = [0i16; 100];
        let mut vel = [0i16; 100];
        for i in 0..100 {
            y[i] = (self.next_rand() % 13) as i16 + 232;
            vel[i] = (self.next_rand() % 9) as i16;
        }
        self.phase = IntroPhase::Diorama(Box::new(DioramaStage::IslandDrop {
            y,
            vel,
            bounce_div: 0,
        }));
        self.pending_music = Some(IntroMusicEvent::PlayTitleMusic);
    }

    fn exit_diorama_to_title(&mut self) {
        self.phase = IntroPhase::TitleMenu { idle_ticks: 0 };
        self.pending_music = Some(IntroMusicEvent::StopTitleMusic);
    }

    fn next_rand(&mut self) -> u16 {
        self.prng_state = self.prng_state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        ((self.prng_state >> 16) & 0x7fff) as u16
    }

    /// Hit-tests `load.pic` bottom-right buttons (`TUTORIAL`, `CONQUEST`, `CUSTOM`)
    /// per `POPULOUS_AMIGA_SPEC.md` §2.1. Clicking during the diorama returns to the title menu.
    pub fn handle_click(&mut self, x: i16, y: i16) -> IntroOutcome {
        self.handle_click_with_layout(x, y, false)
    }

    /// Hit-tests either baked DOS `EGALOAD.DAT` bottom-bar buttons (in `DosOnly` mode when
    /// `load_pic` is present) or Amiga `load.pic` bottom-right buttons.
    pub fn handle_click_for_assets(
        &mut self,
        x: i16,
        y: i16,
        assets: &AssetPack,
    ) -> IntroOutcome {
        let dos_bottom_bar =
            assets.mode == AssetMode::DosOnly && assets.presentation.load_pic.is_some();
        self.handle_click_with_layout(x, y, dos_bottom_bar)
    }

    fn handle_click_with_layout(
        &mut self,
        x: i16,
        y: i16,
        dos_bottom_bar: bool,
    ) -> IntroOutcome {
        if self.is_diorama() {
            self.exit_diorama_to_title();
            return IntroOutcome::None;
        }
        if !(0..FB_WIDTH as i16).contains(&x) || !(0..FB_HEIGHT as i16).contains(&y) {
            return IntroOutcome::None;
        }
        if let IntroPhase::TitleMenu { ref mut idle_ticks } = self.phase {
            *idle_ticks = 0;
        }
        if dos_bottom_bar {
            if (0..=92).contains(&x) && (185..=199).contains(&y) {
                IntroOutcome::StartTutorial
            } else if (114..=206).contains(&x) && (185..=199).contains(&y) {
                IntroOutcome::StartConquest
            } else if (227..=319).contains(&x) && (185..=199).contains(&y) {
                IntroOutcome::StartCustom
            } else {
                IntroOutcome::None
            }
        } else if x >= 231 && (156..=169).contains(&y) {
            IntroOutcome::StartTutorial
        } else if x >= 231 && (170..=183).contains(&y) {
            IntroOutcome::StartConquest
        } else if x >= 241 && y >= 184 {
            IntroOutcome::StartCustom
        } else {
            IntroOutcome::None
        }
    }

    /// Handles title screen keyboard shortcuts in top-to-bottom button order:
    /// `'1'` -> Tutorial, `'2'` -> Conquest, `'3'` -> Custom.
    /// Any keypress during the diorama returns to the title menu.
    pub fn handle_key(&mut self, ch: char) -> IntroOutcome {
        if self.is_diorama() {
            self.exit_diorama_to_title();
            return IntroOutcome::None;
        }
        if let IntroPhase::TitleMenu { ref mut idle_ticks } = self.phase {
            *idle_ticks = 0;
        }
        match ch {
            '1' => IntroOutcome::StartTutorial,
            '2' => IntroOutcome::StartConquest,
            '3' => IntroOutcome::StartCustom,
            _ => IntroOutcome::None,
        }
    }

    /// Advances the title idle timer or diorama simulation by one 50 Hz PAL VBI tick.
    pub fn tick(&mut self, assets: &AssetPack) {
        match &mut self.phase {
            IntroPhase::TitleMenu { idle_ticks } => {
                if assets.presentation.intro.is_some() {
                    *idle_ticks = idle_ticks.saturating_add(1);
                    if *idle_ticks >= TITLE_IDLE_TICKS {
                        self.enter_diorama();
                    }
                }
            }
            IntroPhase::Diorama(_) => {
                let Some(intro) = assets.presentation.intro.as_ref() else {
                    self.exit_diorama_to_title();
                    return;
                };
                self.tick_diorama(intro);
            }
        }
    }

    fn tick_diorama(&mut self, intro: &IntroBinaryData) {
        let mut next_stage: Option<DioramaStage> = None;
        let mut finish_diorama = false;

        if let IntroPhase::Diorama(stage) = &mut self.phase {
            match stage.as_mut() {
                DioramaStage::IslandDrop { y, vel, bounce_div } => {
                    *bounce_div = bounce_div.saturating_add(1);
                    if *bounce_div >= BOUNCE_FRAME_DIV {
                        *bounce_div = 0;
                        if step_bounce(y, vel) {
                            let mut by = [0i16; 18];
                            let mut bvel = [0i16; 18];
                            for i in 0..18 {
                                by[i] = (self.next_rand() % 13) as i16 + 232;
                                bvel[i] = (self.next_rand() % 9) as i16;
                            }
                            next_stage = Some(DioramaStage::BannerDrop {
                                y: by,
                                vel: bvel,
                                hold_ticks: 0,
                                bounce_div: 0,
                            });
                        }
                    }
                }
                DioramaStage::BannerDrop {
                    y,
                    vel,
                    hold_ticks,
                    bounce_div,
                } => {
                    let settled = if *hold_ticks > 0 {
                        true
                    } else {
                        *bounce_div = bounce_div.saturating_add(1);
                        if *bounce_div >= BOUNCE_FRAME_DIV {
                            *bounce_div = 0;
                            step_bounce(y, vel)
                        } else {
                            false
                        }
                    };
                    if settled {
                        *hold_ticks = hold_ticks.saturating_add(1);
                        if *hold_ticks >= BANNER_HOLD_TICKS {
                            let ey = [0xa0i16; 18];
                            let mut evel = [0i16; 18];
                            for v in &mut evel {
                                *v = (self.next_rand() & 7) as i16;
                            }
                            next_stage = Some(DioramaStage::BannerExit {
                                y: ey,
                                vel: evel,
                                bounce_div: 0,
                            });
                        }
                    }
                }
                DioramaStage::BannerExit { y, vel, bounce_div } => {
                    *bounce_div = bounce_div.saturating_add(1);
                    if *bounce_div >= BOUNCE_FRAME_DIV {
                        *bounce_div = 0;
                        if step_bounce(y, vel) {
                            next_stage = Some(init_scripted_battle(intro));
                        }
                    }
                }
                DioramaStage::ScriptedBattle {
                    actors,
                    draws,
                    overlays,
                    global_counter,
                    good_portrait_step,
                    evil_portrait_step,
                    good_portrait_done,
                    evil_portrait_done,
                    anim_parity,
                    credits_scroll,
                    frame_div,
                } => {
                    *frame_div = frame_div.saturating_add(1);
                    if *frame_div >= VM_FRAME_DIV {
                        *frame_div = 0;
                        *anim_parity ^= 1;
                        *credits_scroll = credits_scroll.saturating_add(1);
                        let all_halted = step_intro_vm(
                            intro,
                            actors,
                            draws,
                            overlays,
                            global_counter,
                            good_portrait_step,
                            evil_portrait_step,
                            good_portrait_done,
                            evil_portrait_done,
                            *anim_parity,
                            &mut self.prng_state,
                        );
                        let credits_end = intro.credits.len() as i32 * CREDITS_LINE_STEP + 220;
                        if all_halted && *credits_scroll > credits_end {
                            finish_diorama = true;
                        }
                    }
                }
            }
        }

        if finish_diorama {
            self.exit_diorama_to_title();
        } else if let Some(new_stage) = next_stage {
            self.phase = IntroPhase::Diorama(Box::new(new_stage));
        }
    }

    pub fn render(&self, fb: &mut Framebuffer, assets: &AssetPack, mouse_pos: Option<(i16, i16)>) {
        match &self.phase {
            IntroPhase::TitleMenu { .. } => self.render_title(fb, assets, mouse_pos),
            IntroPhase::Diorama(stage) => self.render_diorama(fb, assets, stage, mouse_pos),
        }
    }

    fn render_title(&self, fb: &mut Framebuffer, assets: &AssetPack, mouse_pos: Option<(i16, i16)>) {
        fb.palette = assets
            .presentation
            .load_palette
            .clone()
            .unwrap_or_else(|| assets.gameplay_palette.clone());

        if let Some(load_pic) = &assets.presentation.load_pic {
            fb.blit_surface(load_pic, 0, 0);
        } else {
            fb.clear(0);
            let font = active_font(assets);
            fb.draw_rect_outline(8, 8, 304, 184, 4);
            fb.draw_text(&font, 96, 56, "OPENPOPULOUS", Some(10));
            fb.draw_text(&font, 68, 76, "SUPPLY AMIGA/DOS DATA", Some(5));
        }

        // Only draw synthetic fallback buttons when no title image (load.pic / EGALOAD.DAT) is loaded.
        if assets.presentation.load_pic.is_none() {
            let font = active_font(assets);
            let buttons = [
                (231, 156, 85, 13, "TUTORIAL"),
                (231, 170, 85, 13, "CONQUEST"),
                (241, 184, 75, 13, "CUSTOM"),
            ];
            for (x, y, w, h, label) in buttons {
                fb.draw_rect(x, y, w, h, 2);
                fb.draw_rect_outline(x, y, w, h, 5);
                let tx = x + (w - label.len() as i32 * 8) / 2;
                fb.draw_text(&font, tx, y + 3, label, Some(10));
            }
        }

        draw_intro_cursor(fb, assets, mouse_pos);
    }

    fn render_diorama(
        &self,
        fb: &mut Framebuffer,
        assets: &AssetPack,
        stage: &DioramaStage,
        mouse_pos: Option<(i16, i16)>,
    ) {
        fb.palette = assets.gameplay_palette.clone();
        if let Some(demo) = &assets.presentation.demo {
            fb.blit_surface(demo, 0, 0);
        } else {
            fb.clear(14);
        }

        let Some(intro) = assets.presentation.intro.as_ref() else {
            return;
        };
        let Some(world) = assets.worlds.first() else {
            return;
        };

        match stage {
            DioramaStage::IslandDrop { y, .. } => {
                render_island(fb, world, intro, y, &intro.map_object, 0);
            }
            DioramaStage::BannerDrop { y, .. } => {
                let zero_y = [0i16; 100];
                render_island(fb, world, intro, &zero_y, &intro.map_object, 0);
                render_banner(fb, intro, y, false);
            }
            DioramaStage::BannerExit { y, .. } => {
                let zero_y = [0i16; 100];
                render_island(fb, world, intro, &zero_y, &intro.map_object, 0);
                render_banner(fb, intro, y, true);
            }
            DioramaStage::ScriptedBattle {
                draws,
                overlays,
                good_portrait_step,
                evil_portrait_step,
                good_portrait_done,
                evil_portrait_done,
                anim_parity,
                credits_scroll,
                ..
            } => {
                let zero_y = [0i16; 100];
                render_island(fb, world, intro, &zero_y, overlays, *anim_parity);

                for draw in draws {
                    let (sx, sy, spr_id) =
                        intro_actor_projection(intro, *draw, 0, *anim_parity);
                    if let Some(spr) = world.sprites.get(spr_id) {
                        fb.blit_surface_masked(spr, sx, sy);
                    }
                }

                if *good_portrait_done || *good_portrait_step > 0 {
                    let step = if *good_portrait_done {
                        19
                    } else {
                        good_portrait_step.saturating_sub(1)
                    };
                    blit_portrait_dissolve(
                        fb,
                        &intro.god_good,
                        &intro.dither_masks,
                        0,
                        0,
                        step,
                    );
                }
                if *evil_portrait_done || *evil_portrait_step > 0 {
                    let step = if *evil_portrait_done {
                        19
                    } else {
                        evil_portrait_step.saturating_sub(1)
                    };
                    blit_portrait_dissolve(
                        fb,
                        &intro.god_evil,
                        &intro.dither_masks,
                        256,
                        0,
                        step,
                    );
                }

                if *credits_scroll > 0 {
                    let font = active_font(assets);
                    for (idx, line) in intro.credits.iter().enumerate() {
                        let ly = FB_HEIGHT as i32 - *credits_scroll + idx as i32 * CREDITS_LINE_STEP;
                        if (-8..FB_HEIGHT as i32).contains(&ly) {
                            let lx = (FB_WIDTH as i32 - line.len() as i32 * 8) / 2;
                            fb.draw_text(&font, lx + 1, ly + 1, line, Some(0));
                            fb.draw_text(&font, lx, ly, line, Some(5));
                        }
                    }
                }
            }
        }

        draw_intro_cursor(fb, assets, mouse_pos);
    }
}

/// Applies one frame of discrete gravity (`+1 px/frame²`) and 50% bounce damping (`v = -(v/2)`).
/// Returns `true` only when every piece has settled at rest (`y[i] == 0 && vel[i] == 0`).
pub(crate) fn step_bounce(y: &mut [i16], vel: &mut [i16]) -> bool {
    let mut active = false;
    for (yi, vi) in y.iter_mut().zip(vel.iter_mut()) {
        *vi = vi.saturating_add(1);
        *yi = yi.saturating_sub(*vi);
        if *yi < 0 {
            *yi = 0;
            *vi = -(*vi / 2);
        }
        if *yi != 0 || *vi != 0 {
            active = true;
        }
    }
    !active
}

/// Computes the exact Amiga `0x150b2` intro actor screen coordinates and sprite ID,
/// including `fixed_flag` parity/direction rules.
fn intro_actor_projection(
    intro: &IntroBinaryData,
    draw: ActorDraw,
    bounce_y: i32,
    anim_parity: u8,
) -> (i32, i32, usize) {
    let tile = draw.tile.clamp(0, 99) as usize;
    let row = (tile / 10) as i32;
    let col = (tile % 10) as i32;
    let h0 = intro.map_height[tile] as i32;
    let dest = tile as i32 + draw.move_delta as i32;
    let h1 = if (0..100).contains(&dest) {
        intro.map_height[dest as usize] as i32
    } else {
        h0
    };
    let (dx_step, dy_step, dir_off) = match draw.move_delta {
        -11 => (0, -2, 0),
        -10 => (2, -1, 2),
        -9 => (4, 0, 4),
        1 => (2, 1, 6),
        11 => (0, 2, 8),
        10 => (-2, 1, 10),
        9 => (-4, 0, 12),
        -1 => (-2, -1, 14),
        _ => (0, 0, 8),
    };
    let step = draw.walk_step as i32;
    let sx = (col - row) * 16 + 0x98 + step * dx_step;
    let sy = (row + col) * 8 + 0x1c - bounce_y - h0 + (((h0 - h1) * step) >> 3) + step * dy_step;

    let parity = (anim_parity & 1) as i32;
    let mut sid = draw.sprite_id as i32;
    if draw.fixed_flag == 0 {
        if sid < 0x40 {
            sid += dir_off + parity;
        }
    } else {
        sid += parity;
    }
    (sx, sy, sid.max(0) as usize)
}

fn init_scripted_battle(intro: &IntroBinaryData) -> DioramaStage {
    let mut actors = [ActorRuntime {
        role: 0,
        pc: 0,
        walk_step: 0,
        move_delta: 0,
        tile: 0,
        dir_or_state: 0,
        sprite_base: 0,
    }; 16];
    for (dst, init) in actors.iter_mut().zip(intro.actors.iter()) {
        *dst = ActorRuntime {
            role: init.flags,
            pc: init.pc.max(0) as usize,
            walk_step: init.step,
            move_delta: init.move_delta,
            tile: init.tile,
            dir_or_state: init.dir_or_state,
            sprite_base: init.sprite_base,
        };
    }
    DioramaStage::ScriptedBattle {
        actors,
        draws: Vec::with_capacity(16),
        overlays: intro.map_object,
        global_counter: 0,
        good_portrait_step: 0,
        evil_portrait_step: 0,
        good_portrait_done: false,
        evil_portrait_done: false,
        anim_parity: 0,
        credits_scroll: 0,
        frame_div: 0,
    }
}

fn script_byte(intro: &IntroBinaryData, actor_idx: usize, pc: usize) -> u8 {
    intro
        .scripts
        .get(actor_idx)
        .and_then(|s| s.get(pc))
        .copied()
        .unwrap_or(0xff)
}

#[allow(clippy::too_many_arguments)]
fn step_intro_vm(
    intro: &IntroBinaryData,
    actors: &mut [ActorRuntime; 16],
    draws: &mut Vec<ActorDraw>,
    overlays: &mut [u8; 100],
    global_counter: &mut i32,
    good_portrait_step: &mut u8,
    evil_portrait_step: &mut u8,
    good_portrait_done: &mut bool,
    evil_portrait_done: &mut bool,
    anim_parity: u8,
    prng_state: &mut u32,
) -> bool {
    draws.clear();
    let mut all_halted = true;

    for i in 0..16usize {
        let mut fuel = 16usize;
        loop {
            if fuel == 0 {
                all_halted = false;
                break;
            }
            fuel -= 1;
            let op = script_byte(intro, i, actors[i].pc);
            match op {
                0x00..=0x63 => {
                    all_halted = false;
                    let target = op as i16;
                    if actors[i].tile == target {
                        actors[i].pc += 1;
                        continue;
                    }
                    let row = actors[i].tile / 10;
                    let col = actors[i].tile % 10;
                    let trow = target / 10;
                    let tcol = target % 10;
                    let delta = (tcol - col).signum() + (trow - row).signum() * 10;
                    actors[i].move_delta = delta;
                    draws.push(ActorDraw {
                        tile: actors[i].tile,
                        move_delta: delta,
                        sprite_id: actors[i].role,
                        walk_step: actors[i].walk_step,
                        fixed_flag: actors[i].sprite_base,
                    });
                    actors[i].walk_step = (actors[i].walk_step + 1) & 7;
                    if actors[i].walk_step == 0 {
                        actors[i].tile = (actors[i].tile + delta).clamp(0, 99);
                    }
                    break;
                }
                0x64..=0x81 => {
                    all_halted = false;
                    let idx = (op - 0x64) as usize;
                    if let Some(&tile_id) = intro.actor_build_table.get(idx) {
                        let t = actors[i].tile.clamp(0, 99) as usize;
                        overlays[t] = tile_id;
                    }
                    draws.push(ActorDraw {
                        tile: actors[i].tile,
                        move_delta: actors[i].move_delta,
                        sprite_id: actors[i].role,
                        walk_step: actors[i].walk_step,
                        fixed_flag: 0,
                    });
                    actors[i].pc += 1;
                    break;
                }
                0x82..=0xdc => {
                    all_halted = false;
                    let idx = (op - 0x82) as usize;
                    if let Some(&spr_id) = intro.actor_sprite_table.get(idx) {
                        draws.push(ActorDraw {
                            tile: actors[i].tile,
                            move_delta: actors[i].move_delta,
                            sprite_id: spr_id as i16,
                            walk_step: actors[i].walk_step,
                            fixed_flag: actors[i].sprite_base,
                        });
                    }
                    actors[i].pc += 1;
                    break;
                }
                0xf6 => {
                    all_halted = false;
                    *global_counter = global_counter.wrapping_add(1);
                    let spr = ((*global_counter & 3) + 0x79) as i16;
                    draws.push(ActorDraw {
                        tile: actors[i].tile,
                        move_delta: actors[i].move_delta,
                        sprite_id: spr,
                        walk_step: actors[i].walk_step,
                        fixed_flag: 0,
                    });
                    break;
                }
                0xf7 => {
                    all_halted = false;
                    for (k, actor) in actors.iter_mut().enumerate() {
                        if script_byte(intro, k, actor.pc) != 0xff {
                            actor.pc += 1;
                        }
                    }
                    break;
                }
                0xf9 => {
                    all_halted = false;
                    if actors[i].role == 0x20 {
                        *global_counter = global_counter.wrapping_add(1);
                        if *global_counter == 0xf0 {
                            for actor in actors.iter_mut() {
                                actor.pc += 1;
                            }
                        }
                        actors[i].walk_step += actors[i].dir_or_state;
                        if actors[i].walk_step < 0 || actors[i].walk_step >= 8 {
                            actors[i].dir_or_state = -actors[i].dir_or_state;
                            actors[i].walk_step += actors[i].dir_or_state;
                        }
                        let spr = ((*global_counter & 3) + 0x8a) as i16;
                        draws.push(ActorDraw {
                            tile: actors[i].tile,
                            move_delta: actors[i].move_delta,
                            sprite_id: spr,
                            walk_step: actors[i].walk_step,
                            fixed_flag: actors[i].sprite_base,
                        });
                    }
                    break;
                }
                0xfa => {
                    all_halted = false;
                    if actors[i].dir_or_state == -1 {
                        draws.push(ActorDraw {
                            tile: actors[i].tile,
                            move_delta: actors[i].move_delta,
                            sprite_id: actors[i].role,
                            walk_step: actors[i].walk_step,
                            fixed_flag: actors[i].sprite_base,
                        });
                    } else {
                        actors[i].dir_or_state = (actors[i].dir_or_state + 1) & 3;
                        draws.push(ActorDraw {
                            tile: actors[i].tile,
                            move_delta: actors[i].move_delta,
                            sprite_id: actors[i].role + actors[i].dir_or_state,
                            walk_step: actors[i].walk_step,
                            fixed_flag: 0,
                        });
                    }
                    break;
                }
                0xfb => {
                    all_halted = false;
                    *prng_state = prng_state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    let r = ((*prng_state >> 16) & 0x7fff) as u16;
                    let idx = if r > 30_000 {
                        0x0e + if i >= 7 { 4 } else { 0 }
                    } else {
                        (anim_parity & 1) as usize + 0x1b + if i >= 7 { 2 } else { 0 }
                    };
                    if let Some(&spr_id) = intro.actor_sprite_table.get(idx) {
                        draws.push(ActorDraw {
                            tile: actors[i].tile,
                            move_delta: actors[i].move_delta,
                            sprite_id: spr_id as i16,
                            walk_step: actors[i].walk_step,
                            fixed_flag: 0,
                        });
                    }
                    break;
                }
                0xfc => {
                    all_halted = false;
                    if *evil_portrait_step >= 20 {
                        actors[i].pc += 1;
                    }
                    break;
                }
                0xfd => {
                    all_halted = false;
                    let cur = *evil_portrait_step;
                    *evil_portrait_step = evil_portrait_step.saturating_add(1);
                    if cur >= 19 {
                        *evil_portrait_done = true;
                        actors[i].pc += 1;
                    }
                    break;
                }
                0xfe => {
                    all_halted = false;
                    let cur = *good_portrait_step;
                    *good_portrait_step = good_portrait_step.saturating_add(1);
                    if cur >= 19 {
                        *good_portrait_done = true;
                        actors[i].pc += 1;
                    }
                    break;
                }
                0xff => {
                    break;
                }
                _ => {
                    actors[i].pc += 1;
                    break;
                }
            }
        }
    }

    all_halted
}

fn render_island(
    fb: &mut Framebuffer,
    world: &pop_assets::pack::WorldAssets,
    intro: &IntroBinaryData,
    y_off: &[i16; 100],
    overlays: &[u8; 100],
    anim_parity: u8,
) {
    for r in 0..10usize {
        for c in 0..10usize {
            let idx = r * 10 + c;
            let raw_t = intro.map_terrain[idx];
            let tid = if raw_t == 0x00 && anim_parity == 0 {
                0x10
            } else {
                raw_t as usize
            };
            let h = intro.map_height[idx] as i32;
            let sx = (c as i32 - r as i32) * 16 + 0x90;
            let sy = (r as i32 + c as i32) * 8 - h + 0x20 - y_off[idx] as i32;
            if let Some(tile) = world.tiles.get(tid) {
                fb.blit_surface_masked(tile, sx, sy);
            }
            let ov = overlays[idx];
            if ov != 0 {
                if let Some(ov_tile) = world.tiles.get(ov as usize) {
                    fb.blit_surface_masked(ov_tile, sx, sy - 8);
                }
            }
        }
    }
}

/// Renders the 10-piece stone tablet (`banner_sprites[5, 6x8, 7]`) and 8 golden `POPULOUS`
/// letters (`letter_indices`, sharing `y[0..8]`).
/// When `exit_up` is `false`, pieces drop from above onto `sy = 168` (`0xa8 - y[i]`).
/// When `exit_up` is `true`, pieces bounce upward from `sy ≈ 168` to `sy = 8` (`y[i] + 8`).
fn render_banner(fb: &mut Framebuffer, intro: &IntroBinaryData, y: &[i16; 18], exit_up: bool) {
    for (i, &yi) in y.iter().enumerate().take(10) {
        let spr_idx = if i == 0 {
            5
        } else if i == 9 {
            7
        } else {
            6
        };
        let sx = 0x50 + i as i32 * 16;
        let sy = if exit_up {
            yi as i32 + 8
        } else {
            0xa8 - yi as i32
        };
        if let Some(spr) = intro.banner_sprites.get(spr_idx) {
            fb.blit_surface_masked(spr, sx, sy);
        }
    }
    for (j, &letter_idx) in intro.letter_indices.iter().enumerate() {
        let sx = 0x60 + j as i32 * 16;
        let sy = if exit_up {
            y[j] as i32 + 8
        } else {
            0xa8 - y[j] as i32
        };
        if let Some(spr) = intro.banner_sprites.get(letter_idx as usize) {
            fb.blit_surface_masked(spr, sx, sy);
        }
    }
}

/// Dissolves a `64x64` God portrait into `fb` at `(dst_x, dst_y)` using Amiga's rotating
/// 3-word ordered dither masks (`dst = (dst & mask) | (src & ~mask)`), zero-clamping indices `>= 18`.
pub fn blit_portrait_dissolve(
    fb: &mut Framebuffer,
    portrait: &Surface,
    dither_masks: &[u16; 22],
    dst_x: i32,
    dst_y: i32,
    step: u8,
) {
    let rows = portrait.h.min(64) as usize;
    let chunks = (portrait.w.min(64) / 16) as usize;
    for row in 0..rows {
        for chunk in 0..chunks {
            let c = row * 4 + chunk;
            let mask_idx = step as usize + ((c + 1) % 3);
            let mask = if mask_idx >= 18 {
                0x0000
            } else {
                dither_masks[mask_idx]
            };
            let base_x = chunk * 16;
            for bit in 0..16usize {
                if ((mask >> (15 - bit)) & 1) == 0 {
                    let px = portrait.get((base_x + bit) as u16, row as u16);
                    if px != TRANSPARENT {
                        fb.set_pixel(dst_x + (base_x + bit) as i32, dst_y + row as i32, px);
                    }
                }
            }
        }
    }
}

fn active_font(assets: &AssetPack) -> Vec<Surface> {
    if assets.font.is_empty() {
        clean_room_fallback_font()
    } else {
        assets.font.clone()
    }
}

fn brightest_neutral_palette_index(palette: &Palette) -> u8 {
    let mut best_neutral: Option<(u32, u8)> = None;
    let mut best_any: Option<(u32, u32, u8)> = None;
    for idx in 0u8..=254 {
        let rgba = palette.0[idx as usize];
        let r = (rgba >> 24) & 0xff;
        let g = (rgba >> 16) & 0xff;
        let b = (rgba >> 8) & 0xff;
        let lum = r * 77 + g * 150 + b * 29;
        if lum == 0 {
            continue;
        }
        let spread = r.max(g).max(b) - r.min(g).min(b);
        if spread <= 24 && best_neutral.is_none_or(|(best_lum, _)| lum > best_lum) {
            best_neutral = Some((lum, idx));
        }
        if best_any.is_none_or(|(best_lum, best_spread, _)| {
            lum > best_lum || (lum == best_lum && spread < best_spread)
        }) {
            best_any = Some((lum, spread, idx));
        }
    }
    best_neutral
        .map(|(_, idx)| idx)
        .or_else(|| best_any.map(|(_, _, idx)| idx))
        .unwrap_or(15)
}

fn draw_intro_cursor(fb: &mut Framebuffer, assets: &AssetPack, mouse_pos: Option<(i16, i16)>) {
    let Some((mx, my)) = mouse_pos else {
        return;
    };
    if let Some(spr) = assets
        .worlds
        .first()
        .and_then(|w| w.sprites.get(0x81))
        .filter(|s| s.has_opaque_pixel())
    {
        fb.blit_surface_masked(spr, mx as i32, my as i32);
    } else {
        let color = brightest_neutral_palette_index(&fb.palette);
        for d in 0..7i32 {
            fb.set_pixel(mx as i32 + d, my as i32 + d, color);
            fb.set_pixel(mx as i32, my as i32 + d, color);
            if d < 5 {
                fb.set_pixel(mx as i32 + d, my as i32, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pop_assets::amiga::{HubbardSongData, IntroActorInit, IntroBinaryData};
    use pop_assets::dos::KeyBindings;
    use pop_assets::pack::{
        AssetDiagnostics, AudioAssets, PresentationAssets, WorldAssets, WorldVisualSource,
    };
    use pop_sim::types::WorldParams;

    fn synthetic_intro_assets() -> AssetPack {
        let mut dither_masks = [0u16; 22];
        for (i, m) in dither_masks.iter_mut().take(18).enumerate() {
            *m = 0xffffu16 >> (i.min(15));
        }
        let intro = IntroBinaryData {
            map_terrain: [0x0f; 100],
            map_object: [0; 100],
            map_height: [1; 100],
            actors: (0..16)
                .map(|i| IntroActorInit {
                    flags: 0x00,
                    pc: 0,
                    step: 0,
                    move_delta: 1,
                    tile: (i * 5 % 100) as i16,
                    dir_or_state: 1,
                    sprite_base: 0,
                })
                .collect(),
            actor_sprite_table: vec![0x46; 73],
            actor_build_table: vec![0x21; 30],
            letter_indices: [0, 1, 0, 2, 3, 1, 2, 4],
            banner_sprites: (0..8)
                .map(|i| Surface::solid(16, 32, (i + 1) as u8))
                .collect(),
            god_good: Surface::solid(64, 64, 15),
            god_evil: Surface::solid(64, 64, 8),
            dither_masks,
            scripts: vec![vec![0xfe, 0xff]; 16],
            credits: vec!["OPENPOPULOUS".into(), "CREDITS LINE".into()],
            hubbard: HubbardSongData {
                speed: 9,
                semitone_table: [4096; 49],
                synth_buf_offsets: [0; 3],
                instruments: Vec::new(),
                vibrato_table: Vec::new(),
                orders: Default::default(),
                patterns: Vec::new(),
            },
        };
        AssetPack {
            mode: AssetMode::AmigaOnly,
            worlds: vec![WorldAssets {
                params: WorldParams::default(),
                tiles: (0..67).map(|_| Surface::solid(32, 24, 12)).collect(),
                tiles_source: WorldVisualSource::Amiga,
                sprites: (0..147).map(|_| Surface::solid(16, 16, 5)).collect(),
                cliff_skirt_sw: None,
                cliff_skirt_se: None,
                monsters: Vec::new(),
            }],
            gameplay_palette: Palette::amiga_gameplay(),
            icons: Vec::new(),
            font: Vec::new(),
            font_is_fallback: true,
            levels_original: Vec::new(),
            levels_promised: Vec::new(),
            keys: KeyBindings::default(),
            keys_from_file: false,
            audio: AudioAssets::default(),
            presentation: PresentationAssets {
                load_pic: Some(Surface::solid(320, 200, 1)),
                load_palette: Some(Palette::amiga_gameplay()),
                demo: Some(Surface::solid(320, 200, 14)),
                intro: Some(intro),
                ..PresentationAssets::default()
            },
            diagnostics: AssetDiagnostics::default(),
        }
    }

    #[test]
    fn title_menu_hitboxes_match_spec() {
        let mut ctrl = IntroController::new();
        assert_eq!(ctrl.handle_click(260, 162), IntroOutcome::StartTutorial);
        assert_eq!(ctrl.handle_click(231, 156), IntroOutcome::StartTutorial);
        assert_eq!(ctrl.handle_click(230, 162), IntroOutcome::None);
        assert_eq!(ctrl.handle_click(260, 176), IntroOutcome::StartConquest);
        assert_eq!(ctrl.handle_click(231, 170), IntroOutcome::StartConquest);
        assert_eq!(ctrl.handle_click(231, 183), IntroOutcome::StartConquest);
        assert_eq!(ctrl.handle_click(260, 190), IntroOutcome::StartCustom);
        assert_eq!(ctrl.handle_click(241, 184), IntroOutcome::StartCustom);
        assert_eq!(ctrl.handle_click(240, 184), IntroOutcome::None);

        assert_eq!(ctrl.handle_key('1'), IntroOutcome::StartTutorial);
        assert_eq!(ctrl.handle_key('2'), IntroOutcome::StartConquest);
        assert_eq!(ctrl.handle_key('3'), IntroOutcome::StartCustom);
        assert_eq!(ctrl.handle_key('x'), IntroOutcome::None);
    }

    #[test]
    fn diorama_auto_enters_steps_and_dissolves_portraits() {
        let assets = synthetic_intro_assets();
        let mut ctrl = IntroController::new();
        for _ in 0..TITLE_IDLE_TICKS {
            ctrl.tick(&assets);
        }
        assert!(ctrl.is_diorama());
        assert_eq!(
            ctrl.take_music_event(),
            Some(IntroMusicEvent::PlayTitleMusic)
        );

        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());
        ctrl.render(&mut fb, &assets, None);
        for _ in 0..600 {
            ctrl.tick(&assets);
        }
        ctrl.render(&mut fb, &assets, None);

        // Portrait dissolve at step >= 18 fully copies src because dither indices >= 18 clamp to 0.
        let mut dither = [0xffffu16; 22];
        dither[18..].fill(0x0000);
        let mut dfb = Framebuffer::new(Palette::amiga_gameplay());
        dfb.clear(2);
        let portrait = Surface::solid(64, 64, 15);
        blit_portrait_dissolve(&mut dfb, &portrait, &dither, 0, 0, 19);
        assert_eq!(dfb.get_pixel(0, 0), Some(15));
        assert_eq!(dfb.get_pixel(63, 63), Some(15));

        // Step 0 with all-1 mask leaves destination untouched.
        dfb.clear(2);
        blit_portrait_dissolve(&mut dfb, &portrait, &dither, 0, 0, 0);
        assert_eq!(dfb.get_pixel(0, 0), Some(2));

        // Clicking during diorama aborts back to title menu and stops title music.
        assert_eq!(ctrl.handle_click(10, 10), IntroOutcome::None);
        assert!(!ctrl.is_diorama());
        assert_eq!(
            ctrl.take_music_event(),
            Some(IntroMusicEvent::StopTitleMusic)
        );
    }

    #[test]
    fn banner_exit_bounces_up_from_168_to_8_and_fixed_flag_rules() {
        let mut assets = synthetic_intro_assets();
        let intro = assets.presentation.intro.as_mut().unwrap();
        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());

        // Exit start: y = 160 -> sy = 168 (tablet sprite 5 is color 6).
        let y_start = [160i16; 18];
        fb.clear(0);
        render_banner(&mut fb, intro, &y_start, true);
        assert_eq!(fb.get_pixel(0x50, 168), Some(6));
        assert_eq!(fb.get_pixel(0x50, 8), Some(0));

        // Exit end: y = 0 -> sy = 8.
        let y_end = [0i16; 18];
        fb.clear(0);
        render_banner(&mut fb, intro, &y_end, true);
        assert_eq!(fb.get_pixel(0x50, 8), Some(6));
        assert_eq!(fb.get_pixel(0x50, 168), Some(0));

        // Actor projection 0x150b2 fixed_flag rules:
        // fixed_flag == 0 & sprite_id < 0x40 adds dir_off (6 for E) + anim_parity (1).
        let d0 = intro_actor_projection(
            intro,
            ActorDraw {
                tile: 11,
                move_delta: 1,
                sprite_id: 0x00,
                walk_step: 2,
                fixed_flag: 0,
            },
            0,
            1,
        );
        assert_eq!(d0.2, 7);
        // fixed_flag == 0 & sprite_id >= 0x40 skips both dir_off and anim_parity.
        let d1 = intro_actor_projection(
            intro,
            ActorDraw {
                tile: 11,
                move_delta: 1,
                sprite_id: 0x46,
                walk_step: 2,
                fixed_flag: 0,
            },
            0,
            1,
        );
        assert_eq!(d1.2, 0x46);
        // fixed_flag != 0 skips dir_off and always adds anim_parity.
        let d2 = intro_actor_projection(
            intro,
            ActorDraw {
                tile: 11,
                move_delta: 1,
                sprite_id: 0x46,
                walk_step: 2,
                fixed_flag: 1,
            },
            0,
            1,
        );
        assert_eq!(d2.2, 0x47);
    }

    #[test]
    fn vm_opcodes_handle_walk_build_sprite_sync_and_portrait_dissolve() {
        let mut assets = synthetic_intro_assets();
        let intro = assets.presentation.intro.as_mut().unwrap();
        // Actor 0 walks to tile 1, builds (0x64), draws sprite (0x82), resumes (0xf7), dissolves Evil (0xfd), halts.
        intro.actors[0].tile = 0;
        intro.scripts[0] = vec![0x01, 0x64, 0x82, 0xf7, 0xfd, 0xff];
        // Actor 1 waits on 0xfc until evil_portrait_step >= 20.
        intro.scripts[1] = vec![0xfc, 0xff];
        // Actor 2 uses 0xfa idle cycle; Actor 3 uses 0xfb clash; Actor 4 uses 0xf6 global anim.
        intro.actors[2].dir_or_state = 0;
        intro.scripts[2] = vec![0xfa, 0xff];
        intro.scripts[3] = vec![0xfb, 0xff];
        intro.scripts[4] = vec![0xf6, 0xff];
        for s in intro.scripts.iter_mut().skip(5) {
            *s = vec![0xff];
        }

        let mut stage = init_scripted_battle(intro);
        let mut prng = 42u32;
        if let DioramaStage::ScriptedBattle {
            ref mut actors,
            ref mut draws,
            ref mut overlays,
            ref mut global_counter,
            ref mut good_portrait_step,
            ref mut evil_portrait_step,
            ref mut good_portrait_done,
            ref mut evil_portrait_done,
            ..
        } = stage
        {
            for step_i in 0..40 {
                let _ = step_intro_vm(
                    intro,
                    actors,
                    draws,
                    overlays,
                    global_counter,
                    good_portrait_step,
                    evil_portrait_step,
                    good_portrait_done,
                    evil_portrait_done,
                    (step_i & 1) as u8,
                    &mut prng,
                );
            }
            assert_eq!(overlays[1], 0x21);
            assert!(*evil_portrait_done);
            assert!(actors[1].pc >= 1);
        }
    }

    #[test]
    fn dos_only_title_omits_overlay_uses_bottom_hitboxes_and_neutral_cursor() {
        let mut assets = synthetic_intro_assets();
        assets.mode = AssetMode::DosOnly;
        assets.presentation.intro = None;
        assets.presentation.demo = None;
        assets.presentation.load_pic = Some(Surface::solid(320, 200, 0));
        // Put purple at index 5 and white at index 14 to verify dynamic neutral cursor selection.
        let mut pal = Palette::default();
        pal.0[5] = Palette::rgba(160, 0, 160);
        pal.0[14] = Palette::rgba(255, 255, 255);
        assets.presentation.load_palette = Some(pal);
        assets.worlds[0].sprites[0x81] = Surface::transparent(16, 16);

        let mut ctrl = IntroController::new();
        for _ in 0..(TITLE_IDLE_TICKS + 10) {
            ctrl.tick(&assets);
        }
        assert!(!ctrl.is_diorama());

        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());
        ctrl.render(&mut fb, &assets, Some((160, 100)));
        // Baked EGALOAD.DAT is present: NO synthetic overlay buttons may be drawn.
        assert_eq!(fb.get_pixel(231, 156), Some(0));
        assert_eq!(fb.get_pixel(241, 184), Some(0));
        // Fallback arrow picks bright neutral index 14 rather than purple index 5.
        assert_eq!(fb.get_pixel(160, 100), Some(14));

        // DOS bottom-bar hitboxes match baked F1/F2/F3 buttons.
        assert_eq!(
            ctrl.handle_click_for_assets(0, 185, &assets),
            IntroOutcome::StartTutorial
        );
        assert_eq!(
            ctrl.handle_click_for_assets(92, 199, &assets),
            IntroOutcome::StartTutorial
        );
        assert_eq!(ctrl.handle_click_for_assets(100, 190, &assets), IntroOutcome::None);
        assert_eq!(
            ctrl.handle_click_for_assets(114, 185, &assets),
            IntroOutcome::StartConquest
        );
        assert_eq!(
            ctrl.handle_click_for_assets(206, 199, &assets),
            IntroOutcome::StartConquest
        );
        assert_eq!(ctrl.handle_click_for_assets(215, 190, &assets), IntroOutcome::None);
        assert_eq!(
            ctrl.handle_click_for_assets(227, 185, &assets),
            IntroOutcome::StartCustom
        );
        assert_eq!(
            ctrl.handle_click_for_assets(319, 199, &assets),
            IntroOutcome::StartCustom
        );
        // Old Amiga bottom-right coordinates do not trigger in DOS-only mode with EGALOAD.DAT.
        assert_eq!(ctrl.handle_click_for_assets(260, 162, &assets), IntroOutcome::None);

        // Amiga load.pic with intro == None still omits overlays and retains Amiga hitboxes.
        assets.mode = AssetMode::AmigaOnly;
        fb.clear(0);
        ctrl.render(&mut fb, &assets, None);
        assert_eq!(fb.get_pixel(231, 156), Some(0));
        assert_eq!(
            ctrl.handle_click_for_assets(260, 162, &assets),
            IntroOutcome::StartTutorial
        );
        assert_eq!(ctrl.handle_click_for_assets(40, 190, &assets), IntroOutcome::None);

        // Missing load_pic DOES render synthetic fallback buttons and keeps Amiga hitboxes.
        assets.mode = AssetMode::DosOnly;
        assets.presentation.load_pic = None;
        ctrl.render(&mut fb, &assets, None);
        assert_eq!(fb.get_pixel(231, 156), Some(5));
        assert_eq!(
            ctrl.handle_click_for_assets(260, 162, &assets),
            IntroOutcome::StartTutorial
        );
    }

    #[test]
    fn local_adf_intro_diorama_runs_cleanly_if_present() {
        let adf = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
            "../../../Populous-Populous-The-Promised-Lands_Amiga_EN/Populous & Populous - The Promised Lands.adf",
        );
        if !adf.exists() {
            return;
        }
        let assets = AssetPack::load(&pop_assets::pack::AssetLoadConfig {
            amiga_paths: vec![adf],
            dos_path: None,
            tile_pref: pop_assets::pack::TilePref::Amiga,
        })
        .expect("load local ADF");
        let mut ctrl = IntroController::new();
        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());
        ctrl.render(&mut fb, &assets, Some((260, 162)));
        assert!(fb.pixels.iter().any(|&p| p != 0));
        ctrl.enter_diorama();
        for _ in 0..800 {
            ctrl.tick(&assets);
        }
        ctrl.render(&mut fb, &assets, None);
        assert!(fb.pixels.iter().any(|&p| p != 0));
    }

    #[test]
    fn step_bounce_waits_past_apex_and_banner_drop_holds_cleanly() {
        // Rebounding piece reaches apex (y = 1, vel = 0) mid-air and must NOT report settled yet;
        // it continues falling, hits the floor, rebounds once, and settles only at (y = 0, vel = 0).
        let mut y = [0i16];
        let mut vel = [-2i16];
        assert!(!step_bounce(&mut y, &mut vel));
        assert_eq!((y[0], vel[0]), (1, -1));
        assert!(!step_bounce(&mut y, &mut vel));
        assert_eq!((y[0], vel[0]), (1, 0));
        assert!(!step_bounce(&mut y, &mut vel));
        assert_eq!((y[0], vel[0]), (0, 1));
        assert!(!step_bounce(&mut y, &mut vel));
        assert_eq!((y[0], vel[0]), (0, -1));
        assert!(step_bounce(&mut y, &mut vel));
        assert_eq!((y[0], vel[0]), (0, 0));

        // IslandDrop divides bounce physics by BOUNCE_FRAME_DIV so bounces run at authentic Amiga speed.
        let assets = synthetic_intro_assets();
        let intro = assets.presentation.intro.as_ref().unwrap();
        let mut island_ctrl = IntroController {
            phase: IntroPhase::Diorama(Box::new(DioramaStage::IslandDrop {
                y: [10; 100],
                vel: [0; 100],
                bounce_div: 0,
            })),
            pending_music: None,
            prng_state: 1,
        };
        for _ in 0..(BOUNCE_FRAME_DIV - 1) {
            island_ctrl.tick_diorama(intro);
            if let IntroPhase::Diorama(stage) = &island_ctrl.phase {
                if let DioramaStage::IslandDrop { y, .. } = stage.as_ref() {
                    assert_eq!(y[0], 10);
                }
            }
        }
        island_ctrl.tick_diorama(intro);
        if let IntroPhase::Diorama(stage) = &island_ctrl.phase {
            if let DioramaStage::IslandDrop { y, vel, .. } = stage.as_ref() {
                assert_eq!((y[0], vel[0]), (9, 1));
            }
        }

        // BannerDrop holds cleanly for exactly BANNER_HOLD_TICKS without re-stepping bounce.
        let mut ctrl = IntroController {
            phase: IntroPhase::Diorama(Box::new(DioramaStage::BannerDrop {
                y: [0; 18],
                vel: [0; 18],
                hold_ticks: 0,
                bounce_div: BOUNCE_FRAME_DIV - 1,
            })),
            pending_music: None,
            prng_state: 1,
        };
        for expected_hold in 1..BANNER_HOLD_TICKS {
            ctrl.tick_diorama(intro);
            match &ctrl.phase {
                IntroPhase::Diorama(stage) => match stage.as_ref() {
                    DioramaStage::BannerDrop {
                        y, vel, hold_ticks, ..
                    } => {
                        assert_eq!(*hold_ticks, expected_hold);
                        assert_eq!(*y, [0; 18]);
                        assert_eq!(*vel, [0; 18]);
                    }
                    other => panic!("expected BannerDrop during hold, got {other:?}"),
                },
                _ => panic!("expected Diorama during hold"),
            }
        }
        // Final hold tick transitions to BannerExit starting at y = 160.
        ctrl.tick_diorama(intro);
        match &ctrl.phase {
            IntroPhase::Diorama(stage) => match stage.as_ref() {
                DioramaStage::BannerExit { y, .. } => assert_eq!(*y, [0xa0; 18]),
                other => panic!("expected BannerExit after hold, got {other:?}"),
            },
            _ => panic!("expected Diorama"),
        }
    }
}
