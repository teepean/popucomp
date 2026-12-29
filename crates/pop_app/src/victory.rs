use pop_assets::planar::{clean_room_fallback_font, Surface};
use pop_assets::AssetPack;
use pop_sim::progression::deity_rank_name;
use pop_sim::world_names::display_world_name;

use crate::framebuffer::Framebuffer;

const RANK_PHRASES: [&[u8]; 10] = [
    &[9],    // MORTAL
    &[5],    // IMMORTAL
    &[3],    // ETERNAL
    &[7],    // DEVA
    &[1, 8], // GREATER BEING
    &[2],    // DEITY
    &[1, 2], // GREATER DEITY
    &[9, 6], // MORTAL GOD
    &[1, 6], // GREATER GOD
    &[3, 6], // ETERNAL GOD
];

const FINAL_CONQUEST_PHRASE: [u8; 5] = [0, 1, 3, 5, 6];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VictoryOutcome {
    None,
    Continue,
}

/// Returns the `gwords` spoken note-ID sequence matching Amiga tables `0x30e12` / `0x30e1c`.
pub fn victory_speech_sequence(rank_idx: usize, conquered_all: bool) -> Vec<u8> {
    if conquered_all {
        return FINAL_CONQUEST_PHRASE.to_vec();
    }
    let mut seq = Vec::with_capacity(3);
    seq.push(0); // "Well done"
    let clamped = rank_idx.min(RANK_PHRASES.len() - 1);
    seq.extend_from_slice(RANK_PHRASES[clamped]);
    seq
}

/// Pure-Rust controller for the animated Amiga victory sequence (`lord.pic` + `mouths.pic`
/// lip-sync frames `0..4` every 4 ticks + Frame `5` wink on final conquest at step `16`),
/// with static `VGALORD.DAT` fallback in DOS-only mode (`POPULOUS_AMIGA_SPEC.md` §3.4).
pub struct VictoryController {
    pub prev_conquest_id: u16,
    pub next_conquest_id: u16,
    pub conquered_all: bool,
    pub score: i32,
    pub rank_idx: usize,
    pub rank_name: &'static str,
    pub mouth_frame: u8,
    mouth_dir: i8,
    pub mouth_tick_accum: u8,
    pub step: u32,
    pub wink_active: bool,
    speech_pending: bool,
}

impl VictoryController {
    pub fn new(
        prev_conquest_id: u16,
        next_conquest_id: u16,
        conquered_all: bool,
        score: i32,
    ) -> Self {
        let rank_id = if conquered_all {
            2470
        } else {
            next_conquest_id
        };
        let rank_idx = (rank_id as usize / 250).min(9);
        let rank_name = deity_rank_name(rank_id);
        Self {
            prev_conquest_id,
            next_conquest_id,
            conquered_all,
            score,
            rank_idx,
            rank_name,
            mouth_frame: 0,
            mouth_dir: 1,
            mouth_tick_accum: 0,
            step: 0,
            wink_active: false,
            speech_pending: true,
        }
    }

    /// Returns the `gwords` phrase note sequence once so the caller can dispatch
    /// `AudioCommand::SpeakVictory(seq)`.
    pub fn take_speech_sequence(&mut self) -> Option<Vec<u8>> {
        if self.speech_pending {
            self.speech_pending = false;
            Some(victory_speech_sequence(self.rank_idx, self.conquered_all))
        } else {
            None
        }
    }

    /// Advances the victory animation by one 50 Hz virtual VBI tick.
    /// While `speech_playing` is `true`, mouth frame ping-pongs `0->1->2->3->4->3->2->1->0`
    /// every 4 ticks. On final conquest (`conquered_all == true`), triggers Frame `5` wink at step `16`.
    pub fn tick(&mut self, speech_playing: bool) {
        self.step = self.step.saturating_add(1);
        if self.conquered_all && self.step >= 16 {
            self.wink_active = true;
        }
        if speech_playing {
            self.mouth_tick_accum = self.mouth_tick_accum.saturating_add(1);
            if self.mouth_tick_accum >= 4 {
                self.mouth_tick_accum = 0;
                let next = self.mouth_frame as i8 + self.mouth_dir;
                if next >= 4 {
                    self.mouth_frame = 4;
                    self.mouth_dir = -1;
                } else if next <= 0 {
                    self.mouth_frame = 0;
                    self.mouth_dir = 1;
                } else {
                    self.mouth_frame = next as u8;
                }
            }
        } else {
            self.mouth_frame = 0;
            self.mouth_dir = 1;
            self.mouth_tick_accum = 0;
        }
    }

    pub fn handle_click(&self) -> VictoryOutcome {
        VictoryOutcome::Continue
    }

    pub fn handle_key(&self) -> VictoryOutcome {
        VictoryOutcome::Continue
    }

    pub fn render(&self, fb: &mut Framebuffer, assets: &AssetPack) {
        fb.palette = assets
            .presentation
            .lord_palette
            .clone()
            .unwrap_or_else(|| assets.gameplay_palette.clone());

        if let Some(lord) = &assets.presentation.lord {
            fb.blit_surface(lord, 0, 0);
        } else {
            fb.clear(0);
        }

        if assets.presentation.mouths.len() >= 5 {
            let idx = (self.mouth_frame as usize).min(4);
            fb.blit_surface(&assets.presentation.mouths[idx], 144, 135);
        }
        if self.wink_active {
            if let Some(wink) = assets.presentation.mouths.get(5) {
                fb.blit_surface(wink, 128, 75);
            }
        }

        let font = if assets.font.is_empty() {
            clean_room_fallback_font()
        } else {
            assets.font.clone()
        };
        render_victory_banner(fb, &font, self);
    }
}

fn draw_centered_shadowed(fb: &mut Framebuffer, font: &[Surface], y: i32, text: &str, color: u8) {
    let x = (320 - text.len() as i32 * 8) / 2;
    fb.draw_text(font, x + 1, y + 1, text, Some(0));
    fb.draw_text(font, x, y, text, Some(color));
}

fn render_victory_banner(fb: &mut Framebuffer, font: &[Surface], vc: &VictoryController) {
    fb.draw_rect(12, 6, 296, 28, 0);
    fb.draw_rect_outline(12, 6, 296, 28, 11);
    if vc.conquered_all {
        draw_centered_shadowed(fb, font, 11, "WELL DONE YOU HAVE", 13);
        draw_centered_shadowed(fb, font, 21, "CONQUERED EVIL", 13);
    } else {
        let next_name = display_world_name(vc.next_conquest_id);
        let line1 = format!("NEXT: {next_name} (#{})", vc.next_conquest_id / 5);
        let line2 = format!("RANK: {}", vc.rank_name);
        draw_centered_shadowed(fb, font, 11, &line1, 13);
        draw_centered_shadowed(fb, font, 21, &line2, 12);
    }

    fb.draw_rect(28, 169, 264, 27, 0);
    fb.draw_rect_outline(28, 169, 264, 27, 11);
    let score_line = format!("SCORE: {}  -  CLICK/KEY", vc.score);
    draw_centered_shadowed(fb, font, 179, &score_line, 13);
}

#[cfg(test)]
mod tests {
    use super::*;
    use pop_assets::dos::KeyBindings;
    use pop_assets::pack::{AssetDiagnostics, AssetMode, AudioAssets, PresentationAssets};
    use pop_assets::planar::{Palette, Surface};

    fn synthetic_victory_assets(with_mouths: bool) -> AssetPack {
        let mouths = if with_mouths {
            (0..6)
                .map(|i| Surface::solid(48, 35, (i + 1) as u8))
                .collect()
        } else {
            Vec::new()
        };
        AssetPack {
            mode: if with_mouths {
                AssetMode::AmigaOnly
            } else {
                AssetMode::DosOnly
            },
            worlds: Vec::new(),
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
                lord: Some(Surface::solid(320, 200, 0)),
                lord_palette: Some(Palette::amiga_gameplay()),
                mouths,
                ..PresentationAssets::default()
            },
            diagnostics: AssetDiagnostics::default(),
        }
    }

    #[test]
    fn victory_mouth_lip_sync_and_final_wink() {
        let mut vc = VictoryController::new(2465, 0, true, 50_000);
        assert_eq!(vc.take_speech_sequence(), Some(vec![0, 1, 3, 5, 6]));
        assert_eq!(vc.take_speech_sequence(), None);
        assert_eq!(victory_speech_sequence(0, false), vec![0, 9]);
        assert_eq!(victory_speech_sequence(4, false), vec![0, 1, 8]);
        assert_eq!(victory_speech_sequence(9, false), vec![0, 3, 6]);

        let expected_seq = [0u8, 1, 2, 3, 4, 3, 2, 1, 0];
        let mut observed = vec![vc.mouth_frame];
        for tick in 1..=32u32 {
            vc.tick(true);
            if tick == 15 {
                assert!(!vc.wink_active, "wink must not trigger before step 16");
            }
            if tick == 16 {
                assert!(
                    vc.wink_active,
                    "wink must trigger at step 16 on final conquest"
                );
            }
            if tick % 4 == 0 {
                observed.push(vc.mouth_frame);
            }
        }
        assert_eq!(observed, expected_seq);

        let assets = synthetic_victory_assets(true);
        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());
        vc.render(&mut fb, &assets);
        // Mouth blitted at (144, 135) with frame 0 -> color 1.
        assert_eq!(fb.get_pixel(144, 135), Some(1));
        // Wink frame 5 blitted at (128, 75) -> color 6.
        assert_eq!(fb.get_pixel(128, 75), Some(6));

        // Stopping speech closes mouth immediately.
        vc.tick(true);
        vc.tick(true);
        vc.tick(true);
        vc.tick(true);
        assert_eq!(vc.mouth_frame, 1);
        vc.tick(false);
        assert_eq!(vc.mouth_frame, 0);

        // DOS-only fallback without mouths.pic renders cleanly without panicking.
        let dos_assets = synthetic_victory_assets(false);
        let mut dfb = Framebuffer::new(dos_assets.gameplay_palette.clone());
        vc.render(&mut dfb, &dos_assets);
        assert_eq!(vc.handle_click(), VictoryOutcome::Continue);
        assert_eq!(vc.handle_key(), VictoryOutcome::Continue);
    }

    #[test]
    fn non_final_victory_never_winks() {
        let mut vc = VictoryController::new(0, 250, false, 30_000);
        assert_eq!(vc.rank_name, "IMMORTAL");
        assert_eq!(vc.take_speech_sequence(), Some(vec![0, 5]));
        for _ in 0..40 {
            vc.tick(true);
        }
        assert!(!vc.wink_active);
    }

    #[test]
    fn victory_bottom_banner_covers_baked_continue_area() {
        let mut assets = synthetic_victory_assets(false);
        let mut lord = Surface::solid(320, 200, 0);
        // Simulate baked "CONTINUE" bright pixels spanning y = 171..=178, x = 143..=191.
        for y in 171..=178u16 {
            for x in 143..=191u16 {
                lord.set(x, y, 13);
            }
        }
        assets.presentation.lord = Some(lord);

        let vc = VictoryController::new(2465, 0, true, 50_000);
        let mut fb = Framebuffer::new(assets.gameplay_palette.clone());
        vc.render(&mut fb, &assets);

        // Top outline at y = 169, interior fully cleared over baked CONTINUE rows 171..=178.
        for x in 143..=191i32 {
            assert_eq!(fb.get_pixel(x, 169), Some(11));
            for y in 170..=178i32 {
                assert_eq!(fb.get_pixel(x, y), Some(0), "leaked pixel at ({x}, {y})");
            }
        }
    }
}
