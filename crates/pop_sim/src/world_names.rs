use crate::prng::Prng;

pub const CONQUEST_STEP: u16 = 5;
pub const MAX_CONQUEST_ID: u16 = 2470;
pub const MAX_PASSWORD_SCAN_ID: u16 = 5000;

pub const PREFIX: [&str; 32] = [
    "RING", "VERY", "KILL", "SHAD", "HURT", "WEAV", "MIN", "EOA", "COR", "JOS", "ALP", "HAM",
    "BUR", "BIN", "TIM", "BAD", "FUT", "MOR", "SAD", "CAL", "IMM", "SUZ", "NIM", "LOW", "SCO",
    "HOB", "DOU", "BIL", "QAZ", "SWA", "BUG", "SHI",
];

pub const MIDDLE: [&str; 32] = [
    "OUT", "QAZ", "ING", "OGO", "QUE", "LOP", "SOD", "HIP", "KOP", "WIL", "IKE", "DIE", "IN", "AS",
    "MP", "DI", "OZ", "EA", "US", "GB", "CE", "ME", "DE", "PE", "OX", "A", "E", "I", "O", "U", "T",
    "Y",
];

pub const SUFFIX: [&str; 32] = [
    "HILL", "TORY", "HOLE", "PERT", "MAR", "CON", "LOW", "DOR", "LIN", "ING", "HAM", "OLD", "PIL",
    "BAR", "MET", "END", "LAS", "OUT", "LUG", "ILL", "ICK", "PAL", "DON", "ORD", "OND", "BOY",
    "JOB", "ER", "ED", "ME", "AL", "T",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldInput {
    Conquest(u16),
    CustomSeed(u16),
    Invalid,
}

pub fn encode_world_name(conquest_id: u16) -> String {
    let mut prng = Prng::new(conquest_id);
    let val = prng.next() as usize;
    let p = PREFIX[val & 31];
    let m = MIDDLE[(val >> 5) & 31];
    let s = SUFFIX[(val >> 10) & 31];
    let mut out = String::with_capacity(p.len() + m.len() + s.len());
    out.push_str(p);
    out.push_str(m);
    out.push_str(s);
    out
}

pub fn display_world_name(conquest_id: u16) -> String {
    if conquest_id == 0 {
        String::from("GENESIS")
    } else {
        encode_world_name(conquest_id)
    }
}

pub fn parse_world_input(input: &str) -> WorldInput {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return WorldInput::Invalid;
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return match trimmed.parse::<u16>() {
            Ok(seed) => WorldInput::CustomSeed(seed),
            Err(_) => WorldInput::Invalid,
        };
    }
    let upper = trimmed.to_ascii_uppercase();
    if upper == "GENESIS" {
        return WorldInput::Conquest(0);
    }
    for id in (0..=MAX_PASSWORD_SCAN_ID).step_by(CONQUEST_STEP as usize) {
        if encode_world_name(id) == upper {
            return WorldInput::Conquest(id);
        }
    }
    WorldInput::Invalid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_names_genesis_weavuspert_and_roundtrip() {
        assert_eq!(display_world_name(0), "GENESIS");
        assert_eq!(encode_world_name(0), "SHISODING");
        assert_eq!(encode_world_name(2470), "WEAVUSPERT");
        assert_eq!(parse_world_input("GENESIS"), WorldInput::Conquest(0));
        assert_eq!(parse_world_input("WEAVUSPERT"), WorldInput::Conquest(2470));
        assert_eq!(parse_world_input("12345"), WorldInput::CustomSeed(12345));
        assert_eq!(parse_world_input("ZZZZZZ"), WorldInput::Invalid);
        assert_eq!(parse_world_input(""), WorldInput::Invalid);
        for id in (0..=2470u16).step_by(5) {
            let name = encode_world_name(id);
            assert_eq!(parse_world_input(&name), WorldInput::Conquest(id));
        }
    }

    #[test]
    fn world_input_is_case_insensitive_and_trims() {
        assert_eq!(parse_world_input("  genesis "), WorldInput::Conquest(0));
        assert_eq!(parse_world_input("weavuspert"), WorldInput::Conquest(2470));
        assert_eq!(parse_world_input("shisoding"), WorldInput::Conquest(0));
        assert_eq!(parse_world_input("0"), WorldInput::CustomSeed(0));
        assert_eq!(parse_world_input("65536"), WorldInput::Invalid);
    }

    #[test]
    fn world_names_scan_past_eof_passwords_through_5000() {
        assert_eq!(encode_world_name(2475), "ALPDIEOUT");
        assert_eq!(encode_world_name(5000), "EOADIEPERT");
        assert_eq!(parse_world_input("ALPDIEOUT"), WorldInput::Conquest(2475));
        assert_eq!(parse_world_input("EOADIEPERT"), WorldInput::Conquest(5000));
        for id in (0..=5000u16).step_by(5) {
            let name = encode_world_name(id);
            assert_eq!(parse_world_input(&name), WorldInput::Conquest(id));
        }
        assert_eq!(
            parse_world_input(&encode_world_name(5005)),
            WorldInput::Invalid
        );
    }
}
