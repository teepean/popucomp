use std::collections::BTreeMap;

use pop_sim::types::{LevelRecord, WorldParams};

use crate::hunk::{
    detect_populous_prg_layout, parse_amiga_hunk, HunkSectionKind, PopulousPrgLayout,
    POPULOUS_PRG_FONT_LEN, POPULOUS_PRG_ICONS_LEN,
};
use crate::planar::{
    decode_amiga_chunk_interleaved, decode_amiga_monster_32x32, decode_amiga_planar_seq,
    decode_amiga_row_interleaved, decode_amiga_sprite_16x16, decode_amiga_sprite_16x32,
    decode_amiga_tile_32x24, decode_font_glyph_8x8, decode_unmasked_icon_16x16, Palette, Surface,
};
use crate::pp20::unpack_hunk_if_packed;
use crate::AssetError;

pub const AMIGA_LAND_HEADER_LEN: usize = 114;
pub const AMIGA_LAND_TILE_COUNT: usize = 70;
pub const AMIGA_LAND_BASE_LEN: usize = AMIGA_LAND_HEADER_LEN + AMIGA_LAND_TILE_COUNT * 480;
pub const AMIGA_LAND_EDITOR_FOOTER_LEN: usize = 160;
pub const HANLON_TRAILER_MAGIC: u16 = 0x1b39;
pub const HANLON_STUB_MAX_BYTES: u16 = 4;

const INTRO_ACTORS_OFF: usize = 0x0000;
const INTRO_ACTOR_SPRITE_TBL_OFF: usize = 0x0100;
const INTRO_ACTOR_BUILD_TBL_OFF: usize = 0x0149;
const INTRO_LETTER_INDICES_OFF: usize = 0x0170;
const INTRO_SCRIPTS_START: usize = 0x1272;
const INTRO_SCRIPTS_END: usize = 0x15b6;
const INTRO_SCRIPT_PTRS_OFF: usize = 0x15b6;
const INTRO_CREDITS_OFF: usize = 0x1dce;
const INTRO_CREDITS_LEN: usize = 402;
const INTRO_DITHER_OFF: usize = 0x1f62;
const INTRO_GOD_GOOD_OFF: usize = 0x4026;
const INTRO_GOD_EVIL_OFF: usize = 0x4826;
const INTRO_BANNER_OFF: usize = 0x5a0c;
const INTRO_MAP_TERRAIN_OFF: usize = 0x640c;
const INTRO_MAP_OBJECT_OFF: usize = 0x6470;
const INTRO_MAP_HEIGHT_OFF: usize = 0x64d4;
const HUBBARD_BASE_OFF: usize = 0x2f98;
const HUBBARD_SEMITONE_REL: usize = 0x59a;
const HUBBARD_SYNTH_REL: usize = 0x5fc;
const HUBBARD_INST_REL: usize = 0x608;
const HUBBARD_VIB_REL: usize = 0x808;
const HUBBARD_SONG0_REL: usize = 0x86e;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmigaLandFile {
    pub params: WorldParams,
    pub tiles: Vec<Surface>,
    pub had_editor_footer: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopsamSample {
    pub sample_rate: u16,
    pub pcm: Vec<i8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopsamBank {
    pub samples: Vec<PopsamSample>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubbardInstrument {
    pub sample_idx: Option<usize>,
    pub loop_bytes: i32,
    pub len_words: u16,
    pub base_period: u16,
    pub volume: u16,
    pub vib_div: u16,
    pub vib_off: u16,
    pub pwm_hi: u16,
    pub pwm_lo: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubbardSongData {
    pub speed: u8,
    pub semitone_table: [u16; 49],
    pub synth_buf_offsets: [u32; 3],
    pub instruments: Vec<HubbardInstrument>,
    pub vibrato_table: Vec<i8>,
    pub orders: [Vec<usize>; 4],
    pub patterns: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HanlonOrder {
    pub pattern_id: u16,
    pub repeat: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HanlonNote {
    pub period: u16,
    pub len_bytes: u16,
    pub vol_pri: i8,
    pub sample_idx: i8,
    pub loop_cycles: u16,
    pub is_stub: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HanlonSample {
    pub len_bytes: u16,
    pub loop_offset: u16,
    pub u2: u16,
    pub u3: u16,
    pub pcm: Vec<i8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HanlonBank {
    pub pattern_lengths: [u16; 64],
    pub orders: Vec<HanlonOrder>,
    pub patterns: Vec<u8>,
    pub notes: Vec<HanlonNote>,
    pub samples: Vec<HanlonSample>,
    pub trailer: u16,
}

impl HanlonBank {
    pub fn has_stubbed_speech(&self) -> bool {
        self.notes.iter().skip(1).take(9).any(|n| n.is_stub)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntroActorInit {
    pub flags: i16,
    pub pc: i16,
    pub step: i16,
    pub move_delta: i16,
    pub tile: i16,
    pub dir_or_state: i16,
    pub sprite_base: i16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntroBinaryData {
    pub map_terrain: [u8; 100],
    pub map_object: [u8; 100],
    pub map_height: [u8; 100],
    pub actors: Vec<IntroActorInit>,
    pub actor_sprite_table: Vec<u8>,
    pub actor_build_table: Vec<u8>,
    pub letter_indices: [u16; 8],
    pub banner_sprites: Vec<Surface>,
    pub god_good: Surface,
    pub god_evil: Surface,
    pub dither_masks: [u16; 22],
    pub scripts: Vec<Vec<u8>>,
    pub credits: Vec<String>,
    pub hubbard: HubbardSongData,
}

fn read_u16_be(bytes: &[u8], off: usize) -> Result<u16, AssetError> {
    let s = bytes
        .get(off..off + 2)
        .ok_or_else(|| AssetError::InvalidFormat(format!("truncated u16 BE at 0x{off:x}")))?;
    Ok(u16::from_be_bytes([s[0], s[1]]))
}

fn read_i16_be(bytes: &[u8], off: usize) -> Result<i16, AssetError> {
    Ok(read_u16_be(bytes, off)? as i16)
}

fn read_u32_be(bytes: &[u8], off: usize) -> Result<u32, AssetError> {
    let s = bytes
        .get(off..off + 4)
        .ok_or_else(|| AssetError::InvalidFormat(format!("truncated u32 BE at 0x{off:x}")))?;
    Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_i32_be(bytes: &[u8], off: usize) -> Result<i32, AssetError> {
    Ok(read_u32_be(bytes, off)? as i32)
}

fn slice_checked<'a>(bytes: &'a [u8], off: usize, len: usize, label: &str) -> Result<&'a [u8], AssetError> {
    let end = off
        .checked_add(len)
        .ok_or_else(|| AssetError::InvalidFormat(format!("{label}: offset overflow")))?;
    bytes
        .get(off..end)
        .ok_or_else(|| AssetError::InvalidFormat(format!("{label}: truncated at 0x{off:x}..0x{end:x}")))
}

pub fn world_params_match(a: &WorldParams, b: &WorldParams) -> bool {
    a.walker_drain == b.walker_drain
        && a.pop_growth == b.pop_growth
        && a.mana_gen == b.mana_gen
        && a.weapon_rating == b.weapon_rating
        && a.bldg_kill_mana == b.bldg_kill_mana
        && a.kill_mana == b.kill_mana
        && a.minimap_colors == b.minimap_colors
}

/// Matches an Amiga 114-byte world header against a catalog of `WorldParams`,
/// preferring an exact match including `spr_id` before falling back to a
/// gameplay-parameter-only match.
pub fn match_world_index(header: &WorldParams, worlds: &[WorldParams]) -> Option<usize> {
    worlds
        .iter()
        .position(|w| world_params_match(header, w) && header.spr_id == w.spr_id)
        .or_else(|| worlds.iter().position(|w| world_params_match(header, w)))
}

pub fn parse_land_file(bytes: &[u8]) -> Result<AmigaLandFile, AssetError> {
    let had_editor_footer = if bytes.len() == AMIGA_LAND_BASE_LEN {
        false
    } else if bytes.len() == AMIGA_LAND_BASE_LEN + AMIGA_LAND_EDITOR_FOOTER_LEN {
        true
    } else {
        return Err(AssetError::InvalidFormat(format!(
            "Amiga land file expected {AMIGA_LAND_BASE_LEN} or {} bytes, got {}",
            AMIGA_LAND_BASE_LEN + AMIGA_LAND_EDITOR_FOOTER_LEN,
            bytes.len()
        )));
    };

    let walker_drain = read_i16_be(bytes, 0x00)?;
    let mut pop_growth = [0i16; 11];
    let mut mana_gen = [0i16; 11];
    let mut weapon_rating = [0i16; 11];
    let mut bldg_kill_mana = [0i16; 11];
    for i in 0..11 {
        pop_growth[i] = read_i16_be(bytes, 0x02 + i * 2)?;
        mana_gen[i] = read_i16_be(bytes, 0x18 + i * 2)?;
        weapon_rating[i] = read_i16_be(bytes, 0x2e + i * 2)?;
        bldg_kill_mana[i] = read_i16_be(bytes, 0x44 + i * 2)?;
    }
    let kill_mana = [
        read_i16_be(bytes, 0x5a)?,
        read_i16_be(bytes, 0x5c)?,
        read_i16_be(bytes, 0x5e)?,
    ];
    let mut minimap_colors = [0u8; 16];
    minimap_colors.copy_from_slice(&bytes[0x60..0x70]);
    let spr_id = read_i16_be(bytes, 0x70)?;

    let params = WorldParams {
        walker_drain,
        pop_growth,
        mana_gen,
        weapon_rating,
        bldg_kill_mana,
        kill_mana,
        minimap_colors,
        spr_id,
        name: String::new(),
    };

    let mut tiles = Vec::with_capacity(AMIGA_LAND_TILE_COUNT);
    for i in 0..AMIGA_LAND_TILE_COUNT {
        let off = AMIGA_LAND_HEADER_LEN + i * 480;
        tiles.push(decode_amiga_tile_32x24(&bytes[off..off + 480])?);
    }

    Ok(AmigaLandFile {
        params,
        tiles,
        had_editor_footer,
    })
}

pub fn parse_sprites_file(bytes: &[u8]) -> Result<Vec<Surface>, AssetError> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(160) {
        return Err(AssetError::InvalidFormat(format!(
            "Amiga sprites file length {} is not a positive multiple of 160",
            bytes.len()
        )));
    }
    let count = bytes.len() / 160;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        out.push(decode_amiga_sprite_16x16(&bytes[i * 160..(i + 1) * 160])?);
    }
    Ok(out)
}

pub fn parse_spr320_file(bytes: &[u8]) -> Result<Vec<Surface>, AssetError> {
    if bytes.len() != 13 * 640 {
        return Err(AssetError::InvalidFormat(format!(
            "Amiga spr_320.dat expected {} bytes, got {}",
            13 * 640,
            bytes.len()
        )));
    }
    let mut out = Vec::with_capacity(13);
    for i in 0..13 {
        out.push(decode_amiga_monster_32x32(&bytes[i * 640..(i + 1) * 640])?);
    }
    Ok(out)
}

pub fn parse_mouths_pic(bytes: &[u8]) -> Result<Vec<Surface>, AssetError> {
    if bytes.len() != 6 * 840 {
        return Err(AssetError::InvalidFormat(format!(
            "Amiga mouths.pic expected {} bytes, got {}",
            6 * 840,
            bytes.len()
        )));
    }
    let mut out = Vec::with_capacity(6);
    for i in 0..6 {
        out.push(decode_amiga_row_interleaved(
            &bytes[i * 840..(i + 1) * 840],
            48,
            35,
            4,
        )?);
    }
    Ok(out)
}

pub fn parse_pic_4plane(bytes: &[u8]) -> Result<(Surface, Option<Palette>), AssetError> {
    match bytes.len() {
        32_000 => Ok((decode_amiga_planar_seq(bytes, 320, 200, 4)?, None)),
        32_032 => {
            let surf = decode_amiga_planar_seq(&bytes[..32_000], 320, 200, 4)?;
            let pal = Palette::from_amiga_12bit_bytes(&bytes[32_000..])?;
            Ok((surf, Some(pal)))
        }
        other => Err(AssetError::InvalidFormat(format!(
            "Amiga 4-plane pic expected 32000 or 32032 bytes, got {other}"
        ))),
    }
}

pub fn parse_load_pic(bytes: &[u8]) -> Result<(Surface, Palette), AssetError> {
    if bytes.len() != 40_064 {
        return Err(AssetError::InvalidFormat(format!(
            "Amiga load.pic expected 40064 bytes, got {}",
            bytes.len()
        )));
    }
    let surf = decode_amiga_planar_seq(&bytes[..40_000], 320, 200, 5)?;
    let pal = Palette::from_amiga_12bit_bytes(&bytes[40_000..])?;
    Ok((surf, pal))
}

pub fn parse_font_dat(bytes: &[u8]) -> Result<Vec<Surface>, AssetError> {
    if bytes.len() != 110 * 40 {
        return Err(AssetError::InvalidFormat(format!(
            "Amiga font.dat expected {} bytes, got {}",
            110 * 40,
            bytes.len()
        )));
    }
    let mut out = Vec::with_capacity(110);
    for i in 0..110 {
        out.push(decode_font_glyph_8x8(&bytes[i * 40..(i + 1) * 40])?);
    }
    Ok(out)
}

pub fn parse_level_dat_be(bytes: &[u8]) -> Result<Vec<LevelRecord>, AssetError> {
    if bytes.len() != 99 * 10 {
        return Err(AssetError::InvalidFormat(format!(
            "Amiga level.dat expected {} bytes, got {}",
            99 * 10,
            bytes.len()
        )));
    }
    let mut out = Vec::with_capacity(99);
    for i in 0..99 {
        let r = &bytes[i * 10..(i + 1) * 10];
        out.push(LevelRecord {
            evil_aggression_inv: r[0],
            evil_rate_inv: r[1],
            evil_6bit_powers: r[2],
            good_6bit_powers: r[3],
            game_options: r[4],
            world_idx: r[5],
            good_start_pop: r[6],
            evil_start_pop: r[7],
            seed_base: u16::from_be_bytes([r[8], r[9]]),
        });
    }
    Ok(out)
}

pub fn parse_embedded_prg_media(
    prg_bytes: &[u8],
) -> Result<(PopulousPrgLayout, Vec<Surface>, Vec<Surface>), AssetError> {
    let unpacked = unpack_hunk_if_packed(prg_bytes)?;
    let hunk = parse_amiga_hunk(&unpacked)?;
    let layout = detect_populous_prg_layout(&hunk)?;
    let code = hunk
        .sections
        .first()
        .filter(|s| s.kind == HunkSectionKind::Code)
        .ok_or_else(|| AssetError::UnsupportedLayout("populous.prg missing Hunk 0 CODE".into()))?;

    let icons_raw = slice_checked(&code.data, layout.icons_off(), POPULOUS_PRG_ICONS_LEN, "prg icons")?;
    let font_raw = slice_checked(&code.data, layout.font_off(), POPULOUS_PRG_FONT_LEN, "prg font")?;

    let mut icons = Vec::with_capacity(30);
    for i in 0..30 {
        icons.push(decode_unmasked_icon_16x16(&icons_raw[i * 128..(i + 1) * 128])?);
    }
    let mut font = Vec::with_capacity(106);
    for i in 0..106 {
        font.push(decode_font_glyph_8x8(&font_raw[i * 40..(i + 1) * 40])?);
    }
    Ok((layout, icons, font))
}

pub fn parse_popsam(bytes: &[u8]) -> Result<PopsamBank, AssetError> {
    let mut pos = 0usize;
    let mut samples = Vec::new();
    while pos < bytes.len() {
        let len = read_u32_be(bytes, pos)? as usize;
        let sample_rate = read_u16_be(bytes, pos + 4)?;
        let pcm_slice = slice_checked(bytes, pos + 6, len, "popsam PCM")?;
        let pcm = pcm_slice.iter().map(|&b| b as i8).collect();
        samples.push(PopsamSample { sample_rate, pcm });
        pos += 6 + len;
    }
    if samples.len() != 8 {
        return Err(AssetError::InvalidFormat(format!(
            "popsam expected 8 sample records, got {}",
            samples.len()
        )));
    }
    Ok(PopsamBank { samples })
}

pub fn parse_hanlon_bank(bytes: &[u8]) -> Result<HanlonBank, AssetError> {
    if bytes.len() < 0x82 {
        return Err(AssetError::InvalidFormat("truncated Hanlon audio bank".into()));
    }
    let mut pattern_lengths = [0u16; 64];
    for (i, slot) in pattern_lengths.iter_mut().enumerate() {
        *slot = read_u16_be(bytes, i * 2)?;
    }

    let num_orders = read_u16_be(bytes, 0x80)? as usize;
    let mut pos = 0x82usize;
    let mut orders = Vec::with_capacity(num_orders);
    for _ in 0..num_orders {
        orders.push(HanlonOrder {
            pattern_id: read_u16_be(bytes, pos)?,
            repeat: read_u16_be(bytes, pos + 2)?,
        });
        pos += 4;
    }

    let pat_size = read_u32_be(bytes, pos)? as usize;
    pos += 4;
    let pat_raw = slice_checked(bytes, pos, pat_size, "Hanlon patterns")?;
    let keep = pat_size.min(0x1000);
    let patterns = pat_raw[..keep].to_vec();
    pos += pat_size;

    let num_notes = read_u16_be(bytes, pos)? as usize;
    pos += 2;
    let mut notes = Vec::with_capacity(num_notes);
    for _ in 0..num_notes {
        let nr = slice_checked(bytes, pos, 8, "Hanlon note entry")?;
        let period = u16::from_be_bytes([nr[0], nr[1]]);
        let len_bytes = u16::from_be_bytes([nr[2], nr[3]]);
        let vol_pri = nr[4] as i8;
        let sample_idx = nr[5] as i8;
        let loop_cycles = u16::from_be_bytes([nr[6], nr[7]]);
        notes.push(HanlonNote {
            period,
            len_bytes,
            vol_pri,
            sample_idx,
            loop_cycles,
            is_stub: len_bytes <= HANLON_STUB_MAX_BYTES,
        });
        pos += 8;
    }

    let num_samples = read_u16_be(bytes, pos)? as usize;
    pos += 2;
    let mut smp_headers = Vec::with_capacity(num_samples);
    for _ in 0..num_samples {
        let sr = slice_checked(bytes, pos, 8, "Hanlon sample header")?;
        smp_headers.push((
            u16::from_be_bytes([sr[0], sr[1]]),
            u16::from_be_bytes([sr[2], sr[3]]),
            u16::from_be_bytes([sr[4], sr[5]]),
            u16::from_be_bytes([sr[6], sr[7]]),
        ));
        pos += 8;
    }

    let pcm_bytes_len = read_u32_be(bytes, pos)? as usize;
    pos += 4;
    let pcm_raw = slice_checked(bytes, pos, pcm_bytes_len, "Hanlon PCM")?;
    pos += pcm_bytes_len;

    let mut samples = Vec::with_capacity(num_samples);
    let mut pcm_off = 0usize;
    for (len_bytes, loop_offset, u2, u3) in smp_headers {
        let pcm_slice = slice_checked(pcm_raw, pcm_off, len_bytes as usize, "Hanlon sample slice")?;
        samples.push(HanlonSample {
            len_bytes,
            loop_offset,
            u2,
            u3,
            pcm: pcm_slice.iter().map(|&b| b as i8).collect(),
        });
        pcm_off += len_bytes as usize;
    }

    let trailer = read_u16_be(bytes, pos)?;
    if trailer != HANLON_TRAILER_MAGIC {
        return Err(AssetError::InvalidFormat(format!(
            "invalid Hanlon trailer magic 0x{trailer:04x} (expected 0x{HANLON_TRAILER_MAGIC:04x})"
        )));
    }
    if pos + 2 != bytes.len() {
        return Err(AssetError::InvalidFormat(format!(
            "unexpected trailing bytes in Hanlon bank ({} extra)",
            bytes.len() - (pos + 2)
        )));
    }

    Ok(HanlonBank {
        pattern_lengths,
        orders,
        patterns,
        notes,
        samples,
        trailer,
    })
}

fn parse_hubbard_song0(code: &[u8]) -> Result<HubbardSongData, AssetError> {
    let base = HUBBARD_BASE_OFF;
    let mut semitone_table = [0u16; 49];
    for (i, slot) in semitone_table.iter_mut().enumerate() {
        *slot = read_u16_be(code, base + HUBBARD_SEMITONE_REL + i * 2)?;
    }
    let synth_buf_offsets = [
        read_u32_be(code, base + HUBBARD_SYNTH_REL)?,
        read_u32_be(code, base + HUBBARD_SYNTH_REL + 4)?,
        read_u32_be(code, base + HUBBARD_SYNTH_REL + 8)?,
    ];

    let mut instruments = Vec::with_capacity(16);
    for i in 0..16 {
        let off = base + HUBBARD_INST_REL + i * 32;
        let loop_bytes = read_i32_be(code, off + 4)?;
        let len_words = read_u16_be(code, off + 8)?;
        let base_period = read_u16_be(code, off + 12)?;
        let volume = read_u16_be(code, off + 14)?;
        let vib_div = read_u16_be(code, off + 16)?;
        let vib_off = read_u16_be(code, off + 18)?;
        let pwm_hi = read_u16_be(code, off + 20)?;
        let pwm_lo = read_u16_be(code, off + 22)?;
        let sample_idx = if i < 8 && pwm_hi == 0 {
            Some(i)
        } else {
            None
        };
        instruments.push(HubbardInstrument {
            sample_idx,
            loop_bytes,
            len_words,
            base_period,
            volume,
            vib_div,
            vib_off,
            pwm_hi,
            pwm_lo,
        });
    }

    let vib_slice = slice_checked(
        code,
        base + HUBBARD_VIB_REL,
        HUBBARD_SONG0_REL - HUBBARD_VIB_REL,
        "Hubbard vibrato table",
    )?;
    let vibrato_table = vib_slice.iter().map(|&b| b as i8).collect();

    let song0 = base + HUBBARD_SONG0_REL;
    let speed = *code
        .get(song0 + 1)
        .ok_or_else(|| AssetError::InvalidFormat("truncated Hubbard Song 0 header".into()))?;
    let mut raw_orders: [Vec<u32>; 4] = Default::default();
    let mut unique_offs: BTreeMap<u32, usize> = BTreeMap::new();
    for (ch, slot) in raw_orders.iter_mut().enumerate() {
        let mut p = base + read_u32_be(code, song0 + 2 + ch * 4)? as usize;
        loop {
            let pat_rel = read_u32_be(code, p)?;
            p += 4;
            if pat_rel == 0 {
                break;
            }
            slot.push(pat_rel);
            unique_offs.insert(pat_rel, 0);
        }
    }

    let mut patterns = Vec::with_capacity(unique_offs.len());
    for (&pat_rel, pat_idx) in &mut unique_offs {
        let start = base + pat_rel as usize;
        let mut cur = start;
        loop {
            let op = *code
                .get(cur)
                .ok_or_else(|| AssetError::InvalidFormat("unterminated Hubbard pattern".into()))?;
            cur += 1;
            match op {
                0x00..=0x82 => {
                    if cur >= code.len() {
                        return Err(AssetError::InvalidFormat(
                            "truncated Hubbard pattern argument".into(),
                        ));
                    }
                    cur += 1;
                }
                0x83 => {}
                0x84 => break,
                other => {
                    return Err(AssetError::InvalidFormat(format!(
                        "unexpected Hubbard opcode 0x{other:02x} at 0x{cur:x}"
                    )));
                }
            }
        }
        *pat_idx = patterns.len();
        patterns.push(code[start..cur].to_vec());
    }

    let mut orders: [Vec<usize>; 4] = Default::default();
    for ch in 0..4 {
        orders[ch] = raw_orders[ch].iter().map(|rel| unique_offs[rel]).collect();
    }

    Ok(HubbardSongData {
        speed,
        semitone_table,
        synth_buf_offsets,
        instruments,
        vibrato_table,
        orders,
        patterns,
    })
}

pub fn parse_intro_hunk(intro_bytes: &[u8]) -> Result<IntroBinaryData, AssetError> {
    let unpacked = unpack_hunk_if_packed(intro_bytes)?;
    let hunk = parse_amiga_hunk(&unpacked)?;
    if hunk.sections.len() < 2
        || hunk.sections[0].kind != HunkSectionKind::Code
        || hunk.sections[1].kind != HunkSectionKind::Data
    {
        return Err(AssetError::UnsupportedLayout(
            "populous intro hunk missing expected CODE+DATA sections".into(),
        ));
    }
    let code = &hunk.sections[0].data;
    let data = &hunk.sections[1].data;

    let mut map_terrain = [0u8; 100];
    map_terrain.copy_from_slice(slice_checked(code, INTRO_MAP_TERRAIN_OFF, 100, "intro terrain")?);
    let mut map_object = [0u8; 100];
    map_object.copy_from_slice(slice_checked(code, INTRO_MAP_OBJECT_OFF, 100, "intro objects")?);
    let mut map_height = [0u8; 100];
    map_height.copy_from_slice(slice_checked(code, INTRO_MAP_HEIGHT_OFF, 100, "intro heights")?);

    let mut actors = Vec::with_capacity(16);
    for i in 0..16 {
        let off = INTRO_ACTORS_OFF + i * 14;
        actors.push(IntroActorInit {
            flags: read_i16_be(data, off)?,
            pc: read_i16_be(data, off + 2)?,
            step: read_i16_be(data, off + 4)?,
            move_delta: read_i16_be(data, off + 6)?,
            tile: read_i16_be(data, off + 8)?,
            dir_or_state: read_i16_be(data, off + 10)?,
            sprite_base: read_i16_be(data, off + 12)?,
        });
    }
    let actor_sprite_table =
        slice_checked(data, INTRO_ACTOR_SPRITE_TBL_OFF, 73, "intro actor sprite table")?.to_vec();
    let actor_build_table =
        slice_checked(data, INTRO_ACTOR_BUILD_TBL_OFF, 30, "intro actor build table")?.to_vec();

    let mut letter_indices = [0u16; 8];
    for (i, slot) in letter_indices.iter_mut().enumerate() {
        *slot = read_u16_be(data, INTRO_LETTER_INDICES_OFF + i * 2)?;
    }

    let mut banner_sprites = Vec::with_capacity(8);
    for i in 0..8 {
        let slice = slice_checked(code, INTRO_BANNER_OFF + i * 320, 320, "intro banner sprite")?;
        banner_sprites.push(decode_amiga_sprite_16x32(slice)?);
    }
    let god_good = decode_amiga_chunk_interleaved(
        slice_checked(code, INTRO_GOD_GOOD_OFF, 2048, "intro good god portrait")?,
        64,
        64,
        4,
    )?;
    let god_evil = decode_amiga_chunk_interleaved(
        slice_checked(code, INTRO_GOD_EVIL_OFF, 2048, "intro evil god portrait")?,
        64,
        64,
        4,
    )?;

    let mut dither_masks = [0u16; 22];
    for (i, slot) in dither_masks.iter_mut().enumerate() {
        *slot = read_u16_be(code, INTRO_DITHER_OFF + i * 2)?;
    }

    let mut script_ptrs = [0usize; 16];
    for (i, slot) in script_ptrs.iter_mut().enumerate() {
        let ptr = read_u32_be(code, INTRO_SCRIPT_PTRS_OFF + i * 4)? as usize;
        if !(INTRO_SCRIPTS_START..INTRO_SCRIPTS_END).contains(&ptr) {
            return Err(AssetError::InvalidFormat(format!(
                "intro script {i} pointer 0x{ptr:x} out of range"
            )));
        }
        *slot = ptr;
    }
    let mut scripts = Vec::with_capacity(16);
    for i in 0..16 {
        let start = script_ptrs[i];
        let end = if i + 1 < 16 {
            script_ptrs[i + 1]
        } else {
            INTRO_SCRIPTS_END
        };
        if end < start {
            return Err(AssetError::InvalidFormat(format!(
                "intro script {i} pointers not monotonic"
            )));
        }
        scripts.push(code[start..end].to_vec());
    }

    let credits_raw = slice_checked(code, INTRO_CREDITS_OFF, INTRO_CREDITS_LEN, "intro credits")?;
    let credits: Vec<String> = credits_raw
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| s.iter().map(|&b| b as char).collect())
        .collect();

    let hubbard = parse_hubbard_song0(code)?;

    Ok(IntroBinaryData {
        map_terrain,
        map_object,
        map_height,
        actors,
        actor_sprite_table,
        actor_build_table,
        letter_indices,
        banner_sprites,
        god_good,
        god_evil,
        dither_masks,
        scripts,
        credits,
        hubbard,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_world_header_be(params: &WorldParams) -> Vec<u8> {
        let mut h = Vec::with_capacity(AMIGA_LAND_HEADER_LEN);
        h.extend_from_slice(&params.walker_drain.to_be_bytes());
        for v in params.pop_growth {
            h.extend_from_slice(&v.to_be_bytes());
        }
        for v in params.mana_gen {
            h.extend_from_slice(&v.to_be_bytes());
        }
        for v in params.weapon_rating {
            h.extend_from_slice(&v.to_be_bytes());
        }
        for v in params.bldg_kill_mana {
            h.extend_from_slice(&v.to_be_bytes());
        }
        for v in params.kill_mana {
            h.extend_from_slice(&v.to_be_bytes());
        }
        h.extend_from_slice(&params.minimap_colors);
        h.extend_from_slice(&params.spr_id.to_be_bytes());
        assert_eq!(h.len(), AMIGA_LAND_HEADER_LEN);
        h
    }

    fn make_synthetic_hanlon(note_lens: &[u16], samples: &[(u16, u16)]) -> Vec<u8> {
        let mut b = Vec::new();
        for i in 0..64u16 {
            b.extend_from_slice(&(if i == 0 { 8u16 } else { 64u16 }).to_be_bytes());
        }
        b.extend_from_slice(&1u16.to_be_bytes());
        b.extend_from_slice(&0u16.to_be_bytes());
        b.extend_from_slice(&1u16.to_be_bytes());
        let pat_sz = 0x1000u32;
        b.extend_from_slice(&pat_sz.to_be_bytes());
        let mut pats = vec![b' '; pat_sz as usize];
        pats[0] = b'A';
        pats[1] = b'B';
        b.extend_from_slice(&pats);
        b.extend_from_slice(&(note_lens.len() as u16).to_be_bytes());
        for (i, &ln) in note_lens.iter().enumerate() {
            b.extend_from_slice(&600u16.to_be_bytes());
            b.extend_from_slice(&ln.to_be_bytes());
            b.push(64);
            b.push((i % samples.len()) as u8);
            b.extend_from_slice(&0u16.to_be_bytes());
        }
        b.extend_from_slice(&(samples.len() as u16).to_be_bytes());
        let mut total_pcm = 0usize;
        for &(ln, loop_off) in samples {
            b.extend_from_slice(&ln.to_be_bytes());
            b.extend_from_slice(&loop_off.to_be_bytes());
            b.extend_from_slice(&1u16.to_be_bytes());
            b.extend_from_slice(&0u16.to_be_bytes());
            total_pcm += ln as usize;
        }
        b.extend_from_slice(&(total_pcm as u32).to_be_bytes());
        b.extend((0..total_pcm).map(|i| (i & 0x7f) as u8));
        b.extend_from_slice(&HANLON_TRAILER_MAGIC.to_be_bytes());
        b
    }

    #[test]
    fn parse_land_ignores_editor_footer_and_matches_by_header() {
        let w_other = WorldParams {
            walker_drain: 12,
            spr_id: 5,
            name: "WILD WEST".into(),
            ..Default::default()
        };

        let mut w_clone_hdr = w_other.clone();
        w_clone_hdr.spr_id = 4;

        let mut raw = write_world_header_be(&w_clone_hdr);
        raw.resize(AMIGA_LAND_BASE_LEN, 0);
        raw.extend_from_slice(b"POPULOUS GRAPHICS EDITOR V1.0");
        raw.resize(AMIGA_LAND_BASE_LEN + AMIGA_LAND_EDITOR_FOOTER_LEN, 0xaa);

        let parsed = parse_land_file(&raw).expect("parse land with 160B footer");
        assert!(parsed.had_editor_footer);
        assert_eq!(parsed.tiles.len(), AMIGA_LAND_TILE_COUNT);
        assert!(world_params_match(&parsed.params, &w_other));

        let catalog = vec![WorldParams::default(), w_other];
        assert_eq!(match_world_index(&parsed.params, &catalog), Some(1));

        let mut w_exact = catalog[1].clone();
        w_exact.spr_id = 4;
        let catalog2 = vec![catalog[0].clone(), catalog[1].clone(), w_exact];
        assert_eq!(match_world_index(&parsed.params, &catalog2), Some(2));
    }

    #[test]
    fn parse_hanlon_bank_flags_stubbed_notes_and_preserves_metadata() {
        let raw = make_synthetic_hanlon(&[100, 2, 4, 5, 0], &[(100, 100), (8, 0)]);
        let bank = parse_hanlon_bank(&raw).expect("parse synthetic hanlon");
        assert_eq!(bank.trailer, HANLON_TRAILER_MAGIC);
        assert_eq!(bank.orders.len(), 1);
        assert_eq!(bank.notes.len(), 5);
        assert!(!bank.notes[0].is_stub);
        assert!(bank.notes[1].is_stub);
        assert!(bank.notes[2].is_stub);
        assert!(!bank.notes[3].is_stub);
        assert!(bank.notes[4].is_stub);
        assert_eq!(bank.samples[1].loop_offset, 0);
        assert_eq!(bank.samples[0].loop_offset, 100);
        assert!(bank.has_stubbed_speech());

        let mut bad_trailer = raw;
        let n = bad_trailer.len();
        bad_trailer[n - 1] ^= 0xff;
        assert!(parse_hanlon_bank(&bad_trailer).is_err());
    }

    #[test]
    fn local_adf_amiga_decoders_verify_assets() {
        let path = crate::test_util::local_adf_path();
        if !path.exists() {
            return;
        }
        let adf_bytes = std::fs::read(&path).unwrap();
        let adf = crate::ofs::AdfImage::parse(&adf_bytes).unwrap();

        let popsam = parse_popsam(&adf.read_file("popsam").unwrap()).unwrap();
        assert_eq!(popsam.samples.len(), 8);
        assert_eq!(popsam.samples[0].sample_rate, 10_000);
        assert_eq!(popsam.samples[0].pcm.len(), 21_004);

        let gmusic1 = parse_hanlon_bank(&adf.read_file("gmusic1").unwrap()).unwrap();
        assert_eq!(gmusic1.samples.len(), 12);
        assert_eq!(gmusic1.notes.len(), 104);
        assert_eq!(gmusic1.orders.len(), 8);
        assert!(!gmusic1.notes[0x42].is_stub);
        assert!(!gmusic1.notes[0x4d].is_stub);

        let gwords = parse_hanlon_bank(&adf.read_file("gwords").unwrap()).unwrap();
        assert_eq!(gwords.samples.len(), 2);
        assert!(!gwords.notes[0].is_stub);
        assert!(gwords.notes[1].is_stub);
        assert!(gwords.has_stubbed_speech());

        let (load_surf, load_pal) = parse_load_pic(&adf.read_file("load.pic").unwrap()).unwrap();
        assert_eq!((load_surf.w, load_surf.h), (320, 200));
        assert!(load_surf.pixels.iter().any(|&p| p >= 16));
        assert_eq!(load_pal.color(19), 0xffaa_00ff);

        let mouths = parse_mouths_pic(&adf.read_file("mouths.pic").unwrap()).unwrap();
        assert_eq!(mouths.len(), 6);
        assert_eq!((mouths[0].w, mouths[0].h), (48, 35));

        let monsters = parse_spr320_file(&adf.read_file("spr_320.dat").unwrap()).unwrap();
        assert_eq!(monsters.len(), 13);
        assert_eq!((monsters[0].w, monsters[0].h), (32, 32));

        let intro = parse_intro_hunk(&adf.read_file("populous").unwrap()).unwrap();
        assert_eq!(intro.actors.len(), 16);
        assert_eq!(intro.scripts.len(), 16);
        assert_eq!(intro.credits.len(), 23);
        assert_eq!(intro.letter_indices, [0, 1, 0, 2, 3, 1, 2, 4]);
        assert_eq!(intro.banner_sprites.len(), 8);
        assert_eq!((intro.god_good.w, intro.god_good.h), (64, 64));
        assert_eq!(intro.hubbard.speed, 9);
        assert_eq!(intro.hubbard.orders[0].len(), 27);
        assert_eq!(intro.hubbard.orders[1].len(), 28);
        assert_eq!(intro.hubbard.orders[2].len(), 26);
        assert_eq!(intro.hubbard.orders[3].len(), 25);
        assert_eq!(intro.hubbard.patterns.len(), 46);
        for (i, inst) in intro
            .hubbard
            .instruments
            .iter()
            .enumerate()
            .take(popsam.samples.len())
        {
            assert_eq!(inst.sample_idx, Some(i));
            assert_eq!(inst.pwm_hi, 0);
        }
        assert_eq!(intro.hubbard.instruments[0].volume, 56);
        assert_eq!(intro.hubbard.instruments[13].pwm_hi, 29);
        assert_eq!(intro.hubbard.instruments[13].pwm_lo, 16);
        assert_eq!(intro.hubbard.instruments[13].len_words, 16);
        assert_eq!(
            intro.hubbard.instruments[0].loop_bytes, 0x254c,
            "inst 0 loop_bytes mismatch"
        );
        assert_eq!(
            intro.hubbard.instruments[3].loop_bytes, 0x3a06,
            "inst 3 loop_bytes mismatch"
        );
        assert_eq!(
            intro.hubbard.instruments[7].loop_bytes, 0x12e4,
            "inst 7 loop_bytes mismatch"
        );

        let (layout, icons, font) =
            parse_embedded_prg_media(&adf.read_file("populous.prg").unwrap()).unwrap();
        assert_eq!(layout.icons_off(), 0x10ee2);
        assert_eq!(icons.len(), 30);
        assert_eq!(font.len(), 106);

        let levels = parse_level_dat_be(&adf.read_file("level.dat").unwrap()).unwrap();
        assert_eq!(levels.len(), 99);
        assert_eq!(levels[0].seed_base, 25_346);
    }
}
