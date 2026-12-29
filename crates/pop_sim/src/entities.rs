use crate::phenomena;
use crate::prng::Prng;
use crate::terrain::TerrainGrid;
use crate::types::{
    Entity, FactionStats, GameOptions, PlayerConfig, PlayerPerm, SfxId, Side, SimEvent,
    WorldParams, CASTLE_OVERLAYS, DIR_DELTAS, EF_BATTLE, EF_BLOCKED, EF_CHEER, EF_DROWN,
    EF_RUINS, EF_SETTLEMENT, EF_STUCK, EF_WALKER, ENTITY_CAP, MANA_THRESHOLDS, MAX_UNIT_STRENGTH,
    MIN_MANA, SPIRAL_25, TILE_COUNT, TOTAL_ENTITY_SLOTS, VERTEX_GRID,
};

/// Shared mutable world view passed to entity simulation and divine powers.
pub struct SimCtx<'a> {
    pub terrain: &'a mut TerrainGrid,
    pub entities: &'a mut [Entity; TOTAL_ENTITY_SLOTS],
    pub entity_count: &'a mut u16,
    pub factions: &'a mut [FactionStats; 2],
    pub players: &'a mut [PlayerConfig; 2],
    pub world: &'a WorldParams,
    pub game_options: GameOptions,
    pub prng: &'a mut Prng,
    pub tick_count: u16,
    pub anim_parity: u8,
    pub armageddon: &'a mut bool,
    pub paint_mode: bool,
    pub cap_monster_spawned: &'a mut bool,
    pub battles_won: &'a mut [i16; 2],
    pub queried_entity: &'a mut u16,
    pub score: &'a mut i32,
    pub local_side: Side,
    pub visible_sfx_flags: u8,
    pub ruins_sfx_cd: &'a mut u8,
    pub events: &'a mut Vec<SimEvent>,
}

/// Converts a tile index plus signed delta into an in-bounds tile index without X-wrap.
#[inline]
pub fn offset_tile(origin: u16, delta: i16) -> Option<usize> {
    let p = origin as i32;
    if p >= TILE_COUNT as i32 {
        return None;
    }
    let dest = p + delta as i32;
    if !(0..TILE_COUNT as i32).contains(&dest) {
        return None;
    }
    if ((dest & 63) - (p & 63)).abs() > 31 {
        return None;
    }
    Some(dest as usize)
}

/// Returns `true` if the entity is an active Knight (never simultaneously a Leader).
#[inline]
pub fn is_knight(e: &Entity) -> bool {
    e.knight_target != 0 && (e.flags & EF_RUINS) == 0
}

#[inline]
fn trim_entity_count(entities: &[Entity; TOTAL_ENTITY_SLOTS], entity_count: &mut u16) {
    let mut n = (*entity_count as usize).min(ENTITY_CAP);
    while n > 0 && entities[n - 1].flags == 0 {
        n -= 1;
    }
    *entity_count = n as u16;
}

/// Allocates the first free slot in `entities[0..ENTITY_CAP]`, updating `entity_count`.
pub fn alloc_entity(
    entities: &mut [Entity; TOTAL_ENTITY_SLOTS],
    entity_count: &mut u16,
) -> Option<usize> {
    for (i, slot) in entities.iter().enumerate().take(ENTITY_CAP) {
        if slot.flags == 0 {
            let next_count = (i + 1) as u16;
            if next_count > *entity_count {
                *entity_count = next_count;
            }
            return Some(i);
        }
    }
    None
}

/// Finds the nearest living non-ruin enemy entity by Manhattan distance (0-based index).
pub fn find_nearest_enemy(
    entities: &[Entity; TOTAL_ENTITY_SLOTS],
    owner: Side,
    from_tile: u16,
) -> Option<usize> {
    let fx = (from_tile as i32) & 63;
    let fy = (from_tile as i32) >> 6;
    let mut best_idx: Option<usize> = None;
    let mut best_dist = i32::MAX;
    for (i, e) in entities.iter().enumerate().take(ENTITY_CAP) {
        if e.flags == 0 || (e.flags & EF_RUINS) != 0 || e.owner == owner {
            continue;
        }
        let ex = (e.tile_idx as i32) & 63;
        let ey = (e.tile_idx as i32) >> 6;
        let dist = (ex - fx).abs() + (ey - fy).abs();
        if dist < best_dist {
            best_dist = dist;
            best_idx = Some(i);
        }
    }
    best_idx
}

/// Clears a settlement's building overlays and owned farmland within map bounds.
pub fn clear_settlement_footprint(
    terrain: &mut TerrainGrid,
    owner: Side,
    center: u16,
    is_castle: bool,
) {
    let own_farm = 0x1f + owner.index() as u8;
    let count = if is_castle { 25 } else { 17 };
    for (i, &delta) in SPIRAL_25[..count].iter().enumerate() {
        let Some(t) = offset_tile(center, delta) else {
            continue;
        };
        if (i == 0 || (is_castle && i < 9)) && (0x21..=0x2c).contains(&terrain.tile_object[t]) {
            terrain.tile_object[t] = 0;
        }
        if terrain.tile_terrain[t] == own_farm {
            terrain.tile_terrain[t] = 0x0f;
        }
    }
}

/// Burns a defeated settlement's overlays (+0x15) and scorches farmland (0x42) within map bounds.
pub fn scorch_settlement_footprint(
    terrain: &mut TerrainGrid,
    owner: Side,
    center: u16,
    is_castle: bool,
) {
    let own_farm = 0x1f + owner.index() as u8;
    let count = if is_castle { 25 } else { 17 };
    for (i, &delta) in SPIRAL_25[..count].iter().enumerate() {
        let Some(t) = offset_tile(center, delta) else {
            continue;
        };
        let obj = terrain.tile_object[t];
        if (i == 0 || (is_castle && i < 9)) && (0x20..=0x2c).contains(&obj) {
            terrain.tile_object[t] = obj + 0x15;
        }
        if terrain.tile_terrain[t] == own_farm {
            terrain.tile_terrain[t] = 0x42;
        }
    }
}

fn clear_ruins_footprint(terrain: &mut TerrainGrid, center: u16) {
    let is_castle = center < TILE_COUNT as u16 && terrain.tile_object[center as usize] == 0x3f;
    let count = if is_castle { 9 } else { 1 };
    for &delta in &SPIRAL_25[..count] {
        let Some(t) = offset_tile(center, delta) else {
            continue;
        };
        if (0x35..=0x41).contains(&terrain.tile_object[t]) {
            terrain.tile_object[t] = 0;
            if terrain.tile_terrain[t] != 0x00 && terrain.tile_terrain[t] != 0x2f {
                terrain.tile_terrain[t] = 0x42;
            }
        }
    }
}

fn stamp_settlement(
    terrain: &mut TerrainGrid,
    owner: Side,
    center: u16,
    tier: usize,
    is_castle: bool,
) {
    let own_farm = 0x1f + owner.index() as u8;
    if is_castle {
        for (i, &delta) in SPIRAL_25[..9].iter().enumerate() {
            if let Some(t) = offset_tile(center, delta) {
                terrain.tile_object[t] = CASTLE_OVERLAYS[i] as u8;
            }
        }
        for &delta in &SPIRAL_25[..25] {
            if let Some(t) = offset_tile(center, delta) {
                if terrain.tile_terrain[t] == 0x0f {
                    terrain.tile_terrain[t] = own_farm;
                }
            }
        }
    } else {
        if (center as usize) < TILE_COUNT {
            terrain.tile_object[center as usize] = 0x20 + tier as u8;
        }
        for &delta in &SPIRAL_25[1..9] {
            if let Some(t) = offset_tile(center, delta) {
                if !(0x21..=0x2c).contains(&terrain.tile_object[t]) {
                    terrain.tile_object[t] = 0;
                }
            }
        }
        for &delta in &SPIRAL_25[..17] {
            if let Some(t) = offset_tile(center, delta) {
                if terrain.tile_terrain[t] == 0x0f {
                    terrain.tile_terrain[t] = own_farm;
                }
            }
        }
    }
}

/// Kills a normal entity (`0..ENTITY_CAP`), cleaning up footprint, leadership, battle link, and query.
#[allow(clippy::too_many_arguments)]
pub fn kill_entity(
    terrain: &mut TerrainGrid,
    entities: &mut [Entity; TOTAL_ENTITY_SLOTS],
    entity_count: &mut u16,
    factions: &mut [FactionStats; 2],
    queried_entity: &mut u16,
    events: &mut Vec<SimEvent>,
    idx: usize,
) {
    if idx >= ENTITY_CAP || entities[idx].flags == 0 {
        return;
    }
    let e = entities[idx];
    let one_based = (idx + 1) as u16;
    let owner = e.owner;
    let tile = e.tile_idx;

    if (e.flags & EF_RUINS) != 0 {
        clear_ruins_footprint(terrain, tile);
    } else if (e.flags & EF_SETTLEMENT) != 0 {
        let is_castle = (tile as usize) < TILE_COUNT && terrain.tile_object[tile as usize] == 0x2a;
        clear_settlement_footprint(terrain, owner, tile, is_castle);
    }

    if (e.flags & EF_BATTLE) != 0 && (1..=ENTITY_CAP as i16).contains(&e.aux) {
        let opp_idx = (e.aux - 1) as usize;
        if opp_idx < ENTITY_CAP && opp_idx != idx && (entities[opp_idx].flags & EF_BATTLE) != 0 {
            let opp_base = if (entities[opp_idx].flags & EF_SETTLEMENT) != 0 {
                EF_SETTLEMENT
            } else {
                EF_WALKER
            };
            entities[opp_idx].flags = opp_base;
            entities[opp_idx].aux = 0;
        }
    }

    if (tile as usize) < TILE_COUNT && terrain.tile_entity[tile as usize] == one_based as u8 {
        terrain.tile_entity[tile as usize] = 0;
    }

    if factions[owner.index()].leader_idx == one_based {
        factions[owner.index()].leader_idx = 0;
        factions[owner.index()].magnet_tile = tile;
        events.push(SimEvent::LeaderDied { side: owner, tile });
    }

    if *queried_entity == one_based {
        *queried_entity = 0;
    }

    entities[idx] = Entity::default();
    trim_entity_count(entities, entity_count);
}

#[allow(clippy::too_many_arguments)]
fn spawn_unit(
    terrain: &mut TerrainGrid,
    entities: &mut [Entity; TOTAL_ENTITY_SLOTS],
    entity_count: &mut u16,
    side: Side,
    tile_idx: usize,
) -> Option<usize> {
    let slot = alloc_entity(entities, entity_count)?;
    entities[slot] = Entity {
        flags: EF_WALKER,
        owner: side,
        vision_range: 1,
        weapon_rating: 1,
        strength: 45,
        aux: 0,
        tile_idx: tile_idx as u16,
        move_delta: 0,
        anim_state: 0,
        knight_target: 0,
        spawned_from_tile: 0,
        ai_flag: 0,
        avoid_delta: 0,
    };
    terrain.tile_entity[tile_idx] = (slot + 1) as u8;
    Some(slot)
}

fn find_good_spawn_tile(terrain: &TerrainGrid) -> Option<usize> {
    for idx in 0x80..TILE_COUNT {
        if terrain.tile_terrain[idx] == 0x0f && terrain.tile_entity[idx] == 0 {
            return Some(idx);
        }
    }
    (0..TILE_COUNT).find(|&idx| terrain.tile_terrain[idx] != 0x00 && terrain.tile_entity[idx] == 0)
}

fn find_evil_spawn_tile(terrain: &TerrainGrid) -> Option<usize> {
    for idx in (0x80..=0xf80).rev() {
        if terrain.tile_terrain[idx] == 0x0f && terrain.tile_entity[idx] == 0 {
            return Some(idx);
        }
    }
    // Fixed Evil fallback: start at 0xfff and decrement strictly inside [0..=0xfff] (never 0x1000).
    let mut idx = 0xfffusize;
    loop {
        if terrain.tile_terrain[idx] != 0x00 && terrain.tile_entity[idx] == 0 {
            return Some(idx);
        }
        if idx == 0 {
            return None;
        }
        idx -= 1;
    }
}

/// Spawns starting Good and Evil populations and promotes each side's last spawned unit to Leader.
#[allow(clippy::too_many_arguments)]
pub fn spawn_initial_populations(
    terrain: &mut TerrainGrid,
    entities: &mut [Entity; TOTAL_ENTITY_SLOTS],
    entity_count: &mut u16,
    factions: &mut [FactionStats; 2],
    score: &mut i32,
    local_side: Side,
    good_count: u8,
    evil_count: u8,
) {
    let local_start = match local_side {
        Side::Good => good_count,
        Side::Evil => evil_count,
    };
    *score += 10 * local_start as i32;

    let mut last_good = None;
    for _ in 0..good_count {
        let Some(tile_idx) = find_good_spawn_tile(terrain) else {
            break;
        };
        if let Some(slot) = spawn_unit(terrain, entities, entity_count, Side::Good, tile_idx) {
            last_good = Some(slot);
            factions[Side::Good.index()].total_pop_hp += 45;
        }
    }
    if let Some(slot) = last_good {
        factions[Side::Good.index()].leader_idx = (slot + 1) as u16;
    }

    let mut last_evil = None;
    for _ in 0..evil_count {
        let Some(tile_idx) = find_evil_spawn_tile(terrain) else {
            break;
        };
        if let Some(slot) = spawn_unit(terrain, entities, entity_count, Side::Evil, tile_idx) {
            last_evil = Some(slot);
            factions[Side::Evil.index()].total_pop_hp += 45;
        }
    }
    if let Some(slot) = last_evil {
        factions[Side::Evil.index()].leader_idx = (slot + 1) as u16;
    }
}

fn settlement_tier_from_obj(obj: u8) -> usize {
    if obj == 0x2a || obj == 0x3f {
        10
    } else if (0x21..=0x29).contains(&obj) {
        (obj - 0x20) as usize
    } else if (0x36..=0x3e).contains(&obj) {
        (obj - 0x35) as usize
    } else {
        1
    }
}

/// Recomputes faction population totals, town/castle counts, and AI targeting pointers.
pub fn recount_factions(
    terrain: &TerrainGrid,
    entities: &[Entity; TOTAL_ENTITY_SLOTS],
    entity_count: u16,
    factions: &mut [FactionStats; 2],
    players: &mut [PlayerConfig; 2],
) {
    for s in 0..2 {
        factions[s].town_count = 0;
        factions[s].total_pop_hp = 0;
        players[s].castle_count = 0;
        players[s].town_count = 0;
        players[s].enemy_largest_town = 0;
        players[s].enemy_oldest_target = 0;
        players[s].own_newest_town = 0;
    }

    let mut enemy_largest_cap = [0i16; 2];
    let mut enemy_oldest_birth = [i32::MAX; 2];
    let mut enemy_oldest_walker = [0u16; 2];
    let mut own_newest_birth = [i32::MIN; 2];

    let limit = (entity_count as usize).min(ENTITY_CAP);
    for (idx, e) in entities.iter().enumerate().take(limit) {
        if e.flags == 0 || (e.flags & EF_RUINS) != 0 {
            continue;
        }
        let s = e.owner.index();
        let opp = e.owner.opposite().index();
        let one_based = (idx + 1) as u16;
        if e.strength > 0 {
            factions[s].total_pop_hp += e.strength as i32;
        }

        if (e.flags & EF_SETTLEMENT) != 0 {
            let t = e.tile_idx as usize;
            let obj = if t < TILE_COUNT {
                terrain.tile_object[t]
            } else {
                0
            };
            let is_castle = obj == 0x2a;
            if is_castle {
                players[s].castle_count += 1;
            } else {
                factions[s].town_count += 1;
                players[s].town_count += 1;
            }
            let cap_proxy = if is_castle {
                3050
            } else {
                terrain.eval_flatland(e.owner, e.tile_idx).score
            };
            if cap_proxy > enemy_largest_cap[opp] {
                enemy_largest_cap[opp] = cap_proxy;
                players[opp].enemy_largest_town = one_based;
            }
            let birth = e.aux as i32;
            if birth < enemy_oldest_birth[opp] {
                enemy_oldest_birth[opp] = birth;
                players[opp].enemy_oldest_target = one_based;
            }
            if birth >= own_newest_birth[s] {
                own_newest_birth[s] = birth;
                players[s].own_newest_town = one_based;
            }
        } else if enemy_oldest_walker[opp] == 0 {
            enemy_oldest_walker[opp] = one_based;
        }
    }

    for opp in 0..2 {
        if players[opp].enemy_oldest_target == 0 {
            players[opp].enemy_oldest_target = enemy_oldest_walker[opp];
        }
    }

    for f in factions.iter_mut() {
        let lidx = f.leader_idx as usize;
        if lidx != 0 && (lidx > ENTITY_CAP || entities[lidx - 1].flags == 0) {
            f.leader_idx = 0;
        }
    }
}

fn is_settleable_tile(terrain: &TerrainGrid, owner: Side, tile: u16, require_empty: bool) -> bool {
    let idx = tile as usize;
    if idx >= TILE_COUNT || terrain.tile_terrain[idx] != 0x0f {
        return false;
    }
    if require_empty && terrain.tile_entity[idx] != 0 {
        return false;
    }
    if terrain.eval_flatland(owner, tile).score == 0 {
        return false;
    }
    for &delta in &SPIRAL_25[9..17] {
        if let Some(t) = offset_tile(tile, delta) {
            if (0x21..=0x2c).contains(&terrain.tile_object[t]) {
                return false;
            }
        }
    }
    true
}

/// Runs Mode 1-3 local multi-ray scanning starting at `start_ray` (`1..=8`), keeping the
/// original `9 -> 0` wrap and `delta != move_delta` meandering exploration quirk.
pub fn mode123_choose_delta(
    terrain: &TerrainGrid,
    entities: &[Entity; TOTAL_ENTITY_SLOTS],
    idx: usize,
    behavior_mode: u8,
    start_ray: usize,
) -> i16 {
    let e = &entities[idx];
    let owner = e.owner;
    let origin = e.tile_idx;
    let range = e.vision_range.clamp(1, 4) as usize;
    let move_delta = e.move_delta as i16;

    // Buckets: [0] settleable, [1] battle, [2] enemy, [3] friendly walker, [4] explore.
    let mut bucket: [Option<i16>; 4] = [None; 4];
    let mut best_explore_visits = u16::MAX;
    let mut best_explore_delta = 999i16;
    let mut same_dir_visits = u16::MAX;
    let mut same_dir_delta = 999i16;

    // Slot 0: current tile.
    if is_settleable_tile(terrain, owner, origin, false) {
        bucket[0] = Some(0);
    }

    // Kept quirk: ray index wraps 9 -> 0 instead of 1 (skipping 1 compass ray when start_ray > 1).
    let mut ray = if (1..=8).contains(&start_ray) {
        start_ray
    } else {
        1
    };
    for _ in 0..8 {
        if ray == 0 {
            if bucket[0].is_none() && is_settleable_tile(terrain, owner, origin, false) {
                bucket[0] = Some(0);
            }
        } else {
            let delta = DIR_DELTAS[ray - 1];
            let mut cur = origin;
            for dist in 1..=range {
                if terrain.check_walkable(cur, delta) != 0 {
                    break;
                }
                let Some(next_idx) = offset_tile(cur, delta) else {
                    break;
                };
                let next_tile = next_idx as u16;
                let occ = terrain.tile_entity[next_idx];
                if occ > 0 && occ as usize <= ENTITY_CAP {
                    let other = &entities[occ as usize - 1];
                    if other.flags != 0 && (other.flags & EF_RUINS) == 0 {
                        if (other.flags & EF_BATTLE) != 0 && bucket[1].is_none() {
                            bucket[1] = Some(delta);
                        } else if other.owner != owner && bucket[2].is_none() {
                            bucket[2] = Some(delta);
                        } else if other.owner == owner
                            && (other.flags & EF_WALKER) != 0
                            && bucket[3].is_none()
                        {
                            bucket[3] = Some(delta);
                        }
                    }
                }
                if bucket[0].is_none() && is_settleable_tile(terrain, owner, next_tile, true) {
                    bucket[0] = Some(delta);
                }
                if dist == 1 {
                    let visits = terrain.tile_visits[next_idx];
                    // Kept quirk: compares delta != move_delta (not != -move_delta).
                    if delta != move_delta {
                        if visits < best_explore_visits {
                            best_explore_visits = visits;
                            best_explore_delta = delta;
                        }
                    } else if visits < same_dir_visits {
                        same_dir_visits = visits;
                        same_dir_delta = delta;
                    }
                }
                cur = next_tile;
            }
        }
        ray += 1;
        if ray == 9 {
            ray = 0;
        }
    }

    let explore = if best_explore_delta != 999 {
        Some(best_explore_delta)
    } else if same_dir_delta != 999 {
        Some(same_dir_delta)
    } else {
        None
    };

    let order: [Option<i16>; 5] = match behavior_mode {
        2 => [bucket[3], bucket[0], bucket[1], bucket[2], explore],
        3 => [bucket[2], bucket[0], bucket[1], bucket[3], explore],
        _ => [bucket[0], bucket[1], bucket[2], bucket[3], explore],
    };

    order.into_iter().flatten().next().unwrap_or(999)
}

fn dir_toward(from_tile: u16, to_tile: u16) -> usize {
    let fx = (from_tile as i32) & 63;
    let fy = (from_tile as i32) >> 6;
    let tx = (to_tile as i32) & 63;
    let ty = (to_tile as i32) >> 6;
    match ((tx - fx).signum(), (ty - fy).signum()) {
        (0, -1) => 0,
        (1, -1) => 1,
        (1, 0) => 2,
        (1, 1) => 3,
        (0, 1) => 4,
        (-1, 1) => 5,
        (-1, 0) => 6,
        (-1, -1) => 7,
        _ => 0,
    }
}

fn choose_directed_delta(ctx: &mut SimCtx<'_>, idx: usize, target_tile: u16) -> i16 {
    let e = ctx.entities[idx];
    let owner = e.owner;
    let tile = e.tile_idx;
    if tile == target_tile {
        return 0;
    }
    let knight = is_knight(&e);
    let start_dir = dir_toward(tile, target_tile);

    let is_dir_passable = |ctx: &SimCtx<'_>, delta: i16| -> bool {
        match ctx.terrain.check_walkable(tile, delta) {
            0 => {
                if knight {
                    offset_tile(tile, delta)
                        .map(|d| ctx.terrain.tile_terrain[d] != 0x35)
                        .unwrap_or(false)
                } else {
                    true
                }
            }
            2 => *ctx.armageddon,
            _ => false,
        }
    };

    // 1. Direct step toward target: take immediately if passable and clear wall-follow memory.
    let direct_delta = DIR_DELTAS[start_dir];
    if is_dir_passable(ctx, direct_delta) {
        ctx.entities[idx].avoid_delta = 0;
        return direct_delta;
    }

    // 2. Direct obstacle blocked: queue water/swamp bridge Raise Land for AI / Armageddon,
    //    and wait 1 tick on the shore so the unit steps straight onto the newly raised tile
    //    instead of wandering away along the coastline.
    let direct_rc = ctx.terrain.check_walkable(tile, direct_delta);
    let s = owner.index();
    if let Some(dest) = offset_tile(tile, direct_delta) {
        let dest_x = (dest & 63) as u8;
        let dest_y = (dest >> 6) as u8;
        let is_water = direct_rc == 3;
        let is_swamp = direct_rc == 0 && ctx.terrain.tile_terrain[dest] == 0x35;
        let ai_can_raise = ctx.players[s].is_ai
            && ctx.players[s]
                .options_flags
                .contains(PlayerPerm::MODIFY_LAND)
            && !ctx.game_options.contains(GameOptions::CANNOT_BUILD)
            && ctx.factions[s].mana >= MANA_THRESHOLDS[1];
        let can_bridge_water = is_water && (*ctx.armageddon || ai_can_raise);
        let can_bridge_swamp = is_swamp
            && !*ctx.armageddon
            && ai_can_raise
            && !ctx.game_options.contains(GameOptions::ONLY_BUILD_UP)
            && ctx.terrain.heightmap[dest_y as usize * VERTEX_GRID + dest_x as usize] < 8;

        if can_bridge_water || can_bridge_swamp {
            if ctx.players[s].cmd == 0 {
                ctx.players[s].cmd = 1;
                ctx.players[s].arg1 = dest_x;
                ctx.players[s].arg2 = dest_y;
                ctx.entities[idx].avoid_delta = 0;
                return 0;
            }
            if *ctx.armageddon && can_bridge_water {
                // Another unit claimed cmd this tick; hold shore position until next tick's raise.
                ctx.entities[idx].avoid_delta = 0;
                return 0;
            }
        }
    }

    // 3. Clockwise obstacle wall-following starting at `ideal - 1` (`FUN_12e5_0e26`).
    let mut fallback = None;
    for k in 0..8 {
        let dir = (start_dir + 7 + k) & 7;
        let delta = DIR_DELTAS[dir];
        if !is_dir_passable(ctx, delta) {
            continue;
        }
        if delta as i8 != e.avoid_delta {
            ctx.entities[idx].avoid_delta = (-delta) as i8;
            return delta;
        }
        if fallback.is_none() {
            fallback = Some(delta);
        }
    }
    fallback.unwrap_or(999)
}

fn merge_walker_into(ctx: &mut SimCtx<'_>, src_idx: usize, dst_idx: usize) {
    let src = ctx.entities[src_idx];
    let dst = &mut ctx.entities[dst_idx];
    let sum = (dst.strength as i32 + src.strength as i32).min(MAX_UNIT_STRENGTH as i32) as i16;
    dst.strength = sum;
    dst.weapon_rating = dst.weapon_rating.max(src.weapon_rating);
    if (dst.flags & (EF_BLOCKED | EF_STUCK)) != 0 {
        dst.flags &= !(EF_BLOCKED | EF_STUCK);
        dst.aux = 0;
    }
    let src_id = (src_idx + 1) as u16;
    let dst_id = (dst_idx + 1) as u16;
    let s = src.owner.index();
    if ctx.factions[s].leader_idx == src_id {
        ctx.factions[s].leader_idx = dst_id;
    }
    if *ctx.queried_entity == src_id {
        *ctx.queried_entity = dst_id;
    }
    if src.knight_target != 0 {
        dst.knight_target = src.knight_target;
        dst.ai_flag = 1;
        if ctx.factions[s].leader_idx == dst_id {
            ctx.factions[s].leader_idx = 0;
            ctx.factions[s].magnet_tile = dst.tile_idx;
        }
    }

    let old_tile = src.tile_idx;
    if src.spawned_from_tile != old_tile
        && (old_tile as usize) < TILE_COUNT
        && ctx.terrain.tile_entity[old_tile as usize] == src_id as u8
    {
        ctx.terrain.tile_entity[old_tile as usize] = 0;
    }
    ctx.entities[src_idx] = Entity::default();
    trim_entity_count(ctx.entities, ctx.entity_count);
}

fn execute_walker_step(ctx: &mut SimCtx<'_>, idx: usize, delta: i16) {
    let old_tile = ctx.entities[idx].tile_idx;
    let Some(dest) = offset_tile(old_tile, delta) else {
        ctx.entities[idx].flags |= EF_STUCK;
        ctx.entities[idx].aux = 7;
        ctx.entities[idx].move_delta = 0;
        return;
    };
    let occ = ctx.terrain.tile_entity[dest];
    let one_based = (idx + 1) as u8;
    let owner = ctx.entities[idx].owner;

    if occ == 0 {
        if ctx.entities[idx].spawned_from_tile == old_tile {
            ctx.entities[idx].spawned_from_tile = 0;
        } else if (old_tile as usize) < TILE_COUNT
            && ctx.terrain.tile_entity[old_tile as usize] == one_based
        {
            ctx.terrain.tile_entity[old_tile as usize] = 0;
        }
        if (old_tile as usize) < TILE_COUNT {
            ctx.terrain.tile_visits[old_tile as usize] =
                ctx.terrain.tile_visits[old_tile as usize].saturating_add(1);
        }
        ctx.entities[idx].tile_idx = dest as u16;
        ctx.entities[idx].move_delta = delta as i8;
        ctx.entities[idx].anim_state = 0;
        ctx.terrain.tile_entity[dest] = one_based;
        return;
    }

    if occ as usize > ENTITY_CAP {
        ctx.entities[idx].flags |= EF_BLOCKED;
        ctx.entities[idx].aux = 0;
        ctx.entities[idx].move_delta = 0;
        return;
    }

    let other_idx = occ as usize - 1;
    if other_idx == idx {
        return;
    }
    let other_flags = ctx.entities[other_idx].flags;
    if (other_flags & EF_RUINS) != 0 || other_flags == 0 {
        ctx.entities[idx].flags |= EF_BLOCKED;
        ctx.entities[idx].aux = 0;
        ctx.entities[idx].move_delta = 0;
        return;
    }

    if ctx.entities[other_idx].owner == owner {
        if is_knight(&ctx.entities[idx]) && (other_flags & EF_SETTLEMENT) != 0 {
            ctx.entities[idx].flags |= EF_BLOCKED;
            ctx.entities[idx].aux = 0;
            ctx.entities[idx].move_delta = 0;
            return;
        }
        merge_walker_into(ctx, idx, other_idx);
        return;
    }

    // Enemy non-ruin: reinforce ongoing battle or initiate combat.
    if (other_flags & EF_BATTLE) != 0 {
        let opp_aux = ctx.entities[other_idx].aux;
        if (1..=ENTITY_CAP as i16).contains(&opp_aux) {
            let friend_idx = (opp_aux - 1) as usize;
            if friend_idx != idx
                && ctx.entities[friend_idx].flags != 0
                && ctx.entities[friend_idx].owner == owner
            {
                merge_walker_into(ctx, idx, friend_idx);
                return;
            }
        }
        ctx.entities[idx].flags |= EF_BLOCKED;
        ctx.entities[idx].aux = 0;
        ctx.entities[idx].move_delta = 0;
        return;
    }

    if ctx.entities[idx].spawned_from_tile == old_tile {
        ctx.entities[idx].spawned_from_tile = 0;
    } else if (old_tile as usize) < TILE_COUNT
        && ctx.terrain.tile_entity[old_tile as usize] == one_based
    {
        ctx.terrain.tile_entity[old_tile as usize] = 0;
    }
    if (old_tile as usize) < TILE_COUNT {
        ctx.terrain.tile_visits[old_tile as usize] =
            ctx.terrain.tile_visits[old_tile as usize].saturating_add(1);
    }

    ctx.entities[idx].flags = EF_BATTLE;
    ctx.entities[idx].aux = (other_idx + 1) as i16;
    ctx.entities[idx].tile_idx = dest as u16;
    ctx.entities[idx].move_delta = 0;
    ctx.entities[idx].anim_state = 0;

    ctx.entities[other_idx].flags = (other_flags & 0x07) | EF_BATTLE;
    ctx.entities[other_idx].aux = (idx + 1) as i16;
    ctx.entities[other_idx].move_delta = 0;
}

fn tick_battle(ctx: &mut SimCtx<'_>, atk_idx: usize, handled: &mut [bool; ENTITY_CAP]) {
    let aux = ctx.entities[atk_idx].aux;
    if !(1..=ENTITY_CAP as i16).contains(&aux) {
        ctx.entities[atk_idx].flags = EF_WALKER;
        ctx.entities[atk_idx].aux = 0;
        return;
    }
    let def_idx = (aux - 1) as usize;
    if ctx.entities[def_idx].flags == 0 || (ctx.entities[def_idx].flags & EF_BATTLE) == 0 {
        ctx.entities[atk_idx].flags = EF_WALKER;
        ctx.entities[atk_idx].aux = 0;
        return;
    }

    let def_was_settlement = (ctx.entities[def_idx].flags & EF_SETTLEMENT) != 0;
    let battle_tile = ctx.entities[def_idx].tile_idx;
    let def_obj = if (battle_tile as usize) < TILE_COUNT {
        ctx.terrain.tile_object[battle_tile as usize]
    } else {
        0
    };
    let def_was_castle = def_was_settlement && def_obj == 0x2a;

    // Exact Bullfrog combat formula: roll Defender FIRST, then Attacker.
    let d_roll = ctx.entities[def_idx].strength as i32 * ((ctx.prng.next() % 3) as i32 + 1);
    let a_roll = ctx.entities[atk_idx].strength as i32 * ((ctx.prng.next() % 3) as i32 + 1);
    let base = (a_roll.min(d_roll) / 100) as i16;
    let dmg_to_def = (ctx.entities[atk_idx].weapon_rating as i16)
        .saturating_mul(base)
        .saturating_add(10);
    let dmg_to_atk = (ctx.entities[def_idx].weapon_rating as i16)
        .saturating_mul(base)
        .saturating_add(10);
    ctx.entities[def_idx].strength = ctx.entities[def_idx].strength.saturating_sub(dmg_to_def);
    ctx.entities[atk_idx].strength = ctx.entities[atk_idx].strength.saturating_sub(dmg_to_atk);

    let atk_dead = ctx.entities[atk_idx].strength <= 0;
    let def_dead = ctx.entities[def_idx].strength <= 0;
    if !atk_dead && !def_dead {
        return;
    }

    if atk_dead && def_dead {
        handled[def_idx] = true;
        kill_entity(
            ctx.terrain,
            ctx.entities,
            ctx.entity_count,
            ctx.factions,
            ctx.queried_entity,
            ctx.events,
            atk_idx,
        );
        kill_entity(
            ctx.terrain,
            ctx.entities,
            ctx.entity_count,
            ctx.factions,
            ctx.queried_entity,
            ctx.events,
            def_idx,
        );
        return;
    }

    let (win_idx, lose_idx) = if def_dead {
        (atk_idx, def_idx)
    } else {
        (def_idx, atk_idx)
    };
    handled[atk_idx] = true;
    handled[def_idx] = true;
    let win_owner = ctx.entities[win_idx].owner;
    let lose_owner = ctx.entities[lose_idx].owner;
    let lose_was_settlement = lose_idx == def_idx && def_was_settlement;
    let lose_was_knight = is_knight(&ctx.entities[lose_idx]);
    let lose_was_leader = ctx.factions[lose_owner.index()].leader_idx == (lose_idx + 1) as u16;

    let mana_reward = if lose_was_settlement {
        let tier = settlement_tier_from_obj(def_obj);
        ctx.world.bldg_kill_mana[tier.min(10)] as i32
    } else if lose_was_knight {
        ctx.world.kill_mana[1] as i32
    } else if lose_was_leader {
        ctx.world.kill_mana[2] as i32
    } else {
        ctx.world.kill_mana[0] as i32
    };
    ctx.factions[win_owner.index()].mana += mana_reward;
    ctx.factions[lose_owner.index()].mana =
        (ctx.factions[lose_owner.index()].mana - mana_reward).max(MIN_MANA);

    ctx.battles_won[win_owner.index()] += 1;
    ctx.events.push(SimEvent::BattleWon {
        winner: win_owner,
        tile: battle_tile,
    });

    let win_was_settlement = win_idx == def_idx && def_was_settlement;
    let win_is_knight = is_knight(&ctx.entities[win_idx]);
    ctx.entities[win_idx].flags = if win_was_settlement {
        EF_SETTLEMENT | EF_CHEER
    } else {
        EF_WALKER | EF_CHEER
    };
    ctx.entities[win_idx].anim_state = 0x55;
    ctx.entities[win_idx].aux = 0;

    if lose_was_settlement && win_is_knight {
        // Knight razes defeated settlement into burning ruins (bounds-checked 17 or 25 tiles).
        scorch_settlement_footprint(ctx.terrain, lose_owner, battle_tile, def_was_castle);
        if ctx.factions[lose_owner.index()].leader_idx == (lose_idx + 1) as u16 {
            ctx.factions[lose_owner.index()].leader_idx = 0;
            ctx.factions[lose_owner.index()].magnet_tile = battle_tile;
            ctx.events.push(SimEvent::LeaderDied {
                side: lose_owner,
                tile: battle_tile,
            });
        }
        if *ctx.queried_entity == (lose_idx + 1) as u16 {
            *ctx.queried_entity = 0;
        }
        ctx.entities[lose_idx].flags = EF_RUINS;
        ctx.entities[lose_idx].strength = 1;
        ctx.entities[lose_idx].aux = 40;
        ctx.entities[lose_idx].knight_target = 0;
        ctx.entities[lose_idx].anim_state = 0;
        return;
    }

    // Standard kill of loser.
    ctx.entities[lose_idx].flags &= !EF_BATTLE;
    ctx.entities[lose_idx].aux = 0;
    kill_entity(
        ctx.terrain,
        ctx.entities,
        ctx.entity_count,
        ctx.factions,
        ctx.queried_entity,
        ctx.events,
        lose_idx,
    );

    if (battle_tile as usize) < TILE_COUNT {
        ctx.terrain.tile_entity[battle_tile as usize] = (win_idx + 1) as u8;
    }
    ctx.entities[win_idx].tile_idx = battle_tile;

    // Non-Knight winner converts defeated settlement if viable flatland remains.
    if lose_was_settlement && !win_is_knight && !*ctx.armageddon {
        let eval = ctx.terrain.eval_flatland(win_owner, battle_tile);
        if eval.score > 0 {
            let is_castle = eval.score == 3050;
            let tier = if is_castle {
                10
            } else {
                ((eval.score as usize) * 10) / 305
            };
            stamp_settlement(ctx.terrain, win_owner, battle_tile, tier, is_castle);
            ctx.entities[win_idx].flags = EF_SETTLEMENT | EF_CHEER;
            ctx.entities[win_idx].aux = ctx.tick_count as i16;
        }
    }
}

fn tick_settlement(ctx: &mut SimCtx<'_>, idx: usize) {
    let owner = ctx.entities[idx].owner;
    let tile = ctx.entities[idx].tile_idx;
    let eval = ctx.terrain.eval_flatland(owner, tile);
    let was_castle = (tile as usize) < TILE_COUNT && ctx.terrain.tile_object[tile as usize] == 0x2a;

    if eval.score == 0 || is_knight(&ctx.entities[idx]) || *ctx.armageddon {
        clear_settlement_footprint(ctx.terrain, owner, tile, was_castle);
        ctx.entities[idx].flags = EF_WALKER;
        ctx.entities[idx].anim_state = 0;
        ctx.entities[idx].spawned_from_tile = 0;
        ctx.entities[idx].ai_flag = 0;
        return;
    }

    let is_castle = eval.score == 3050;
    let tier = if is_castle {
        10
    } else {
        ((eval.score as usize) * 10) / 305
    };
    let cap = if is_castle { 3050 } else { eval.score };
    if was_castle && !is_castle {
        clear_settlement_footprint(ctx.terrain, owner, tile, true);
    }
    stamp_settlement(ctx.terrain, owner, tile, tier, is_castle);
    ctx.entities[idx].anim_state = if is_castle { 0x2a } else { 0x20 + tier as u8 };

    if (ctx.tick_count & 7) != 0 {
        return;
    }

    let s = owner.index();
    let mut split_cap = cap;
    if tier == 10
        && ctx.players[s].is_ai
        && !ctx.players[s].ai_lockout
        && ctx.entities[idx].strength > 305
    {
        split_cap = 305;
        ctx.players[s].ai_lockout = true;
    }

    ctx.factions[s].mana += ctx.world.mana_gen[tier] as i32;
    ctx.entities[idx].weapon_rating = ctx.world.weapon_rating[tier] as u8;

    if ctx.entities[idx].strength > split_cap {
        if let Some(child_idx) = alloc_entity(ctx.entities, ctx.entity_count) {
            let half = split_cap >> 1;
            let child_str = ctx.entities[idx].strength - half;
            let parent_vision = ctx.entities[idx].vision_range;
            let parent_weapon = ctx.entities[idx].weapon_rating;
            ctx.entities[idx].strength = half;
            ctx.entities[idx].vision_range = (parent_vision + 1).min(4);
            ctx.entities[child_idx] = Entity {
                flags: EF_WALKER,
                owner,
                vision_range: parent_vision,
                weapon_rating: parent_weapon,
                strength: child_str,
                aux: 0,
                tile_idx: tile,
                move_delta: 0,
                anim_state: 0,
                knight_target: 0,
                spawned_from_tile: tile,
                ai_flag: 0,
                avoid_delta: 0,
            };
            let parent_id = (idx + 1) as u16;
            let child_id = (child_idx + 1) as u16;
            if ctx.factions[s].leader_idx == parent_id {
                ctx.factions[s].leader_idx = child_id;
            }
            if *ctx.queried_entity == parent_id {
                *ctx.queried_entity = child_id;
            }
        } else if !*ctx.cap_monster_spawned {
            *ctx.cap_monster_spawned = true;
            let _ = phenomena::spawn_phenomenon(
                ctx.terrain,
                ctx.entities,
                ctx.entity_count,
                ctx.factions,
                ctx.queried_entity,
                ctx.prng,
                ctx.events,
                1,
            );
        }
    }

    ctx.entities[idx].strength = ctx.entities[idx]
        .strength
        .saturating_add(ctx.world.pop_growth[tier]);
    if ctx.entities[idx].strength <= 0 {
        kill_entity(
            ctx.terrain,
            ctx.entities,
            ctx.entity_count,
            ctx.factions,
            ctx.queried_entity,
            ctx.events,
            idx,
        );
    }
}

fn tick_walker(ctx: &mut SimCtx<'_>, idx: usize) {
    let owner = ctx.entities[idx].owner;
    let tile = ctx.entities[idx].tile_idx;
    let in_water = (tile as usize) < TILE_COUNT && ctx.terrain.tile_terrain[tile as usize] == 0x00;

    if in_water {
        if (ctx.entities[idx].flags & EF_DROWN) == 0 {
            ctx.entities[idx].flags = EF_DROWN | EF_WALKER;
            ctx.entities[idx].anim_state = 0;
            return;
        }
        if ctx.game_options.contains(GameOptions::WATER_IS_FATAL) {
            kill_entity(
                ctx.terrain,
                ctx.entities,
                ctx.entity_count,
                ctx.factions,
                ctx.queried_entity,
                ctx.events,
                idx,
            );
            return;
        }
        ctx.entities[idx].strength = ctx.entities[idx]
            .strength
            .saturating_sub(2 * ctx.world.walker_drain);
        if ctx.entities[idx].strength <= 0 {
            kill_entity(
                ctx.terrain,
                ctx.entities,
                ctx.entity_count,
                ctx.factions,
                ctx.queried_entity,
                ctx.events,
                idx,
            );
        }
        return;
    } else if (ctx.entities[idx].flags & EF_DROWN) != 0 {
        ctx.entities[idx].flags = EF_WALKER;
        ctx.entities[idx].anim_state = 0;
    }

    if (ctx.entities[idx].flags & (EF_BLOCKED | EF_STUCK)) != 0 {
        ctx.entities[idx].strength = ctx.entities[idx]
            .strength
            .saturating_sub(ctx.world.walker_drain);
        if ctx.entities[idx].strength <= 0 {
            kill_entity(
                ctx.terrain,
                ctx.entities,
                ctx.entity_count,
                ctx.factions,
                ctx.queried_entity,
                ctx.events,
                idx,
            );
            return;
        }
        ctx.entities[idx].aux += 1;
        if ctx.entities[idx].aux >= 16 {
            ctx.entities[idx].flags &= !(EF_BLOCKED | EF_STUCK);
            ctx.entities[idx].aux = 0;
            ctx.entities[idx].anim_state = 0;
        }
        return;
    }

    if ctx.entities[idx].move_delta != 0 {
        if ctx.entities[idx].anim_state < 7 {
            ctx.entities[idx].anim_state += 1;
            return;
        }
        // Step completion (8th tick).
        ctx.entities[idx].strength = ctx.entities[idx]
            .strength
            .saturating_sub(ctx.world.walker_drain);
        if ctx.entities[idx].strength <= 0 {
            kill_entity(
                ctx.terrain,
                ctx.entities,
                ctx.entity_count,
                ctx.factions,
                ctx.queried_entity,
                ctx.events,
                idx,
            );
            return;
        }
        if (tile as usize) < TILE_COUNT && ctx.terrain.tile_terrain[tile as usize] == 0x35 {
            ctx.events.push(SimEvent::Sfx(SfxId::SwampSink));
            if !ctx.game_options.contains(GameOptions::SWAMPS_BOTTOMLESS) {
                ctx.terrain.tile_terrain[tile as usize] = 0x0f;
            }
            kill_entity(
                ctx.terrain,
                ctx.entities,
                ctx.entity_count,
                ctx.factions,
                ctx.queried_entity,
                ctx.events,
                idx,
            );
            return;
        }
        ctx.entities[idx].anim_state = 0;
        ctx.entities[idx].move_delta = 0;
    }

    let s = owner.index();
    let one_based = (idx + 1) as u16;
    let knight = is_knight(&ctx.entities[idx]);

    if ctx.factions[s].leader_idx == 0 && !knight && tile == ctx.factions[s].magnet_tile {
        ctx.factions[s].leader_idx = one_based;
    }

    let mode = ctx.factions[s].behavior_mode;
    let chosen = if knight || *ctx.armageddon || mode == 0 {
        let target = if knight {
            if let Some(enemy_idx) = find_nearest_enemy(ctx.entities, owner, tile) {
                ctx.entities[idx].knight_target = (enemy_idx + 1) as u16;
                ctx.entities[enemy_idx].tile_idx
            } else {
                ctx.entities[idx].knight_target = one_based;
                tile
            }
        } else if ctx.factions[s].leader_idx == one_based {
            ctx.factions[s].magnet_tile
        } else if ctx.factions[s].leader_idx != 0 {
            let l_idx = (ctx.factions[s].leader_idx - 1) as usize;
            if l_idx < ENTITY_CAP && ctx.entities[l_idx].flags != 0 {
                ctx.entities[l_idx].tile_idx
            } else {
                ctx.factions[s].magnet_tile
            }
        } else {
            ctx.factions[s].magnet_tile
        };
        choose_directed_delta(ctx, idx, target)
    } else {
        let start_ray = (ctx.prng.next() % 8) as usize + 1;
        mode123_choose_delta(ctx.terrain, ctx.entities, idx, mode, start_ray)
    };

    if chosen == 0 {
        if !knight && !*ctx.armageddon && mode != 0 {
            let eval = ctx.terrain.eval_flatland(owner, tile);
            if eval.score > 0 {
                let is_castle = eval.score == 3050;
                let tier = if is_castle {
                    10
                } else {
                    ((eval.score as usize) * 10) / 305
                };
                stamp_settlement(ctx.terrain, owner, tile, tier, is_castle);
                ctx.entities[idx].flags = EF_SETTLEMENT;
                ctx.entities[idx].move_delta = 0;
                ctx.entities[idx].anim_state = if is_castle { 0x2a } else { 0x20 + tier as u8 };
                ctx.entities[idx].aux = ctx.tick_count as i16;
                ctx.entities[idx].spawned_from_tile = 0;
                ctx.entities[idx].ai_flag = 0;
            }
        }
    } else if chosen == 999 {
        ctx.entities[idx].flags |= EF_STUCK;
        ctx.entities[idx].aux = 7;
        ctx.entities[idx].move_delta = 0;
    } else {
        execute_walker_step(ctx, idx, chosen);
    }
}

/// Advances all normal entities (settlements, walkers, knights, battles, drowning, ruins).
pub fn tick_entities(ctx: &mut SimCtx<'_>) {
    if ctx.anim_parity == 1 {
        ctx.factions[0].mana += 1;
        ctx.factions[1].mana += 1;
    }

    *ctx.ruins_sfx_cd = ctx.ruins_sfx_cd.saturating_sub(1);
    if (ctx.visible_sfx_flags & EF_BATTLE) != 0 {
        let sfx = if ctx.anim_parity == 0 {
            SfxId::BattleClashA
        } else {
            SfxId::BattleClashB
        };
        ctx.events.push(SimEvent::Sfx(sfx));
    }
    if (ctx.visible_sfx_flags & EF_RUINS) != 0 && *ctx.ruins_sfx_cd == 0 {
        ctx.events.push(SimEvent::Sfx(SfxId::BurningRuins));
        *ctx.ruins_sfx_cd = 3;
    }

    let limit = (*ctx.entity_count as usize).min(ENTITY_CAP);
    let mut handled = [false; ENTITY_CAP];
    for idx in 0..limit {
        if handled[idx] {
            continue;
        }
        let flags = ctx.entities[idx].flags;
        if flags == 0 {
            continue;
        }

        // Enforce Leader-Knight exclusivity.
        let one_based = (idx + 1) as u16;
        let owner = ctx.entities[idx].owner;
        if is_knight(&ctx.entities[idx]) && ctx.factions[owner.index()].leader_idx == one_based {
            ctx.factions[owner.index()].leader_idx = 0;
            ctx.factions[owner.index()].magnet_tile = ctx.entities[idx].tile_idx;
        }

        if (flags & EF_RUINS) != 0 {
            ctx.entities[idx].aux -= 1;
            if ctx.entities[idx].aux <= 0 {
                kill_entity(
                    ctx.terrain,
                    ctx.entities,
                    ctx.entity_count,
                    ctx.factions,
                    ctx.queried_entity,
                    ctx.events,
                    idx,
                );
            }
            continue;
        }

        if (flags & EF_BATTLE) != 0 {
            if flags == EF_BATTLE {
                tick_battle(ctx, idx, &mut handled);
            }
            continue;
        }

        if (flags & EF_CHEER) != 0 {
            let next_anim = if ctx.entities[idx].anim_state < 0x55 {
                0x55
            } else {
                ctx.entities[idx].anim_state + 1
            };
            if next_anim >= 0x58 {
                ctx.entities[idx].flags &= !EF_CHEER;
                ctx.entities[idx].anim_state = 0;
                if (ctx.entities[idx].flags & EF_SETTLEMENT) != 0 {
                    ctx.entities[idx].aux = ctx.tick_count as i16;
                }
            } else {
                ctx.entities[idx].anim_state = next_anim;
            }
            continue;
        }

        if (flags & EF_SETTLEMENT) != 0 {
            tick_settlement(ctx, idx);
        } else if (flags & EF_WALKER) != 0 {
            tick_walker(ctx, idx);
        }
    }

    recount_factions(
        ctx.terrain,
        ctx.entities,
        *ctx.entity_count,
        ctx.factions,
        ctx.players,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        CASTLE_OVERLAYS, EF_BATTLE, EF_CHEER, EF_DROWN, EF_RUINS, EF_SETTLEMENT, EF_WALKER,
        ENTITY_CAP, MAP_SIZE, MAX_UNIT_STRENGTH, PHENOM_SLOT_0, PHENOM_SLOT_1, SPIRAL_25,
    };

    struct TestWorld {
        terrain: TerrainGrid,
        entities: [Entity; TOTAL_ENTITY_SLOTS],
        entity_count: u16,
        factions: [FactionStats; 2],
        players: [PlayerConfig; 2],
        world: WorldParams,
        game_options: GameOptions,
        prng: Prng,
        tick_count: u16,
        anim_parity: u8,
        armageddon: bool,
        paint_mode: bool,
        cap_monster_spawned: bool,
        battles_won: [i16; 2],
        queried_entity: u16,
        score: i32,
        local_side: Side,
        visible_sfx_flags: u8,
        ruins_sfx_cd: u8,
        events: Vec<SimEvent>,
    }

    impl TestWorld {
        fn new(seed: u16) -> Self {
            Self {
                terrain: TerrainGrid::new(),
                entities: [Entity::default(); TOTAL_ENTITY_SLOTS],
                entity_count: 0,
                factions: [FactionStats::default(), FactionStats::default()],
                players: [PlayerConfig::default(), PlayerConfig::default()],
                world: WorldParams::default(),
                game_options: GameOptions::default(),
                prng: Prng::new(seed),
                tick_count: 0,
                anim_parity: 0,
                armageddon: false,
                paint_mode: false,
                cap_monster_spawned: false,
                battles_won: [0, 0],
                queried_entity: 0,
                score: 0,
                local_side: Side::Good,
                visible_sfx_flags: 0,
                ruins_sfx_cd: 0,
                events: Vec::new(),
            }
        }

        fn ctx(&mut self) -> SimCtx<'_> {
            SimCtx {
                terrain: &mut self.terrain,
                entities: &mut self.entities,
                entity_count: &mut self.entity_count,
                factions: &mut self.factions,
                players: &mut self.players,
                world: &self.world,
                game_options: self.game_options,
                prng: &mut self.prng,
                tick_count: self.tick_count,
                anim_parity: self.anim_parity,
                armageddon: &mut self.armageddon,
                paint_mode: self.paint_mode,
                cap_monster_spawned: &mut self.cap_monster_spawned,
                battles_won: &mut self.battles_won,
                queried_entity: &mut self.queried_entity,
                score: &mut self.score,
                local_side: self.local_side,
                visible_sfx_flags: self.visible_sfx_flags,
                ruins_sfx_cd: &mut self.ruins_sfx_cd,
                events: &mut self.events,
            }
        }
    }

    fn tile(x: usize, y: usize) -> u16 {
        (y * MAP_SIZE + x) as u16
    }

    fn fill_flat(terrain: &mut TerrainGrid, cx: usize, cy: usize, r: isize, terr: u8) {
        for dy in -r..=r {
            for dx in -r..=r {
                let x = cx as isize + dx;
                let y = cy as isize + dy;
                if (0..64).contains(&x) && (0..64).contains(&y) {
                    terrain.tile_terrain[y as usize * MAP_SIZE + x as usize] = terr;
                }
            }
        }
    }

    #[test]
    fn combat_rolls_defender_first_and_exact_damage() {
        let mut w = TestWorld::new(0x1234);
        let t = tile(20, 20);
        w.terrain.tile_terrain[t as usize] = 0x0f;

        // Attacker Good walker at slot 0, Defender Evil walker at slot 1.
        w.entities[0] = Entity {
            flags: EF_BATTLE,
            owner: Side::Good,
            weapon_rating: 3,
            strength: 500,
            aux: 2,
            tile_idx: t,
            ..Entity::default()
        };
        w.entities[1] = Entity {
            flags: EF_WALKER | EF_BATTLE,
            owner: Side::Evil,
            weapon_rating: 5,
            strength: 400,
            aux: 1,
            tile_idx: t,
            ..Entity::default()
        };
        w.terrain.tile_entity[t as usize] = 2;
        w.entity_count = 2;

        // Compute expected PRNG rolls with Defender rolled FIRST, then Attacker.
        let mut shadow = Prng::new(0x1234);
        let d_roll = 400i32 * ((shadow.next() % 3) as i32 + 1);
        let a_roll = 500i32 * ((shadow.next() % 3) as i32 + 1);
        let base = (a_roll.min(d_roll) / 100) as i16;
        let expected_d = 400 - (3 * base + 10);
        let expected_a = 500 - (5 * base + 10);

        tick_entities(&mut w.ctx());
        assert_eq!(w.entities[1].strength, expected_d);
        assert_eq!(w.entities[0].strength, expected_a);
        assert_eq!(w.prng.seed, shadow.seed);

        // Mutual death transfers 0 mana.
        let mut w_mut = TestWorld::new(0x0042);
        w_mut.factions[0].mana = 1000;
        w_mut.factions[1].mana = 1000;
        w_mut.entities[0] = Entity {
            flags: EF_BATTLE,
            owner: Side::Good,
            weapon_rating: 1,
            strength: 5,
            aux: 2,
            tile_idx: t,
            ..Entity::default()
        };
        w_mut.entities[1] = Entity {
            flags: EF_WALKER | EF_BATTLE,
            owner: Side::Evil,
            weapon_rating: 1,
            strength: 5,
            aux: 1,
            tile_idx: t,
            ..Entity::default()
        };
        w_mut.terrain.tile_entity[t as usize] = 2;
        w_mut.entity_count = 2;
        tick_entities(&mut w_mut.ctx());
        assert_eq!(w_mut.entities[0].flags, 0);
        assert_eq!(w_mut.entities[1].flags, 0);
        assert_eq!(w_mut.factions[0].mana, 1000);
        assert_eq!(w_mut.factions[1].mana, 1000);
        assert_eq!(w_mut.battles_won, [0, 0]);

        // Winner gets cheer (EF_CHEER = 4).
        let mut w_win = TestWorld::new(0x0100);
        w_win.factions[0].mana = 1000;
        w_win.factions[1].mana = 1000;
        w_win.entities[0] = Entity {
            flags: EF_BATTLE,
            owner: Side::Good,
            weapon_rating: 10,
            strength: 200,
            aux: 2,
            tile_idx: t,
            ..Entity::default()
        };
        w_win.entities[1] = Entity {
            flags: EF_WALKER | EF_BATTLE,
            owner: Side::Evil,
            weapon_rating: 1,
            strength: 5,
            aux: 1,
            tile_idx: t,
            ..Entity::default()
        };
        w_win.terrain.tile_entity[t as usize] = 2;
        w_win.entity_count = 2;
        tick_entities(&mut w_win.ctx());
        assert_ne!(w_win.entities[0].flags & EF_CHEER, 0);
        assert_eq!(w_win.entities[1].flags, 0);
        assert_eq!(w_win.factions[0].mana, 1100);
        assert_eq!(w_win.factions[1].mana, 900);
        assert_eq!(w_win.battles_won[0], 1);

        // Knight winner burns corner Castle at (1, 1) without OOB panic.
        let mut w_k = TestWorld::new(0x0200);
        let castle_t = tile(1, 1);
        fill_flat(&mut w_k.terrain, 1, 1, 2, 0x20);
        for (i, &delta) in SPIRAL_25[..9].iter().enumerate() {
            if let Some(p) = offset_tile(castle_t, delta) {
                w_k.terrain.tile_object[p] = CASTLE_OVERLAYS[i] as u8;
            }
        }
        w_k.entities[0] = Entity {
            flags: EF_BATTLE,
            owner: Side::Good,
            weapon_rating: 50,
            strength: 5000,
            aux: 2,
            tile_idx: castle_t,
            knight_target: 2,
            ai_flag: 1,
            ..Entity::default()
        };
        w_k.entities[1] = Entity {
            flags: EF_SETTLEMENT | EF_BATTLE,
            owner: Side::Evil,
            weapon_rating: 1,
            strength: 10,
            aux: 1,
            tile_idx: castle_t,
            ..Entity::default()
        };
        w_k.terrain.tile_entity[castle_t as usize] = 2;
        w_k.entity_count = 2;
        tick_entities(&mut w_k.ctx());
        assert_eq!(w_k.entities[1].flags, EF_RUINS);
        assert_eq!(w_k.entities[1].aux, 40);
        assert_eq!(w_k.entities[1].strength, 1);
        assert_eq!(w_k.terrain.tile_object[castle_t as usize], 0x2a + 0x15);
        assert_eq!(w_k.terrain.tile_terrain[tile(0, 0) as usize], 0x42);
        assert_eq!(w_k.terrain.tile_terrain[tile(3, 3) as usize], 0x42);
        assert_ne!(w_k.entities[0].flags & EF_CHEER, 0);
        // Ensure opposite row end (63, 0) was never wrapped-scorched from corner (1,1).
        assert_eq!(w_k.terrain.tile_terrain[tile(63, 0) as usize], 0x00);

        // Ruins count down 40 -> 0 and disappear.
        w_k.entities[0] = Entity::default();
        w_k.terrain.tile_entity[castle_t as usize] = 2;
        for _ in 0..40 {
            tick_entities(&mut w_k.ctx());
        }
        assert_eq!(w_k.entities[1].flags, 0);
    }

    #[test]
    fn evil_fallback_spawn_always_creates_leader() {
        // Zero flat tiles anywhere; only a single coastal slope at (0, 0).
        let mut w = TestWorld::new(0);
        w.terrain.tile_terrain[0] = 0x11;
        spawn_initial_populations(
            &mut w.terrain,
            &mut w.entities,
            &mut w.entity_count,
            &mut w.factions,
            &mut w.score,
            Side::Evil,
            0,
            1,
        );
        assert_ne!(w.factions[Side::Evil.index()].leader_idx, 0);
        assert_eq!(w.score, 10);

        // Single non-flat tile at (63, 63) (0xfff) also spawns Evil Leader.
        let mut w2 = TestWorld::new(0);
        w2.terrain.tile_terrain[0xfff] = 0x11;
        spawn_initial_populations(
            &mut w2.terrain,
            &mut w2.entities,
            &mut w2.entity_count,
            &mut w2.factions,
            &mut w2.score,
            Side::Good,
            0,
            1,
        );
        assert_ne!(w2.factions[Side::Evil.index()].leader_idx, 0);
    }

    #[test]
    fn entity_cap_208_saturation_triggers_phenomenon_without_panic() {
        let mut w = TestWorld::new(0x0555);
        let center = tile(30, 30);
        fill_flat(&mut w.terrain, 30, 30, 3, 0x0f);

        // Slot 0: large Good settlement ready to split on tick_count % 8 == 0.
        w.entities[0] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Good,
            vision_range: 1,
            weapon_rating: 1,
            strength: 5000,
            tile_idx: center,
            ..Entity::default()
        };
        w.terrain.tile_entity[center as usize] = 1;

        // Fill remaining 207 slots (1..208).
        for (i, slot) in w.entities.iter_mut().enumerate().take(ENTITY_CAP).skip(1) {
            *slot = Entity {
                flags: EF_WALKER,
                owner: Side::Good,
                vision_range: 1,
                weapon_rating: 1,
                strength: 45,
                tile_idx: tile(i % 64, i / 64),
                ..Entity::default()
            };
        }
        w.entity_count = ENTITY_CAP as u16;
        w.tick_count = 8;

        tick_entities(&mut w.ctx());
        assert!(w.cap_monster_spawned);
        let p0 = w.entities[PHENOM_SLOT_0].flags != 0;
        let p1 = w.entities[PHENOM_SLOT_1].flags != 0;
        assert!(p0 || p1, "expected phenomenon slot 209 or 210 to spawn");

        // Second split must not spawn a second cap phenomenon.
        w.entities[0].strength = 5000;
        tick_entities(&mut w.ctx());
        assert!(!(w.entities[PHENOM_SLOT_0].flags != 0 && w.entities[PHENOM_SLOT_1].flags != 0));
    }

    #[test]
    fn mode1_to_3_preserves_meandering_raycast() {
        // Place an enemy at ray 1 (NE = -63 from (20, 20)).
        let mut w = TestWorld::new(0);
        let center = tile(20, 20);
        fill_flat(&mut w.terrain, 20, 20, 4, 0x0f);
        // Make center non-flat (owned farm) so ray 0 doesn't settle.
        w.terrain.tile_terrain[center as usize] = 0x1f;
        let enemy_t = (center as i16 + crate::types::DIR_DELTAS[0]) as u16; // ray 1: N (-64)
        w.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            vision_range: 2,
            tile_idx: center,
            ..Entity::default()
        };
        w.entities[1] = Entity {
            flags: EF_WALKER,
            owner: Side::Evil,
            strength: 45,
            tile_idx: enemy_t,
            ..Entity::default()
        };
        w.terrain.tile_entity[center as usize] = 1;
        w.terrain.tile_entity[enemy_t as usize] = 2;

        // start_ray = 1 visits rays 1..=8 (sees ray 1 -> -64).
        let d1 = mode123_choose_delta(&w.terrain, &w.entities, 0, 3, 1);
        assert_eq!(d1, crate::types::DIR_DELTAS[0]);

        // start_ray = 2 wraps 9 -> 0 instead of 1, skipping ray 1 completely!
        let d2 = mode123_choose_delta(&w.terrain, &w.entities, 0, 3, 2);
        assert_ne!(d2, crate::types::DIR_DELTAS[0]);

        // Exploration fallback prefers delta != move_delta (even allowing exact backtrack -move_delta).
        let mut w2 = TestWorld::new(0);
        fill_flat(&mut w2.terrain, 20, 20, 2, 0x1f);
        w2.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            vision_range: 1,
            tile_idx: center,
            move_delta: -64, // came northward
            ..Entity::default()
        };
        // Surround with high visits except N (-64 == move_delta) and S (+64 == -move_delta).
        for &d in &crate::types::DIR_DELTAS {
            if d != -64 && d != 64 {
                w2.terrain.tile_visits[(center as i16 + d) as usize] = 10;
            }
        }
        w2.terrain.tile_visits[(center as i16 - 64) as usize] = 0;
        w2.terrain.tile_visits[(center as i16 + 64) as usize] = 0;
        let chosen = mode123_choose_delta(&w2.terrain, &w2.entities, 0, 1, 1);
        assert_eq!(chosen, 64, "must prefer delta != move_delta even if backtracking");
    }

    #[test]
    fn settlement_growth_mana_split_and_abandon() {
        let mut w = TestWorld::new(0);
        let center = tile(25, 25);
        fill_flat(&mut w.terrain, 25, 25, 3, 0x0f);
        w.entities[0] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Good,
            vision_range: 1,
            weapon_rating: 1,
            strength: 3055,
            tile_idx: center,
            ..Entity::default()
        };
        w.terrain.tile_entity[center as usize] = 1;
        w.factions[0].leader_idx = 1;
        w.factions[0].mana = 0;
        w.queried_entity = 1;
        w.entity_count = 1;
        w.tick_count = 8;
        w.anim_parity = 1;

        tick_entities(&mut w.ctx());
        // Odd parity +1, Castle tier 10 mana_gen +20 => 21.
        assert_eq!(w.factions[0].mana, 21);
        assert_eq!(w.terrain.tile_object[center as usize], 0x2a);
        // Split 3055 at cap 3050 -> parent 1525 + growth 5 = 1530, child 1530.
        assert_eq!(w.entities[0].strength, 1530);
        assert_eq!(w.entities[1].strength, 1530);
        assert_eq!(w.entities[1].vision_range, 1);
        assert_eq!(w.entities[0].vision_range, 2);
        assert_eq!(w.entities[1].spawned_from_tile, center);
        assert_eq!(w.factions[0].leader_idx, 2);
        assert_eq!(w.queried_entity, 2);

        // Armageddon abandons settlement into walker.
        w.armageddon = true;
        tick_entities(&mut w.ctx());
        assert_eq!(w.entities[0].flags, EF_WALKER);
        assert_eq!(w.terrain.tile_object[center as usize], 0);
    }

    #[test]
    fn walker_swamp_drowning_merge_and_leader_knight_exclusivity() {
        let mut w = TestWorld::new(0);
        let t = tile(10, 10);
        // Harmful water: tick 1 enters drowning (0 dmg), tick 2 loses 2 * drain.
        w.game_options = GameOptions::EMPTY;
        w.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            strength: 20,
            tile_idx: t,
            ..Entity::default()
        };
        w.terrain.tile_entity[t as usize] = 1;
        w.entity_count = 1;
        tick_entities(&mut w.ctx());
        assert_eq!(w.entities[0].flags, EF_DROWN | EF_WALKER);
        assert_eq!(w.entities[0].strength, 20);
        tick_entities(&mut w.ctx());
        assert_eq!(w.entities[0].strength, 18);

        // Leader-Knight exclusivity drops magnet and clears leader_idx.
        w.terrain.tile_terrain[t as usize] = 0x0f;
        w.entities[0].flags = EF_WALKER;
        w.entities[0].knight_target = 1;
        w.factions[0].leader_idx = 1;
        w.factions[0].magnet_tile = tile(5, 5);
        tick_entities(&mut w.ctx());
        assert_eq!(w.factions[0].leader_idx, 0);
        assert_eq!(w.factions[0].magnet_tile, t);

        // Friendly merge caps at 32,000.
        let t2 = tile(11, 10);
        w.terrain.tile_terrain[t2 as usize] = 0x0f;
        w.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            strength: 20_000,
            weapon_rating: 4,
            tile_idx: t,
            move_delta: 1,
            anim_state: 7,
            ..Entity::default()
        };
        w.entities[1] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            strength: 20_000,
            weapon_rating: 2,
            tile_idx: t2,
            ..Entity::default()
        };
        w.terrain.tile_entity[t as usize] = 1;
        w.terrain.tile_entity[t2 as usize] = 2;
        w.entity_count = 2;
        w.factions[0].behavior_mode = 0;
        w.factions[0].magnet_tile = t2;
        w.factions[0].leader_idx = 2;
        tick_entities(&mut w.ctx());
        assert_eq!(w.entities[1].strength, MAX_UNIT_STRENGTH);
        assert_eq!(w.entities[1].weapon_rating, 4);
        assert_eq!(w.entities[0].flags, 0);

        // Shallow swamp kills walker on arrival and clears to 0x0f.
        let ts = tile(15, 15);
        w.terrain.tile_terrain[ts as usize] = 0x35;
        w.entities[2] = Entity {
            flags: EF_WALKER,
            owner: Side::Evil,
            strength: 45,
            tile_idx: ts,
            move_delta: 1,
            anim_state: 7,
            ..Entity::default()
        };
        w.terrain.tile_entity[ts as usize] = 3;
        w.entity_count = 3;
        w.events.clear();
        tick_entities(&mut w.ctx());
        assert_eq!(w.entities[2].flags, 0);
        assert_eq!(w.terrain.tile_terrain[ts as usize], 0x0f);
        assert!(w.events.contains(&SimEvent::Sfx(crate::types::SfxId::SwampSink)));
    }

    #[test]
    fn castle_downgrade_clears_outer_walls_and_survives_as_tier9() {
        let mut w = TestWorld::new(0);
        let center = tile(25, 25);
        fill_flat(&mut w.terrain, 25, 25, 3, 0x0f);
        w.entities[0] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Good,
            vision_range: 1,
            weapon_rating: 1,
            strength: 200,
            tile_idx: center,
            ..Entity::default()
        };
        w.terrain.tile_entity[center as usize] = 1;
        w.entity_count = 1;
        w.tick_count = 1;

        // Tick 1: forms Castle (0x2a) with 8 outer wall/turret tiles.
        tick_entities(&mut w.ctx());
        assert_eq!(w.terrain.tile_object[center as usize], 0x2a);
        for &delta in &SPIRAL_25[1..9] {
            let p = offset_tile(center, delta).unwrap();
            assert!((0x29..=0x2c).contains(&w.terrain.tile_object[p]));
        }

        // Disrupt 1 outer radius-2 star tile (SPIRAL_25[13] = (+2, -2)) to a slope.
        let corner_r2 = offset_tile(center, SPIRAL_25[13]).unwrap();
        w.terrain.tile_terrain[corner_r2] = 0x01;

        // Tick 2: downgrades to tier-9 house (0x29) and clears all 8 outer wall tiles.
        w.tick_count = 2;
        tick_entities(&mut w.ctx());
        assert_eq!(w.entities[0].flags, EF_SETTLEMENT);
        assert_eq!(w.terrain.tile_object[center as usize], 0x29);
        assert_eq!(w.entities[0].anim_state, 0x29);
        for &delta in &SPIRAL_25[1..9] {
            let p = offset_tile(center, delta).unwrap();
            assert_eq!(
                w.terrain.tile_object[p], 0,
                "outer wall tile delta={delta} should be cleared on Castle downgrade"
            );
        }
        // Radius-2 edge tiles (SPIRAL_25[17..25]) revert from owned farm to unclaimed flat (0x0f).
        for &delta in &SPIRAL_25[17..25] {
            let p = offset_tile(center, delta).unwrap();
            assert_eq!(w.terrain.tile_terrain[p], 0x0f);
        }

        // Tick 3: downgraded tier-9 house stays alive instead of collapsing.
        w.tick_count = 3;
        tick_entities(&mut w.ctx());
        assert_eq!(w.entities[0].flags, EF_SETTLEMENT);
        assert_eq!(w.terrain.tile_object[center as usize], 0x29);
        assert_eq!(w.entities[0].anim_state, 0x29);
    }
}
