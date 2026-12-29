use crate::ai;
use crate::entities::{recount_factions, spawn_initial_populations, tick_entities, SimCtx};
use crate::phenomena::{spawn_phenomenon, tick_phenomena};
use crate::powers::{execute_power, PowerOutcome};
use crate::prng::Prng;
use crate::progression::level_record_for_id;
use crate::terrain::TerrainGrid;
use crate::types::{
    Command, Entity, FactionStats, GameOptions, LevelRecord, PlayerConfig, PlayerPerm, Side,
    SimEvent, WorldParams, DEFAULT_MAGNET_TILE, DEMO_GOOD_MANA, EF_SETTLEMENT, ENTITY_CAP,
    LATE_CONQUEST_EVIL_MANA, LATE_CONQUEST_MANA_ID, MANA_THRESHOLDS, TOTAL_ENTITY_SLOTS,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameState {
    pub terrain: TerrainGrid,
    pub entities: [Entity; TOTAL_ENTITY_SLOTS],
    pub entity_count: u16,
    pub factions: [FactionStats; 2],
    pub players: [PlayerConfig; 2],
    pub world: WorldParams,
    pub world_idx: u16,
    pub level_rec: LevelRecord,
    pub conquest_id: u16,
    pub conquest_prog: u16,
    pub game_options: GameOptions,
    pub prng: Prng,
    pub map_seed: u16,
    pub tick_count: u16,
    pub anim_parity: u8,
    pub local_side: Side,
    pub one_player: bool,
    pub paused: bool,
    pub paint_mode: bool,
    pub armageddon: bool,
    pub cap_monster_spawned: bool,
    pub battles_won: [i16; 2],
    pub queried_entity: u16,
    pub score: i32,
    pub tool: u16,
    pub surrender_side: Option<Side>,
    pub visible_sfx_flags: u8,
    pub ruins_sfx_cd: u8,
    pub auto_flatten_target: u16,
    pub game_over: Option<Side>,
}

impl GameState {
    #[allow(clippy::too_many_arguments)]
    fn build_and_generate(
        map_seed: u16,
        world: WorldParams,
        world_idx: u16,
        level_rec: LevelRecord,
        conquest_id: u16,
        local_side: Side,
        one_player: bool,
        game_options: GameOptions,
        mut players: [PlayerConfig; 2],
        good_mana_override: Option<i32>,
        evil_mana_override: Option<i32>,
        good_pop: u8,
        evil_pop: u8,
    ) -> Self {
        let mut prng = Prng::new(map_seed);
        for (s, p) in players.iter_mut().enumerate() {
            p.cmd = 0;
            p.arg1 = 0;
            p.arg2 = 0;
            p.sync_prng_lo = 0;
            p.ai_lockout = false;
            p.ai_disaster_count = 0;
            p.castle_count = 0;
            p.town_count = 0;
            p.ai_eq_limit = (prng.next() % 3) as i16;
            p.ai_swamp_limit = (prng.next() % 5) as i16 + p.ai_eq_limit + 1;
            p.ai_magnet_hold = 2;
            p.ai_magnet_target = DEFAULT_MAGNET_TILE;
            p.minimap_color = if s == 0 { 5 } else { 1 };
            p.enemy_largest_town = 0;
            p.enemy_oldest_target = 0;
            p.own_newest_town = 0;
        }

        let mut terrain = TerrainGrid::new();
        terrain.generate_world(&mut prng);

        let mut entities = [Entity::default(); TOTAL_ENTITY_SLOTS];
        let mut entity_count = 0u16;
        let mut factions = [FactionStats::default(), FactionStats::default()];
        if let Some(m) = good_mana_override {
            factions[Side::Good.index()].mana = m;
        }
        if let Some(m) = evil_mana_override {
            factions[Side::Evil.index()].mana = m;
        }
        let mut score = 0i32;
        spawn_initial_populations(
            &mut terrain,
            &mut entities,
            &mut entity_count,
            &mut factions,
            &mut score,
            local_side,
            good_pop,
            evil_pop,
        );
        // §3.5 step 7: post-worldgen seed increment.
        prng.seed = prng.seed.wrapping_add(1);
        recount_factions(&terrain, &entities, entity_count, &mut factions, &mut players);

        Self {
            terrain,
            entities,
            entity_count,
            factions,
            players,
            world,
            world_idx,
            level_rec,
            conquest_id,
            conquest_prog: conquest_id,
            game_options,
            prng,
            map_seed,
            tick_count: 0,
            anim_parity: 0,
            local_side,
            one_player,
            paused: false,
            paint_mode: false,
            armageddon: false,
            cap_monster_spawned: false,
            battles_won: [0, 0],
            queried_entity: 0,
            score,
            tool: 2,
            surrender_side: None,
            visible_sfx_flags: 0,
            ruins_sfx_cd: 0,
            auto_flatten_target: 0,
            game_over: None,
        }
    }

    pub fn new_custom(
        seed: u16,
        world: WorldParams,
        world_idx: u16,
        local_side: Side,
        one_player: bool,
        game_options: GameOptions,
        players: [PlayerConfig; 2],
    ) -> Self {
        let start_pop = if one_player {
            let enemy = local_side.opposite().index();
            if players[enemy].aggression_inv > 4 {
                3
            } else {
                1
            }
        } else {
            1
        };
        Self::build_and_generate(
            seed,
            world,
            world_idx,
            LevelRecord::default(),
            0,
            local_side,
            one_player,
            game_options,
            players,
            None,
            None,
            start_pop,
            start_pop,
        )
    }

    pub fn new_conquest(
        conquest_id: u16,
        records: &[LevelRecord],
        worlds: &[WorldParams],
        local_side: Side,
    ) -> Self {
        let level_rec = level_record_for_id(records, conquest_id);
        let map_seed = (conquest_id & 7).wrapping_add(level_rec.seed_base);
        let world_idx = level_rec.world_idx as u16;
        let world = worlds.get(world_idx as usize).cloned().unwrap_or_default();
        let game_options = GameOptions(level_rec.game_options as u16);

        let mut players = [PlayerConfig::default(), PlayerConfig::default()];
        let enemy = local_side.opposite();
        players[local_side.index()] = PlayerConfig {
            is_ai: false,
            aggression_inv: 5,
            rate_inv: 5,
            options_flags: PlayerPerm::from_level_6bit(level_rec.good_6bit_powers),
            ..PlayerConfig::default()
        };
        players[enemy.index()] = PlayerConfig {
            is_ai: true,
            aggression_inv: level_rec.evil_aggression_inv.clamp(1, 10) as i16,
            rate_inv: level_rec.evil_rate_inv.clamp(1, 10) as i16,
            options_flags: PlayerPerm::from_level_6bit(level_rec.evil_6bit_powers),
            ..PlayerConfig::default()
        };

        let evil_mana = (conquest_id >= LATE_CONQUEST_MANA_ID).then_some(LATE_CONQUEST_EVIL_MANA);
        Self::build_and_generate(
            map_seed,
            world,
            world_idx,
            level_rec,
            conquest_id,
            local_side,
            true,
            game_options,
            players,
            None,
            evil_mana,
            level_rec.good_start_pop,
            level_rec.evil_start_pop,
        )
    }

    /// Creates the Amiga self-playing Tutorial / Demo preset (`seed = 0x69bc`, both AI,
    /// `WATER_IS_FATAL`, Good mana = `10,000`). Starts unpaused so headless callers can
    /// step immediately; UI launchers may set `state.paused = true` if desired.
    pub fn new_tutorial(world: WorldParams) -> Self {
        let players = [
            PlayerConfig {
                is_ai: true,
                aggression_inv: 10,
                rate_inv: 10,
                options_flags: PlayerPerm::from_level_6bit(0x3f),
                ..PlayerConfig::default()
            },
            PlayerConfig {
                is_ai: true,
                aggression_inv: 10,
                rate_inv: 10,
                options_flags: PlayerPerm::from_level_6bit(0x03),
                ..PlayerConfig::default()
            },
        ];
        Self::build_and_generate(
            0x69bc,
            world,
            0,
            LevelRecord::default(),
            0,
            Side::Good,
            true,
            GameOptions::WATER_IS_FATAL,
            players,
            Some(DEMO_GOOD_MANA),
            None,
            1,
            1,
        )
    }

    pub fn queue_command(&mut self, side: Side, cmd: Command) {
        let (c, a1, a2) = cmd.to_wire();
        let p = &mut self.players[side.index()];
        p.cmd = c;
        p.arg1 = a1;
        p.arg2 = a2;
        p.sync_prng_lo = (self.prng.seed & 0xff) as u8;
    }

    pub fn apply_power(
        &mut self,
        side: Side,
        cmd: Command,
        events: &mut Vec<SimEvent>,
    ) -> PowerOutcome {
        let outcome = {
            let mut ctx = SimCtx {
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
                events,
            };
            execute_power(&mut ctx, side, cmd)
        };
        match outcome {
            PowerOutcome::TogglePause => {
                self.paused = !self.paused;
                self.anim_parity = 0;
            }
            PowerOutcome::Disconnect => {
                self.switch_to_one_player();
                self.paused = true;
            }
            _ => {}
        }
        outcome
    }

    fn execute_queued_commands(&mut self, events: &mut Vec<SimEvent>) {
        for side in [Side::Good, Side::Evil] {
            let s = side.index();
            let cmd = Command::from_wire(
                self.players[s].cmd,
                self.players[s].arg1,
                self.players[s].arg2,
            );
            if cmd != Command::None {
                let _ = self.apply_power(side, cmd, events);
            }
            self.players[s].cmd = 0;
            self.players[s].arg1 = 0;
            self.players[s].arg2 = 0;
        }
    }

    fn step_human_auto_flatten(&mut self) {
        if self.auto_flatten_target == 0 {
            return;
        }
        let local = self.local_side.index();
        let target_id = self.auto_flatten_target as usize;
        if self.players[local].cmd != 0 || target_id == 0 || target_id > ENTITY_CAP {
            self.auto_flatten_target = 0;
            return;
        }
        let e = self.entities[target_id - 1];
        if e.owner != self.local_side || e.flags != EF_SETTLEMENT {
            self.auto_flatten_target = 0;
            return;
        }
        let done = ai::flatten_settlement_step(
            &mut self.terrain,
            &mut self.players[local],
            self.game_options,
            e.tile_idx,
            &ai::HUMAN_FLATTEN_OFFSETS,
        );
        if done {
            self.auto_flatten_target = 0;
        } else {
            self.players[local].sync_prng_lo = (self.prng.seed & 0xff) as u8;
        }
    }

    pub fn step_tick(&mut self) -> Vec<SimEvent> {
        let mut events = Vec::new();
        if self.game_over.is_some() {
            for p in &mut self.players {
                p.cmd = 0;
                p.arg1 = 0;
                p.arg2 = 0;
            }
            return events;
        }

        if self.paused || self.paint_mode {
            if let Some(surr) = self.surrender_side {
                let winner = surr.opposite();
                self.game_over = Some(winner);
                events.push(SimEvent::GameEnded { winner });
            } else {
                self.execute_queued_commands(&mut events);
            }
            return events;
        }

        self.anim_parity ^= 1;

        tick_phenomena(
            &mut self.terrain,
            &mut self.entities,
            &mut self.entity_count,
            &mut self.factions,
            &mut self.queried_entity,
            &mut self.prng,
            &mut events,
        );

        for side in [Side::Good, Side::Evil] {
            ai::plan_ai_turn(self, side);
        }
        self.step_human_auto_flatten();

        {
            let mut ctx = SimCtx {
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
                events: &mut events,
            };
            tick_entities(&mut ctx);
        }

        self.tick_count = self.tick_count.wrapping_add(1);
        if self.tick_count == 4096 {
            let kind = (self.map_seed & 3) as u8;
            if kind <= 2 {
                let _ = spawn_phenomenon(
                    &mut self.terrain,
                    &mut self.entities,
                    &mut self.entity_count,
                    &mut self.factions,
                    &mut self.queried_entity,
                    &mut self.prng,
                    &mut events,
                    kind,
                );
            }
        }

        // Win/loss evaluation: local defeat checked first on tie.
        let local = self.local_side;
        let enemy = local.opposite();
        if self.factions[local.index()].total_pop_hp == 0 || self.surrender_side == Some(local) {
            self.game_over = Some(enemy);
            events.push(SimEvent::GameEnded { winner: enemy });
        } else if self.factions[enemy.index()].total_pop_hp == 0
            || self.surrender_side == Some(enemy)
        {
            self.game_over = Some(local);
            events.push(SimEvent::GameEnded { winner: local });
        }

        self.execute_queued_commands(&mut events);

        for s in 0..2 {
            let rate = self.players[s].rate_inv.max(1) as u16;
            if self.players[s].is_ai && self.tick_count.is_multiple_of(rate) {
                self.players[s].ai_lockout = false;
            }
        }

        events
    }

    /// Switches from 2-player to 1-player mode (fixes Amiga bug that flipped local AI flag).
    pub fn switch_to_one_player(&mut self) {
        self.one_player = true;
        let local = self.local_side.index();
        let enemy = self.local_side.opposite().index();
        self.players[local].is_ai = false;
        self.players[enemy].is_ai = true;
    }

    /// Computes diagonal mana bar marker position `(x, y)` aligned to the brass rail in
    /// `qaz.pic` / `VGAQAZ.DAT` (`FUN_106d_158e`), staying inside the rail start-cap `(172, 14)`
    /// for low/negative mana and capping at the rail end `(304, 80)` at/above `160,000` mana.
    pub fn mana_bar_position(&self, side: Side) -> (i16, i16) {
        let mana = self.factions[side.index()].mana;
        if mana >= MANA_THRESHOLDS[9] {
            return (304, 80);
        }
        if mana < MANA_THRESHOLDS[1] {
            let clamped = mana.max(MANA_THRESHOLDS[0]);
            let span = (MANA_THRESHOLDS[1] - MANA_THRESHOLDS[0]) as i64;
            let step = (((clamped - MANA_THRESHOLDS[0]) as i64 * 2) / span).clamp(0, 2) as i16;
            return (172 + step * 2, 14 + step);
        }
        let mut i = 1usize;
        while i < 9 && mana >= MANA_THRESHOLDS[i + 1] {
            i += 1;
        }
        let lo = MANA_THRESHOLDS[i];
        let hi = MANA_THRESHOLDS[i + 1];
        let frac = (((mana - lo) as i64 * 8) / (hi - lo) as i64).clamp(0, 7) as i16;
        let slot = (i + 1) as i16;
        (144 + slot * 16 + frac * 2, slot * 8 + frac)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_2p_to_1p_sets_enemy_ai() {
        let players = [
            PlayerConfig {
                is_ai: false,
                ..PlayerConfig::default()
            },
            PlayerConfig {
                is_ai: false,
                ..PlayerConfig::default()
            },
        ];
        let mut s = GameState::new_custom(
            0x0101,
            WorldParams::default(),
            0,
            Side::Good,
            false,
            GameOptions::default(),
            players,
        );
        s.switch_to_one_player();
        assert!(s.one_player);
        assert!(!s.players[Side::Good.index()].is_ai);
        assert!(s.players[Side::Evil.index()].is_ai);

        let mut s2 = GameState::new_custom(
            0x0101,
            WorldParams::default(),
            0,
            Side::Evil,
            false,
            GameOptions::default(),
            players,
        );
        s2.switch_to_one_player();
        assert!(s2.one_player);
        assert!(!s2.players[Side::Evil.index()].is_ai);
        assert!(s2.players[Side::Good.index()].is_ai);
    }

    #[test]
    fn mana_gauge_underflow_clamped() {
        let mut s = GameState::new_tutorial(WorldParams::default());
        // Low / negative mana stays nestled on the brass start-cap (172, 14)..(174, 15).
        s.factions[0].mana = -1_000;
        assert_eq!(s.mana_bar_position(Side::Good), (172, 14));
        s.factions[0].mana = -250;
        assert_eq!(s.mana_bar_position(Side::Good), (172, 14));
        s.factions[0].mana = 0;
        assert_eq!(s.mana_bar_position(Side::Good), (174, 15));
        // Power thresholds align directly with each icon divider along the rail.
        s.factions[0].mana = 10;
        assert_eq!(s.mana_bar_position(Side::Good), (176, 16));
        s.factions[0].mana = 200;
        assert_eq!(s.mana_bar_position(Side::Good), (192, 24));
        s.factions[0].mana = 80_000;
        assert_eq!(s.mana_bar_position(Side::Good), (288, 72));
        // High mana caps cleanly inside the 320px frame at the end of the Armageddon rail.
        s.factions[0].mana = 160_000;
        assert_eq!(s.mana_bar_position(Side::Good), (304, 80));
        s.factions[0].mana = 200_000;
        assert_eq!(s.mana_bar_position(Side::Good), (304, 80));
    }

    #[test]
    fn deterministic_500_tick_ai_vs_ai_replay() {
        let mut a = GameState::new_tutorial(WorldParams::default());
        let mut b = GameState::new_tutorial(WorldParams::default());
        assert_eq!(a.map_seed, 0x69bc);
        assert_eq!(b.map_seed, 0x69bc);
        for _ in 0..500 {
            let ea = a.step_tick();
            let eb = b.step_tick();
            assert_eq!(ea, eb);
        }
        assert_eq!(a.prng.seed, b.prng.seed);
        assert_eq!(a.terrain.heightmap, b.terrain.heightmap);
        assert_eq!(a.factions, b.factions);
        assert_eq!(a.entities, b.entities);
        assert_eq!(a.score, b.score);
        assert_eq!(a.tick_count, 500);
    }

    #[test]
    fn conquest_late_battle_grants_evil_bonus_mana() {
        let worlds = [WorldParams::default()];
        let recs = [LevelRecord::default()];
        let early = GameState::new_conquest(0, &recs, &worlds, Side::Good);
        assert_eq!(early.factions[Side::Evil.index()].mana, 399);
        let late = GameState::new_conquest(LATE_CONQUEST_MANA_ID, &recs, &worlds, Side::Good);
        assert_eq!(late.factions[Side::Evil.index()].mana, LATE_CONQUEST_EVIL_MANA);
    }

    #[test]
    fn armageddon_stranded_walker_bridges_sea_into_final_battle() {
        use crate::types::EF_WALKER;

        let mut s = GameState::new_tutorial(WorldParams::default());
        s.terrain.clear();
        for e in &mut s.entities {
            *e = Entity::default();
        }
        s.entity_count = 0;

        // Build two separate islands: North island around (32, 32) and South island at y = 40..=44
        // separated by 6 tiles of open sea (y = 34..=39).
        for y in 30..=34 {
            for x in 30..=34 {
                s.terrain.raise_vertex(x, y);
            }
        }
        for y in 40..=45 {
            for x in 28..=36 {
                s.terrain.raise_vertex(x, y);
            }
        }
        s.terrain.compile_tiles(0, 0, 63, 63);
        s.terrain.reset_dirty_bbox();

        s.armageddon = true;
        s.factions[0].magnet_tile = DEFAULT_MAGNET_TILE;
        s.factions[1].magnet_tile = DEFAULT_MAGNET_TILE;
        s.factions[0].leader_idx = 1;
        s.factions[1].leader_idx = 90; // Stale dead leader slot should be cleaned up automatically.
        s.players[0].is_ai = false;
        s.players[1].is_ai = true;

        // Good giant mega-unit waiting at (32, 32).
        let center = DEFAULT_MAGNET_TILE;
        s.entities[0] = Entity {
            flags: EF_WALKER,
            owner: Side::Good,
            vision_range: 4,
            weapon_rating: 20,
            strength: 20_000,
            tile_idx: center,
            ..Entity::default()
        };
        s.terrain.tile_entity[center as usize] = 1;

        // Lone Evil survivor stranded on the south island at (30, 42).
        let evil_start = 42 * 64 + 30;
        s.entities[1] = Entity {
            flags: EF_WALKER,
            owner: Side::Evil,
            vision_range: 1,
            weapon_rating: 1,
            strength: 150,
            tile_idx: evil_start,
            ..Entity::default()
        };
        s.terrain.tile_entity[evil_start as usize] = 2;
        s.entity_count = 2;

        // Evil must build a direct bridge across the sea without wandering south and reach (32, 32)
        // for the final battle well within 160 ticks (~10 tiles * 9 ticks).
        let mut min_y_seen = 42u16;
        let mut max_y_seen = 42u16;
        for _ in 0..160 {
            let _ = s.step_tick();
            if s.entities[1].flags != 0 {
                let ey = s.entities[1].tile_idx >> 6;
                min_y_seen = min_y_seen.min(ey);
                max_y_seen = max_y_seen.max(ey);
            }
            if s.game_over.is_some() {
                break;
            }
        }
        assert_eq!(s.game_over, Some(Side::Good), "final Armageddon battle must complete");
        assert!(max_y_seen <= 42, "walker wandered south to y={max_y_seen} instead of bridging north");
        assert!(min_y_seen <= 33, "walker never reached center battle (min_y={min_y_seen})");
        assert_eq!(s.factions[1].leader_idx, 0);
    }
}
