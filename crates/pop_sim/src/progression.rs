use crate::types::{LevelRecord, PlayerPerm};
use crate::world_names::{CONQUEST_STEP, MAX_CONQUEST_ID};

pub const DEITY_RANKS: [&str; 10] = [
    "MORTAL",
    "IMMORTAL",
    "ETERNAL",
    "DEVA",
    "GREATER BEING",
    "DEITY",
    "GREATER DEITY",
    "MORTAL GOD",
    "GREATER GOD",
    "ETERNAL GOD",
];

pub fn level_record_for_id(records: &[LevelRecord], conquest_id: u16) -> LevelRecord {
    if records.is_empty() {
        return LevelRecord::default();
    }
    let idx = (conquest_id as usize / 25).min(records.len() - 1);
    records[idx]
}

#[allow(clippy::too_many_arguments)]
pub fn compute_final_score(
    base_score: i32,
    battles_won_you: i32,
    battles_won_him: i32,
    own_perm: PlayerPerm,
    enemy_perm: PlayerPerm,
    one_player: bool,
    enemy_rate_inv: i16,
    won: bool,
) -> i32 {
    let mut score = base_score;
    if battles_won_you > battles_won_him {
        score = score.saturating_add(5_000);
    }
    for bit in PlayerPerm::SPELL_BITS {
        if !own_perm.contains(bit) {
            score = score.saturating_add(1_000);
        }
        if enemy_perm.contains(bit) {
            score = score.saturating_add(1_000);
        }
    }
    if one_player {
        score = score.saturating_add(15_i32.saturating_mul(10 - enemy_rate_inv as i32));
    }
    if won {
        score = score.saturating_mul(10);
    }
    if score < 500 {
        500
    } else if score > 555_555 {
        515_090
    } else {
        score
    }
}

pub fn advance_conquest(cur_id: u16, score: i32) -> (u16, bool) {
    if cur_id >= MAX_CONQUEST_ID {
        return (0, true);
    }
    let battles = (score.max(0) / 25_000).saturating_add(1);
    let next = (cur_id as i32).saturating_add(battles.saturating_mul(CONQUEST_STEP as i32));
    if next >= MAX_CONQUEST_ID as i32 {
        (MAX_CONQUEST_ID, false)
    } else {
        (next as u16, false)
    }
}

pub fn deity_rank_name(conquest_id: u16) -> &'static str {
    let rank = (conquest_id as usize / 250).min(DEITY_RANKS.len() - 1);
    DEITY_RANKS[rank]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progression_scoring_advancement_and_past_eof_clamp() {
        assert_eq!(advance_conquest(0, 25_000), (10, false));
        assert_eq!(advance_conquest(2470, 50_000), (0, true));
        assert_eq!(deity_rank_name(0), "MORTAL");
        assert_eq!(deity_rank_name(2250), "ETERNAL GOD");
        assert_eq!(deity_rank_name(5000), "ETERNAL GOD");
        let recs = vec![LevelRecord::default(); 99];
        let _ = level_record_for_id(&recs, 5000);
    }

    #[test]
    fn level_record_clamps_to_last_and_handles_empty() {
        let mut recs = vec![LevelRecord::default(); 99];
        recs[98].seed_base = 0x1234;
        assert_eq!(level_record_for_id(&recs, 2475).seed_base, 0x1234);
        assert_eq!(level_record_for_id(&recs, 5000).seed_base, 0x1234);
        assert_eq!(level_record_for_id(&[], 0), LevelRecord::default());
        assert_eq!(advance_conquest(2460, 50_000), (2470, false));
        assert_eq!(advance_conquest(5000, 500), (0, true));
    }

    #[test]
    fn compute_final_score_applies_bonuses_and_clamps() {
        // Defeat with minimal score clamps to 500.
        assert_eq!(
            compute_final_score(0, 0, 1, PlayerPerm(0x01ff), PlayerPerm(0x0007), false, 10, false),
            500
        );
        // Victory: +5000 battles, +6000 disabled own, +6000 enabled enemy, +15*(10-1)=135 => 17135 * 10 = 171350.
        assert_eq!(
            compute_final_score(0, 5, 2, PlayerPerm(0x0007), PlayerPerm(0x01ff), true, 1, true),
            171_350
        );
        // Score > 555_555 clamps to 515_090.
        assert_eq!(
            compute_final_score(60_000, 0, 0, PlayerPerm(0x01ff), PlayerPerm(0x0007), false, 10, true),
            515_090
        );
    }
}
