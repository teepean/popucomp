use core::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign};

pub const MAP_SIZE: usize = 64;
pub const VERTEX_GRID: usize = 65;
pub const TILE_COUNT: usize = MAP_SIZE * MAP_SIZE;
pub const VERTEX_COUNT: usize = VERTEX_GRID * VERTEX_GRID;
pub const ENTITY_CAP: usize = 208;
pub const SENTINEL_SLOT: usize = 208;
pub const PHENOM_SLOT_0: usize = 209;
pub const PHENOM_SLOT_1: usize = 210;
pub const TOTAL_ENTITY_SLOTS: usize = 211;
pub const DEFAULT_MAGNET_TILE: u16 = 0x0820;
pub const MAX_UNIT_STRENGTH: i16 = 32_000;
pub const MIN_MANA: i32 = -250;
pub const STARTING_MANA: i32 = 399;
pub const DEMO_GOOD_MANA: i32 = 10_000;
pub const LATE_CONQUEST_EVIL_MANA: i32 = 2_700;
pub const LATE_CONQUEST_MANA_ID: u16 = 1240;

pub const EF_SETTLEMENT: u8 = 0x01;
pub const EF_WALKER: u8 = 0x02;
pub const EF_CHEER: u8 = 0x04;
pub const EF_BATTLE: u8 = 0x08;
pub const EF_DROWN: u8 = 0x10;
pub const EF_BLOCKED: u8 = 0x20;
pub const EF_STUCK: u8 = 0x40;
pub const EF_RUINS: u8 = 0x80;

pub const MANA_THRESHOLDS: [i32; 11] = [
    -250, 10, 200, 2_500, 5_000, 7_500, 10_000, 40_000, 80_000, 160_000, 1_999_999,
];

/// 25-tile concentric footprint offsets (`dy * 64 + dx`).
/// `0` = center, `1..=4` = r=1 cardinal, `5..=8` = r=1 diagonal (3x3),
/// `9..=16` = r=2 cardinal & corners (17-tile star), `17..=24` = r=2 edges (5x5).
pub const SPIRAL_25: [i16; 25] = [
    0, -64, 1, 64, -1, -63, 65, 63, -65, -128, 2, 128, -2, -126, 130, 126, -130, -127, -62, 66,
    129, 127, 62, -66, -129,
];

/// Clockwise 8-direction tile deltas: N, NE, E, SE, S, SW, W, NW.
pub const DIR_DELTAS: [i16; 8] = [-64, -63, 1, 65, 64, 63, -1, -65];

/// Castle 3x3 overlay IDs indexed by `SPIRAL_25[0..9]`.
pub const CASTLE_OVERLAYS: [u16; 9] = [0x2a, 0x2c, 0x2b, 0x2c, 0x2b, 0x29, 0x29, 0x29, 0x29];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Side {
    #[default]
    Good = 0,
    Evil = 1,
}

impl Side {
    #[inline]
    pub const fn opposite(self) -> Self {
        match self {
            Self::Good => Self::Evil,
            Self::Evil => Self::Good,
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        if v == 0 {
            Self::Good
        } else {
            Self::Evil
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entity {
    pub flags: u8,
    pub owner: Side,
    pub vision_range: u8,
    pub weapon_rating: u8,
    pub strength: i16,
    pub aux: i16,
    pub tile_idx: u16,
    pub move_delta: i8,
    pub anim_state: u8,
    /// 0 = normal/leader; 1..=208 = 1-based target entity index (or self for Knight).
    pub knight_target: u16,
    pub spawned_from_tile: u16,
    pub ai_flag: u8,
    pub avoid_delta: i8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FactionStats {
    /// 0 = no living leader; 1..=208 = 1-based entity index.
    pub leader_idx: u16,
    pub magnet_tile: u16,
    /// 0 = Go to Magnet, 1 = Settle, 2 = Gather, 3 = Fight.
    pub behavior_mode: u8,
    pub town_count: i16,
    pub total_pop_hp: i32,
    pub mana: i32,
}

impl Default for FactionStats {
    fn default() -> Self {
        Self {
            leader_idx: 0,
            magnet_tile: DEFAULT_MAGNET_TILE,
            behavior_mode: 1,
            town_count: 0,
            total_pop_hp: 0,
            mana: STARTING_MANA,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerConfig {
    pub cmd: u8,
    pub arg1: u8,
    pub arg2: u8,
    pub sync_prng_lo: u8,
    pub is_ai: bool,
    pub ai_lockout: bool,
    /// 1 (HIGH / VERY GOOD) .. 10 (LOW / VERY POOR).
    pub aggression_inv: i16,
    pub options_flags: PlayerPerm,
    /// 1 (FAST) .. 10 (SLOW).
    pub rate_inv: i16,
    pub ai_disaster_count: i16,
    pub castle_count: i16,
    pub town_count: i16,
    pub ai_swamp_limit: i16,
    pub ai_eq_limit: i16,
    pub ai_magnet_hold: i16,
    pub ai_magnet_target: u16,
    pub minimap_color: u8,
    /// 1-based entity indices (0 = none).
    pub enemy_largest_town: u16,
    pub enemy_oldest_target: u16,
    pub own_newest_town: u16,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        Self {
            cmd: 0,
            arg1: 0,
            arg2: 0,
            sync_prng_lo: 0,
            is_ai: false,
            ai_lockout: false,
            aggression_inv: 5,
            options_flags: PlayerPerm::ALL,
            rate_inv: 5,
            ai_disaster_count: 0,
            castle_count: 0,
            town_count: 0,
            ai_swamp_limit: 1,
            ai_eq_limit: 0,
            ai_magnet_hold: 2,
            ai_magnet_target: DEFAULT_MAGNET_TILE,
            minimap_color: 5,
            enemy_largest_town: 0,
            enemy_oldest_target: 0,
            own_newest_town: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldParams {
    pub walker_drain: i16,
    pub pop_growth: [i16; 11],
    pub mana_gen: [i16; 11],
    pub weapon_rating: [i16; 11],
    pub bldg_kill_mana: [i16; 11],
    pub kill_mana: [i16; 3],
    pub minimap_colors: [u8; 16],
    pub spr_id: i16,
    pub name: String,
}

impl Default for WorldParams {
    /// Grassy Plains (World 0) parameters from the clean-room specification.
    fn default() -> Self {
        Self {
            walker_drain: 1,
            pop_growth: [0, 1, 1, 2, 2, 3, 3, 3, 4, 4, 5],
            mana_gen: [0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 20],
            weapon_rating: [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 20],
            bldg_kill_mana: [50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 2000],
            kill_mana: [100, 1000, 3000],
            minimap_colors: [
                14, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 11,
            ],
            spr_id: 0,
            name: String::from("GRASSY PLAINS"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelRecord {
    pub evil_aggression_inv: u8,
    pub evil_rate_inv: u8,
    pub evil_6bit_powers: u8,
    pub good_6bit_powers: u8,
    pub game_options: u8,
    pub world_idx: u8,
    pub good_start_pop: u8,
    pub evil_start_pop: u8,
    pub seed_base: u16,
}

impl Default for LevelRecord {
    fn default() -> Self {
        Self {
            evil_aggression_inv: 5,
            evil_rate_inv: 5,
            evil_6bit_powers: 0x3f,
            good_6bit_powers: 0x3f,
            game_options: GameOptions::BUILD_NEAR_TOWNS.0 as u8,
            world_idx: 0,
            good_start_pop: 1,
            evil_start_pop: 1,
            seed_base: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PlayerPerm(pub u16);

impl PlayerPerm {
    pub const EMPTY: Self = Self(0);
    pub const MODIFY_LAND: Self = Self(0x0001);
    pub const ATTACK_TOWNS: Self = Self(0x0002);
    pub const ATTACK_LEADER: Self = Self(0x0004);
    pub const EARTHQUAKE: Self = Self(0x0008);
    pub const SWAMP: Self = Self(0x0010);
    pub const KNIGHT: Self = Self(0x0020);
    pub const VOLCANO: Self = Self(0x0040);
    pub const FLOOD: Self = Self(0x0080);
    pub const ARMAGEDDON: Self = Self(0x0100);
    pub const ALL: Self = Self(0x01ff);

    pub const SPELL_BITS: [Self; 6] = [
        Self::EARTHQUAKE,
        Self::SWAMP,
        Self::KNIGHT,
        Self::VOLCANO,
        Self::FLOOD,
        Self::ARMAGEDDON,
    ];

    #[inline]
    pub const fn bits(self) -> u16 {
        self.0
    }

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub const fn from_level_6bit(v: u8) -> Self {
        Self(((v as u16) << 3) | 0x0007)
    }

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub const fn with(self, other: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | other.0)
        } else {
            Self(self.0 & !other.0)
        }
    }
}

impl BitOr for PlayerPerm {
    type Output = Self;
    #[inline]
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for PlayerPerm {
    #[inline]
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for PlayerPerm {
    type Output = Self;
    #[inline]
    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

impl BitAndAssign for PlayerPerm {
    #[inline]
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GameOptions(pub u16);

impl GameOptions {
    pub const EMPTY: Self = Self(0);
    pub const WATER_IS_FATAL: Self = Self(0x0001);
    pub const SWAMPS_BOTTOMLESS: Self = Self(0x0002);
    pub const CANNOT_BUILD: Self = Self(0x0004);
    pub const ONLY_BUILD_UP: Self = Self(0x0008);
    pub const BUILD_NEAR_TOWNS: Self = Self(0x0010);
    pub const ALL: Self = Self(0x001f);

    #[inline]
    pub const fn bits(self) -> u16 {
        self.0
    }

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub const fn with(self, other: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | other.0)
        } else {
            Self(self.0 & !other.0)
        }
    }
}

impl Default for GameOptions {
    fn default() -> Self {
        Self::BUILD_NEAR_TOWNS
    }
}

impl BitOr for GameOptions {
    type Output = Self;
    #[inline]
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for GameOptions {
    #[inline]
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for GameOptions {
    type Output = Self;
    #[inline]
    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

impl BitAndAssign for GameOptions {
    #[inline]
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Command {
    #[default]
    None,
    RaiseLand { x: u8, y: u8 },
    LowerLand { x: u8, y: u8 },
    Earthquake { x: u8, y: u8 },
    Swamp { x: u8, y: u8 },
    MoveMagnet { x: u8, y: u8 },
    Volcano { x: u8, y: u8 },
    /// `kind`: `7` = Good Walker, `8` = Evil Walker, `9` = Good Leader, `10` = Evil Leader.
    PaintSpawn { kind: u8, x: u8, y: u8 },
    PaintTree { x: u8, y: u8 },
    PaintRock { x: u8, y: u8 },
    PaintErase { x: u8, y: u8 },
    SetBehaviorMode { mode: u8 },
    ChatMessage { data: u8 },
    Armageddon,
    Flood,
    CreateKnight,
    TogglePause,
    OptionsDialog { arg: u8 },
    GameSetupDialog { arg: u8 },
    PaintMana { side: Side, halve: bool },
    PaintMirror,
    PaintClear,
    PaintSwitchWorld { arg: u8 },
    Disconnect,
}

impl Command {
    pub const fn to_wire(self) -> (u8, u8, u8) {
        match self {
            Self::None => (0, 0, 0),
            Self::RaiseLand { x, y } => (1, x, y),
            Self::LowerLand { x, y } => (2, x, y),
            Self::Earthquake { x, y } => (3, x, y),
            Self::Swamp { x, y } => (4, x, y),
            Self::MoveMagnet { x, y } => (5, x, y),
            Self::Volcano { x, y } => (6, x, y),
            Self::PaintSpawn { kind, x, y } => (kind, x, y),
            Self::PaintTree { x, y } => (11, x, y),
            Self::PaintRock { x, y } => (12, x, y),
            Self::PaintErase { x, y } => (13, x, y),
            Self::SetBehaviorMode { mode } => (14, mode, 1),
            Self::ChatMessage { data } => (14, data, 2),
            Self::Armageddon => (14, 0, 3),
            Self::Flood => (14, 0, 4),
            Self::CreateKnight => (14, 0, 5),
            Self::TogglePause => (14, 0, 6),
            Self::OptionsDialog { arg } => (14, arg, 7),
            Self::GameSetupDialog { arg } => (14, arg, 8),
            Self::PaintMana { side: Side::Good, halve } => (14, halve as u8, 9),
            Self::PaintMana { side: Side::Evil, halve } => (14, halve as u8, 10),
            Self::PaintMirror => (14, 0, 11),
            Self::PaintClear => (14, 0, 12),
            Self::PaintSwitchWorld { arg } => (14, arg, 13),
            Self::Disconnect => (15, 0, 0),
        }
    }

    pub const fn from_wire(cmd: u8, arg1: u8, arg2: u8) -> Self {
        match cmd {
            0 => Self::None,
            1 => Self::RaiseLand { x: arg1, y: arg2 },
            2 => Self::LowerLand { x: arg1, y: arg2 },
            3 => Self::Earthquake { x: arg1, y: arg2 },
            4 => Self::Swamp { x: arg1, y: arg2 },
            5 => Self::MoveMagnet { x: arg1, y: arg2 },
            6 => Self::Volcano { x: arg1, y: arg2 },
            7..=10 => Self::PaintSpawn {
                kind: cmd,
                x: arg1,
                y: arg2,
            },
            11 => Self::PaintTree { x: arg1, y: arg2 },
            12 => Self::PaintRock { x: arg1, y: arg2 },
            13 => Self::PaintErase { x: arg1, y: arg2 },
            14 => match arg2 {
                1 => Self::SetBehaviorMode { mode: arg1 },
                2 => Self::ChatMessage { data: arg1 },
                3 => Self::Armageddon,
                4 => Self::Flood,
                5 => Self::CreateKnight,
                6 => Self::TogglePause,
                7 => Self::OptionsDialog { arg: arg1 },
                8 => Self::GameSetupDialog { arg: arg1 },
                9 => Self::PaintMana {
                    side: Side::Good,
                    halve: arg1 != 0,
                },
                10 => Self::PaintMana {
                    side: Side::Evil,
                    halve: arg1 != 0,
                },
                11 => Self::PaintMirror,
                12 => Self::PaintClear,
                13 => Self::PaintSwitchWorld { arg: arg1 },
                _ => Self::None,
            },
            15 => Self::Disconnect,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SfxId {
    Earthquake,
    SwampSink,
    PlaceMagnet,
    Flood,
    Volcano,
    BurningRuins,
    Armageddon,
    BattleClashA,
    BattleClashB,
    CreateKnight,
    HeartbeatLub,
    HeartbeatDub,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimEvent {
    Sfx(SfxId),
    ScreenShake { frames: u8 },
    MonsterSpawned { slot: usize, kind: u8 },
    BattleWon { winner: Side, tile: u16 },
    LeaderDied { side: Side, tile: u16 },
    GameEnded { winner: Side },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_constants_and_defaults_match_spec() {
        assert_eq!(ENTITY_CAP, 208);
        assert_eq!(TOTAL_ENTITY_SLOTS, 211);
        assert_eq!(
            MANA_THRESHOLDS,
            [-250, 10, 200, 2500, 5000, 7500, 10000, 40000, 80000, 160000, 1999999]
        );
        assert_eq!(DIR_DELTAS, [-64, -63, 1, 65, 64, 63, -1, -65]);
        assert_eq!(SPIRAL_25[0], 0);
        assert_eq!(SPIRAL_25[1..9], [-64, 1, 64, -1, -63, 65, 63, -65]);
        assert_eq!(SPIRAL_25[9..17], [-128, 2, 128, -2, -126, 130, 126, -130]);
        assert_eq!(SPIRAL_25[17..25], [-127, -62, 66, 129, 127, 62, -66, -129]);
        assert_eq!(CASTLE_OVERLAYS, [0x2a, 0x2c, 0x2b, 0x2c, 0x2b, 0x29, 0x29, 0x29, 0x29]);
        assert_eq!(Side::Good.opposite(), Side::Evil);
        assert_eq!(Side::Evil.opposite(), Side::Good);
        assert_eq!(Side::from_u8(0), Side::Good);
        assert_eq!(Side::from_u8(1), Side::Evil);
        assert_eq!(Side::Good.index(), 0);
        assert_eq!(Side::Evil.index(), 1);

        let w = WorldParams::default();
        assert_eq!(w.name, "GRASSY PLAINS");
        assert_eq!(w.walker_drain, 1);
        assert_eq!(w.pop_growth, [0, 1, 1, 2, 2, 3, 3, 3, 4, 4, 5]);
        assert_eq!(w.mana_gen, [0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 20]);
        assert_eq!(w.weapon_rating, [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 20]);
        assert_eq!(w.bldg_kill_mana, [50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 2000]);
        assert_eq!(w.kill_mana, [100, 1000, 3000]);
        assert_eq!(w.spr_id, 0);

        assert_eq!(GameOptions::default().0, 0x0010);
        assert_eq!(FactionStats::default().mana, 399);
        assert_eq!(FactionStats::default().magnet_tile, 0x0820);
        assert_eq!(FactionStats::default().behavior_mode, 1);
        assert_eq!(PlayerPerm::from_level_6bit(0x3f), PlayerPerm::ALL);
        assert_eq!(PlayerPerm::from_level_6bit(0x00), PlayerPerm(0x0007));
    }

    #[test]
    fn command_wire_roundtrip() {
        let samples = [
            Command::None,
            Command::RaiseLand { x: 12, y: 34 },
            Command::LowerLand { x: 1, y: 2 },
            Command::Earthquake { x: 10, y: 20 },
            Command::Swamp { x: 5, y: 6 },
            Command::MoveMagnet { x: 32, y: 32 },
            Command::Volcano { x: 7, y: 8 },
            Command::PaintSpawn { kind: 7, x: 3, y: 4 },
            Command::PaintSpawn { kind: 10, x: 9, y: 11 },
            Command::PaintTree { x: 2, y: 3 },
            Command::PaintRock { x: 4, y: 5 },
            Command::PaintErase { x: 6, y: 7 },
            Command::SetBehaviorMode { mode: 3 },
            Command::ChatMessage { data: b'A' },
            Command::Armageddon,
            Command::Flood,
            Command::CreateKnight,
            Command::TogglePause,
            Command::OptionsDialog { arg: 1 },
            Command::GameSetupDialog { arg: 0 },
            Command::PaintMana { side: Side::Good, halve: false },
            Command::PaintMana { side: Side::Evil, halve: true },
            Command::PaintMirror,
            Command::PaintClear,
            Command::PaintSwitchWorld { arg: 2 },
            Command::Disconnect,
        ];
        for cmd in samples {
            let (c, a1, a2) = cmd.to_wire();
            assert_eq!(Command::from_wire(c, a1, a2), cmd);
        }
    }
}
