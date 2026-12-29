use pop_sim::types::{LevelRecord, WorldParams};

use crate::planar::{
    decode_amiga_planar_seq, decode_dos_sprite_16x16, decode_dos_tile_32x24,
    decode_font_glyph_8x8, decode_unmasked_icon_16x16, stitch_2x2_sprites_32x32, Palette, Surface,
};
use crate::AssetError;

pub const DOS_WORLD_RECORD_LEN: usize = 134;
pub const DOS_WORLD_COUNT: usize = 10;
pub const DOS_LAND_TILE_COUNT: usize = 67;
pub const DOS_SPRITE_COUNT: usize = 198;
pub const DOS_MONSTER_COUNT: usize = 13;
pub const DOS_ICON_COUNT: usize = 90;
pub const DOS_FONT_GLYPH_COUNT: usize = 110;
pub const DOS_LEVEL_RECORD_LEN: usize = 10;
pub const DOS_LEVEL_COUNT: usize = 99;
pub const DOS_KEYS_LEN: usize = 380;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyBinding {
    pub mod_scancode: u16,
    pub action: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBindings {
    pub gameplay: Vec<KeyBinding>,
    pub paint: Vec<KeyBinding>,
    pub menu: Vec<KeyBinding>,
}

impl Default for KeyBindings {
    fn default() -> Self {
        let kb = |pairs: &[(u16, u16)]| -> Vec<KeyBinding> {
            pairs
                .iter()
                .map(|&(mod_scancode, action)| KeyBinding {
                    mod_scancode,
                    action,
                })
                .collect()
        };
        Self {
            gameplay: kb(&[
                (0x011f, 1),
                (0x041f, 2),
                (0x0022, 5),
                (0x002c, 6),
                (0x0030, 7),
                (0x0130, 8),
                (0x0201, 9),
                (0x0035, 10),
                (0x0037, 11),
                (0x001c, 12),
                (0x004e, 13),
                (0x003b, 14),
                (0x0019, 15),
                (0x0010, 16),
                (0x001f, 17),
                (0x0025, 18),
                (0x002f, 19),
                (0x0021, 20),
                (0x0011, 21),
                (0x0045, 22),
                (0x003c, 23),
                (0x003d, 24),
                (0x003e, 25),
                (0x003f, 26),
                (0x0040, 27),
                (0x0041, 28),
                (0x0042, 29),
                (0x013b, 30),
                (0x013d, 31),
                (0x013e, 32),
                (0x013c, 33),
                (0x0232, 34),
                (0x0048, 36),
                (0x0050, 37),
                (0x004b, 38),
                (0x004d, 39),
                (0x0047, 40),
                (0x0049, 41),
                (0x004f, 42),
                (0x0051, 43),
                (0x0148, 44),
                (0x0150, 45),
                (0x014b, 46),
                (0x014d, 47),
                (0x0147, 48),
                (0x0149, 49),
                (0x014f, 50),
                (0x0151, 51),
                (0x0248, 52),
                (0x0250, 53),
                (0x024b, 54),
                (0x024d, 55),
                (0x0247, 56),
                (0x0249, 57),
                (0x024f, 58),
                (0x0251, 59),
                (0x0448, 60),
                (0x0450, 61),
                (0x044b, 62),
                (0x044d, 63),
                (0x0447, 64),
                (0x0449, 65),
                (0x044f, 66),
                (0x0451, 67),
                (0x0044, 68),
                (0x0144, 69),
                (0x0043, 70),
            ]),
            paint: kb(&[
                (0x003b, 1),
                (0x013b, 2),
                (0x003c, 3),
                (0x013c, 4),
                (0x003d, 5),
                (0x003e, 6),
                (0x003f, 7),
                (0x0040, 8),
                (0x0140, 9),
                (0x0041, 10),
                (0x0141, 11),
                (0x0042, 12),
                (0x0043, 13),
                (0x000d, 14),
                (0x000c, 15),
            ]),
            menu: kb(&[
                (0x001c, 1),
                (0x0052, 2),
                (0x0053, 3),
                (0x000f, 4),
                (0x0048, 5),
                (0x0050, 6),
                (0x004b, 7),
                (0x004d, 8),
            ]),
        }
    }
}

impl KeyBindings {
    pub fn lookup(&self, table: usize, mod_mask: u8, xt_scancode: u8) -> u16 {
        let code = ((mod_mask as u16) << 8) | xt_scancode as u16;
        if code == 0 {
            return 0;
        }
        let entries = match table {
            0 => &self.gameplay,
            1 => &self.paint,
            2 => &self.menu,
            _ => return 0,
        };
        entries
            .iter()
            .find(|b| b.mod_scancode == code)
            .map_or(0, |b| b.action)
    }

    pub fn total_entries(&self) -> usize {
        self.gameplay.len() + self.paint.len() + self.menu.len()
    }
}

fn read_u16_le(bytes: &[u8], off: usize) -> Result<u16, AssetError> {
    let s = bytes
        .get(off..off + 2)
        .ok_or_else(|| AssetError::InvalidFormat(format!("truncated u16 LE at 0x{off:x}")))?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn read_i16_le(bytes: &[u8], off: usize) -> Result<i16, AssetError> {
    Ok(read_u16_le(bytes, off)? as i16)
}

pub fn parse_world_dat(bytes: &[u8]) -> Result<Vec<WorldParams>, AssetError> {
    if bytes.len() != DOS_WORLD_COUNT * DOS_WORLD_RECORD_LEN {
        return Err(AssetError::InvalidFormat(format!(
            "WORLD.DAT expected {} bytes, got {}",
            DOS_WORLD_COUNT * DOS_WORLD_RECORD_LEN,
            bytes.len()
        )));
    }
    let mut worlds = Vec::with_capacity(DOS_WORLD_COUNT);
    for w in 0..DOS_WORLD_COUNT {
        let e = &bytes[w * DOS_WORLD_RECORD_LEN..(w + 1) * DOS_WORLD_RECORD_LEN];
        let walker_drain = read_i16_le(e, 0x00)?;
        let mut pop_growth = [0i16; 11];
        let mut mana_gen = [0i16; 11];
        let mut weapon_rating = [0i16; 11];
        let mut bldg_kill_mana = [0i16; 11];
        for i in 0..11 {
            pop_growth[i] = read_i16_le(e, 0x02 + i * 2)?;
            mana_gen[i] = read_i16_le(e, 0x18 + i * 2)?;
            weapon_rating[i] = read_i16_le(e, 0x2e + i * 2)?;
            bldg_kill_mana[i] = read_i16_le(e, 0x44 + i * 2)?;
        }
        let kill_mana = [
            read_i16_le(e, 0x5a)?,
            read_i16_le(e, 0x5c)?,
            read_i16_le(e, 0x5e)?,
        ];
        let mut minimap_colors = [0u8; 16];
        minimap_colors.copy_from_slice(&e[0x60..0x70]);
        let spr_id = read_i16_le(e, 0x70)?;
        let name_raw = &e[0x72..0x86];
        let name_end = name_raw.iter().position(|&b| b == 0).unwrap_or(name_raw.len());
        let name = name_raw[..name_end]
            .iter()
            .map(|&b| b as char)
            .collect::<String>()
            .trim()
            .to_string();
        worlds.push(WorldParams {
            walker_drain,
            pop_growth,
            mana_gen,
            weapon_rating,
            bldg_kill_mana,
            kill_mana,
            minimap_colors,
            spr_id,
            name,
        });
    }
    Ok(worlds)
}

pub fn parse_vgaland(bytes: &[u8]) -> Result<Vec<Surface>, AssetError> {
    if bytes.len() != DOS_LAND_TILE_COUNT * 480 {
        return Err(AssetError::InvalidFormat(format!(
            "VGALAND expected {} bytes, got {}",
            DOS_LAND_TILE_COUNT * 480,
            bytes.len()
        )));
    }
    let mut tiles = Vec::with_capacity(DOS_LAND_TILE_COUNT);
    for i in 0..DOS_LAND_TILE_COUNT {
        tiles.push(decode_dos_tile_32x24(&bytes[i * 480..(i + 1) * 480])?);
    }
    Ok(tiles)
}

pub fn parse_vgaspr(bytes: &[u8]) -> Result<(Vec<Surface>, Vec<Surface>), AssetError> {
    if bytes.len() != DOS_SPRITE_COUNT * 160 {
        return Err(AssetError::InvalidFormat(format!(
            "VGASPR expected {} bytes, got {}",
            DOS_SPRITE_COUNT * 160,
            bytes.len()
        )));
    }
    let mut sprites = Vec::with_capacity(DOS_SPRITE_COUNT);
    for i in 0..DOS_SPRITE_COUNT {
        sprites.push(decode_dos_sprite_16x16(&bytes[i * 160..(i + 1) * 160])?);
    }
    let mut monsters = Vec::with_capacity(DOS_MONSTER_COUNT);
    for m in 0..DOS_MONSTER_COUNT {
        let base = 0x92 + m * 4;
        monsters.push(stitch_2x2_sprites_32x32([
            &sprites[base],
            &sprites[base + 1],
            &sprites[base + 2],
            &sprites[base + 3],
        ])?);
    }
    Ok((sprites, monsters))
}

pub fn parse_vgaicon(bytes: &[u8]) -> Result<Vec<Surface>, AssetError> {
    if bytes.len() != DOS_ICON_COUNT * 128 {
        return Err(AssetError::InvalidFormat(format!(
            "VGAICON expected {} bytes, got {}",
            DOS_ICON_COUNT * 128,
            bytes.len()
        )));
    }
    let mut icons = Vec::with_capacity(DOS_ICON_COUNT);
    for i in 0..DOS_ICON_COUNT {
        icons.push(decode_unmasked_icon_16x16(&bytes[i * 128..(i + 1) * 128])?);
    }
    Ok(icons)
}

pub fn parse_vgafont(bytes: &[u8]) -> Result<Vec<Surface>, AssetError> {
    if bytes.len() != DOS_FONT_GLYPH_COUNT * 40 {
        return Err(AssetError::InvalidFormat(format!(
            "VGAFONT expected {} bytes, got {}",
            DOS_FONT_GLYPH_COUNT * 40,
            bytes.len()
        )));
    }
    let mut glyphs = Vec::with_capacity(DOS_FONT_GLYPH_COUNT);
    for i in 0..DOS_FONT_GLYPH_COUNT {
        glyphs.push(decode_font_glyph_8x8(&bytes[i * 40..(i + 1) * 40])?);
    }
    Ok(glyphs)
}

pub fn parse_pic_4plane(bytes: &[u8]) -> Result<(Surface, Option<Palette>), AssetError> {
    match bytes.len() {
        32_000 => Ok((decode_amiga_planar_seq(bytes, 320, 200, 4)?, None)),
        32_048 => {
            let surf = decode_amiga_planar_seq(&bytes[..32_000], 320, 200, 4)?;
            let pal = Palette::from_dos_6bit_bytes(&bytes[32_000..])?;
            Ok((surf, Some(pal)))
        }
        other => Err(AssetError::InvalidFormat(format!(
            "DOS 4-plane pic expected 32000 or 32048 bytes, got {other}"
        ))),
    }
}

pub fn parse_level_dat_le(bytes: &[u8]) -> Result<Vec<LevelRecord>, AssetError> {
    if bytes.len() != DOS_LEVEL_COUNT * DOS_LEVEL_RECORD_LEN {
        return Err(AssetError::InvalidFormat(format!(
            "LEVEL*.DAT expected {} bytes, got {}",
            DOS_LEVEL_COUNT * DOS_LEVEL_RECORD_LEN,
            bytes.len()
        )));
    }
    let mut out = Vec::with_capacity(DOS_LEVEL_COUNT);
    for i in 0..DOS_LEVEL_COUNT {
        let r = &bytes[i * DOS_LEVEL_RECORD_LEN..(i + 1) * DOS_LEVEL_RECORD_LEN];
        out.push(LevelRecord {
            evil_aggression_inv: r[0],
            evil_rate_inv: r[1],
            evil_6bit_powers: r[2],
            good_6bit_powers: r[3],
            game_options: r[4],
            world_idx: r[5],
            good_start_pop: r[6],
            evil_start_pop: r[7],
            seed_base: u16::from_le_bytes([r[8], r[9]]),
        });
    }
    Ok(out)
}

pub fn parse_keys_dat(bytes: &[u8]) -> Result<KeyBindings, AssetError> {
    if bytes.len() < 8 {
        return Err(AssetError::InvalidFormat("KEYS.DAT truncated".into()));
    }
    let num_tables = read_u16_le(bytes, 0)? as usize;
    if num_tables != 3 {
        return Err(AssetError::InvalidFormat(format!(
            "KEYS.DAT expected 3 tables, got {num_tables}"
        )));
    }
    let mut pos = 2usize;
    let mut tables: [Vec<KeyBinding>; 3] = Default::default();
    for slot in &mut tables {
        let count = read_u16_le(bytes, pos)? as usize;
        pos += 2;
        let section_len = count
            .checked_mul(4)
            .ok_or_else(|| AssetError::InvalidFormat("KEYS.DAT table overflow".into()))?;
        let end = pos
            .checked_add(section_len)
            .ok_or_else(|| AssetError::InvalidFormat("KEYS.DAT offset overflow".into()))?;
        if end > bytes.len() {
            return Err(AssetError::InvalidFormat(format!(
                "KEYS.DAT truncated table of {count} entries"
            )));
        }
        let actions_base = pos + count * 2;
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            entries.push(KeyBinding {
                mod_scancode: read_u16_le(bytes, pos + i * 2)?,
                action: read_u16_le(bytes, actions_base + i * 2)?,
            });
        }
        *slot = entries;
        pos = end;
    }
    // Trailing 12 bytes (or any extra padding) are ignored by FUN_1a65_068d.
    let [gameplay, paint, menu] = tables;
    Ok(KeyBindings {
        gameplay,
        paint,
        menu,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_keys_dat_validates_three_tables_and_ignores_trailing_bytes() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&3u16.to_le_bytes());
        raw.extend_from_slice(&1u16.to_le_bytes());
        raw.extend_from_slice(&0x0201u16.to_le_bytes());
        raw.extend_from_slice(&9u16.to_le_bytes());
        raw.extend_from_slice(&1u16.to_le_bytes());
        raw.extend_from_slice(&0x003bu16.to_le_bytes());
        raw.extend_from_slice(&1u16.to_le_bytes());
        raw.extend_from_slice(&1u16.to_le_bytes());
        raw.extend_from_slice(&0x001cu16.to_le_bytes());
        raw.extend_from_slice(&1u16.to_le_bytes());
        raw.extend_from_slice(&[7, 0, 8, 0, 5, 0, 6, 0, 7, 0, 8, 0]);

        let kb = parse_keys_dat(&raw).expect("parse synthetic KEYS.DAT");
        assert_eq!(kb.total_entries(), 3);
        assert_eq!(kb.lookup(0, 0x02, 0x01), 9);
        assert_eq!(kb.lookup(1, 0x00, 0x3b), 1);
        assert_eq!(kb.lookup(2, 0x00, 0x1c), 1);
        assert_eq!(kb.lookup(0, 0, 0), 0);
        assert!(parse_keys_dat(&raw[..10]).is_err());
    }

    #[test]
    fn local_dos_data_and_amiga_parity_verify() {
        let dos_dir = crate::test_util::local_dos_dir();
        if !dos_dir.exists() {
            return;
        }
        let worlds = parse_world_dat(&std::fs::read(dos_dir.join("WORLD.DAT")).unwrap()).unwrap();
        assert_eq!(worlds.len(), 10);
        assert_eq!(worlds[0].name, "GRASSY PLAINS");
        assert_eq!(worlds[5].name, "WILD WEST");
        assert_eq!(worlds[6].name, "BLOCKLAND");
        assert_eq!(worlds[7].name, "SILLY WORLD");
        assert_eq!(worlds[8].name, "FRANCAISE");

        let l0 = parse_level_dat_le(&std::fs::read(dos_dir.join("LEVEL0.DAT")).unwrap()).unwrap();
        let l1 = parse_level_dat_le(&std::fs::read(dos_dir.join("LEVEL1.DAT")).unwrap()).unwrap();
        assert_eq!(l0.len(), 99);
        assert_eq!(l1.len(), 99);

        let keys = parse_keys_dat(&std::fs::read(dos_dir.join("KEYS.DAT")).unwrap()).unwrap();
        assert_eq!(keys.gameplay.len(), 67);
        assert_eq!(keys.paint.len(), 15);
        assert_eq!(keys.menu.len(), 8);
        assert_eq!(keys.total_entries(), 90);
        assert_eq!(keys.lookup(0, 0x02, 0x01), 9);
        let default_keys = KeyBindings::default();
        assert_eq!(keys.total_entries(), default_keys.total_entries());
        for (tbl_idx, tbl) in [&keys.gameplay, &keys.paint, &keys.menu].into_iter().enumerate() {
            for b in tbl {
                let m = (b.mod_scancode >> 8) as u8;
                let sc = (b.mod_scancode & 0xff) as u8;
                assert_eq!(
                    default_keys.lookup(tbl_idx, m, sc),
                    b.action,
                    "default key mismatch tbl={tbl_idx} mod={m:#x} sc={sc:#x}"
                );
            }
        }

        let icons = parse_vgaicon(&std::fs::read(dos_dir.join("VGAICON.DAT")).unwrap()).unwrap();
        assert_eq!(icons.len(), 90);
        let font = parse_vgafont(&std::fs::read(dos_dir.join("VGAFONT.DAT")).unwrap()).unwrap();
        assert_eq!(font.len(), 110);

        let (spr0, monsters0) =
            parse_vgaspr(&std::fs::read(dos_dir.join("VGASPR0.DAT")).unwrap()).unwrap();
        assert_eq!(spr0.len(), 198);
        assert_eq!(monsters0.len(), 13);
        assert!(!spr0[0x4c].has_opaque_pixel());
        assert!(!spr0[0x4d].has_opaque_pixel());

        let (lord, lord_pal) =
            parse_pic_4plane(&std::fs::read(dos_dir.join("VGALORD.DAT")).unwrap()).unwrap();
        assert_eq!((lord.w, lord.h), (320, 200));
        assert!(lord_pal.is_some());

        let adf_path = crate::test_util::local_adf_path();
        if adf_path.exists() {
            let adf = crate::ofs::AdfImage::parse(&std::fs::read(adf_path).unwrap()).unwrap();
            let dos_blockland =
                parse_vgaland(&std::fs::read(dos_dir.join("VGALAND6.DAT")).unwrap()).unwrap();
            let amiga_blockland =
                crate::amiga::parse_land_file(&adf.read_file("land2").unwrap()).unwrap();
            assert_eq!(dos_blockland[..67], amiga_blockland.tiles[..67]);

            let amiga_monsters =
                crate::amiga::parse_spr320_file(&adf.read_file("spr_320.dat").unwrap()).unwrap();
            assert_eq!(monsters0, amiga_monsters);

            let (_, amiga_icons, _) =
                crate::amiga::parse_embedded_prg_media(&adf.read_file("populous.prg").unwrap())
                    .unwrap();
            assert_eq!(icons[..24], amiga_icons[..24]);

            let amiga_levels =
                crate::amiga::parse_level_dat_be(&adf.read_file("level.dat").unwrap()).unwrap();
            assert_eq!(l0, amiga_levels);
        }
    }
}
