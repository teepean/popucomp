use core::fmt;

use crate::entities::{find_nearest_enemy, recount_factions};
use crate::prng::Prng;
use crate::state::GameState;
use crate::terrain::TerrainGrid;
use crate::types::{
    Entity, FactionStats, GameOptions, LevelRecord, PlayerConfig, PlayerPerm, Side, WorldParams,
    EF_RUINS, ENTITY_CAP, TILE_COUNT, TOTAL_ENTITY_SLOTS, VERTEX_COUNT,
};

pub const DOS_GAM_SIZE: usize = 31_744;
pub const AMIGA_GAM_SIZE: usize = 29_646;
pub const DOS_GAM_MAGIC: u32 = 0x0000_b615;
pub const AMIGA_GAM_MAGIC: u32 = 0xffff_b615;
const MAX_SAVE_NAME_LEN: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GamError {
    Empty,
    Truncated { expected: usize, actual: usize },
    InvalidSize(usize),
    BadMagic(u32),
    InvalidSaveName(String),
    InvalidData(String),
}

impl fmt::Display for GamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "empty .GAM buffer"),
            Self::Truncated { expected, actual } => {
                write!(f, "truncated .GAM buffer: expected {expected} bytes, got {actual}")
            }
            Self::InvalidSize(actual) => write!(f, "invalid .GAM size: {actual} bytes"),
            Self::BadMagic(magic) => write!(f, "unrecognized .GAM magic: 0x{magic:08x}"),
            Self::InvalidSaveName(name) => write!(f, "invalid save name: {name:?}"),
            Self::InvalidData(msg) => write!(f, "invalid .GAM data: {msg}"),
        }
    }
}

impl std::error::Error for GamError {}

#[inline]
fn put_u16(out: &mut Vec<u8>, v: u16, be: bool) {
    let b = if be { v.to_be_bytes() } else { v.to_le_bytes() };
    out.extend_from_slice(&b);
}

#[inline]
fn put_i16(out: &mut Vec<u8>, v: i16, be: bool) {
    put_u16(out, v as u16, be);
}

#[inline]
fn put_u32(out: &mut Vec<u8>, v: u32, be: bool) {
    let b = if be { v.to_be_bytes() } else { v.to_le_bytes() };
    out.extend_from_slice(&b);
}

#[inline]
fn put_i32(out: &mut Vec<u8>, v: i32, be: bool) {
    put_u32(out, v as u32, be);
}

#[inline]
fn read_u16(bytes: &[u8], off: &mut usize, be: bool) -> u16 {
    let arr = [bytes[*off], bytes[*off + 1]];
    *off += 2;
    if be {
        u16::from_be_bytes(arr)
    } else {
        u16::from_le_bytes(arr)
    }
}

#[inline]
fn read_i16(bytes: &[u8], off: &mut usize, be: bool) -> i16 {
    read_u16(bytes, off, be) as i16
}

#[inline]
fn read_u32(bytes: &[u8], off: &mut usize, be: bool) -> u32 {
    let arr = [bytes[*off], bytes[*off + 1], bytes[*off + 2], bytes[*off + 3]];
    *off += 4;
    if be {
        u32::from_be_bytes(arr)
    } else {
        u32::from_le_bytes(arr)
    }
}

#[inline]
fn read_i32(bytes: &[u8], off: &mut usize, be: bool) -> i32 {
    read_u32(bytes, off, be) as i32
}

#[inline]
fn read_u8(bytes: &[u8], off: &mut usize) -> u8 {
    let v = bytes[*off];
    *off += 1;
    v
}

#[inline]
fn sum_byte_slice_words(slice: &[u8], big_endian: bool) -> u16 {
    let mut sum = 0u16;
    for &pair in slice.as_chunks::<2>().0 {
        let w = if big_endian {
            u16::from_be_bytes(pair)
        } else {
            u16::from_le_bytes(pair)
        };
        sum = sum.wrapping_add(w);
    }
    sum
}

/// Computes the 16-bit wrapping word-sum checksum over `heightmap`, the 4 tile grids,
/// and the low 16 bits of both `total_pop_hp` values.
pub fn compute_gam_checksum(state: &GameState, big_endian: bool) -> u16 {
    let mut sum = 0u16;
    for &h in &state.terrain.heightmap {
        sum = sum.wrapping_add(h as u16);
    }
    sum = sum.wrapping_add(sum_byte_slice_words(&state.terrain.tile_height, big_endian));
    sum = sum.wrapping_add(sum_byte_slice_words(&state.terrain.tile_terrain, big_endian));
    sum = sum.wrapping_add(sum_byte_slice_words(&state.terrain.tile_object, big_endian));
    sum = sum.wrapping_add(sum_byte_slice_words(&state.terrain.tile_entity, big_endian));
    sum = sum.wrapping_add((state.factions[0].total_pop_hp as u32 & 0xffff) as u16);
    sum = sum.wrapping_add((state.factions[1].total_pop_hp as u32 & 0xffff) as u16);
    sum
}

/// Serializes `state` to the exact MS-DOS `31,744`-byte (`0x7c00`) little-endian `.GAM` format.
pub fn save_dos_gam(state: &GameState) -> Vec<u8> {
    let be = false;
    let mut out = Vec::with_capacity(DOS_GAM_SIZE);
    // 0x0000: Magic (4B LE).
    put_u32(&mut out, DOS_GAM_MAGIC, be);
    // 0x0004: heightmap[65][65] (8,450B).
    for &h in &state.terrain.heightmap {
        put_i16(&mut out, h, be);
    }
    // 0x2106..0x6105: 4 tile grids (4 * 4,096B).
    out.extend_from_slice(&state.terrain.tile_height);
    out.extend_from_slice(&state.terrain.tile_terrain);
    out.extend_from_slice(&state.terrain.tile_object);
    out.extend_from_slice(&state.terrain.tile_entity);
    // 0x6106: factions[2] (2 * 16B = 32B).
    for f in &state.factions {
        put_u16(&mut out, f.leader_idx, be);
        put_u16(&mut out, f.magnet_tile, be);
        put_i16(&mut out, f.behavior_mode as i16, be);
        put_i16(&mut out, f.town_count, be);
        put_i32(&mut out, f.total_pop_hp, be);
        put_i32(&mut out, f.mana, be);
    }
    // 0x6126: entities[211] (211 * 32B = 6,752B).
    for e in &state.entities {
        out.push(e.flags);
        out.push(e.owner as u8);
        out.push(e.vision_range);
        out.push(e.weapon_rating);
        put_i16(&mut out, e.strength, be);
        put_i16(&mut out, e.aux, be);
        put_u16(&mut out, e.tile_idx, be);
        out.push(e.move_delta as u8);
        out.push(e.anim_state);
        put_u16(&mut out, e.knight_target, be);
        put_u16(&mut out, e.spawned_from_tile, be);
        out.push(e.ai_flag);
        out.push(e.avoid_delta as u8);
        out.extend_from_slice(&[0u8; 14]);
    }
    // 0x7b86: players[2] (2 * 40B = 80B).
    for p in &state.players {
        let sum8 = p
            .cmd
            .wrapping_add(p.arg1)
            .wrapping_add(p.arg2)
            .wrapping_add(p.sync_prng_lo);
        out.push(p.cmd);
        out.push(p.arg1);
        out.push(p.arg2);
        out.push(p.sync_prng_lo);
        out.push(sum8);
        out.push(0);
        put_i16(&mut out, i16::from(p.is_ai), be);
        put_i16(&mut out, i16::from(p.ai_lockout), be);
        put_i16(&mut out, 0, be);
        put_i16(&mut out, p.aggression_inv, be);
        put_u16(&mut out, p.options_flags.bits(), be);
        put_i16(&mut out, p.rate_inv, be);
        put_i16(&mut out, p.ai_disaster_count, be);
        put_i16(&mut out, p.castle_count, be);
        put_i16(&mut out, p.town_count, be);
        put_i16(&mut out, p.ai_swamp_limit, be);
        put_i16(&mut out, p.ai_eq_limit, be);
        put_i16(&mut out, p.ai_magnet_hold, be);
        put_u16(&mut out, p.ai_magnet_target, be);
        put_u16(&mut out, p.minimap_color as u16, be);
        put_u16(&mut out, p.enemy_largest_town, be);
        put_u16(&mut out, p.enemy_oldest_target, be);
        put_u16(&mut out, p.own_newest_town, be);
    }
    // 0x7bd6: trailer scalars (40B + 2B checksum).
    put_u16(&mut out, state.tool, be);
    put_u16(&mut out, state.prng.seed, be);
    put_u16(&mut out, state.map_seed, be);
    put_u16(&mut out, state.local_side as u16, be);
    put_u16(&mut out, state.world_idx, be);
    put_u16(&mut out, u16::from(state.armageddon), be);
    put_u16(&mut out, state.tick_count, be);
    // 0x7be4: level_rec (10B).
    out.push(state.level_rec.evil_aggression_inv);
    out.push(state.level_rec.evil_rate_inv);
    out.push(state.level_rec.evil_6bit_powers);
    out.push(state.level_rec.good_6bit_powers);
    out.push(state.level_rec.game_options);
    out.push(state.level_rec.world_idx);
    out.push(state.level_rec.good_start_pop);
    out.push(state.level_rec.evil_start_pop);
    put_u16(&mut out, state.level_rec.seed_base, be);
    // 0x7bee: conquest_id, paint_mode (4B).
    put_i16(&mut out, state.conquest_id as i16, be);
    put_i16(&mut out, i16::from(state.paint_mode), be);
    // 0x7bf2: battles_won[2] (4B).
    put_i16(&mut out, state.battles_won[0], be);
    put_i16(&mut out, state.battles_won[1], be);
    // 0x7bf6: game_options, conquest_prog (4B).
    put_u16(&mut out, state.game_options.bits(), be);
    put_u16(&mut out, state.conquest_prog, be);
    // 0x7bfa: score (4B).
    put_i32(&mut out, state.score, be);
    // 0x7bfe: checksum (2B).
    put_u16(&mut out, compute_gam_checksum(state, be), be);
    debug_assert_eq!(out.len(), DOS_GAM_SIZE);
    out
}

/// Auto-detects and loads either a DOS (`31,744` B LE `0x0000b615`) or Amiga
/// (`29,646` B BE `0xffffb615`) `.GAM` save file without mutating caller state on error.
/// Recomputes `knight_target` pointers via nearest-enemy search and refreshes faction totals.
pub fn load_gam(bytes: &[u8], worlds: &[WorldParams]) -> Result<GameState, GamError> {
    if bytes.is_empty() {
        return Err(GamError::Empty);
    }
    if bytes.len() < 4 {
        return Err(GamError::Truncated {
            expected: AMIGA_GAM_SIZE,
            actual: bytes.len(),
        });
    }

    let magic_le = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let magic_be = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let (be, expected_size) = if magic_le == DOS_GAM_MAGIC {
        (false, DOS_GAM_SIZE)
    } else if magic_be == AMIGA_GAM_MAGIC {
        (true, AMIGA_GAM_SIZE)
    } else {
        return Err(GamError::BadMagic(magic_be));
    };

    if bytes.len() < expected_size {
        return Err(GamError::Truncated {
            expected: expected_size,
            actual: bytes.len(),
        });
    }
    if bytes.len() > expected_size {
        return Err(GamError::InvalidSize(bytes.len()));
    }

    let mut off = 4usize;
    let mut terrain = TerrainGrid::new();
    for (i, h) in terrain.heightmap.iter_mut().take(VERTEX_COUNT).enumerate() {
        let v = read_i16(bytes, &mut off, be);
        if !(0..=8).contains(&v) {
            return Err(GamError::InvalidData(format!(
                "heightmap[{i}]={v} out of range 0..=8"
            )));
        }
        *h = v;
    }
    terrain
        .tile_height
        .copy_from_slice(&bytes[off..off + TILE_COUNT]);
    off += TILE_COUNT;
    terrain
        .tile_terrain
        .copy_from_slice(&bytes[off..off + TILE_COUNT]);
    off += TILE_COUNT;
    terrain
        .tile_object
        .copy_from_slice(&bytes[off..off + TILE_COUNT]);
    off += TILE_COUNT;
    terrain
        .tile_entity
        .copy_from_slice(&bytes[off..off + TILE_COUNT]);
    off += TILE_COUNT;
    for (i, &occ) in terrain.tile_entity.iter().enumerate() {
        if (occ as usize) > TOTAL_ENTITY_SLOTS {
            return Err(GamError::InvalidData(format!(
                "tile_entity[{i}]={occ} exceeds {TOTAL_ENTITY_SLOTS}"
            )));
        }
    }

    let mut factions = [FactionStats::default(), FactionStats::default()];
    for (s, f) in factions.iter_mut().enumerate() {
        f.leader_idx = read_u16(bytes, &mut off, be);
        if (f.leader_idx as usize) > ENTITY_CAP {
            return Err(GamError::InvalidData(format!(
                "factions[{s}].leader_idx={} exceeds {ENTITY_CAP}",
                f.leader_idx
            )));
        }
        f.magnet_tile = read_u16(bytes, &mut off, be);
        if (f.magnet_tile as usize) >= TILE_COUNT {
            return Err(GamError::InvalidData(format!(
                "factions[{s}].magnet_tile={} out of range 0..{TILE_COUNT}",
                f.magnet_tile
            )));
        }
        f.behavior_mode = (read_i16(bytes, &mut off, be).clamp(0, 3)) as u8;
        f.town_count = read_i16(bytes, &mut off, be);
        f.total_pop_hp = read_i32(bytes, &mut off, be);
        f.mana = read_i32(bytes, &mut off, be);
    }

    let mut entities = [Entity::default(); TOTAL_ENTITY_SLOTS];
    let mut is_knight_flag = [false; ENTITY_CAP];
    let mut entity_count = 0u16;
    for (i, e) in entities.iter_mut().enumerate() {
        e.flags = read_u8(bytes, &mut off);
        e.owner = Side::from_u8(read_u8(bytes, &mut off));
        e.vision_range = read_u8(bytes, &mut off);
        e.weapon_rating = read_u8(bytes, &mut off);
        e.strength = read_i16(bytes, &mut off, be);
        e.aux = read_i16(bytes, &mut off, be);
        e.tile_idx = read_u16(bytes, &mut off, be);
        let knight_nonzero = if be {
            // Amiga 22-byte Entity layout.
            e.move_delta = read_i16(bytes, &mut off, be) as i8;
            e.anim_state = read_u16(bytes, &mut off, be) as u8;
            let kptr = read_u32(bytes, &mut off, be);
            e.spawned_from_tile = read_u16(bytes, &mut off, be);
            e.ai_flag = read_u8(bytes, &mut off);
            e.avoid_delta = read_u8(bytes, &mut off) as i8;
            kptr != 0
        } else {
            // DOS 32-byte Entity layout.
            e.move_delta = read_u8(bytes, &mut off) as i8;
            e.anim_state = read_u8(bytes, &mut off);
            let ktarget = read_u16(bytes, &mut off, be);
            e.spawned_from_tile = read_u16(bytes, &mut off, be);
            e.ai_flag = read_u8(bytes, &mut off);
            e.avoid_delta = read_u8(bytes, &mut off) as i8;
            off += 14;
            ktarget != 0
        };
        if e.flags != 0 {
            if (e.tile_idx as usize) >= TILE_COUNT {
                return Err(GamError::InvalidData(format!(
                    "entities[{i}].tile_idx={} out of range 0..{TILE_COUNT}",
                    e.tile_idx
                )));
            }
            if (e.spawned_from_tile as usize) >= TILE_COUNT {
                return Err(GamError::InvalidData(format!(
                    "entities[{i}].spawned_from_tile={} out of range 0..{TILE_COUNT}",
                    e.spawned_from_tile
                )));
            }
        }
        if i < ENTITY_CAP {
            if e.flags != 0 {
                entity_count = (i + 1) as u16;
            }
            if knight_nonzero && e.flags != 0 && (e.flags & EF_RUINS) == 0 {
                is_knight_flag[i] = true;
            }
        }
    }

    // Recompute knight_target on load via nearest enemy search.
    for (i, &knight) in is_knight_flag.iter().enumerate() {
        if knight {
            let owner = entities[i].owner;
            let tile = entities[i].tile_idx;
            entities[i].knight_target = find_nearest_enemy(&entities, owner, tile)
                .map(|t| (t + 1) as u16)
                .unwrap_or((i + 1) as u16);
        }
    }

    let mut players = [PlayerConfig::default(), PlayerConfig::default()];
    for p in &mut players {
        p.cmd = read_u8(bytes, &mut off);
        p.arg1 = read_u8(bytes, &mut off);
        p.arg2 = read_u8(bytes, &mut off);
        p.sync_prng_lo = read_u8(bytes, &mut off);
        let _checksum = read_u8(bytes, &mut off);
        let _pad = read_u8(bytes, &mut off);
        p.is_ai = read_i16(bytes, &mut off, be) != 0;
        p.ai_lockout = read_i16(bytes, &mut off, be) != 0;
        let _unused = read_i16(bytes, &mut off, be);
        p.aggression_inv = read_i16(bytes, &mut off, be).clamp(1, 10);
        p.options_flags = PlayerPerm(read_u16(bytes, &mut off, be));
        p.rate_inv = read_i16(bytes, &mut off, be).clamp(1, 10);
        p.ai_disaster_count = read_i16(bytes, &mut off, be);
        p.castle_count = read_i16(bytes, &mut off, be);
        p.town_count = read_i16(bytes, &mut off, be);
        p.ai_swamp_limit = read_i16(bytes, &mut off, be);
        p.ai_eq_limit = read_i16(bytes, &mut off, be);
        p.ai_magnet_hold = read_i16(bytes, &mut off, be);
        p.ai_magnet_target = read_u16(bytes, &mut off, be);
        p.minimap_color = read_u16(bytes, &mut off, be) as u8;
        if be {
            // Amiga stores 3 × 32-bit pointers (recomputed by recount_factions below).
            off += 12;
        } else {
            off += 6;
        }
    }

    let tool = read_u16(bytes, &mut off, be);
    let prng_seed = read_u16(bytes, &mut off, be);
    let map_seed = read_u16(bytes, &mut off, be);
    let local_side = Side::from_u8(read_u16(bytes, &mut off, be) as u8);
    let world_idx = read_u16(bytes, &mut off, be);
    let armageddon = read_u16(bytes, &mut off, be) != 0;
    let tick_count = read_u16(bytes, &mut off, be);

    let level_rec = LevelRecord {
        evil_aggression_inv: read_u8(bytes, &mut off),
        evil_rate_inv: read_u8(bytes, &mut off),
        evil_6bit_powers: read_u8(bytes, &mut off),
        good_6bit_powers: read_u8(bytes, &mut off),
        game_options: read_u8(bytes, &mut off),
        world_idx: read_u8(bytes, &mut off),
        good_start_pop: read_u8(bytes, &mut off),
        evil_start_pop: read_u8(bytes, &mut off),
        seed_base: read_u16(bytes, &mut off, be),
    };

    let conquest_id = read_i16(bytes, &mut off, be).max(0) as u16;
    let paint_mode = read_i16(bytes, &mut off, be) != 0;
    let battles_won = [read_i16(bytes, &mut off, be), read_i16(bytes, &mut off, be)];
    let game_options = GameOptions(read_u16(bytes, &mut off, be));
    let conquest_prog = read_u16(bytes, &mut off, be);
    let score = read_i32(bytes, &mut off, be);
    let _saved_checksum = read_u16(bytes, &mut off, be);
    debug_assert_eq!(off, expected_size);

    recount_factions(&terrain, &entities, entity_count, &mut factions, &mut players);

    let world = worlds
        .get(world_idx as usize)
        .cloned()
        .unwrap_or_default();
    let one_player = players[0].is_ai || players[1].is_ai;

    Ok(GameState {
        terrain,
        entities,
        entity_count,
        factions,
        players,
        world,
        world_idx,
        level_rec,
        conquest_id,
        conquest_prog,
        game_options,
        prng: Prng::new(prng_seed),
        map_seed,
        tick_count,
        anim_parity: 0,
        local_side,
        one_player,
        paused: false,
        paint_mode,
        armageddon,
        cap_monster_spawned: false,
        battles_won,
        queried_entity: 0,
        score,
        tool,
        surrender_side: None,
        visible_sfx_flags: 0,
        ruins_sfx_cd: 0,
        auto_flatten_target: 0,
        game_over: None,
    })
}

/// Validates a save filename against empty strings, path traversal, separators, and control chars.
pub fn sanitize_save_name(name: &str) -> Result<String, GamError> {
    if name.is_empty()
        || name.trim().is_empty()
        || name.len() > MAX_SAVE_NAME_LEN
        || name == "."
        || name.contains("..")
        || name.contains('/')
        || name.contains('\\')
        || name.chars().any(|c| {
            c.is_control() || !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
        })
    {
        return Err(GamError::InvalidSaveName(name.to_string()));
    }
    Ok(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Entity, Side, EF_WALKER, MAP_SIZE};

    #[test]
    fn gam_roundtrip_and_corrupt_handling() {
        let mut s = GameState::new_tutorial(WorldParams::default());
        for _ in 0..10 {
            let _ = s.step_tick();
        }
        // Make entity 0 a Knight so we verify knight_target recomputation on load.
        s.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            strength: 120,
            tile_idx: (10 * MAP_SIZE + 10) as u16,
            knight_target: 99,
            ai_flag: 1,
            ..Entity::default()
        };
        s.entities[1] = Entity {
            flags: EF_WALKER,
            owner: Side::Evil,
            strength: 80,
            tile_idx: (12 * MAP_SIZE + 10) as u16,
            ..Entity::default()
        };
        s.entity_count = s.entity_count.max(2);

        let dos_bytes = save_dos_gam(&s);
        assert_eq!(dos_bytes.len(), DOS_GAM_SIZE);
        let worlds = [WorldParams::default()];
        let loaded = load_gam(&dos_bytes, &worlds).expect("DOS .GAM should load");
        assert_eq!(loaded.prng.seed, s.prng.seed);
        assert_eq!(loaded.terrain.heightmap, s.terrain.heightmap);
        assert_eq!(loaded.terrain.tile_terrain, s.terrain.tile_terrain);
        assert_eq!(loaded.factions[0].mana, s.factions[0].mana);
        assert_eq!(loaded.factions[1].mana, s.factions[1].mana);
        assert_eq!(loaded.tick_count, s.tick_count);
        assert_eq!(loaded.score, s.score);
        // knight_target must be recomputed to nearest enemy (slot 1 -> 1-based 2).
        assert_eq!(loaded.entities[0].knight_target, 2);

        // Amiga 29,646 B big-endian fixture.
        let mut amiga = vec![0u8; AMIGA_GAM_SIZE];
        amiga[0..4].copy_from_slice(&AMIGA_GAM_MAGIC.to_be_bytes());
        amiga[4..6].copy_from_slice(&3i16.to_be_bytes());
        amiga[0x6106 + 12..0x6106 + 16].copy_from_slice(&7777i32.to_be_bytes());
        let e0 = 0x6126usize;
        amiga[e0] = EF_WALKER;
        amiga[e0 + 1] = 0; // Good
        amiga[e0 + 4..e0 + 6].copy_from_slice(&150i16.to_be_bytes());
        amiga[e0 + 8..e0 + 10].copy_from_slice(&((5 * MAP_SIZE + 5) as u16).to_be_bytes());
        amiga[e0 + 14..e0 + 18].copy_from_slice(&0xdead_beefu32.to_be_bytes());
        let e1 = e0 + 22;
        amiga[e1] = EF_WALKER;
        amiga[e1 + 1] = 1; // Evil
        amiga[e1 + 4..e1 + 6].copy_from_slice(&90i16.to_be_bytes());
        amiga[e1 + 8..e1 + 10].copy_from_slice(&((6 * MAP_SIZE + 5) as u16).to_be_bytes());

        let loaded_amiga = load_gam(&amiga, &worlds).expect("Amiga .GAM should load");
        assert_eq!(loaded_amiga.terrain.heightmap[0], 3);
        assert_eq!(loaded_amiga.factions[0].mana, 7777);
        assert_eq!(loaded_amiga.entities[0].knight_target, 2);

        // Corrupt / empty / truncated / oversized / wrong magic.
        assert_eq!(load_gam(&[], &worlds), Err(GamError::Empty));
        assert!(matches!(
            load_gam(&dos_bytes[..100], &worlds),
            Err(GamError::Truncated { .. })
        ));
        assert!(matches!(
            load_gam(&amiga[..100], &worlds),
            Err(GamError::Truncated { .. })
        ));
        let mut oversized = dos_bytes.clone();
        oversized.push(0);
        assert!(matches!(
            load_gam(&oversized, &worlds),
            Err(GamError::InvalidSize(_))
        ));
        let mut bad_magic = dos_bytes.clone();
        bad_magic[0] ^= 0xff;
        assert!(matches!(load_gam(&bad_magic, &worlds), Err(GamError::BadMagic(_))));

        // Path traversal and control char rejection.
        assert!(sanitize_save_name("../evil").is_err());
        assert!(sanitize_save_name("foo/bar").is_err());
        assert!(sanitize_save_name("foo\\bar").is_err());
        assert!(sanitize_save_name("").is_err());
        assert!(sanitize_save_name("   ").is_err());
        assert!(sanitize_save_name(".").is_err());
        assert!(sanitize_save_name("bad\0name").is_err());
        assert!(sanitize_save_name("bad\nname").is_err());
        assert_eq!(sanitize_save_name("SAVE01.GAM").unwrap(), "SAVE01.GAM");
    }

    #[test]
    fn gam_rejects_out_of_range_indices_and_heights() {
        let s = GameState::new_tutorial(WorldParams::default());
        let base = save_dos_gam(&s);
        let worlds = [WorldParams::default()];

        // factions[0].leader_idx = 500 (at 0x6106).
        let mut bad_leader = base.clone();
        bad_leader[0x6106..0x6108].copy_from_slice(&500u16.to_le_bytes());
        assert!(matches!(
            load_gam(&bad_leader, &worlds),
            Err(GamError::InvalidData(_))
        ));

        // factions[0].magnet_tile = TILE_COUNT (at 0x6108).
        let mut bad_magnet = base.clone();
        bad_magnet[0x6108..0x610a].copy_from_slice(&(TILE_COUNT as u16).to_le_bytes());
        assert!(matches!(
            load_gam(&bad_magnet, &worlds),
            Err(GamError::InvalidData(_))
        ));

        // Active entity 0 tile_idx = TILE_COUNT (at 0x6126 + 8).
        let mut bad_ent_tile = base.clone();
        bad_ent_tile[0x6126] = EF_WALKER;
        bad_ent_tile[0x6126 + 8..0x6126 + 10].copy_from_slice(&(TILE_COUNT as u16).to_le_bytes());
        assert!(matches!(
            load_gam(&bad_ent_tile, &worlds),
            Err(GamError::InvalidData(_))
        ));

        // Active entity 0 spawned_from_tile = TILE_COUNT (at 0x6126 + 14).
        let mut bad_spawn = base.clone();
        bad_spawn[0x6126] = EF_WALKER;
        bad_spawn[0x6126 + 8..0x6126 + 10].copy_from_slice(&10u16.to_le_bytes());
        bad_spawn[0x6126 + 14..0x6126 + 16].copy_from_slice(&(TILE_COUNT as u16).to_le_bytes());
        assert!(matches!(
            load_gam(&bad_spawn, &worlds),
            Err(GamError::InvalidData(_))
        ));

        // heightmap[0] = 9 and -1 (at 0x0004).
        let mut bad_h_hi = base.clone();
        bad_h_hi[4..6].copy_from_slice(&9i16.to_le_bytes());
        assert!(matches!(
            load_gam(&bad_h_hi, &worlds),
            Err(GamError::InvalidData(_))
        ));
        let mut bad_h_lo = base.clone();
        bad_h_lo[4..6].copy_from_slice(&(-1i16).to_le_bytes());
        assert!(matches!(
            load_gam(&bad_h_lo, &worlds),
            Err(GamError::InvalidData(_))
        ));

        // tile_entity[0] = TOTAL_ENTITY_SLOTS + 1 (at 0x5106).
        let mut bad_te = base;
        bad_te[0x5106] = (TOTAL_ENTITY_SLOTS + 1) as u8;
        assert!(matches!(
            load_gam(&bad_te, &worlds),
            Err(GamError::InvalidData(_))
        ));
    }
}
