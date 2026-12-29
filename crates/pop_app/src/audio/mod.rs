pub mod fallback;
pub mod hanlon;
pub mod hubbard;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

use pop_assets::{AssetPack, AudioAssets, HubbardSongData};
use pop_sim::types::SfxId;
use sdl3::audio::{AudioCallback, AudioFormat, AudioSpec, AudioStream, AudioStreamWithCallback};

use self::fallback::FallbackAudio;
use self::hanlon::HanlonPlayer;
use self::hubbard::HubbardPlayer;

pub const OUTPUT_SAMPLE_RATE: u32 = 44_100;
pub const PAL_PAULA_CLOCK: f64 = 3_546_895.0;
pub const NTSC_PAULA_CLOCK: f64 = 3_579_545.0;
pub const VBI_HZ: f64 = 50.0;

/// Soft-blended Amiga L-R-R-L stereo panning table for Paula channels 0..3.
const PAULA_PAN: [(f32, f32); 4] = [
    (0.85, 0.15),
    (0.15, 0.85),
    (0.15, 0.85),
    (0.85, 0.15),
];

/// Sum scale ensuring 4 full-scale channels stay bounded within [-1.0, 1.0].
const MIX_GAIN: f32 = 0.48;

static EMPTY_SYNTH_BUFS: [Vec<i8>; 3] = [Vec::new(), Vec::new(), Vec::new()];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioCommand {
    PlayTitleMusic,
    StopTitleMusic,
    StartGameMusic,
    SetMusicEnabled(bool),
    SetSfxEnabled(bool),
    TriggerSfx(SfxId),
    SetHeartbeat {
        own_pop: i32,
        enemy_pop: i32,
        muted: bool,
    },
    SpeakVictory(Vec<u8>),
    StopAll,
}

#[derive(Clone)]
pub struct AudioHandle {
    tx: mpsc::Sender<AudioCommand>,
    speech_playing: Arc<AtomicBool>,
}

impl AudioHandle {
    pub fn send(&self, cmd: AudioCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn is_speech_playing(&self) -> bool {
        self.speech_playing.load(Ordering::Acquire)
    }

    pub fn noop() -> Self {
        let (tx, _rx) = mpsc::channel();
        Self {
            tx,
            speech_playing: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChannelRole {
    #[default]
    None,
    Hubbard,
    Music,
    Sfx,
    Heartbeat,
    Speech,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LoopCount {
    #[default]
    None,
    Infinite,
    Remaining(u16),
}

#[derive(Clone)]
pub enum SampleRef {
    Shared(Arc<[i8]>),
    SynthBuf(usize),
}

pub struct ChannelTrigger {
    pub sample: SampleRef,
    pub play_start: usize,
    pub play_len: usize,
    pub loop_start: usize,
    pub loop_len: usize,
    pub loop_count: LoopCount,
    pub period: u16,
    pub volume: u8,
    pub priority: i8,
    pub role: ChannelRole,
}

#[derive(Clone, Default)]
pub struct PaulaChannel {
    active: bool,
    dma_enabled: bool,
    sample: Option<SampleRef>,
    play_start: usize,
    play_len: usize,
    loop_start: usize,
    loop_len: usize,
    loop_count: LoopCount,
    in_loop: bool,
    pos: f64,
    period: u16,
    volume: u8,
    priority: i8,
    role: ChannelRole,
}

impl PaulaChannel {
    fn clear(&mut self) {
        *self = Self::default();
    }
}

pub struct PaulaMixer {
    channels: [PaulaChannel; 4],
}

impl Default for PaulaMixer {
    fn default() -> Self {
        Self::new()
    }
}

impl PaulaMixer {
    pub fn new() -> Self {
        Self {
            channels: Default::default(),
        }
    }

    pub fn trigger(&mut self, ch: usize, trig: ChannelTrigger) {
        let Some(slot) = self.channels.get_mut(ch) else {
            return;
        };
        if trig.play_len == 0 || trig.period == 0 {
            slot.clear();
            return;
        }
        *slot = PaulaChannel {
            active: true,
            dma_enabled: true,
            sample: Some(trig.sample),
            play_start: trig.play_start,
            play_len: trig.play_len,
            loop_start: trig.loop_start,
            loop_len: trig.loop_len,
            loop_count: trig.loop_count,
            in_loop: false,
            pos: 0.0,
            period: trig.period,
            volume: trig.volume.min(64),
            priority: trig.priority,
            role: trig.role,
        };
    }

    pub fn stop_channel(&mut self, ch: usize) {
        if let Some(slot) = self.channels.get_mut(ch) {
            slot.clear();
        }
    }

    pub fn stop_role(&mut self, role: ChannelRole) {
        for slot in &mut self.channels {
            if slot.role == role {
                slot.clear();
            }
        }
    }

    pub fn stop_all(&mut self) {
        for slot in &mut self.channels {
            slot.clear();
        }
    }

    pub fn set_period(&mut self, ch: usize, period: u16) {
        if let Some(slot) = self.channels.get_mut(ch) {
            slot.period = period;
        }
    }

    pub fn set_dma_enabled(&mut self, ch: usize, enabled: bool) {
        if let Some(slot) = self.channels.get_mut(ch) {
            slot.dma_enabled = enabled;
        }
    }

    pub fn is_active(&self, ch: usize) -> bool {
        self.channels.get(ch).is_some_and(|c| c.active)
    }

    pub fn channel_priority(&self, ch: usize) -> i8 {
        self.channels.get(ch).map_or(i8::MIN, |c| c.priority)
    }

    pub fn channel_role(&self, ch: usize) -> ChannelRole {
        self.channels
            .get(ch)
            .map_or(ChannelRole::None, |c| c.role)
    }

    pub fn channel_in_loop(&self, ch: usize) -> bool {
        self.channels.get(ch).is_some_and(|c| c.in_loop)
    }

    pub fn channel_period(&self, ch: usize) -> u16 {
        self.channels.get(ch).map_or(0, |c| c.period)
    }

    pub fn channel_loop_bounds(&self, ch: usize) -> (usize, usize, LoopCount) {
        self.channels
            .get(ch)
            .map_or((0, 0, LoopCount::None), |c| {
                (c.loop_start, c.loop_len, c.loop_count)
            })
    }

    pub fn render_frame(&mut self, synth_bufs: &[Vec<i8>; 3]) -> (f32, f32) {
        let mut left = 0.0f32;
        let mut right = 0.0f32;

        for (ch, c) in self.channels.iter_mut().enumerate() {
            if !c.active || !c.dma_enabled || c.period == 0 {
                continue;
            }
            let pcm: &[i8] = match c.sample.as_ref() {
                Some(SampleRef::Shared(arc)) => arc.as_ref(),
                Some(SampleRef::SynthBuf(idx)) => {
                    synth_bufs.get(*idx).map(Vec::as_slice).unwrap_or(&[])
                }
                None => &[],
            };
            if pcm.is_empty() {
                c.clear();
                continue;
            }

            let (raw_start, raw_len) = if c.in_loop {
                (c.loop_start, c.loop_len)
            } else {
                (c.play_start, c.play_len)
            };
            let seg_start = raw_start.min(pcm.len());
            let seg_len = raw_len.min(pcm.len() - seg_start);
            if seg_len == 0 {
                c.clear();
                continue;
            }

            let i0 = (c.pos as usize).min(seg_len - 1);
            let frac = (c.pos - i0 as f64).clamp(0.0, 1.0) as f32;
            let idx0 = seg_start + i0;
            let s0 = pcm[idx0] as f32 / 128.0;

            let idx1 = if i0 + 1 < seg_len {
                seg_start + i0 + 1
            } else if (c.in_loop
                || matches!(c.loop_count, LoopCount::Infinite)
                || matches!(c.loop_count, LoopCount::Remaining(n) if n > 0))
                && c.loop_len > 0
                && c.loop_start < pcm.len()
            {
                c.loop_start
            } else {
                idx0
            };
            let s1 = pcm[idx1] as f32 / 128.0;
            let gain = c.volume.min(64) as f32 / 64.0;
            let sample_val = (s0 + (s1 - s0) * frac) * gain;

            let (pan_l, pan_r) = PAULA_PAN[ch];
            left += sample_val * pan_l;
            right += sample_val * pan_r;

            let phase_inc = (PAL_PAULA_CLOCK / c.period as f64) / OUTPUT_SAMPLE_RATE as f64;
            c.pos += phase_inc;

            let seg_len_f = seg_len as f64;
            if c.pos >= seg_len_f {
                if !c.in_loop {
                    c.pos -= seg_len_f;
                    match c.loop_count {
                        LoopCount::None => {
                            c.clear();
                        }
                        LoopCount::Infinite => {
                            if c.loop_len > 0 && c.loop_start < pcm.len() {
                                let eff_loop_len = c.loop_len.min(pcm.len() - c.loop_start) as f64;
                                c.in_loop = true;
                                c.pos %= eff_loop_len;
                            } else {
                                c.clear();
                            }
                        }
                        LoopCount::Remaining(n) => {
                            if n > 0 && c.loop_len > 0 && c.loop_start < pcm.len() {
                                let eff_loop_len = c.loop_len.min(pcm.len() - c.loop_start) as f64;
                                let wraps = (c.pos / eff_loop_len) as u64;
                                let rem_after_enter = (n - 1) as u64;
                                if wraps > rem_after_enter {
                                    c.clear();
                                } else {
                                    c.in_loop = true;
                                    c.loop_count =
                                        LoopCount::Remaining((rem_after_enter - wraps) as u16);
                                    c.pos %= eff_loop_len;
                                }
                            } else {
                                c.clear();
                            }
                        }
                    }
                } else {
                    let wraps = (c.pos / seg_len_f) as u64;
                    match c.loop_count {
                        LoopCount::Infinite => {
                            c.pos %= seg_len_f;
                        }
                        LoopCount::Remaining(n) => {
                            if wraps > n as u64 {
                                c.clear();
                            } else {
                                c.loop_count = LoopCount::Remaining(n - wraps as u16);
                                c.pos %= seg_len_f;
                            }
                        }
                        LoopCount::None => {
                            c.clear();
                        }
                    }
                }
            }
        }

        (
            (left * MIX_GAIN).clamp(-1.0, 1.0),
            (right * MIX_GAIN).clamp(-1.0, 1.0),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EngineMode {
    Idle,
    TitleMusic,
    Game,
}

pub struct AudioEngine {
    mixer: PaulaMixer,
    hubbard: Option<HubbardPlayer>,
    hanlon: Option<HanlonPlayer>,
    fallback: FallbackAudio,
    mode: EngineMode,
    music_enabled: bool,
    sfx_enabled: bool,
    vbi_accum: f64,
    speech_playing: Arc<AtomicBool>,
}

impl AudioEngine {
    pub fn from_assets(audio: &AudioAssets, intro_hubbard: Option<&HubbardSongData>) -> Self {
        let speech_playing = Arc::new(AtomicBool::new(false));
        let hubbard = match (intro_hubbard, audio.popsam.as_ref()) {
            (Some(song), Some(popsam)) => Some(HubbardPlayer::new(song, popsam)),
            _ => None,
        };
        let hanlon = if audio.gmusic1.is_some() || audio.gwords.is_some() {
            Some(HanlonPlayer::new(
                audio.gmusic1.clone(),
                audio.gwords.clone(),
                Arc::clone(&speech_playing),
            ))
        } else {
            None
        };
        Self {
            mixer: PaulaMixer::new(),
            hubbard,
            hanlon,
            fallback: FallbackAudio::new(),
            mode: EngineMode::Idle,
            music_enabled: true,
            sfx_enabled: true,
            vbi_accum: 0.0,
            speech_playing,
        }
    }

    pub fn from_pack(pack: &AssetPack) -> Self {
        Self::from_assets(
            &pack.audio,
            pack.presentation.intro.as_ref().map(|i| &i.hubbard),
        )
    }

    pub fn new_fallback() -> Self {
        Self {
            mixer: PaulaMixer::new(),
            hubbard: None,
            hanlon: None,
            fallback: FallbackAudio::new(),
            mode: EngineMode::Idle,
            music_enabled: true,
            sfx_enabled: true,
            vbi_accum: 0.0,
            speech_playing: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn apply_command(&mut self, cmd: AudioCommand) {
        match cmd {
            AudioCommand::PlayTitleMusic => {
                if let Some(ref mut hanlon) = self.hanlon {
                    hanlon.stop_all();
                }
                self.fallback.stop_all();
                self.mixer.stop_all();
                self.speech_playing.store(false, Ordering::Release);
                self.mode = EngineMode::TitleMusic;
                if let Some(ref mut hubbard) = self.hubbard {
                    hubbard.reset();
                }
            }
            AudioCommand::StopTitleMusic => {
                if self.mode == EngineMode::TitleMusic {
                    self.mode = EngineMode::Idle;
                    self.mixer.stop_role(ChannelRole::Hubbard);
                }
            }
            AudioCommand::StartGameMusic => {
                self.mixer.stop_role(ChannelRole::Hubbard);
                self.mode = EngineMode::Game;
                if let Some(ref mut hanlon) = self.hanlon {
                    hanlon.start_music();
                }
            }
            AudioCommand::SetMusicEnabled(enabled) => {
                self.music_enabled = enabled;
                if !enabled {
                    self.mixer.stop_role(ChannelRole::Hubbard);
                    self.mixer.stop_role(ChannelRole::Music);
                }
            }
            AudioCommand::SetSfxEnabled(enabled) => {
                self.sfx_enabled = enabled;
                if !enabled {
                    self.mixer.stop_role(ChannelRole::Sfx);
                    self.mixer.stop_role(ChannelRole::Heartbeat);
                    if let Some(ref mut hanlon) = self.hanlon {
                        hanlon.clear_pending_sfx();
                    }
                    self.fallback.clear_pending();
                }
            }
            AudioCommand::TriggerSfx(sfx) => {
                if !self.sfx_enabled {
                    return;
                }
                if self.hanlon.as_ref().is_some_and(HanlonPlayer::has_gmusic1) {
                    if let Some(ref mut hanlon) = self.hanlon {
                        hanlon.queue_sfx(sfx);
                    }
                } else {
                    self.fallback.trigger_sfx(&mut self.mixer, sfx);
                }
            }
            AudioCommand::SetHeartbeat {
                own_pop,
                enemy_pop,
                muted,
            } => {
                if self.hanlon.as_ref().is_some_and(HanlonPlayer::has_gmusic1) {
                    if let Some(ref mut hanlon) = self.hanlon {
                        hanlon.set_heartbeat(own_pop, enemy_pop, muted);
                    }
                } else {
                    self.fallback.set_heartbeat(own_pop, enemy_pop, muted);
                }
            }
            AudioCommand::SpeakVictory(seq) => {
                if let Some(ref mut hanlon) = self.hanlon {
                    hanlon.queue_speech(&mut self.mixer, seq);
                } else {
                    self.speech_playing.store(false, Ordering::Release);
                }
            }
            AudioCommand::StopAll => {
                self.mode = EngineMode::Idle;
                self.mixer.stop_all();
                if let Some(ref mut hubbard) = self.hubbard {
                    hubbard.reset();
                }
                if let Some(ref mut hanlon) = self.hanlon {
                    hanlon.stop_all();
                }
                self.fallback.stop_all();
                self.speech_playing.store(false, Ordering::Release);
            }
        }
    }

    pub fn step_vbi(&mut self) {
        let speech_active = if let Some(ref mut hanlon) = self.hanlon {
            hanlon.step_speech(&mut self.mixer)
        } else {
            false
        };
        if speech_active {
            return;
        }

        match self.mode {
            EngineMode::TitleMusic => {
                if self.music_enabled {
                    if let Some(ref mut hubbard) = self.hubbard {
                        hubbard.step_vbi(&mut self.mixer);
                    }
                }
            }
            EngineMode::Game => {
                if self.hanlon.as_ref().is_some_and(HanlonPlayer::has_gmusic1) {
                    if let Some(ref mut hanlon) = self.hanlon {
                        hanlon.step_vbi(
                            &mut self.mixer,
                            self.music_enabled,
                            self.sfx_enabled,
                        );
                    }
                } else {
                    self.fallback.step_vbi(&mut self.mixer, self.sfx_enabled);
                }
            }
            EngineMode::Idle => {
                if self.hanlon.as_ref().is_some_and(HanlonPlayer::has_gmusic1) {
                    if let Some(ref mut hanlon) = self.hanlon {
                        hanlon.step_vbi(&mut self.mixer, false, self.sfx_enabled);
                    }
                } else {
                    self.fallback.step_vbi(&mut self.mixer, self.sfx_enabled);
                }
            }
        }
    }

    /// Renders interleaved stereo `f32` samples (`[L, R, L, R, ...]`).
    /// If `out.len()` is odd, the trailing sample is set to `0.0`.
    pub fn render_stereo(&mut self, out: &mut [f32]) {
        let frames = out.len() / 2;
        for i in 0..frames {
            self.vbi_accum += VBI_HZ;
            while self.vbi_accum >= OUTPUT_SAMPLE_RATE as f64 {
                self.vbi_accum -= OUTPUT_SAMPLE_RATE as f64;
                self.step_vbi();
            }
            let synth_bufs = self
                .hubbard
                .as_ref()
                .map_or(&EMPTY_SYNTH_BUFS, HubbardPlayer::synth_bufs);
            let (l, r) = self.mixer.render_frame(synth_bufs);
            out[i * 2] = l;
            out[i * 2 + 1] = r;
        }
        if !out.len().is_multiple_of(2) {
            out[out.len() - 1] = 0.0;
        }
    }

    pub fn is_speech_playing(&self) -> bool {
        self.speech_playing.load(Ordering::Acquire)
    }

    pub fn speech_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.speech_playing)
    }

    pub fn mixer(&self) -> &PaulaMixer {
        &self.mixer
    }

    pub fn mixer_mut(&mut self) -> &mut PaulaMixer {
        &mut self.mixer
    }

    pub fn hubbard(&self) -> Option<&HubbardPlayer> {
        self.hubbard.as_ref()
    }

    pub fn hanlon(&self) -> Option<&HanlonPlayer> {
        self.hanlon.as_ref()
    }

    pub fn fallback(&self) -> &FallbackAudio {
        &self.fallback
    }
}

struct SdlAudioCallbackState {
    engine: AudioEngine,
    rx: mpsc::Receiver<AudioCommand>,
    scratch: Vec<f32>,
}

impl AudioCallback<f32> for SdlAudioCallbackState {
    fn callback(&mut self, stream: &mut AudioStream, requested: i32) {
        while let Ok(cmd) = self.rx.try_recv() {
            self.engine.apply_command(cmd);
        }
        let frames = requested.max(0) as usize / 2;
        if frames == 0 {
            return;
        }
        let sample_count = frames * 2;
        if self.scratch.len() < sample_count {
            self.scratch.resize(sample_count, 0.0);
        }
        self.engine
            .render_stereo(&mut self.scratch[..sample_count]);
        let _ = stream.put_data_f32(&self.scratch[..sample_count]);
    }
}

pub struct SdlAudioOutput {
    stream: AudioStreamWithCallback<SdlAudioCallbackState>,
    handle: AudioHandle,
}

impl SdlAudioOutput {
    pub fn open(
        audio_subsystem: &sdl3::AudioSubsystem,
        engine: AudioEngine,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let handle = AudioHandle {
            tx,
            speech_playing: engine.speech_flag(),
        };
        let spec = AudioSpec {
            freq: Some(OUTPUT_SAMPLE_RATE as i32),
            channels: Some(2),
            format: Some(AudioFormat::f32_sys()),
        };
        let cb_state = SdlAudioCallbackState {
            engine,
            rx,
            scratch: vec![0.0f32; 4096],
        };
        let stream = audio_subsystem
            .open_playback_stream(&spec, cb_state)
            .map_err(|e| e.to_string())?;
        let output = Self { stream, handle };
        output.stream.resume().map_err(|e| e.to_string())?;
        Ok(output)
    }

    pub fn handle(&self) -> AudioHandle {
        self.handle.clone()
    }

    pub fn pause(&self) -> Result<(), String> {
        self.stream.pause().map_err(|e| e.to_string())
    }

    pub fn resume(&self) -> Result<(), String> {
        self.stream.resume().map_err(|e| e.to_string())
    }
}

impl Drop for SdlAudioOutput {
    fn drop(&mut self) {
        // sdl3 0.24.0's AudioStreamWithCallback::drop frees callback userdata before
        // destroying the underlying SDL_AudioStream. Pause and clear the C callback under
        // SDL's stream lock first so no audio thread can dereference dropped userdata.
        let _ = self.stream.pause();
        unsafe {
            sdl3::sys::audio::SDL_SetAudioStreamGetCallback(
                self.stream.raw(),
                None,
                std::ptr::null_mut(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pop_assets::{
        parse_hanlon_bank, parse_intro_hunk, parse_popsam, AdfImage, HanlonBank, HanlonNote,
        HanlonOrder, HanlonSample,
    };
    use std::path::PathBuf;

    fn local_adf_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
            "../../../Populous-Populous-The-Promised-Lands_Amiga_EN/Populous & Populous - The Promised Lands.adf",
        )
    }

    fn synth_hanlon_for_priority_and_loop() -> HanlonBank {
        let mut pattern_lengths = [64u16; 64];
        pattern_lengths[0] = 64;
        let mut patterns = vec![b' '; 0x1000];
        // Row 0 plays note 0 ('A') on Ch 2 and Ch 3 at low music volume (18).
        patterns[2 * 64] = b'A';
        patterns[3 * 64] = b'A';
        let mut notes = vec![
            HanlonNote {
                period: 400,
                len_bytes: 2000,
                vol_pri: 18,
                sample_idx: 0,
                loop_cycles: 0,
                is_stub: false,
            };
            0x4e
        ];
        // Earthquake note 0x4c: vol 51, loop_cycles 5, sample 1 with loop_offset = 64
        notes[0x4c] = HanlonNote {
            period: 357,
            len_bytes: 256,
            vol_pri: 51,
            sample_idx: 1,
            loop_cycles: 5,
            is_stub: false,
        };
        // Quiet SFX 0x4d: vol 20
        notes[0x4d] = HanlonNote {
            period: 500,
            len_bytes: 200,
            vol_pri: 20,
            sample_idx: 0,
            loop_cycles: 0,
            is_stub: false,
        };
        // Heartbeat lub/dub on Ch 0
        notes[0x47] = HanlonNote {
            period: 357,
            len_bytes: 64,
            vol_pri: 30,
            sample_idx: 0,
            loop_cycles: 0,
            is_stub: false,
        };
        notes[0x48] = HanlonNote {
            period: 325,
            len_bytes: 64,
            vol_pri: 41,
            sample_idx: 0,
            loop_cycles: 0,
            is_stub: false,
        };
        let samples = vec![
            HanlonSample {
                len_bytes: 2000,
                loop_offset: 2000,
                u2: 0,
                u3: 0,
                pcm: (0..2000).map(|i| ((i * 7) % 120) as i8 - 60).collect(),
            },
            HanlonSample {
                len_bytes: 256,
                loop_offset: 64,
                u2: 0,
                u3: 0,
                pcm: (0..256)
                    .map(|i| if i < 64 { 20 } else { ((i * 11) % 120) as i8 - 60 })
                    .collect(),
            },
        ];
        HanlonBank {
            pattern_lengths,
            orders: vec![HanlonOrder {
                pattern_id: 0,
                repeat: 1,
            }],
            patterns,
            notes,
            samples,
            trailer: pop_assets::HANLON_TRAILER_MAGIC,
        }
    }

    fn synth_gwords_with_stubs() -> HanlonBank {
        let notes = vec![
            HanlonNote {
                period: 357,
                len_bytes: 512,
                vol_pri: 64,
                sample_idx: 0,
                loop_cycles: 0,
                is_stub: false,
            },
            HanlonNote {
                period: 357,
                len_bytes: 2,
                vol_pri: 64,
                sample_idx: 1,
                loop_cycles: 0,
                is_stub: true,
            },
            HanlonNote {
                period: 357,
                len_bytes: 4,
                vol_pri: 64,
                sample_idx: 1,
                loop_cycles: 0,
                is_stub: true,
            },
            HanlonNote {
                period: 357,
                len_bytes: 2,
                vol_pri: 64,
                sample_idx: 1,
                loop_cycles: 0,
                is_stub: true,
            },
        ];
        let samples = vec![
            HanlonSample {
                len_bytes: 512,
                loop_offset: 512,
                u2: 0,
                u3: 0,
                pcm: (0..512).map(|i| ((i * 13) % 100) as i8 - 50).collect(),
            },
            HanlonSample {
                len_bytes: 4,
                loop_offset: 4,
                u2: 0,
                u3: 0,
                pcm: vec![0, 0, 0, 0],
            },
        ];
        HanlonBank {
            pattern_lengths: [64; 64],
            orders: vec![],
            patterns: vec![b' '; 0x1000],
            notes,
            samples,
            trailer: pop_assets::HANLON_TRAILER_MAGIC,
        }
    }

    #[test]
    fn heartbeat_tempo_and_zero_pop_safety() {
        assert_eq!(hanlon::compute_heartbeat_timing(0, 100), (0, 1));
        assert_eq!(hanlon::compute_heartbeat_timing(-5, 100), (0, 1));
        assert_eq!(hanlon::compute_heartbeat_timing(100, 100), (48, 16));
        assert_eq!(hanlon::compute_heartbeat_timing(10, 220), (7, 2));
        assert_eq!(hanlon::compute_heartbeat_timing(10, 500), (7, 2));
        assert_eq!(hanlon::compute_heartbeat_timing(100, 0), (50, 16));
    }

    #[test]
    fn hanlon_heartbeat_fires_dub_and_lub_on_channel_0() {
        let audio = AudioAssets {
            popsam: None,
            gmusic1: Some(synth_hanlon_for_priority_and_loop()),
            gwords: None,
            gwords_stubbed: false,
        };
        let mut engine = AudioEngine::from_assets(&audio, None);
        engine.apply_command(AudioCommand::SetHeartbeat {
            own_pop: 100,
            enemy_pop: 100,
            muted: false,
        });
        // period=48, gap=16 => dub at VBI 32, lub at VBI 48.
        for _ in 0..31 {
            engine.step_vbi();
        }
        assert!(!engine.mixer().is_active(0));
        engine.step_vbi();
        assert!(engine.mixer().is_active(0));
        assert_eq!(engine.mixer().channel_priority(0), 41); // dub
        assert_eq!(engine.mixer().channel_period(0), 325);
        // Render 1 VBI (20 ms) so the 64-byte dub (~5.9 ms) finishes naturally, then run 15 more VBIs.
        let mut scratch = vec![0.0f32; 882 * 2];
        engine.render_stereo(&mut scratch);
        for _ in 0..15 {
            engine.step_vbi();
        }
        assert!(engine.mixer().is_active(0));
        assert_eq!(engine.mixer().channel_priority(0), 30);
        assert_eq!(engine.mixer().channel_period(0), 357);
    }

    #[test]
    fn hanlon_volume_priority_and_earthquake_loop_fix() {
        let audio = AudioAssets {
            popsam: None,
            gmusic1: Some(synth_hanlon_for_priority_and_loop()),
            gwords: None,
            gwords_stubbed: false,
        };
        let mut engine = AudioEngine::from_assets(&audio, None);
        engine.apply_command(AudioCommand::StartGameMusic);
        engine.step_vbi(); // plays music note 0 (vol 18) on Ch 2+3

        assert!(engine.mixer().is_active(2));
        assert!(engine.mixer().is_active(3));
        assert_eq!(engine.mixer().channel_priority(2), 18);
        assert_eq!(engine.mixer().channel_priority(3), 18);

        // Trigger Earthquake 0x4c (vol 51, loop_cycles 5, loop_offset 64)
        engine.apply_command(AudioCommand::TriggerSfx(SfxId::Earthquake));
        engine.step_vbi();

        assert_eq!(engine.mixer().channel_priority(2), 51);
        assert_eq!(engine.mixer().channel_priority(3), 51);
        assert_eq!(
            engine.mixer().channel_loop_bounds(2),
            (64, 192, LoopCount::Remaining(5))
        );
        assert_eq!(
            engine.hanlon().unwrap().music_countdown(),
            40,
            "SFX must duck music tempo from 10 to 40 VBIs"
        );

        // Lower-volume SFX (0x4d, vol 20) must NOT preempt vol 51 on Ch 2+3
        engine.apply_command(AudioCommand::TriggerSfx(SfxId::PlaceMagnet));
        engine.step_vbi();
        assert_eq!(engine.mixer().channel_priority(2), 51);
        assert_eq!(engine.mixer().channel_priority(3), 51);

        // Render enough frames to traverse initial pass + all 5 loop passes cleanly without panic
        let mut pcm = vec![0.0f32; 44_100 * 2];
        engine.render_stereo(&mut pcm);
        assert!(pcm.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
        assert!(pcm.iter().any(|&s| s.abs() > 1e-4));
        assert!(!engine.mixer().is_active(2), "counted loop must terminate");
    }

    #[test]
    fn gwords_skips_stubbed_notes_cleanly() {
        let audio = AudioAssets {
            popsam: None,
            gmusic1: None,
            gwords: Some(synth_gwords_with_stubs()),
            gwords_stubbed: true,
        };
        let mut engine = AudioEngine::from_assets(&audio, None);
        assert!(!engine.is_speech_playing());

        engine.apply_command(AudioCommand::SpeakVictory(vec![0, 1, 3]));
        assert!(
            engine.is_speech_playing(),
            "note 0 is playable so speech flag must go true immediately"
        );

        // Render past note 0 (~512 bytes @ 9935 Hz = ~51.5 ms, plus plenty of slack)
        let mut pcm = vec![0.0f32; 4410 * 2];
        engine.render_stereo(&mut pcm);
        assert!(pcm.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
        assert!(pcm.iter().any(|&s| s.abs() > 1e-4));
        assert!(
            !engine.is_speech_playing(),
            "after note 0 ends, stubbed notes 1 and 3 must be skipped and speech flag cleared"
        );

        // All-stub sequence stays false cleanly
        engine.apply_command(AudioCommand::SpeakVictory(vec![1, 2, 3]));
        assert!(!engine.is_speech_playing());
    }

    #[test]
    fn music_and_sfx_mute_are_independent() {
        let audio = AudioAssets {
            popsam: None,
            gmusic1: Some(synth_hanlon_for_priority_and_loop()),
            gwords: None,
            gwords_stubbed: false,
        };
        let mut engine = AudioEngine::from_assets(&audio, None);
        engine.apply_command(AudioCommand::StartGameMusic);
        engine.step_vbi();
        assert_eq!(engine.mixer().channel_role(2), ChannelRole::Music);

        engine.apply_command(AudioCommand::SetMusicEnabled(false));
        assert!(!engine.mixer().is_active(2));

        engine.apply_command(AudioCommand::TriggerSfx(SfxId::Earthquake));
        engine.step_vbi();
        assert_eq!(engine.mixer().channel_role(2), ChannelRole::Sfx);

        engine.apply_command(AudioCommand::SetSfxEnabled(false));
        assert!(!engine.mixer().is_active(2));
    }

    #[test]
    fn hubbard_and_fallback_generate_nonzero_pcm() {
        // 1. DOS-only procedural fallback SFX & heartbeat
        let mut fb = AudioEngine::new_fallback();
        fb.apply_command(AudioCommand::TriggerSfx(SfxId::Earthquake));
        fb.apply_command(AudioCommand::SetHeartbeat {
            own_pop: 100,
            enemy_pop: 200,
            muted: false,
        });
        let mut fb_pcm = vec![0.0f32; 4410 * 2];
        fb.render_stereo(&mut fb_pcm);
        assert!(fb_pcm
            .iter()
            .all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
        assert!(
            fb_pcm.iter().any(|&s| s.abs() > 1e-4),
            "fallback SFX must render nonzero PCM"
        );

        // 2. Hubbard Song 0 gated on local Amiga ADF
        let adf_path = local_adf_path();
        if !adf_path.exists() {
            return;
        }
        let adf_bytes = std::fs::read(&adf_path).unwrap();
        let adf = AdfImage::parse(&adf_bytes).unwrap();
        let popsam = parse_popsam(&adf.read_file("popsam").unwrap()).unwrap();
        let intro = parse_intro_hunk(&adf.read_file("populous").unwrap()).unwrap();
        let gmusic1 = parse_hanlon_bank(&adf.read_file("gmusic1").unwrap()).unwrap();
        let gwords = parse_hanlon_bank(&adf.read_file("gwords").unwrap()).unwrap();

        let audio = AudioAssets {
            popsam: Some(popsam),
            gmusic1: Some(gmusic1),
            gwords: Some(gwords),
            gwords_stubbed: true,
        };
        let mut engine = AudioEngine::from_assets(&audio, Some(&intro.hubbard));
        engine.apply_command(AudioCommand::PlayTitleMusic);
        let mut pcm = vec![0.0f32; 4410 * 2];
        engine.render_stereo(&mut pcm);
        assert!(pcm.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
        assert!(
            pcm.iter().any(|&s| s.abs() > 1e-4),
            "Hubbard Song 0 must render nonzero PCM"
        );
    }
}
