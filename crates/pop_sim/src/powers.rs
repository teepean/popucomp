use crate::entities::{alloc_entity, find_nearest_enemy, kill_entity, SimCtx};
use crate::types::{
    Command, Entity, GameOptions, PlayerPerm, SfxId, Side, SimEvent, DEFAULT_MAGNET_TILE,
    EF_WALKER, ENTITY_CAP, MANA_THRESHOLDS, MAP_SIZE, PHENOM_SLOT_0, PHENOM_SLOT_1, TILE_COUNT,
    VERTEX_COUNT, VERTEX_GRID,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerOutcome {
    None,
    TogglePause,
    OpenOptionsDialog { arg: u8 },
    OpenGameSetupDialog { arg: u8 },
    ChatMessage { data: u8 },
    SwitchWorld { arg: u8 },
    Disconnect,
}

#[inline]
fn add_score(ctx: &mut SimCtx<'_>, side: Side, pts: i32) {
    if !ctx.paint_mode && side == ctx.local_side {
        *ctx.score += pts;
    }
}

#[inline]
fn leader_tile(ctx: &SimCtx<'_>, side: Side) -> Option<u16> {
    let lidx = ctx.factions[side.index()].leader_idx;
    if lidx == 0 || lidx as usize > ENTITY_CAP {
        return None;
    }
    let e = &ctx.entities[lidx as usize - 1];
    (e.flags != 0).then_some(e.tile_idx)
}

/// Executes a player command (divine powers, terraform, mode, paint, or UI signals).
pub fn execute_power(ctx: &mut SimCtx<'_>, side: Side, cmd: Command) -> PowerOutcome {
    let s = side.index();
    match cmd {
        Command::None => PowerOutcome::None,
        Command::RaiseLand { x, y } => {
            if !ctx.paint_mode && !*ctx.armageddon && ctx.factions[s].mana < MANA_THRESHOLDS[1] {
                return PowerOutcome::None;
            }
            let (_, modified) = ctx.terrain.raise_vertex(x as i16, y as i16);
            ctx.terrain.compile_dirty();
            if !ctx.paint_mode && !*ctx.armageddon {
                ctx.factions[s].mana -= 10 + 4 * modified as i32;
            }
            PowerOutcome::None
        }
        Command::LowerLand { x, y } => {
            if !ctx.paint_mode
                && (*ctx.armageddon
                    || ctx.game_options.contains(GameOptions::ONLY_BUILD_UP)
                    || ctx.factions[s].mana < MANA_THRESHOLDS[1])
            {
                return PowerOutcome::None;
            }
            let (_, modified) = ctx.terrain.lower_vertex(x as i16, y as i16);
            ctx.terrain.compile_dirty();
            if !ctx.paint_mode {
                ctx.factions[s].mana -= 10 + 4 * modified as i32;
            }
            PowerOutcome::None
        }
        Command::Earthquake { x, y } => {
            if !ctx.paint_mode
                && (*ctx.armageddon
                    || !ctx.players[s].options_flags.contains(PlayerPerm::EARTHQUAKE)
                    || ctx.factions[s].mana < MANA_THRESHOLDS[3])
            {
                return PowerOutcome::None;
            }
            if !ctx.paint_mode {
                ctx.factions[s].mana -= MANA_THRESHOLDS[3];
            }
            add_score(ctx, side, 25);
            ctx.events.push(SimEvent::Sfx(SfxId::Earthquake));
            ctx.events.push(SimEvent::ScreenShake { frames: 20 });

            for _pass in 0..2 {
                for vy in (y as i16)..=(y as i16 + 8) {
                    for vx in (x as i16)..=(x as i16 + 8) {
                        if !(0..=64).contains(&vx) || !(0..=64).contains(&vy) {
                            continue;
                        }
                        if ctx.terrain.heightmap[vy as usize * VERTEX_GRID + vx as usize] == 0 {
                            continue;
                        }
                        match ctx.prng.next() % 5 {
                            1 => {
                                ctx.terrain.raise_vertex(vx, vy);
                            }
                            2..=4 => {
                                ctx.terrain.lower_vertex(vx, vy);
                            }
                            _ => {}
                        }
                    }
                }
            }
            ctx.terrain.compile_dirty();
            PowerOutcome::None
        }
        Command::Swamp { x, y } => {
            if !ctx.paint_mode
                && (*ctx.armageddon
                    || !ctx.players[s].options_flags.contains(PlayerPerm::SWAMP)
                    || ctx.factions[s].mana < MANA_THRESHOLDS[4])
            {
                return PowerOutcome::None;
            }
            if !ctx.paint_mode {
                ctx.factions[s].mana -= MANA_THRESHOLDS[4];
            }
            add_score(ctx, side, 50);
            ctx.events.push(SimEvent::Sfx(SfxId::SwampSink));

            for _ in 0..30 {
                let tx = x as i16 - 3 + (ctx.prng.next() % 7) as i16;
                let ty = y as i16 - 3 + (ctx.prng.next() % 7) as i16;
                if !(0..64).contains(&tx) || !(0..64).contains(&ty) {
                    continue;
                }
                let idx = ty as usize * MAP_SIZE + tx as usize;
                if ctx.terrain.tile_entity[idx] == 0
                    && matches!(ctx.terrain.tile_terrain[idx], 0x0f | 0x1f | 0x20 | 0x42)
                {
                    ctx.terrain.tile_terrain[idx] = 0x35;
                }
            }
            PowerOutcome::None
        }
        Command::MoveMagnet { x, y } => {
            if *ctx.armageddon || ctx.factions[s].leader_idx == 0 {
                return PowerOutcome::None;
            }
            if !ctx.paint_mode && ctx.factions[s].mana < MANA_THRESHOLDS[2] {
                return PowerOutcome::None;
            }
            if !ctx.paint_mode {
                ctx.factions[s].mana -= MANA_THRESHOLDS[2];
            }
            let cx = x.min(63) as u16;
            let cy = y.min(63) as u16;
            ctx.factions[s].magnet_tile = cy * MAP_SIZE as u16 + cx;
            ctx.events.push(SimEvent::Sfx(SfxId::PlaceMagnet));
            PowerOutcome::None
        }
        Command::Volcano { x, y } => {
            if !ctx.paint_mode
                && (*ctx.armageddon
                    || !ctx.players[s].options_flags.contains(PlayerPerm::VOLCANO)
                    || ctx.factions[s].mana < MANA_THRESHOLDS[6])
            {
                return PowerOutcome::None;
            }
            if !ctx.paint_mode {
                ctx.factions[s].mana -= MANA_THRESHOLDS[6];
            }
            add_score(ctx, side, 100);
            ctx.events.push(SimEvent::Sfx(SfxId::Volcano));

            // Phase 1: 5 concentric squares, 60% Raise.
            for k in 0..5i16 {
                for vy in (y as i16 + k)..=(y as i16 + 8 - k) {
                    for vx in (x as i16 + k)..=(x as i16 + 8 - k) {
                        if !(0..=64).contains(&vx) || !(0..=64).contains(&vy) {
                            continue;
                        }
                        if matches!(ctx.prng.next() % 5, 1 | 2 | 4) {
                            ctx.terrain.raise_vertex(vx, vy);
                        }
                    }
                }
            }
            ctx.terrain.compile_dirty();

            // Phase 2: 8x8 rocks protecting BOTH Good & Evil Leaders and Magnets, height < 6 cap.
            let good_leader = leader_tile(ctx, Side::Good);
            let evil_leader = leader_tile(ctx, Side::Evil);
            let good_mag = ctx.factions[Side::Good.index()].magnet_tile;
            let evil_mag = ctx.factions[Side::Evil.index()].magnet_tile;

            for ty in (y as i16)..=(y as i16 + 7) {
                for tx in (x as i16)..=(x as i16 + 7) {
                    if !(0..64).contains(&tx) || !(0..64).contains(&ty) {
                        continue;
                    }
                    let idx = ty as usize * MAP_SIZE + tx as usize;
                    if ctx.prng.next().is_multiple_of(5) {
                        let t = idx as u16;
                        if ctx.terrain.tile_height[idx] < 6
                            && good_leader != Some(t)
                            && evil_leader != Some(t)
                            && t != good_mag
                            && t != evil_mag
                        {
                            ctx.terrain.tile_terrain[idx] = 0x2f;
                            ctx.terrain.tile_object[idx] = 0;
                        }
                    }
                }
            }
            PowerOutcome::None
        }
        Command::CreateKnight => {
            if ctx.factions[s].leader_idx == 0 {
                return PowerOutcome::None;
            }
            if !ctx.paint_mode
                && (*ctx.armageddon
                    || !ctx.players[s].options_flags.contains(PlayerPerm::KNIGHT)
                    || ctx.factions[s].mana < MANA_THRESHOLDS[5])
            {
                return PowerOutcome::None;
            }
            if !ctx.paint_mode {
                ctx.factions[s].mana -= MANA_THRESHOLDS[5];
            }
            add_score(ctx, side, 150);
            ctx.events.push(SimEvent::Sfx(SfxId::CreateKnight));

            let l_slot = (ctx.factions[s].leader_idx - 1) as usize;
            let l_tile = ctx.entities[l_slot].tile_idx;
            let target = find_nearest_enemy(ctx.entities, side, l_tile)
                .map(|i| (i + 1) as u16)
                .unwrap_or((l_slot + 1) as u16);
            ctx.entities[l_slot].knight_target = target;
            ctx.entities[l_slot].ai_flag = 1;
            ctx.factions[s].magnet_tile = l_tile;
            ctx.factions[s].leader_idx = 0;
            PowerOutcome::None
        }
        Command::Flood => {
            if !ctx.paint_mode
                && (*ctx.armageddon
                    || !ctx.players[s].options_flags.contains(PlayerPerm::FLOOD)
                    || ctx.factions[s].mana < MANA_THRESHOLDS[7])
            {
                return PowerOutcome::None;
            }
            if !ctx.paint_mode {
                ctx.factions[s].mana -= MANA_THRESHOLDS[7];
            }
            add_score(ctx, side, 250);
            for _ in 0..3 {
                ctx.events.push(SimEvent::Sfx(SfxId::Flood));
            }
            for h in ctx.terrain.heightmap.iter_mut() {
                if *h > 0 {
                    *h -= 1;
                }
            }
            ctx.terrain.compile_tiles(0, 0, 63, 63);
            ctx.terrain.reset_dirty_bbox();
            PowerOutcome::None
        }
        Command::Armageddon => {
            if !ctx.paint_mode
                && (*ctx.armageddon
                    || !ctx.players[s].options_flags.contains(PlayerPerm::ARMAGEDDON)
                    || ctx.factions[s].mana < MANA_THRESHOLDS[8])
            {
                return PowerOutcome::None;
            }
            if !ctx.paint_mode {
                ctx.factions[s].mana -= MANA_THRESHOLDS[8];
            }
            add_score(ctx, side, 5_000);
            ctx.events.push(SimEvent::Sfx(SfxId::Armageddon));
            for e in ctx.entities.iter_mut().take(ENTITY_CAP) {
                e.knight_target = 0;
            }
            *ctx.armageddon = true;
            ctx.factions[0].magnet_tile = DEFAULT_MAGNET_TILE;
            ctx.factions[1].magnet_tile = DEFAULT_MAGNET_TILE;
            PowerOutcome::None
        }
        Command::SetBehaviorMode { mode } => {
            if mode <= 3 {
                ctx.factions[s].behavior_mode = mode;
            }
            PowerOutcome::None
        }
        Command::PaintSpawn { kind, x, y } => {
            if !ctx.paint_mode || !(7..=10).contains(&kind) {
                return PowerOutcome::None;
            }
            let idx = y.min(63) as usize * MAP_SIZE + x.min(63) as usize;
            if ctx.terrain.tile_entity[idx] != 0 {
                return PowerOutcome::None;
            }
            let owner = if kind == 7 || kind == 9 {
                Side::Good
            } else {
                Side::Evil
            };
            let is_leader = kind == 9 || kind == 10;
            if let Some(slot) = alloc_entity(ctx.entities, ctx.entity_count) {
                ctx.entities[slot] = Entity {
                    flags: EF_WALKER,
                    owner,
                    vision_range: 1,
                    weapon_rating: 1,
                    strength: 45,
                    tile_idx: idx as u16,
                    ..Entity::default()
                };
                ctx.terrain.tile_entity[idx] = (slot + 1) as u8;
                if is_leader {
                    ctx.factions[owner.index()].leader_idx = (slot + 1) as u16;
                }
            }
            PowerOutcome::None
        }
        Command::PaintTree { x, y } => {
            if !ctx.paint_mode {
                return PowerOutcome::None;
            }
            let idx = y.min(63) as usize * MAP_SIZE + x.min(63) as usize;
            if ctx.terrain.tile_terrain[idx] != 0x00 {
                ctx.terrain.tile_object[idx] = match ctx.terrain.tile_object[idx] {
                    0x32 => 0x33,
                    0x33 => 0x34,
                    _ => 0x32,
                };
            }
            PowerOutcome::None
        }
        Command::PaintRock { x, y } => {
            if !ctx.paint_mode {
                return PowerOutcome::None;
            }
            let idx = y.min(63) as usize * MAP_SIZE + x.min(63) as usize;
            if ctx.terrain.tile_terrain[idx] != 0x00 {
                ctx.terrain.tile_terrain[idx] = match ctx.terrain.tile_terrain[idx] {
                    0x2f => 0x30,
                    0x30 => 0x31,
                    _ => 0x2f,
                };
            }
            PowerOutcome::None
        }
        Command::PaintErase { x, y } => {
            if !ctx.paint_mode {
                return PowerOutcome::None;
            }
            let tx = x.min(63);
            let ty = y.min(63);
            let idx = ty as usize * MAP_SIZE + tx as usize;
            let occ = ctx.terrain.tile_entity[idx];
            if occ != 0 {
                let slot = occ as usize - 1;
                if slot < ENTITY_CAP {
                    kill_entity(
                        ctx.terrain,
                        ctx.entities,
                        ctx.entity_count,
                        ctx.factions,
                        ctx.queried_entity,
                        ctx.events,
                        slot,
                    );
                } else if slot == PHENOM_SLOT_0 || slot == PHENOM_SLOT_1 {
                    ctx.entities[slot] = Entity::default();
                    ctx.terrain.tile_entity[idx] = 0;
                }
            }
            ctx.terrain.tile_object[idx] = 0;
            if (0x2f..=0x31).contains(&ctx.terrain.tile_terrain[idx]) {
                ctx.terrain.tile_terrain[idx] = 0x0f;
                ctx.terrain
                    .compile_tiles(tx as i16, ty as i16, tx as i16, ty as i16);
            }
            PowerOutcome::None
        }
        Command::PaintMana {
            side: target_side,
            halve,
        } => {
            if !ctx.paint_mode {
                return PowerOutcome::None;
            }
            let mana = &mut ctx.factions[target_side.index()].mana;
            if halve {
                *mana /= 2;
            } else if *mana < 100_000 {
                *mana = *mana * 2 + 500;
            }
            PowerOutcome::None
        }
        Command::PaintMirror => {
            if !ctx.paint_mode {
                return PowerOutcome::None;
            }
            for i in 0..(VERTEX_COUNT / 2) {
                let j = VERTEX_COUNT - 1 - i;
                let max_h = ctx.terrain.heightmap[i].max(ctx.terrain.heightmap[j]);
                ctx.terrain.heightmap[i] = max_h;
                ctx.terrain.heightmap[j] = max_h;
            }
            for i in 0..(TILE_COUNT / 2) {
                let j = TILE_COUNT - 1 - i;
                let oi = ctx.terrain.tile_object[i];
                let oj = ctx.terrain.tile_object[j];
                if (0x32..=0x34).contains(&oi) && !(0x32..=0x34).contains(&oj) {
                    ctx.terrain.tile_object[j] = oi;
                } else if (0x32..=0x34).contains(&oj) && !(0x32..=0x34).contains(&oi) {
                    ctx.terrain.tile_object[i] = oj;
                }
            }
            ctx.terrain.compile_tiles(0, 0, 63, 63);
            ctx.terrain.reset_dirty_bbox();
            PowerOutcome::None
        }
        Command::PaintClear => {
            if !ctx.paint_mode {
                return PowerOutcome::None;
            }
            ctx.terrain.clear();
            for e in ctx.entities.iter_mut() {
                *e = Entity::default();
            }
            *ctx.entity_count = 0;
            *ctx.queried_entity = 0;
            for f in ctx.factions.iter_mut() {
                f.leader_idx = 0;
                f.town_count = 0;
                f.total_pop_hp = 0;
            }
            PowerOutcome::None
        }
        Command::PaintSwitchWorld { arg } => {
            if ctx.paint_mode {
                PowerOutcome::SwitchWorld { arg }
            } else {
                PowerOutcome::None
            }
        }
        Command::TogglePause => PowerOutcome::TogglePause,
        Command::OptionsDialog { arg } => PowerOutcome::OpenOptionsDialog { arg },
        Command::GameSetupDialog { arg } => PowerOutcome::OpenGameSetupDialog { arg },
        Command::ChatMessage { data } => PowerOutcome::ChatMessage { data },
        Command::Disconnect => PowerOutcome::Disconnect,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prng::Prng;
    use crate::terrain::TerrainGrid;
    use crate::types::{
        Entity, FactionStats, GameOptions, PlayerConfig, PlayerPerm, SfxId, SimEvent, WorldParams,
        DEFAULT_MAGNET_TILE, EF_WALKER, MAP_SIZE, TOTAL_ENTITY_SLOTS, VERTEX_COUNT,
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

    #[test]
    fn volcano_protects_both_leaders_and_respects_height_cap() {
        let mut w = TestWorld::new(0x0001);
        for y in 10..=17usize {
            for x in 10..=17usize {
                let idx = y * MAP_SIZE + x;
                w.terrain.tile_terrain[idx] = 0x0f;
                w.terrain.tile_height[idx] = if x >= 14 { 6 } else { 2 };
            }
        }
        // Good Leader at (11,11), Evil Leader at (12,12).
        let good_tile = (11 * MAP_SIZE + 11) as u16;
        let evil_tile = (12 * MAP_SIZE + 12) as u16;
        w.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            strength: 45,
            tile_idx: good_tile,
            ..Entity::default()
        };
        w.entities[1] = Entity {
            flags: EF_WALKER,
            owner: Side::Evil,
            strength: 45,
            tile_idx: evil_tile,
            ..Entity::default()
        };
        w.factions[0].leader_idx = 1;
        w.factions[1].leader_idx = 2;
        w.factions[0].magnet_tile = (13 * MAP_SIZE + 11) as u16;
        w.factions[1].magnet_tile = (13 * MAP_SIZE + 12) as u16;
        w.terrain.tile_entity[good_tile as usize] = 1;
        w.terrain.tile_entity[evil_tile as usize] = 2;
        w.entity_count = 2;

        // Cast repeatedly across many seeds so every tile hits r % 5 == 0 multiple times.
        let mut saw_low_rock = false;
        for seed in 0..80u16 {
            for vy in 0..=64usize {
                for vx in 0..=64usize {
                    w.terrain.heightmap[vy * VERTEX_GRID + vx] = if vx >= 14 { 7 } else { 2 };
                }
            }
            w.terrain.tile_terrain.fill(0);
            w.terrain.compile_tiles(0, 0, 63, 63);
            w.terrain.reset_dirty_bbox();

            w.prng = Prng::new(seed);
            w.factions[0].mana = 20_000;
            execute_power(&mut w.ctx(), Side::Good, Command::Volcano { x: 10, y: 10 });

            for y in 10..=17usize {
                for x in 14..=17usize {
                    assert!(w.terrain.tile_height[y * MAP_SIZE + x] >= 6);
                    assert_ne!(
                        w.terrain.tile_terrain[y * MAP_SIZE + x],
                        0x2f,
                        "tile ({x},{y}) at height >= 6 must never become 0x2f rock"
                    );
                }
                for x in 10..=13usize {
                    if w.terrain.tile_terrain[y * MAP_SIZE + x] == 0x2f {
                        saw_low_rock = true;
                    }
                }
            }
            assert_ne!(w.terrain.tile_terrain[good_tile as usize], 0x2f);
            assert_ne!(w.terrain.tile_terrain[evil_tile as usize], 0x2f);
            assert_ne!(w.terrain.tile_terrain[w.factions[0].magnet_tile as usize], 0x2f);
            assert_ne!(w.terrain.tile_terrain[w.factions[1].magnet_tile as usize], 0x2f);
        }
        assert!(saw_low_rock, "expected volcano to place 0x2f rock on low unprotected tiles");
        assert!(w.events.contains(&SimEvent::Sfx(SfxId::Volcano)));
    }

    #[test]
    fn powers_mana_costs_effects_and_paint_commands() {
        let mut w = TestWorld::new(0x1111);
        w.factions[0].mana = 100_000;

        // Raise Land: 1 vertex modified => 10 + 4 * 1 = 14 mana.
        execute_power(&mut w.ctx(), Side::Good, Command::RaiseLand { x: 10, y: 10 });
        assert_eq!(w.factions[0].mana, 100_000 - 14);

        // Lower Land: 1 vertex modified => 10 + 4 * 1 = 14 mana.
        execute_power(&mut w.ctx(), Side::Good, Command::LowerLand { x: 10, y: 10 });
        assert_eq!(w.factions[0].mana, 100_000 - 28);

        // ONLY_BUILD_UP blocks Lower Land.
        w.game_options = GameOptions::ONLY_BUILD_UP;
        execute_power(&mut w.ctx(), Side::Good, Command::RaiseLand { x: 10, y: 10 });
        let mana_before_blocked = w.factions[0].mana;
        execute_power(&mut w.ctx(), Side::Good, Command::LowerLand { x: 10, y: 10 });
        assert_eq!(w.factions[0].mana, mana_before_blocked);
        w.game_options = GameOptions::default();

        // Earthquake emits 20-frame shake and deducts 2,500 mana, +25 score.
        w.factions[0].mana = 5_000;
        w.events.clear();
        execute_power(&mut w.ctx(), Side::Good, Command::Earthquake { x: 8, y: 8 });
        assert_eq!(w.factions[0].mana, 2_500);
        assert_eq!(w.score, 25);
        assert!(w.events.contains(&SimEvent::Sfx(SfxId::Earthquake)));
        assert!(w.events.contains(&SimEvent::ScreenShake { frames: 20 }));

        // Swamp deducts 5,000 mana and creates 0x35 on flat land.
        for y in 20..=26usize {
            for x in 20..=26usize {
                w.terrain.tile_terrain[y * MAP_SIZE + x] = 0x0f;
            }
        }
        w.factions[0].mana = 5_000;
        execute_power(&mut w.ctx(), Side::Good, Command::Swamp { x: 23, y: 23 });
        assert_eq!(w.factions[0].mana, 0);
        assert_eq!(w.score, 75);
        assert!((20..=26).any(|y| (20..=26).any(|x| w.terrain.tile_terrain[y * MAP_SIZE + x] == 0x35)));

        // Move Magnet requires leader and 200 mana.
        w.factions[0].mana = 500;
        execute_power(&mut w.ctx(), Side::Good, Command::MoveMagnet { x: 12, y: 13 });
        assert_eq!(w.factions[0].magnet_tile, DEFAULT_MAGNET_TILE);
        w.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            strength: 45,
            tile_idx: 100,
            ..Entity::default()
        };
        w.entities[1] = Entity {
            flags: EF_WALKER,
            owner: Side::Evil,
            strength: 45,
            tile_idx: 200,
            ..Entity::default()
        };
        w.factions[0].leader_idx = 1;
        w.entity_count = 2;
        execute_power(&mut w.ctx(), Side::Good, Command::MoveMagnet { x: 12, y: 13 });
        assert_eq!(w.factions[0].mana, 300);
        assert_eq!(w.factions[0].magnet_tile, (13 * MAP_SIZE + 12) as u16);

        // Knight costs 7,500 mana, +150 score, promotes Leader and drops Magnet.
        w.factions[0].mana = 7_500;
        w.events.clear();
        execute_power(&mut w.ctx(), Side::Good, Command::CreateKnight);
        assert_eq!(w.factions[0].mana, 0);
        assert_eq!(w.score, 225);
        assert_eq!(w.factions[0].leader_idx, 0);
        assert_eq!(w.factions[0].magnet_tile, 100);
        assert_eq!(w.entities[0].knight_target, 2);
        assert!(w.events.contains(&SimEvent::Sfx(SfxId::CreateKnight)));

        // Flood decrements every vertex > 0 and emits SFX x3.
        w.terrain.heightmap.fill(2);
        w.terrain.heightmap[0] = 0;
        w.factions[0].mana = 40_000;
        w.events.clear();
        execute_power(&mut w.ctx(), Side::Good, Command::Flood);
        assert_eq!(w.factions[0].mana, 0);
        assert_eq!(w.score, 475);
        assert_eq!(w.terrain.heightmap[0], 0);
        assert_eq!(w.terrain.heightmap[VERTEX_COUNT - 1], 1);
        assert_eq!(
            w.events
                .iter()
                .filter(|e| **e == SimEvent::Sfx(SfxId::Flood))
                .count(),
            3
        );

        // Armageddon clears knights, sets flag, locks magnets to 0x0820.
        w.factions[0].mana = 80_000;
        execute_power(&mut w.ctx(), Side::Good, Command::Armageddon);
        assert!(w.armageddon);
        assert_eq!(w.score, 5_475);
        assert_eq!(w.entities[0].knight_target, 0);
        assert_eq!(w.factions[0].magnet_tile, DEFAULT_MAGNET_TILE);
        assert_eq!(w.factions[1].magnet_tile, DEFAULT_MAGNET_TILE);

        // Permission bit blocks Earthquake.
        w.armageddon = false;
        w.players[0].options_flags = PlayerPerm::EMPTY;
        w.factions[0].mana = 10_000;
        execute_power(&mut w.ctx(), Side::Good, Command::Earthquake { x: 8, y: 8 });
        assert_eq!(w.factions[0].mana, 10_000);

        // Paint commands bypass mana and perms.
        w.paint_mode = true;
        w.terrain.tile_terrain[500] = 0x0f;
        let px = (500 % 64) as u8;
        let py = (500 / 64) as u8;
        execute_power(&mut w.ctx(), Side::Good, Command::PaintTree { x: px, y: py });
        assert_eq!(w.terrain.tile_object[500], 0x32);
        execute_power(&mut w.ctx(), Side::Good, Command::PaintTree { x: px, y: py });
        assert_eq!(w.terrain.tile_object[500], 0x33);
        execute_power(&mut w.ctx(), Side::Good, Command::PaintRock { x: px, y: py });
        assert_eq!(w.terrain.tile_terrain[500], 0x2f);
        execute_power(&mut w.ctx(), Side::Good, Command::PaintSpawn { kind: 9, x: 5, y: 5 });
        assert_ne!(w.factions[0].leader_idx, 0);
        execute_power(&mut w.ctx(), Side::Good, Command::PaintErase { x: 5, y: 5 });
        assert_eq!(w.factions[0].leader_idx, 0);
        assert_eq!(
            execute_power(&mut w.ctx(), Side::Good, Command::PaintSwitchWorld { arg: 3 }),
            PowerOutcome::SwitchWorld { arg: 3 }
        );
        w.factions[0].mana = 1_000;
        execute_power(&mut w.ctx(), Side::Good, Command::PaintMana { side: Side::Good, halve: false });
        assert_eq!(w.factions[0].mana, 2_500);
        execute_power(&mut w.ctx(), Side::Good, Command::PaintMana { side: Side::Good, halve: true });
        assert_eq!(w.factions[0].mana, 1_250);
        w.terrain.heightmap[0] = 5;
        execute_power(&mut w.ctx(), Side::Good, Command::PaintMirror);
        assert_eq!(w.terrain.heightmap[VERTEX_COUNT - 1], 5);
        execute_power(&mut w.ctx(), Side::Good, Command::PaintClear);
        assert_eq!(w.terrain.heightmap[0], 0);
        assert_eq!(w.entity_count, 0);
    }
}
