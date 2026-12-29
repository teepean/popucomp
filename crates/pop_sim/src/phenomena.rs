use crate::entities::{kill_entity, offset_tile};
use crate::prng::Prng;
use crate::terrain::TerrainGrid;
use crate::types::{
    Entity, FactionStats, SimEvent, EF_WALKER, ENTITY_CAP, MAP_SIZE, PHENOM_SLOT_0,
    PHENOM_SLOT_1, TOTAL_ENTITY_SLOTS,
};

fn trail_offsets(kind: u8) -> [i16; 3] {
    match kind {
        0 => [-1, 1, 0],
        1 => [-64, -1, 0],
        _ => [64, 1, 0],
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_trail(
    terrain: &mut TerrainGrid,
    entities: &mut [Entity; TOTAL_ENTITY_SLOTS],
    entity_count: &mut u16,
    factions: &mut [FactionStats; 2],
    queried_entity: &mut u16,
    prng: &mut Prng,
    events: &mut Vec<SimEvent>,
    center: u16,
    kind: u8,
) {
    for off in trail_offsets(kind) {
        let Some(t) = offset_tile(center, off) else {
            continue;
        };
        let occ = terrain.tile_entity[t];
        if occ > 0 && occ as usize <= ENTITY_CAP {
            kill_entity(
                terrain,
                entities,
                entity_count,
                factions,
                queried_entity,
                events,
                occ as usize - 1,
            );
        }
        match kind {
            0 => {
                if terrain.tile_terrain[t] != 0x00 {
                    terrain.tile_object[t] = 0x32 + (prng.next() % 3) as u8;
                }
            }
            1 => {
                if matches!(terrain.tile_terrain[t], 0x0f | 0x1f | 0x20 | 0x42) {
                    terrain.tile_terrain[t] = 0x35;
                    terrain.tile_object[t] = 0;
                }
            }
            _ => {
                if terrain.tile_terrain[t] != 0x00 {
                    terrain.tile_terrain[t] = 0x2f + (prng.next() % 3) as u8;
                }
            }
        }
    }
}

/// Spawns a wandering phenomenon (0 = Flora, 1 = Swamp, 2 = Rock) in slot 209 or 210.
/// Fixes the original Type 1 out-of-bounds spawn bug by clamping to east/south edges.
#[allow(clippy::too_many_arguments)]
pub fn spawn_phenomenon(
    terrain: &mut TerrainGrid,
    entities: &mut [Entity; TOTAL_ENTITY_SLOTS],
    entity_count: &mut u16,
    factions: &mut [FactionStats; 2],
    queried_entity: &mut u16,
    prng: &mut Prng,
    events: &mut Vec<SimEvent>,
    kind: u8,
) -> Option<usize> {
    if kind > 2 {
        return None;
    }
    let slot = [PHENOM_SLOT_0, PHENOM_SLOT_1]
        .into_iter()
        .find(|&s| entities[s].flags == 0)?;

    let (tile_idx, move_delta, min_frame, max_frame) = match kind {
        0 => {
            let x = (prng.next() % 43) + 10;
            (63 * MAP_SIZE as u16 + x, -64i8, 0u8, 4u8)
        }
        1 => {
            // Fixed Type 1 spawn: east edge (rand()%43 + 20)*64 + 63 or south edge 63*64 + (rand()%43 + 20).
            let t = if (prng.next() & 1) == 0 {
                ((prng.next() % 43) + 20) * MAP_SIZE as u16 + 63
            } else {
                63 * MAP_SIZE as u16 + (prng.next() % 43) + 20
            };
            (t, -65i8, 5u8, 8u8)
        }
        _ => {
            let t = if (prng.next() & 1) == 0 {
                (prng.next() % 43) * MAP_SIZE as u16
            } else {
                prng.next() % 43
            };
            (t, 65i8, 9u8, 12u8)
        }
    };

    let occ = terrain.tile_entity[tile_idx as usize];
    if occ > 0 && occ as usize <= ENTITY_CAP {
        kill_entity(
            terrain,
            entities,
            entity_count,
            factions,
            queried_entity,
            events,
            occ as usize - 1,
        );
    }

    entities[slot] = Entity {
        flags: EF_WALKER,
        ai_flag: kind,
        tile_idx,
        move_delta,
        anim_state: 0,
        weapon_rating: min_frame,
        vision_range: max_frame,
        aux: min_frame as i16,
        avoid_delta: 1,
        strength: 1,
        ..Entity::default()
    };
    terrain.tile_entity[tile_idx as usize] = (slot + 1) as u8;
    events.push(SimEvent::MonsterSpawned { slot, kind });
    Some(slot)
}

/// Advances active wandering phenomena in slots 209 and 210.
pub fn tick_phenomena(
    terrain: &mut TerrainGrid,
    entities: &mut [Entity; TOTAL_ENTITY_SLOTS],
    entity_count: &mut u16,
    factions: &mut [FactionStats; 2],
    queried_entity: &mut u16,
    prng: &mut Prng,
    events: &mut Vec<SimEvent>,
) {
    for slot in [PHENOM_SLOT_0, PHENOM_SLOT_1] {
        if entities[slot].flags == 0 {
            continue;
        }
        // Ping-pong animation frame between weapon_rating (min) and vision_range (max).
        let min_f = entities[slot].weapon_rating as i16;
        let max_f = entities[slot].vision_range as i16;
        let mut frame = entities[slot].aux + entities[slot].avoid_delta as i16;
        if frame >= max_f {
            frame = max_f;
            entities[slot].avoid_delta = -1;
        } else if frame <= min_f {
            frame = min_f;
            entities[slot].avoid_delta = 1;
        }
        entities[slot].aux = frame;

        if entities[slot].anim_state < 7 {
            entities[slot].anim_state += 1;
            continue;
        }
        entities[slot].anim_state = 0;

        let old_tile = entities[slot].tile_idx;
        let slot_marker = (slot + 1) as u8;
        if terrain.tile_entity[old_tile as usize] == slot_marker {
            terrain.tile_entity[old_tile as usize] = 0;
        }

        let delta = entities[slot].move_delta as i16;
        let Some(new_idx) = offset_tile(old_tile, delta) else {
            entities[slot] = Entity::default();
            continue;
        };
        let new_tile = new_idx as u16;
        let kind = entities[slot].ai_flag;
        apply_trail(
            terrain,
            entities,
            entity_count,
            factions,
            queried_entity,
            prng,
            events,
            new_tile,
            kind,
        );
        entities[slot].tile_idx = new_tile;
        terrain.tile_entity[new_idx] = slot_marker;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{EF_WALKER, MAP_SIZE, PHENOM_SLOT_0, PHENOM_SLOT_1, TILE_COUNT};

    #[test]
    fn wandering_type1_never_spawns_out_of_bounds() {
        for seed in 0..1_000u16 {
            let mut terrain = TerrainGrid::new();
            let mut entities = [Entity::default(); TOTAL_ENTITY_SLOTS];
            let mut entity_count = 0;
            let mut factions = [FactionStats::default(), FactionStats::default()];
            let mut queried = 0;
            let mut prng = Prng::new(seed);
            let mut events = Vec::new();

            let slot = spawn_phenomenon(
                &mut terrain,
                &mut entities,
                &mut entity_count,
                &mut factions,
                &mut queried,
                &mut prng,
                &mut events,
                1,
            )
            .expect("slot should spawn");
            assert!(slot == PHENOM_SLOT_0 || slot == PHENOM_SLOT_1);
            let t = entities[slot].tile_idx as usize;
            assert!(t < TILE_COUNT, "seed {seed} spawned OOB tile {t}");
            let x = t % MAP_SIZE;
            let y = t / MAP_SIZE;
            assert!(
                x == 63 || y == 63,
                "seed {seed} Type 1 should spawn on east or south edge, got ({x},{y})"
            );
            assert_eq!(terrain.tile_entity[t], (slot + 1) as u8);
        }
    }

    #[test]
    fn phenomena_trail_kills_entities_and_despawns_off_map() {
        let mut terrain = TerrainGrid::new();
        let mut entities = [Entity::default(); TOTAL_ENTITY_SLOTS];
        let mut entity_count = 1;
        let mut factions = [FactionStats::default(), FactionStats::default()];
        let mut queried = 0;
        let mut prng = Prng::new(7);
        let mut events = Vec::new();

        // Place Type 0 (Flora) at (10, 1) moving N (-64) with a walker at (10, 0).
        let p_tile = 10 + MAP_SIZE;
        let victim_tile = 10;
        terrain.tile_terrain[victim_tile] = 0x0f;
        terrain.tile_terrain[p_tile] = 0x0f;
        entities[0] = Entity {
            flags: EF_WALKER,
            owner: crate::types::Side::Good,
            strength: 45,
            tile_idx: victim_tile as u16,
            ..Entity::default()
        };
        terrain.tile_entity[victim_tile] = 1;
        entities[PHENOM_SLOT_0] = Entity {
            flags: EF_WALKER,
            ai_flag: 0,
            tile_idx: p_tile as u16,
            move_delta: -64,
            anim_state: 7,
            weapon_rating: 0,
            vision_range: 4,
            aux: 0,
            avoid_delta: 1,
            strength: 1,
            ..Entity::default()
        };
        terrain.tile_entity[p_tile] = (PHENOM_SLOT_0 + 1) as u8;

        tick_phenomena(
            &mut terrain,
            &mut entities,
            &mut entity_count,
            &mut factions,
            &mut queried,
            &mut prng,
            &mut events,
        );
        assert_eq!(entities[0].flags, 0);
        assert!((0x32..=0x34).contains(&terrain.tile_object[victim_tile]));

        // After 8 more ticks, stepping north from y=0 despawns cleanly.
        for _ in 0..8 {
            tick_phenomena(
                &mut terrain,
                &mut entities,
                &mut entity_count,
                &mut factions,
                &mut queried,
                &mut prng,
                &mut events,
            );
        }
        assert_eq!(entities[PHENOM_SLOT_0].flags, 0);
    }
}
