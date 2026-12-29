use std::sync::Arc;

use pop_sim::types::SfxId;

use super::hanlon::compute_heartbeat_timing;
use super::{ChannelRole, ChannelTrigger, LoopCount, PaulaMixer, SampleRef};

struct SynthClip {
    pcm: Arc<[i8]>,
    period: u16,
    volume: u8,
}

fn next_xorshift(state: &mut u32) -> f32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    ((x as f32) / (u32::MAX as f32)) * 2.0 - 1.0
}

fn clamp_i8(v: f32) -> i8 {
    (v.clamp(-1.0, 1.0) * 110.0) as i8
}

fn make_sine_sweep(len: usize, rate: f32, f0: f32, f1: f32, amp: f32) -> Arc<[i8]> {
    let mut out = Vec::with_capacity(len);
    let mut phase = 0.0f32;
    let tau = std::f32::consts::TAU;
    for i in 0..len {
        let t = i as f32 / len.max(1) as f32;
        let freq = f0 + (f1 - f0) * t;
        let env = (1.0 - t).max(0.0);
        phase += freq / rate;
        out.push(clamp_i8((phase * tau).sin() * env * amp));
    }
    Arc::from(out)
}

fn make_noise_burst(
    len: usize,
    rate: f32,
    seed: u32,
    smooth: f32,
    mod_hz: f32,
    amp: f32,
) -> Arc<[i8]> {
    let mut out = Vec::with_capacity(len);
    let mut rng = seed.max(1);
    let mut lp = 0.0f32;
    let tau = std::f32::consts::TAU;
    for i in 0..len {
        let t = i as f32 / len.max(1) as f32;
        let env = (1.0 - t).max(0.0);
        let n = next_xorshift(&mut rng);
        lp += (n - lp) * smooth;
        let lfo = if mod_hz > 0.0 {
            0.55 + 0.45 * (i as f32 / rate * mod_hz * tau).sin()
        } else {
            1.0
        };
        out.push(clamp_i8(lp * env * lfo * amp));
    }
    Arc::from(out)
}

fn make_chime(len: usize, rate: f32, freqs: &[f32], amp: f32) -> Arc<[i8]> {
    let mut out = Vec::with_capacity(len);
    let tau = std::f32::consts::TAU;
    let inv = 1.0 / freqs.len().max(1) as f32;
    for i in 0..len {
        let t = i as f32 / len.max(1) as f32;
        let env = (1.0 - t).powf(1.4);
        let time = i as f32 / rate;
        let mut s = 0.0f32;
        for &f in freqs {
            s += (time * f * tau).sin();
        }
        out.push(clamp_i8(s * inv * env * amp));
    }
    Arc::from(out)
}

fn make_arpeggio(len: usize, rate: f32, freqs: &[f32], amp: f32) -> Arc<[i8]> {
    let mut out = Vec::with_capacity(len);
    let tau = std::f32::consts::TAU;
    let step = (len / freqs.len().max(1)).max(1);
    let mut phase = 0.0f32;
    for i in 0..len {
        let t = i as f32 / len.max(1) as f32;
        let idx = (i / step).min(freqs.len() - 1);
        let env = (1.0 - t * 0.85).max(0.0);
        phase += freqs[idx] / rate;
        out.push(clamp_i8((phase * tau).sin() * env * amp));
    }
    Arc::from(out)
}

fn clip_for_sfx(sfx: SfxId) -> usize {
    match sfx {
        SfxId::Earthquake => 0,
        SfxId::SwampSink => 1,
        SfxId::PlaceMagnet => 2,
        SfxId::Flood => 3,
        SfxId::Volcano => 4,
        SfxId::BurningRuins => 5,
        SfxId::Armageddon => 6,
        SfxId::BattleClashA => 7,
        SfxId::BattleClashB => 8,
        SfxId::CreateKnight => 9,
        SfxId::HeartbeatLub => 10,
        SfxId::HeartbeatDub => 11,
    }
}

pub struct FallbackAudio {
    clips: [SynthClip; 12],
    hb_period: u32,
    hb_gap: u32,
    hb_counter: u32,
    sfx_this_vbi: bool,
}

impl Default for FallbackAudio {
    fn default() -> Self {
        Self::new()
    }
}

impl FallbackAudio {
    pub fn new() -> Self {
        // Synthesize at ~9,935 Hz (period 357) or ~5,500 Hz (period 645) for clean crisp tone.
        let clips = [
            // 0: Earthquake
            SynthClip {
                pcm: make_noise_burst(4000, 9935.0, 0x11aa_22bb, 0.14, 14.0, 1.0),
                period: 357,
                volume: 51,
            },
            // 1: SwampSink
            SynthClip {
                pcm: make_sine_sweep(2400, 5423.0, 320.0, 90.0, 0.9),
                period: 654,
                volume: 58,
            },
            // 2: PlaceMagnet
            SynthClip {
                pcm: make_chime(1400, 7450.0, &[523.25, 659.25], 0.8),
                period: 476,
                volume: 30,
            },
            // 3: Flood
            SynthClip {
                pcm: make_noise_burst(4500, 5000.0, 0x33cc_44dd, 0.25, 3.0, 0.95),
                period: 709,
                volume: 58,
            },
            // 4: Volcano
            SynthClip {
                pcm: make_noise_burst(3600, 5000.0, 0x55ee_66ff, 0.18, 9.0, 1.0),
                period: 709,
                volume: 56,
            },
            // 5: BurningRuins
            SynthClip {
                pcm: make_noise_burst(2800, 7389.0, 0x7711_8822, 0.65, 22.0, 0.85),
                period: 480,
                volume: 34,
            },
            // 6: Armageddon
            SynthClip {
                pcm: make_sine_sweep(3500, 4000.0, 180.0, 42.0, 1.0),
                period: 887,
                volume: 64,
            },
            // 7: BattleClashA
            SynthClip {
                pcm: make_noise_burst(900, 5060.0, 0x9933_aa44, 0.85, 0.0, 0.95),
                period: 701,
                volume: 51,
            },
            // 8: BattleClashB
            SynthClip {
                pcm: make_noise_burst(900, 4961.0, 0xbb55_cc66, 0.78, 0.0, 1.0),
                period: 715,
                volume: 60,
            },
            // 9: CreateKnight
            SynthClip {
                pcm: make_arpeggio(2600, 7450.0, &[392.0, 493.88, 587.33, 783.99], 0.9),
                period: 476,
                volume: 60,
            },
            // 10: HeartbeatLub
            SynthClip {
                pcm: make_sine_sweep(900, 9935.0, 90.0, 45.0, 0.95),
                period: 357,
                volume: 34,
            },
            // 11: HeartbeatDub
            SynthClip {
                pcm: make_sine_sweep(800, 10914.0, 115.0, 62.0, 1.0),
                period: 325,
                volume: 42,
            },
        ];
        Self {
            clips,
            hb_period: 0,
            hb_gap: 1,
            hb_counter: 0,
            sfx_this_vbi: false,
        }
    }

    pub fn set_heartbeat(&mut self, own_pop: i32, enemy_pop: i32, muted: bool) {
        if muted {
            self.hb_period = 0;
            self.hb_gap = 1;
            self.hb_counter = 0;
        } else {
            let (period, gap) = compute_heartbeat_timing(own_pop, enemy_pop);
            self.hb_period = period;
            self.hb_gap = gap;
            if period == 0 {
                self.hb_counter = 0;
            }
        }
    }

    pub fn clear_pending(&mut self) {
        self.sfx_this_vbi = false;
    }

    pub fn stop_all(&mut self) {
        self.hb_counter = 0;
        self.sfx_this_vbi = false;
    }

    fn play_clip(&self, mixer: &mut PaulaMixer, ch: usize, idx: usize, role: ChannelRole) {
        let clip = &self.clips[idx];
        mixer.trigger(
            ch,
            ChannelTrigger {
                sample: SampleRef::Shared(Arc::clone(&clip.pcm)),
                play_start: 0,
                play_len: clip.pcm.len(),
                loop_start: 0,
                loop_len: 0,
                loop_count: LoopCount::None,
                period: clip.period,
                volume: clip.volume,
                priority: clip.volume as i8,
                role,
            },
        );
    }

    pub fn trigger_sfx(&mut self, mixer: &mut PaulaMixer, sfx: SfxId) {
        let idx = clip_for_sfx(sfx);
        match sfx {
            SfxId::HeartbeatLub | SfxId::HeartbeatDub => {
                self.play_clip(mixer, 0, idx, ChannelRole::Heartbeat);
            }
            _ => {
                self.sfx_this_vbi = true;
                self.play_clip(mixer, 2, idx, ChannelRole::Sfx);
                self.play_clip(mixer, 3, idx, ChannelRole::Sfx);
            }
        }
    }

    pub fn step_vbi(&mut self, mixer: &mut PaulaMixer, sfx_enabled: bool) {
        let skip = self.sfx_this_vbi;
        self.sfx_this_vbi = false;
        if sfx_enabled && !skip && self.hb_period != 0 {
            self.hb_counter += 1;
            if self.hb_counter == self.hb_period.saturating_sub(self.hb_gap) {
                self.play_clip(mixer, 0, 11, ChannelRole::Heartbeat);
            }
            if self.hb_counter >= self.hb_period {
                self.play_clip(mixer, 0, 10, ChannelRole::Heartbeat);
                self.hb_counter = 0;
            }
        }
    }
}
