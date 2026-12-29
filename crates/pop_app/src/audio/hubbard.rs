use std::sync::Arc;

use pop_assets::{HubbardSongData, PopsamBank};

use super::{ChannelRole, ChannelTrigger, LoopCount, PaulaMixer, SampleRef};

const NTSC_CLOCK_HZ: u32 = 3_579_545;

#[derive(Clone)]
struct BoundInstrument {
    sample: Option<SampleRef>,
    byte_len: usize,
    loop_bytes: i32,
    base_period: u16,
    volume: u8,
    vib_div: u16,
    vib_off: usize,
    pwm_hi: u16,
    pwm_lo: u16,
}

#[derive(Clone, Default)]
struct HubbardChannel {
    order_idx: usize,
    pat_pos: usize,
    tick_timer: u16,
    inst_idx: usize,
    cur_period: u16,
    porta: i8,
    porta_active: bool,
    pwm_pos: i32,
    pwm_dir_down: bool,
    vib_start: usize,
    vib_idx: usize,
}

pub struct HubbardPlayer {
    speed: u8,
    semitone_table: [u16; 49],
    instruments: Vec<BoundInstrument>,
    vibrato_table: Vec<i8>,
    orders: [Vec<usize>; 4],
    patterns: Vec<Vec<u8>>,
    channels: [HubbardChannel; 4],
    synth_bufs: [Vec<i8>; 3],
}

impl HubbardPlayer {
    pub fn new(song: &HubbardSongData, popsam: &PopsamBank) -> Self {
        let mut synth_bufs: [Vec<i8>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        let mut instruments = Vec::with_capacity(song.instruments.len());

        for (i, inst) in song.instruments.iter().enumerate() {
            if let Some(sidx) = inst.sample_idx {
                if let Some(sample) = popsam.samples.get(sidx) {
                    let byte_len = sample.pcm.len();
                    let base_period = if sample.sample_rate > 0 {
                        (NTSC_CLOCK_HZ / sample.sample_rate as u32) as u16
                    } else {
                        0
                    };
                    let pcm: Arc<[i8]> = Arc::from(sample.pcm.as_slice());
                    instruments.push(BoundInstrument {
                        sample: Some(SampleRef::Shared(pcm)),
                        byte_len,
                        loop_bytes: inst.loop_bytes,
                        base_period,
                        volume: inst.volume.min(64) as u8,
                        vib_div: inst.vib_div,
                        vib_off: inst.vib_off as usize,
                        pwm_hi: inst.pwm_hi,
                        pwm_lo: inst.pwm_lo,
                    });
                    continue;
                }
            }

            if inst.pwm_hi != 0 {
                let slot = i.saturating_sub(13).min(2);
                let byte_len = (inst.len_words as usize) * 2;
                if synth_bufs[slot].len() < byte_len {
                    synth_bufs[slot].resize(byte_len, 0);
                }
                instruments.push(BoundInstrument {
                    sample: Some(SampleRef::SynthBuf(slot)),
                    byte_len,
                    loop_bytes: -1,
                    base_period: inst.base_period,
                    volume: inst.volume.min(64) as u8,
                    vib_div: inst.vib_div,
                    vib_off: inst.vib_off as usize,
                    pwm_hi: inst.pwm_hi,
                    pwm_lo: inst.pwm_lo,
                });
            } else {
                instruments.push(BoundInstrument {
                    sample: None,
                    byte_len: (inst.len_words as usize) * 2,
                    loop_bytes: inst.loop_bytes,
                    base_period: inst.base_period,
                    volume: inst.volume.min(64) as u8,
                    vib_div: inst.vib_div,
                    vib_off: inst.vib_off as usize,
                    pwm_hi: inst.pwm_hi,
                    pwm_lo: inst.pwm_lo,
                });
            }
        }

        let mut player = Self {
            speed: song.speed.max(1),
            semitone_table: song.semitone_table,
            instruments,
            vibrato_table: song.vibrato_table.clone(),
            orders: song.orders.clone(),
            patterns: song.patterns.clone(),
            channels: Default::default(),
            synth_bufs,
        };
        player.reset();
        player
    }

    pub fn reset(&mut self) {
        for ch in &mut self.channels {
            *ch = HubbardChannel {
                tick_timer: 1,
                ..Default::default()
            };
        }
        for buf in &mut self.synth_bufs {
            buf.fill(0);
        }
    }

    pub fn synth_bufs(&self) -> &[Vec<i8>; 3] {
        &self.synth_bufs
    }

    pub fn step_vbi(&mut self, mixer: &mut PaulaMixer) {
        for ch in 0..4 {
            if self.orders[ch].is_empty() {
                continue;
            }
            self.channels[ch].tick_timer = self.channels[ch].tick_timer.saturating_sub(1);
            if self.channels[ch].tick_timer == 0 {
                // Spec §8.2: clr.w chan+0x00 clears portamento & PWM dir flags on fetch VBI,
                // and skips 0x131f0 effects on this trigger VBI.
                self.channels[ch].porta_active = false;
                self.channels[ch].pwm_dir_down = false;
                self.fetch_and_trigger(ch, mixer);
            } else {
                if self.channels[ch].tick_timer == 1 {
                    // 1-VBI gate-off, still executing 0x131f0 effects.
                    mixer.set_dma_enabled(ch, false);
                }
                self.run_effects(ch, mixer);
            }
        }
    }

    fn fetch_and_trigger(&mut self, ch: usize, mixer: &mut PaulaMixer) {
        let mut steps = 0usize;
        while steps < 256 {
            steps += 1;
            let order_len = self.orders[ch].len();
            if order_len == 0 {
                break;
            }
            let pat_idx = self.orders[ch][self.channels[ch].order_idx % order_len];
            let Some(pat) = self.patterns.get(pat_idx) else {
                self.channels[ch].order_idx = (self.channels[ch].order_idx + 1) % order_len;
                self.channels[ch].pat_pos = 0;
                continue;
            };
            let pos = self.channels[ch].pat_pos;
            let Some(&op) = pat.get(pos) else {
                self.channels[ch].order_idx = (self.channels[ch].order_idx + 1) % order_len;
                self.channels[ch].pat_pos = 0;
                continue;
            };
            self.channels[ch].pat_pos += 1;

            match op {
                0x00..=0x7f => {
                    let Some(&note) = pat.get(self.channels[ch].pat_pos) else {
                        self.channels[ch].order_idx = (self.channels[ch].order_idx + 1) % order_len;
                        self.channels[ch].pat_pos = 0;
                        break;
                    };
                    self.channels[ch].pat_pos += 1;
                    let dur = (op as u16).saturating_mul(self.speed as u16).max(1);
                    self.channels[ch].tick_timer = dur;
                    self.trigger_note(ch, note, mixer);
                    break;
                }
                0x80 => {
                    if let Some(&inst_idx) = pat.get(self.channels[ch].pat_pos) {
                        self.channels[ch].pat_pos += 1;
                        self.channels[ch].inst_idx = inst_idx as usize;
                    } else {
                        self.channels[ch].order_idx = (self.channels[ch].order_idx + 1) % order_len;
                        self.channels[ch].pat_pos = 0;
                    }
                }
                0x81 => {
                    if let Some(&porta_byte) = pat.get(self.channels[ch].pat_pos) {
                        self.channels[ch].pat_pos += 1;
                        self.channels[ch].porta = porta_byte as i8;
                        self.channels[ch].porta_active = true;
                    } else {
                        self.channels[ch].order_idx = (self.channels[ch].order_idx + 1) % order_len;
                        self.channels[ch].pat_pos = 0;
                    }
                }
                0x82 => {
                    let rest_dur = pat.get(self.channels[ch].pat_pos).copied().unwrap_or(1);
                    self.channels[ch].pat_pos += 1;
                    self.channels[ch].tick_timer =
                        (rest_dur as u16).saturating_mul(self.speed as u16).max(1);
                    self.channels[ch].cur_period = 0;
                    mixer.stop_channel(ch);
                    break;
                }
                0x83 => {}
                0x84 => {
                    self.channels[ch].order_idx = (self.channels[ch].order_idx + 1) % order_len;
                    self.channels[ch].pat_pos = 0;
                }
                _ => {
                    self.channels[ch].order_idx = (self.channels[ch].order_idx + 1) % order_len;
                    self.channels[ch].pat_pos = 0;
                    break;
                }
            }
        }
    }

    fn trigger_note(&mut self, ch: usize, note: u8, mixer: &mut PaulaMixer) {
        let Some(inst) = self.instruments.get(self.channels[ch].inst_idx) else {
            self.channels[ch].cur_period = 0;
            mixer.stop_channel(ch);
            return;
        };

        // Spec §8.2 quirk: note == 0x82 reads semitone[0x82] == 0x0000 -> period 0 (silence).
        let period = if (note as usize) < self.semitone_table.len() {
            ((inst.base_period as u32 * self.semitone_table[note as usize] as u32) >> 10) as u16
        } else {
            0
        };

        let chan = &mut self.channels[ch];
        chan.cur_period = period;
        chan.pwm_pos = inst.pwm_lo as i32;
        chan.vib_start = inst.vib_off;
        chan.vib_idx = inst.vib_off;

        if period == 0 || inst.byte_len == 0 {
            mixer.stop_channel(ch);
            return;
        }
        let Some(sample_ref) = inst.sample.clone() else {
            mixer.stop_channel(ch);
            return;
        };

        // Spec §8.2: loop_bytes is in BYTES (0 = one-shot, <0 = loop from 0, >0 = loop offset).
        let (loop_start, loop_len, loop_count) = if inst.loop_bytes < 0 {
            (0, inst.byte_len, LoopCount::Infinite)
        } else if inst.loop_bytes > 0 {
            let lb = inst.loop_bytes as usize;
            if lb < inst.byte_len {
                (lb, inst.byte_len - lb, LoopCount::Infinite)
            } else {
                (0, 0, LoopCount::None)
            }
        } else {
            (0, 0, LoopCount::None)
        };

        mixer.trigger(
            ch,
            ChannelTrigger {
                sample: sample_ref,
                play_start: 0,
                play_len: inst.byte_len,
                loop_start,
                loop_len,
                loop_count,
                period,
                volume: inst.volume,
                priority: inst.volume as i8,
                role: ChannelRole::Hubbard,
            },
        );
    }

    fn run_effects(&mut self, ch: usize, mixer: &mut PaulaMixer) {
        let Some(inst) = self.instruments.get(self.channels[ch].inst_idx).cloned() else {
            return;
        };
        let chan = &mut self.channels[ch];

        if chan.porta_active {
            chan.cur_period = (chan.cur_period as i32 + chan.porta as i32)
                .clamp(0, u16::MAX as i32) as u16;
            mixer.set_period(ch, chan.cur_period);
        }

        if inst.vib_div != 0 && !self.vibrato_table.is_empty() && chan.cur_period != 0 {
            let start = chan.vib_start.min(self.vibrato_table.len() - 1);
            let mut idx = chan.vib_idx.min(self.vibrato_table.len() - 1);
            let mut v = self.vibrato_table[idx];
            if v as u8 == 0x84 {
                idx = start;
                v = self.vibrato_table[idx];
            }
            if v as u8 != 0x84 {
                chan.vib_idx = (idx + 1) % self.vibrato_table.len();
                let depth = (chan.cur_period as i32) / (inst.vib_div as i32);
                let eff_period = (chan.cur_period as i32 + (v as i32) * depth)
                    .clamp(0, u16::MAX as i32) as u16;
                // Modulates Paula period without mutating chan.cur_period.
                mixer.set_period(ch, eff_period);
            }
        }

        if inst.pwm_hi != 0 {
            if let Some(SampleRef::SynthBuf(slot)) = inst.sample {
                let buf = &mut self.synth_bufs[slot];
                let val = if !chan.pwm_dir_down {
                    chan.pwm_pos += 1;
                    if chan.pwm_pos > inst.pwm_hi as i32 {
                        chan.pwm_dir_down = true;
                        0x3ci8
                    } else {
                        0x00i8
                    }
                } else {
                    chan.pwm_pos -= 1;
                    if chan.pwm_pos <= inst.pwm_lo as i32 {
                        chan.pwm_dir_down = false;
                        0x00i8
                    } else {
                        0x3ci8
                    }
                };
                if let Ok(idx) = usize::try_from(chan.pwm_pos) {
                    if let Some(byte) = buf.get_mut(idx) {
                        *byte = val;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pop_assets::{HubbardInstrument, PopsamSample};

    fn test_song_with_fx(pattern: Vec<u8>) -> (HubbardSongData, PopsamBank) {
        let mut semitone_table = [0u16; 49];
        semitone_table[0] = 4096;
        semitone_table[12] = 2048;
        semitone_table[24] = 1024;
        let mut instruments = vec![
            HubbardInstrument {
                sample_idx: Some(0),
                loop_bytes: 0,
                len_words: 0,
                base_period: 0,
                volume: 48,
                vib_div: 0,
                vib_off: 0,
                pwm_hi: 0,
                pwm_lo: 0,
            };
            14
        ];
        // Slot 13: PWM synth with vibrato
        instruments[13] = HubbardInstrument {
            sample_idx: None,
            loop_bytes: -1,
            len_words: 16,
            base_period: 428,
            volume: 48,
            vib_div: 64,
            vib_off: 0,
            pwm_hi: 29,
            pwm_lo: 16,
        };
        let song = HubbardSongData {
            speed: 4,
            semitone_table,
            synth_buf_offsets: [0; 3],
            instruments,
            vibrato_table: vec![0, 1, 2, 1, 0, -1, -2, -1, 0x84u8 as i8],
            orders: [vec![0], vec![], vec![], vec![]],
            patterns: vec![pattern],
        };
        let popsam = PopsamBank {
            samples: vec![PopsamSample {
                sample_rate: 8_000,
                pcm: vec![32i8; 256],
            }],
        };
        (song, popsam)
    }

    #[test]
    fn portamento_vibrato_pwm_and_note_82_rest() {
        // Test 1: PWM synth + vibrato does not mutate cur_period, and portamento clears on next note.
        let (song, popsam) = test_song_with_fx(vec![
            0x80, 13,   // inst 13 (PWM + vibrato)
            0x81, 5,    // portamento +5/VBI
            0x02, 24,   // dur=2 -> tick_timer=8, note 24 -> period = 428
            0x02, 0x82, // rest quirk -> silence
            0x84,
        ]);
        let mut player = HubbardPlayer::new(&song, &popsam);
        let mut mixer = PaulaMixer::new();

        // Trigger VBI: skips effects, sets cur_period = 428, porta_active = true
        player.step_vbi(&mut mixer);
        assert_eq!(player.channels[0].cur_period, 428);
        assert_eq!(mixer.channel_period(0), 428);
        assert!(player.channels[0].porta_active);

        // Next VBI (tick_timer=7): porta +5 -> cur_period=433, vib[0]=0 -> eff=433, PWM writes buf[17]=0
        player.step_vbi(&mut mixer);
        assert_eq!(player.channels[0].cur_period, 433);
        assert_eq!(mixer.channel_period(0), 433);

        // Next VBI (tick_timer=6): porta +5 -> cur_period=438, vib[1]=1 -> eff=438+6=444 (cur_period stays 438!)
        player.step_vbi(&mut mixer);
        assert_eq!(player.channels[0].cur_period, 438);
        assert_eq!(mixer.channel_period(0), 444);

        // Run until tick_timer==1 (1-VBI gate-off) and verify DMA disabled while effects ran
        for _ in 0..5 {
            player.step_vbi(&mut mixer);
        }
        assert_eq!(player.channels[0].tick_timer, 1);
        assert!(player.channels[0].porta_active);
        assert!(!mixer.channels[0].dma_enabled);

        // Next VBI fetches (dur=2, note=0x82) -> clears porta_active and silences channel
        player.step_vbi(&mut mixer);
        assert!(!player.channels[0].porta_active);
        assert_eq!(player.channels[0].cur_period, 0);
        assert!(!mixer.is_active(0));

        // Verify PWM synth writes 0x3c when crossing pwm_hi (29)
        let (song2, popsam2) = test_song_with_fx(vec![0x80, 13, 0x05, 24, 0x84]);
        let mut p2 = HubbardPlayer::new(&song2, &popsam2);
        let mut m2 = PaulaMixer::new();
        for _ in 0..16 {
            p2.step_vbi(&mut m2);
        }
        assert_eq!(p2.synth_bufs()[0][30], 0x3c);
    }

    #[test]
    fn binds_popsam_loop_bytes_from_byte_offset() {
        let mut song = test_song_with_fx(vec![0x80, 0, 0x02, 24, 0x84]).0;
        song.instruments[0].loop_bytes = 100;
        let popsam = PopsamBank {
            samples: vec![PopsamSample {
                sample_rate: 10_000,
                pcm: vec![10i8; 256],
            }],
        };
        let mut player = HubbardPlayer::new(&song, &popsam);
        let mut mixer = PaulaMixer::new();
        player.step_vbi(&mut mixer);
        assert_eq!(mixer.channel_period(0), 357);
        assert_eq!(
            mixer.channel_loop_bounds(0),
            (100, 156, LoopCount::Infinite)
        );
    }
}
