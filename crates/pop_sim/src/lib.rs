pub mod ai;
pub mod entities;
pub mod gam;
pub mod phenomena;
pub mod powers;
pub mod prng;
pub mod progression;
pub mod protocol;
pub mod state;
pub mod terrain;
pub mod types;
pub mod world_names;

pub use ai::{
    flatten_settlement_step, pick_auto_flatten_settlement, plan_ai_turn, AI_FLATTEN_OFFSETS,
    HUMAN_FLATTEN_OFFSETS,
};
pub use entities::{
    alloc_entity, clear_settlement_footprint, find_nearest_enemy, is_knight, kill_entity,
    mode123_choose_delta, offset_tile, recount_factions, scorch_settlement_footprint,
    spawn_initial_populations, tick_entities, SimCtx,
};
pub use gam::{
    compute_gam_checksum, load_gam, sanitize_save_name, save_dos_gam, GamError, AMIGA_GAM_MAGIC,
    AMIGA_GAM_SIZE, DOS_GAM_MAGIC, DOS_GAM_SIZE,
};
pub use phenomena::{spawn_phenomenon, tick_phenomena};
pub use powers::{execute_power, PowerOutcome};

pub use prng::Prng;
pub use progression::{
    advance_conquest, compute_final_score, deity_rank_name, level_record_for_id, DEITY_RANKS,
};
pub use protocol::{
    decode_frame, encode_frame, verify_turn_packet, Handshake22, ProtocolError, SubCmd7, SubCmd8,
    TurnPacket5, WireFrame, MAX_CHAT_LEN, PROTOCOL_MAGIC, PROTOCOL_VERSION,
};
pub use state::GameState;
pub use terrain::{FlatlandEval, TerrainGrid};
pub use types::{
    Command, Entity, FactionStats, GameOptions, LevelRecord, PlayerConfig, PlayerPerm, SfxId, Side,
    SimEvent, WorldParams, CASTLE_OVERLAYS, DEFAULT_MAGNET_TILE, DEMO_GOOD_MANA, DIR_DELTAS,
    EF_BATTLE, EF_BLOCKED, EF_CHEER, EF_DROWN, EF_RUINS, EF_SETTLEMENT, EF_STUCK, EF_WALKER,
    ENTITY_CAP, LATE_CONQUEST_EVIL_MANA, LATE_CONQUEST_MANA_ID, MANA_THRESHOLDS, MAP_SIZE,
    MAX_UNIT_STRENGTH, MIN_MANA, PHENOM_SLOT_0, PHENOM_SLOT_1, SENTINEL_SLOT, SPIRAL_25,
    STARTING_MANA, TILE_COUNT, TOTAL_ENTITY_SLOTS, VERTEX_COUNT, VERTEX_GRID,
};
pub use world_names::{
    display_world_name, encode_world_name, parse_world_input, WorldInput, CONQUEST_STEP,
    MAX_CONQUEST_ID, MAX_PASSWORD_SCAN_ID, MIDDLE, PREFIX, SUFFIX,
};
