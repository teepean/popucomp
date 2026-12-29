use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use pop_assets::{HanlonBank, HANLON_STUB_MAX_BYTES};
use pop_sim::types::SfxId;

use super::{ChannelRole, ChannelTrigger, LoopCount, PaulaMixer, SampleRef};

const MUSIC_CADENCE_NORMAL: u32 = 10;
const MUSIC_CADENCE_DUCKED: u32 = 40;

pub fn compute_heartbeat_timing(own_pop: i32, enemy_pop: i32) -> (u32, u32) {
    if own_pop <= 0 {
        return (0, 1);
    }
    let ratio = enemy_pop.max(0) / own_pop;
    let period = (50 - 2 * ratio).max(7) as u32;
    let gap = period / 3;
    (period, gap)
}

pub fn sfx_to_note_id(sfx: SfxId) -> usize {
    match sfx {
        SfxId::SwampSink => 0x42,
        SfxId::BattleClashA => 0x43,
        SfxId::BattleClashB => 0x44,
        SfxId::CreateKnight => 0x45,
        SfxId::BurningRuins => 0x46,
        SfxId::HeartbeatLub => 0x47,
        SfxId::HeartbeatDub => 0x48,
        SfxId::Armageddon => 0x49,
        SfxId::Flood => 0x4a,
        SfxId::Volcano => 0x4b,
        SfxId::Earthquake => 0x4c,
        SfxId::PlaceMagnet => 0x4d,
    }
}

struct LoadedBank {
    bank: HanlonBank,
    pcm: Vec<Arc<[i8]>>,
}

impl LoadedBank {
    fn new(bank: HanlonBank) -> Self {
        let pcm = bank
            .samples
            .iter()
            .map(|s| Arc::from(s.pcm.as_slice()))
            .collect();
        Self { bank, pcm }
    }
}

fn play_note(
    mixer: &mut PaulaMixer,
    loaded: &LoadedBank,
    ch: usize,
    note_id: usize,
    role: ChannelRole,
) -> bool {
    let Some(note) = loaded.bank.notes.get(note_id) else {
        return false;
    };
    if note.is_stub || note.len_bytes <= HANLON_STUB_MAX_BYTES {
        return false;
    }
    let Ok(smp_idx) = usize::try_from(note.sample_idx) else {
        return false;
    };
    let (Some(sample), Some(pcm)) = (loaded.bank.samples.get(smp_idx), loaded.pcm.get(smp_idx))
    else {
        return false;
    };

    let new_vol = note.vol_pri.clamp(0, 64) as u8;
    // Spec §3.1: preempt only if new_vol >= playing_vol.
    if mixer.is_active(ch) && (new_vol as i8) < mixer.channel_priority(ch) {
        return false;
    }

    let initial_len = (note.len_bytes as usize).min(pcm.len());
    if initial_len == 0 || note.period == 0 {
        return false;
    }

    // Spec §8.4 regression fix #6: pass typed byte loop_offset and u16 loop_cycles directly
    // (skipping loop if loop_offset >= initial_len).
    let loop_off = sample.loop_offset as usize;
    let (loop_start, loop_len, loop_count) = if note.loop_cycles > 0 && loop_off < initial_len {
        (
            loop_off,
            initial_len - loop_off,
            LoopCount::Remaining(note.loop_cycles),
        )
    } else {
        (0, 0, LoopCount::None)
    };

    mixer.trigger(
        ch,
        ChannelTrigger {
            sample: SampleRef::Shared(Arc::clone(pcm)),
            play_start: 0,
            play_len: initial_len,
            loop_start,
            loop_len,
            loop_count,
            period: note.period,
            volume: new_vol,
            priority: new_vol as i8,
            role,
        },
    );
    true
}

pub struct HanlonPlayer {
    gmusic1: Option<LoadedBank>,
    gwords: Option<LoadedBank>,
    speech_flag: Arc<AtomicBool>,
    speech_queue: VecDeque<u8>,
    speech_playing_note: bool,
    music_active: bool,
    music_countdown: u32,
    order_idx: usize,
    repeat_done: u16,
    row: usize,
    pending_sfx: Option<SfxId>,
    hb_period: u32,
    hb_gap: u32,
    hb_counter: u32,
}

impl HanlonPlayer {
    pub fn new(
        gmusic1: Option<HanlonBank>,
        gwords: Option<HanlonBank>,
        speech_flag: Arc<AtomicBool>,
    ) -> Self {
        Self {
            gmusic1: gmusic1.map(LoadedBank::new),
            gwords: gwords.map(LoadedBank::new),
            speech_flag,
            speech_queue: VecDeque::new(),
            speech_playing_note: false,
            music_active: false,
            music_countdown: 1,
            order_idx: 0,
            repeat_done: 0,
            row: 0,
            pending_sfx: None,
            hb_period: 0,
            hb_gap: 1,
            hb_counter: 0,
        }
    }

    pub fn has_gmusic1(&self) -> bool {
        self.gmusic1.is_some()
    }

    pub fn music_countdown(&self) -> u32 {
        self.music_countdown
    }

    pub fn start_music(&mut self) {
        self.music_active = true;
        self.music_countdown = 1;
        self.order_idx = 0;
        self.repeat_done = 0;
        self.row = 0;
    }

    pub fn clear_pending_sfx(&mut self) {
        self.pending_sfx = None;
    }

    pub fn queue_sfx(&mut self, sfx: SfxId) {
        self.pending_sfx = Some(sfx);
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

    pub fn queue_speech(&mut self, mixer: &mut PaulaMixer, seq: Vec<u8>) {
        self.speech_queue = seq.into_iter().collect();
        self.speech_playing_note = false;
        self.pending_sfx = None;
        mixer.stop_role(ChannelRole::Speech);
        mixer.stop_role(ChannelRole::Music);
        mixer.stop_role(ChannelRole::Sfx);
        mixer.stop_role(ChannelRole::Heartbeat);
        self.advance_speech(mixer);
    }

    pub fn stop_all(&mut self) {
        self.music_active = false;
        self.music_countdown = 1;
        self.order_idx = 0;
        self.repeat_done = 0;
        self.row = 0;
        self.pending_sfx = None;
        self.speech_queue.clear();
        self.speech_playing_note = false;
        self.hb_counter = 0;
        self.speech_flag.store(false, Ordering::Release);
    }

    pub fn step_speech(&mut self, mixer: &mut PaulaMixer) -> bool {
        if !self.speech_playing_note {
            if self.speech_queue.is_empty() {
                self.speech_flag.store(false, Ordering::Release);
                return false;
            }
            self.advance_speech(mixer);
        } else if !mixer.is_active(2) {
            self.speech_playing_note = false;
            self.advance_speech(mixer);
        }
        self.speech_playing_note
    }

    fn advance_speech(&mut self, mixer: &mut PaulaMixer) {
        let Some(ref gwords) = self.gwords else {
            self.speech_queue.clear();
            self.speech_playing_note = false;
            self.speech_flag.store(false, Ordering::Release);
            return;
        };
        while let Some(note_id) = self.speech_queue.pop_front() {
            let started = play_note(mixer, gwords, 2, note_id as usize, ChannelRole::Speech);
            if started {
                // Mirror onto Ch 3 for balanced L+R speech playback; lip-sync tracks Ch 2.
                play_note(mixer, gwords, 3, note_id as usize, ChannelRole::Speech);
                self.speech_playing_note = true;
                self.speech_flag.store(true, Ordering::Release);
                return;
            }
        }
        self.speech_playing_note = false;
        self.speech_flag.store(false, Ordering::Release);
    }

    pub fn step_vbi(&mut self, mixer: &mut PaulaMixer, music_enabled: bool, sfx_enabled: bool) {
        let Some(ref gmusic1) = self.gmusic1 else {
            return;
        };

        let mut sfx_fired_this_vbi = false;
        if sfx_enabled {
            if let Some(sfx) = self.pending_sfx.take() {
                sfx_fired_this_vbi = true;
                let note_id = sfx_to_note_id(sfx);
                match sfx {
                    SfxId::HeartbeatLub | SfxId::HeartbeatDub => {
                        play_note(mixer, gmusic1, 0, note_id, ChannelRole::Heartbeat);
                    }
                    _ => {
                        // Spec §3.1: duck music cadence from 10 to 40 VBIs and fire on Ch 2+3.
                        self.music_countdown = MUSIC_CADENCE_DUCKED;
                        play_note(mixer, gmusic1, 2, note_id, ChannelRole::Sfx);
                        play_note(mixer, gmusic1, 3, note_id, ChannelRole::Sfx);
                    }
                }
            }
        } else {
            self.pending_sfx = None;
        }

        if music_enabled && self.music_active && !sfx_fired_this_vbi && !gmusic1.bank.orders.is_empty() {
            self.music_countdown = self.music_countdown.saturating_sub(1);
            if self.music_countdown == 0 {
                self.music_countdown = MUSIC_CADENCE_NORMAL;
                let order_idx = self.order_idx % gmusic1.bank.orders.len();
                let order = &gmusic1.bank.orders[order_idx];
                let pat_id = order.pattern_id as usize;
                let pat_len = gmusic1
                    .bank
                    .pattern_lengths
                    .get(pat_id)
                    .copied()
                    .unwrap_or(64)
                    .min(64) as usize;
                if pat_len > 0 {
                    for ch in 0..4 {
                        let off = pat_id * 256 + ch * 64 + self.row;
                        if let Some(&byte) = gmusic1.bank.patterns.get(off) {
                            if byte != b' ' && byte >= 0x41 {
                                let note_id = (byte - 0x41) as usize;
                                play_note(mixer, gmusic1, ch, note_id, ChannelRole::Music);
                            }
                        }
                    }
                    self.row += 1;
                    if self.row >= pat_len {
                        self.row = 0;
                        self.repeat_done += 1;
                        if self.repeat_done >= order.repeat.max(1) {
                            self.repeat_done = 0;
                            self.order_idx = (self.order_idx + 1) % gmusic1.bank.orders.len();
                        }
                    }
                }
            }
        }

        // Spec §3.3: dynamic heartbeat ticks on Ch 0 only when sfx_enabled && pending_sfx == 0.
        if sfx_enabled && !sfx_fired_this_vbi && self.hb_period != 0 {
            self.hb_counter += 1;
            if self.hb_counter == self.hb_period.saturating_sub(self.hb_gap) {
                play_note(mixer, gmusic1, 0, 0x48, ChannelRole::Heartbeat);
            }
            if self.hb_counter >= self.hb_period {
                play_note(mixer, gmusic1, 0, 0x47, ChannelRole::Heartbeat);
                self.hb_counter = 0;
            }
        }
    }
}
