use crate::state::GameState;
use crate::terrain::TerrainGrid;
use crate::types::{
    Command, Entity, GameOptions, PlayerConfig, PlayerPerm, Side, EF_DROWN, EF_RUINS,
    EF_SETTLEMENT, EF_WALKER, ENTITY_CAP, MANA_THRESHOLDS, MAP_SIZE, TILE_COUNT,
    TOTAL_ENTITY_SLOTS, VERTEX_GRID,
};

/// DOS `DS:0x334c` human auto-flatten offsets (35 valid pairs; excludes original garbage 36th pair).
pub const HUMAN_FLATTEN_OFFSETS: [(i16, i16); 35] = [
    (-1, -1), (-1, 0), (-1, 1), (0, -1), (0, 1), (1, -1), (1, 0), (1, 1),
    (2, -1), (2, 0), (2, 1), (2, 2), (1, 2), (0, 2), (-1, 2),
    (3, -1), (3, 0), (3, 1), (3, 2), (3, 3), (2, 3), (1, 3), (0, 3), (-1, 3),
    (-2, -2), (-1, -2), (0, -2), (1, -2), (2, -2), (3, -2),
    (-2, -1), (-2, 0), (-2, 1), (-2, 2), (-2, 3),
];

/// DOS `DS:0x33da` AI 9x9 outer-inward settlement plateau offsets (81 pairs).
pub const AI_FLATTEN_OFFSETS: [(i16, i16); 81] = [
    (-4, -4), (-4, -3), (-4, -2), (-4, -1), (-4, 0), (-4, 1), (-4, 2), (-4, 3), (-4, 4),
    (-3, -4), (-3, -3), (-3, -2), (-3, -1), (-3, 0), (-3, 1), (-3, 2), (-3, 3), (-3, 4),
    (4, -4), (4, -3), (4, -2), (4, -1), (4, 0), (4, 1), (4, 2), (4, 3), (4, 4),
    (3, -4), (3, -3), (3, -2), (3, -1), (3, 0), (3, 1), (3, 2), (3, 3), (3, 4),
    (-2, -4), (-2, -3), (-2, -2), (-2, -1), (-2, 0), (-2, 1), (-2, 2), (-2, 3), (-2, 4),
    (2, -4), (2, -3), (2, -2), (2, -1), (2, 0), (2, 1), (2, 2), (2, 3), (2, 4),
    (-1, -4), (-1, -3), (-1, -2), (-1, -1), (-1, 0), (-1, 1), (-1, 2), (-1, 3), (-1, 4),
    (1, -4), (1, -3), (1, -2), (1, -1), (1, 0), (1, 1), (1, 2), (1, 3), (1, 4),
    (0, -4), (0, -3), (0, -2), (0, -1), (0, 0), (0, 1), (0, 2), (0, 3), (0, 4),
];

#[inline]
fn emit_cmd(player: &mut PlayerConfig, cmd: Command, prng_seed: u16, lock: bool) {
    let (c, a1, a2) = cmd.to_wire();
    player.cmd = c;
    player.arg1 = a1;
    player.arg2 = a2;
    player.sync_prng_lo = (prng_seed & 0xff) as u8;
    if lock {
        player.ai_lockout = true;
    }
}

/// Scans `offsets` around `center_tile`'s vertex height and emits at most one
/// Raise (`cmd = 1`) or Lower (`cmd = 2`) command for `player`.
/// Returns `true` when finished (completely flat) or blocked by permissions,
/// and `false` when a terraforming command was emitted.
pub fn flatten_settlement_step(
    terrain: &mut TerrainGrid,
    player: &mut PlayerConfig,
    game_options: GameOptions,
    center_tile: u16,
    offsets: &[(i16, i16)],
) -> bool {
    if !player.options_flags.contains(PlayerPerm::MODIFY_LAND)
        || game_options.contains(GameOptions::CANNOT_BUILD)
        || center_tile as usize >= TILE_COUNT
    {
        return true;
    }
    let cx = (center_tile & 63) as i16;
    let cy = (center_tile >> 6) as i16;
    let target_h = terrain.heightmap[cy as usize * VERTEX_GRID + cx as usize];
    let only_up = game_options.contains(GameOptions::ONLY_BUILD_UP);

    for &(dx, dy) in offsets {
        let vx = cx + dx;
        let vy = cy + dy;
        if !(0..=64).contains(&vx) || !(0..=64).contains(&vy) {
            continue;
        }
        let vh = terrain.heightmap[vy as usize * VERTEX_GRID + vx as usize];
        let tile_terr = if vx < 64 && vy < 64 {
            terrain.tile_terrain[vy as usize * MAP_SIZE + vx as usize]
        } else {
            0
        };

        if tile_terr == 0x2f && !only_up {
            terrain.tile_terrain[vy as usize * MAP_SIZE + vx as usize] = 0x30;
            player.cmd = 2;
            player.arg1 = vx as u8;
            player.arg2 = vy as u8;
            player.ai_lockout = true;
            return false;
        }
        if target_h > vh {
            player.cmd = 1;
            player.arg1 = vx as u8;
            player.arg2 = vy as u8;
            player.ai_lockout = true;
            return false;
        }
        if !only_up && (vh > target_h || tile_terr == 0x35 || tile_terr == 0x42) {
            player.cmd = 2;
            player.arg1 = vx as u8;
            player.arg2 = vy as u8;
            player.ai_lockout = true;
            return false;
        }
    }
    true
}

/// Selects the first own non-battle settlement around vertex `(vx, vy)`
/// in exact DOS order `(0,0), (-1,0), (0,-1), (-1,-1)`. Returns 1-based entity index (`0` = none).
pub fn pick_auto_flatten_settlement(
    terrain: &TerrainGrid,
    entities: &[Entity; TOTAL_ENTITY_SLOTS],
    side: Side,
    vx: i16,
    vy: i16,
) -> u16 {
    const CHECK_ORDER: [(i16, i16); 4] = [(0, 0), (-1, 0), (0, -1), (-1, -1)];
    for (dx, dy) in CHECK_ORDER {
        let tx = vx + dx;
        let ty = vy + dy;
        if !(0..64).contains(&tx) || !(0..64).contains(&ty) {
            continue;
        }
        let occ = terrain.tile_entity[ty as usize * MAP_SIZE + tx as usize];
        if occ == 0 || occ as usize > ENTITY_CAP {
            continue;
        }
        let e = &entities[occ as usize - 1];
        if e.owner == side && e.flags == EF_SETTLEMENT {
            return occ as u16;
        }
    }
    0
}

fn leader_strength(state: &GameState, side: Side) -> Option<i16> {
    let lidx = state.factions[side.index()].leader_idx;
    if lidx == 0 || lidx as usize > ENTITY_CAP {
        return None;
    }
    let e = &state.entities[lidx as usize - 1];
    if e.flags != 0 && (e.flags & EF_RUINS) == 0 {
        Some(e.strength)
    } else {
        None
    }
}

fn leader_tile(state: &GameState, side: Side) -> Option<u16> {
    let lidx = state.factions[side.index()].leader_idx;
    if lidx == 0 || lidx as usize > ENTITY_CAP {
        return None;
    }
    let e = &state.entities[lidx as usize - 1];
    if e.flags != 0 && (e.flags & EF_RUINS) == 0 {
        Some(e.tile_idx)
    } else {
        None
    }
}

fn disaster_target_coords(state: &GameState, side: Side) -> Option<(u8, u8)> {
    let s = side.index();
    let opp = side.opposite();
    let mag = state.factions[s].magnet_tile;
    if leader_tile(state, side).is_none() && (mag as usize) < TILE_COUNT {
        let occ = state.terrain.tile_entity[mag as usize];
        if occ > 0 && occ as usize <= ENTITY_CAP {
            let e = &state.entities[occ as usize - 1];
            if e.flags != 0 && (e.flags & EF_RUINS) == 0 && e.owner == opp {
                let tx = (mag & 63) as u8;
                let ty = (mag >> 6) as u8;
                return Some((tx.saturating_sub(3), ty.saturating_sub(3)));
            }
        }
    }
    let target_id = state.players[s].enemy_oldest_target;
    if target_id == 0 || target_id as usize > ENTITY_CAP {
        return None;
    }
    let e = &state.entities[target_id as usize - 1];
    if e.flags == 0 || (e.flags & EF_RUINS) != 0 {
        return None;
    }
    let tx = (e.tile_idx & 63) as u8;
    let ty = (e.tile_idx >> 6) as u8;
    Some((tx.saturating_sub(3), ty.saturating_sub(3)))
}

fn maybe_move_ai_magnet(state: &mut GameState, side: Side, target_tile: u16) {
    let s = side.index();
    if state.players[s].ai_lockout
        || state.players[s].cmd != 0
        || state.factions[s].mana < MANA_THRESHOLDS[2]
    {
        return;
    }
    if state.factions[s].magnet_tile == target_tile {
        state.players[s].ai_magnet_target = target_tile;
        state.players[s].ai_magnet_hold = 2;
        return;
    }
    if state.players[s].ai_magnet_target != target_tile {
        state.players[s].ai_magnet_target = target_tile;
        state.players[s].ai_magnet_hold = 2;
    }
    if state.players[s].ai_magnet_hold > 0 {
        state.players[s].ai_magnet_hold -= 1;
        let seed = state.prng.seed;
        emit_cmd(
            &mut state.players[s],
            Command::MoveMagnet {
                x: (target_tile & 63) as u8,
                y: (target_tile >> 6) as u8,
            },
            seed,
            true,
        );
    } else {
        // Hold window expired without moving magnet (e.g. failed MoveMagnet); reset for retry.
        state.players[s].ai_magnet_hold = 2;
    }
}

fn plan_magnet_and_mode(state: &mut GameState, side: Side) {
    let s = side.index();
    let opp = side.opposite();
    let total_settlements = state.players[s].castle_count + state.players[s].town_count;
    let expand_thresh = state.players[s].aggression_inv * 2 + 15;
    let expand_window = ((state.tick_count % 90) as i16) < state.players[s].aggression_inv + 10;
    let own_leader_str = leader_strength(state, side);
    let opp_leader_str = leader_strength(state, opp);

    if total_settlements < expand_thresh || expand_window {
        if state.factions[s].behavior_mode == 0 {
            let next_mode = (state.prng.next() % 3) as u8 + 1;
            state.factions[s].behavior_mode = next_mode;
        }
        return;
    }

    let Some(own_str) = own_leader_str else {
        state.factions[s].behavior_mode = 0;
        return;
    };

    if own_str < 6_000 {
        state.factions[s].behavior_mode = 0;
        let newest_id = state.players[s].own_newest_town;
        if newest_id != 0 && newest_id as usize <= ENTITY_CAP {
            let target_tile = state.entities[newest_id as usize - 1].tile_idx;
            maybe_move_ai_magnet(state, side, target_tile);
        }
        return;
    }

    // Crusade (own_leader.strength >= 6000).
    state.factions[s].behavior_mode = 0;
    let crusade_target = if opp_leader_str.is_some_and(|ost| own_str > ost + 500)
        && state.factions[opp.index()].behavior_mode == 0
        && state.players[s]
            .options_flags
            .contains(PlayerPerm::ATTACK_LEADER)
    {
        Some(state.factions[opp.index()].magnet_tile)
    } else if state.players[s]
        .options_flags
        .contains(PlayerPerm::ATTACK_TOWNS)
        && state.players[s].enemy_largest_town != 0
        && state.players[s].enemy_largest_town as usize <= ENTITY_CAP
    {
        Some(state.entities[state.players[s].enemy_largest_town as usize - 1].tile_idx)
    } else {
        None
    };

    if let Some(target_tile) = crusade_target {
        maybe_move_ai_magnet(state, side, target_tile);
    }
}

fn plan_divine_powers(state: &mut GameState, side: Side) {
    let s = side.index();
    let opp = side.opposite();
    if state.players[s].ai_lockout || state.players[s].cmd != 0 {
        return;
    }
    let perms = state.players[s].options_flags;
    let mana = state.factions[s].mana;
    let seed = state.prng.seed;

    // 1. Armageddon.
    if perms.contains(PlayerPerm::ARMAGEDDON)
        && mana > 80_999
        && state.factions[s].total_pop_hp > state.factions[opp.index()].total_pop_hp
    {
        emit_cmd(&mut state.players[s], Command::Armageddon, seed, true);
        return;
    }

    // 2. Flood.
    if perms.contains(PlayerPerm::FLOOD) && mana > 41_999 {
        emit_cmd(&mut state.players[s], Command::Flood, seed, true);
        return;
    }

    // 3. Knight (or save mana above 3000 HP Leader).
    let own_leader_str = leader_strength(state, side);
    if perms.contains(PlayerPerm::KNIGHT) && own_leader_str.is_some_and(|st| st >= 3_001) {
        if mana > 8_000 {
            emit_cmd(&mut state.players[s], Command::CreateKnight, seed, true);
        }
        return;
    }

    let opp_leader_str = leader_strength(state, opp);
    let opp_leader_tile = leader_tile(state, opp);

    // 4. Volcano.
    if perms.contains(PlayerPerm::VOLCANO)
        && mana > 10_500
        && state.players[s].enemy_oldest_target != 0
    {
        if let Some((x, y)) = disaster_target_coords(state, side) {
            state.players[s].ai_disaster_count = 0;
            emit_cmd(&mut state.players[s], Command::Volcano { x, y }, seed, true);
            return;
        }
    }

    // 5. Swamp (fixed: sets ai_lockout = true when queueing cmd = 4!).
    if perms.contains(PlayerPerm::SWAMP)
        && mana > 5_500
        && state.players[s].enemy_oldest_target != 0
    {
        let eq_ok = !perms.contains(PlayerPerm::EARTHQUAKE)
            || state.players[s].ai_disaster_count >= state.players[s].ai_eq_limit;
        let volc_ok = !perms.contains(PlayerPerm::VOLCANO)
            || state.players[s].ai_disaster_count <= state.players[s].ai_swamp_limit;
        let enemy_stronger = opp_leader_str.is_some_and(|ost| own_leader_str.is_none_or(|m| ost > m));
        if eq_ok && volc_ok && enemy_stronger {
            if let Some(t) = opp_leader_tile {
                state.players[s].ai_disaster_count =
                    state.players[s].ai_disaster_count.saturating_add(1);
                emit_cmd(
                    &mut state.players[s],
                    Command::Swamp {
                        x: (t & 63) as u8,
                        y: (t >> 6) as u8,
                    },
                    seed,
                    true,
                );
                return;
            }
        }
    }

    // 6. Earthquake (target must be a settlement).
    let target_id = state.players[s].enemy_oldest_target;
    if perms.contains(PlayerPerm::EARTHQUAKE)
        && mana > 3_000
        && target_id != 0
        && target_id as usize <= ENTITY_CAP
        && (state.entities[target_id as usize - 1].flags & EF_SETTLEMENT) != 0
    {
        let count_ok = state.players[s].ai_disaster_count < state.players[s].ai_eq_limit
            || (!perms.contains(PlayerPerm::SWAMP) && !perms.contains(PlayerPerm::VOLCANO));
        if count_ok {
            if let Some((x, y)) = disaster_target_coords(state, side) {
                state.players[s].ai_disaster_count =
                    state.players[s].ai_disaster_count.saturating_add(1);
                emit_cmd(
                    &mut state.players[s],
                    Command::Earthquake { x, y },
                    seed,
                    true,
                );
            }
        }
    }
}

fn plan_settlement_flattening(state: &mut GameState, side: Side) {
    let s = side.index();
    if state.players[s].ai_lockout
        || state.players[s].cmd != 0
        || state.factions[s].mana < MANA_THRESHOLDS[1]
        || !state.players[s]
            .options_flags
            .contains(PlayerPerm::MODIFY_LAND)
        || state.game_options.contains(GameOptions::CANNOT_BUILD)
    {
        return;
    }

    let limit = (state.entity_count as usize).min(ENTITY_CAP);
    for idx in 0..limit {
        let e = state.entities[idx];
        if (e.flags & EF_SETTLEMENT) == 0 || e.owner != side || e.ai_flag != 0 {
            continue;
        }
        let finished = flatten_settlement_step(
            &mut state.terrain,
            &mut state.players[s],
            state.game_options,
            e.tile_idx,
            &AI_FLATTEN_OFFSETS,
        );
        if finished {
            state.entities[idx].ai_flag = 1;
        } else {
            state.players[s].sync_prng_lo = (state.prng.seed & 0xff) as u8;
            return;
        }
    }
}

fn plan_walker_flattening(state: &mut GameState, side: Side) {
    let s = side.index();
    if state.players[s].ai_lockout
        || state.players[s].cmd != 0
        || state.factions[s].mana < 20
        || state.players[s].town_count > 50
        || !state.players[s]
            .options_flags
            .contains(PlayerPerm::MODIFY_LAND)
        || state.game_options.contains(GameOptions::CANNOT_BUILD)
    {
        return;
    }

    let only_up = state.game_options.contains(GameOptions::ONLY_BUILD_UP);
    let seed = state.prng.seed;
    let limit = (state.entity_count as usize).min(ENTITY_CAP);
    for idx in 0..limit {
        let e = state.entities[idx];
        if (e.flags & EF_WALKER) == 0 || e.owner != side || (e.flags & EF_DROWN) != 0 {
            continue;
        }
        let tile = e.tile_idx as usize;
        if tile >= TILE_COUNT {
            continue;
        }
        let tx = tile & 63;
        let ty = tile >> 6;

        // Clear scorched rubble under walker.
        if !only_up && state.terrain.tile_terrain[tile] == 0x42 {
            emit_cmd(
                &mut state.players[s],
                Command::LowerLand {
                    x: tx as u8,
                    y: ty as u8,
                },
                seed,
                true,
            );
            return;
        }

        let corners = [(tx, ty), (tx + 1, ty), (tx + 1, ty + 1), (tx, ty + 1)];
        let heights = [
            state.terrain.heightmap[corners[0].1 * VERTEX_GRID + corners[0].0],
            state.terrain.heightmap[corners[1].1 * VERTEX_GRID + corners[1].0],
            state.terrain.heightmap[corners[2].1 * VERTEX_GRID + corners[2].0],
            state.terrain.heightmap[corners[3].1 * VERTEX_GRID + corners[3].0],
        ];
        let h_sum = heights[0] + heights[1] + heights[2] + heights[3];
        if h_sum == 1 {
            continue;
        }
        match h_sum % 4 {
            3 => {
                let min_h = *heights.iter().min().unwrap_or(&0);
                if let Some((ci, _)) = heights.iter().enumerate().find(|(_, &h)| h == min_h) {
                    emit_cmd(
                        &mut state.players[s],
                        Command::RaiseLand {
                            x: corners[ci].0 as u8,
                            y: corners[ci].1 as u8,
                        },
                        seed,
                        true,
                    );
                    return;
                }
            }
            1 if !only_up => {
                let max_h = *heights.iter().max().unwrap_or(&0);
                if let Some((ci, _)) = heights.iter().enumerate().find(|(_, &h)| h == max_h) {
                    emit_cmd(
                        &mut state.players[s],
                        Command::LowerLand {
                            x: corners[ci].0 as u8,
                            y: corners[ci].1 as u8,
                        },
                        seed,
                        true,
                    );
                    return;
                }
            }
            _ => {}
        }
    }
}

fn plan_drowning_rescue(state: &mut GameState, side: Side) {
    let s = side.index();
    if state.players[s].cmd != 0
        || state.game_options.contains(GameOptions::WATER_IS_FATAL)
        || state.game_options.contains(GameOptions::CANNOT_BUILD)
        || state.factions[s].mana < MANA_THRESHOLDS[1]
    {
        return;
    }
    let seed = state.prng.seed;
    let limit = (state.entity_count as usize).min(ENTITY_CAP);
    for idx in 0..limit {
        let e = state.entities[idx];
        if e.flags != 0 && (e.flags & EF_DROWN) != 0 && e.owner == side {
            emit_cmd(
                &mut state.players[s],
                Command::RaiseLand {
                    x: (e.tile_idx & 63) as u8,
                    y: (e.tile_idx >> 6) as u8,
                },
                seed,
                false,
            );
            return;
        }
    }
}

/// Runs the full computer AI priority cascade for `side`.
pub fn plan_ai_turn(state: &mut GameState, side: Side) {
    if !state.players[side.index()].is_ai || state.armageddon {
        return;
    }
    plan_magnet_and_mode(state, side);
    plan_divine_powers(state, side);
    plan_settlement_flattening(state, side);
    plan_walker_flattening(state, side);
    plan_drowning_rescue(state, side);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        Entity, PlayerConfig, PlayerPerm, Side, WorldParams, EF_SETTLEMENT, EF_WALKER, MAP_SIZE,
    };

    #[test]
    fn ai_swamp_sets_lockout() {
        let players = [
            PlayerConfig {
                is_ai: false,
                options_flags: PlayerPerm::ALL,
                aggression_inv: 10,
                rate_inv: 5,
                ..PlayerConfig::default()
            },
            PlayerConfig {
                is_ai: true,
                options_flags: PlayerPerm::SWAMP | PlayerPerm::MODIFY_LAND,
                aggression_inv: 10,
                rate_inv: 5,
                ..PlayerConfig::default()
            },
        ];
        let mut state = GameState::new_custom(
            0x1234,
            WorldParams::default(),
            0,
            Side::Good,
            true,
            GameOptions::default(),
            players,
        );
        // Place Good leader (stronger) and settlement target, and Evil leader (weaker).
        let good_tile = (20 * MAP_SIZE + 20) as u16;
        let evil_tile = (30 * MAP_SIZE + 30) as u16;
        state.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            strength: 500,
            tile_idx: good_tile,
            ..Entity::default()
        };
        state.entities[1] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Good,
            strength: 200,
            tile_idx: (22 * MAP_SIZE + 22) as u16,
            ..Entity::default()
        };
        state.entities[2] = Entity {
            flags: EF_WALKER,
            owner: Side::Evil,
            strength: 100,
            tile_idx: evil_tile,
            ..Entity::default()
        };
        state.entity_count = 3;
        state.factions[Side::Good.index()].leader_idx = 1;
        state.factions[Side::Evil.index()].leader_idx = 3;
        state.factions[Side::Evil.index()].mana = 6_000;
        state.players[Side::Evil.index()].ai_lockout = false;
        state.players[Side::Evil.index()].ai_disaster_count = 0;
        state.players[Side::Evil.index()].ai_eq_limit = 0;
        state.players[Side::Evil.index()].ai_swamp_limit = 2;
        state.players[Side::Evil.index()].cmd = 0;
        state.players[Side::Evil.index()].enemy_oldest_target = 2;
        state.tick_count = 50;
        state.players[Side::Evil.index()].town_count = 40;

        // Also put an unflattened Evil settlement so flattening would overwrite cmd if unlocked.
        state.entities[3] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Evil,
            strength: 100,
            tile_idx: (35 * MAP_SIZE + 35) as u16,
            ai_flag: 0,
            ..Entity::default()
        };
        state.terrain.heightmap[35 * VERTEX_GRID + 35] = 4;
        state.entity_count = 4;

        plan_ai_turn(&mut state, Side::Evil);
        assert_eq!(state.players[Side::Evil.index()].cmd, 4);
        assert_eq!(state.players[Side::Evil.index()].arg1, 20);
        assert_eq!(state.players[Side::Evil.index()].arg2, 20);
        assert!(state.players[Side::Evil.index()].ai_lockout);
        assert_eq!(state.players[Side::Evil.index()].ai_disaster_count, 1);
    }

    #[test]
    fn flatten_offsets_and_human_auto_flatten_rules() {
        assert_eq!(HUMAN_FLATTEN_OFFSETS.len(), 35);
        assert_eq!(AI_FLATTEN_OFFSETS.len(), 81);
        assert!(!HUMAN_FLATTEN_OFFSETS.contains(&(162, -4)));

        let mut terrain = TerrainGrid::new();
        let center = (20 * MAP_SIZE + 20) as u16;
        terrain.heightmap[20 * VERTEX_GRID + 20] = 2;
        terrain.tile_terrain[19 * MAP_SIZE + 19] = 0x2f; // rock at (-1, -1)
        let mut player = PlayerConfig::default();

        // First call cracks rock 0x2f -> 0x30 and emits LowerLand (cmd = 2).
        let done = flatten_settlement_step(
            &mut terrain,
            &mut player,
            GameOptions::EMPTY,
            center,
            &HUMAN_FLATTEN_OFFSETS,
        );
        assert!(!done);
        assert_eq!(player.cmd, 2);
        assert_eq!((player.arg1, player.arg2), (19, 19));
        assert_eq!(terrain.tile_terrain[19 * MAP_SIZE + 19], 0x30);

        // Next call raises (-1, -1) toward target height 2.
        player.cmd = 0;
        let done = flatten_settlement_step(
            &mut terrain,
            &mut player,
            GameOptions::ONLY_BUILD_UP,
            center,
            &HUMAN_FLATTEN_OFFSETS,
        );
        assert!(!done);
        assert_eq!(player.cmd, 1);
        assert_eq!((player.arg1, player.arg2), (19, 19));

        // CANNOT_BUILD returns true immediately.
        player.cmd = 0;
        assert!(flatten_settlement_step(
            &mut terrain,
            &mut player,
            GameOptions::CANNOT_BUILD,
            center,
            &HUMAN_FLATTEN_OFFSETS,
        ));
        assert_eq!(player.cmd, 0);
    }

    #[test]
    fn pick_auto_flatten_checks_four_neighbor_tiles() {
        let mut terrain = TerrainGrid::new();
        let mut entities = [Entity::default(); TOTAL_ENTITY_SLOTS];
        let target_tile = 19 * MAP_SIZE + 19; // (-1, -1) from vertex (20, 20)
        entities[0] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Good,
            tile_idx: target_tile as u16,
            ..Entity::default()
        };
        terrain.tile_entity[target_tile] = 1;
        assert_eq!(pick_auto_flatten_settlement(&terrain, &entities, Side::Good, 20, 20), 1);
        assert_eq!(pick_auto_flatten_settlement(&terrain, &entities, Side::Evil, 20, 20), 0);
    }

    #[test]
    fn ai_magnet_hold_recovers_after_target_shifts_and_failed_moves() {
        let players = [
            PlayerConfig {
                is_ai: false,
                options_flags: PlayerPerm::ALL,
                aggression_inv: 10,
                rate_inv: 1,
                ..PlayerConfig::default()
            },
            PlayerConfig {
                is_ai: true,
                options_flags: PlayerPerm::ATTACK_TOWNS | PlayerPerm::MODIFY_LAND,
                aggression_inv: 10,
                rate_inv: 1,
                ..PlayerConfig::default()
            },
        ];
        let mut state = GameState::new_custom(
            0x0202,
            WorldParams::default(),
            0,
            Side::Good,
            true,
            GameOptions::default(),
            players,
        );
        let e = Side::Evil.index();
        state.tick_count = 50; // outside expand window
        state.players[e].town_count = 40; // past expand threshold
        state.factions[e].mana = 1_000;
        state.factions[e].magnet_tile = (5 * MAP_SIZE + 5) as u16;
        state.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Evil,
            strength: 500,
            tile_idx: (10 * MAP_SIZE + 10) as u16,
            ..Entity::default()
        };
        state.entities[1] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Evil,
            strength: 200,
            tile_idx: (12 * MAP_SIZE + 15) as u16,
            ..Entity::default()
        };
        state.entities[2] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Evil,
            strength: 200,
            tile_idx: (20 * MAP_SIZE + 25) as u16,
            ..Entity::default()
        };
        state.entities[3] = Entity {
            flags: EF_SETTLEMENT,
            owner: Side::Evil,
            strength: 200,
            tile_idx: (30 * MAP_SIZE + 35) as u16,
            ..Entity::default()
        };
        state.entity_count = 4;
        state.factions[e].leader_idx = 1;

        // Target shifts three times without magnet ever arriving; AI must keep emitting cmd = 5.
        for (slot, (tx, ty)) in [(2u16, (15u8, 12u8)), (3, (25, 20)), (4, (35, 30))] {
            state.players[e].own_newest_town = slot;
            state.players[e].cmd = 0;
            state.players[e].ai_lockout = false;
            plan_ai_turn(&mut state, Side::Evil);
            assert_eq!(state.players[e].cmd, 5);
            assert_eq!((state.players[e].arg1, state.players[e].arg2), (tx, ty));
        }

        // Same target failing MoveMagnet repeatedly (e.g. leader dies mid-move): hold expires,
        // resets to 2, and AI retries emitting cmd = 5 rather than latching permanently at 0.
        state.players[e].cmd = 0;
        state.players[e].ai_lockout = false;
        plan_ai_turn(&mut state, Side::Evil); // hold 1 -> 0, emits MoveMagnet
        assert_eq!(state.players[e].cmd, 5);
        assert_eq!(state.players[e].ai_magnet_hold, 0);

        state.players[e].cmd = 0;
        state.players[e].ai_lockout = false;
        plan_ai_turn(&mut state, Side::Evil); // hold 0 -> resets to 2
        assert_eq!(state.players[e].ai_magnet_hold, 2);

        state.players[e].cmd = 0;
        state.players[e].ai_lockout = false;
        plan_ai_turn(&mut state, Side::Evil); // retries MoveMagnet!
        assert_eq!(state.players[e].cmd, 5);
        assert_eq!((state.players[e].arg1, state.players[e].arg2), (35, 30));
    }
}
