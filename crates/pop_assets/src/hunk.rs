use crate::AssetError;

pub const POPULOUS_PRG_UNPROTECTED_CODE_LEN: usize = 0x1315c;
pub const POPULOUS_PRG_WRAPPED_CODE_LEN: usize = 0x143c8;
pub const POPULOUS_PRG_ICONS_END_OFFSET: usize = 0x34e6;
pub const POPULOUS_PRG_ICONS_LEN: usize = 30 * 128;
pub const POPULOUS_PRG_FONT_END_OFFSET: usize = 0x1b76;
pub const POPULOUS_PRG_FONT_LEN: usize = 4272;

const HUNK_HEADER: u32 = 0x0000_03f3;
const HUNK_CODE: u32 = 0x0000_03e9;
const HUNK_DATA: u32 = 0x0000_03ea;
const HUNK_BSS: u32 = 0x0000_03eb;
const HUNK_RELOC32: u32 = 0x0000_03ec;
const HUNK_END: u32 = 0x0000_03f2;
const HUNK_SIZE_MASK: u32 = 0x3fff_ffff;
const HUNK_MEM_FLAGS_MASK: u32 = 0xc000_0000;
const HUNKF_ADVISORY: u32 = 0xc000_0000;
const MAX_HUNKS: u32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkSectionKind {
    Code,
    Data,
    Bss,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkReloc32 {
    pub target_hunk: u32,
    pub offsets: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkSection {
    pub index: u32,
    pub kind: HunkSectionKind,
    pub mem_flags: u32,
    pub file_header_off: usize,
    pub payload_off: usize,
    pub alloc_size: u32,
    pub bss_size: u32,
    pub data: Vec<u8>,
    pub relocs: Vec<HunkReloc32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmigaHunkImage {
    pub table_size: u32,
    pub first_hunk: u32,
    pub last_hunk: u32,
    pub sections: Vec<HunkSection>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopulousPrgLayout {
    Unprotected {
        base_delta: usize,
        icons_off: usize,
        font_off: usize,
    },
    CopyLockWrapped {
        base_delta: usize,
        icons_off: usize,
        font_off: usize,
    },
}

impl PopulousPrgLayout {
    pub fn icons_off(self) -> usize {
        match self {
            Self::Unprotected { icons_off, .. } | Self::CopyLockWrapped { icons_off, .. } => {
                icons_off
            }
        }
    }

    pub fn font_off(self) -> usize {
        match self {
            Self::Unprotected { font_off, .. } | Self::CopyLockWrapped { font_off, .. } => font_off,
        }
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn read_u32_be(&mut self, ctx: &str) -> Result<u32, AssetError> {
        let raw = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| AssetError::InvalidFormat(format!("truncated hunk while reading {ctx}")))?;
        self.pos += 4;
        Ok(u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]))
    }

    fn read_bytes(&mut self, len: usize, ctx: &str) -> Result<&'a [u8], AssetError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| AssetError::InvalidFormat(format!("hunk offset overflow in {ctx}")))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| AssetError::InvalidFormat(format!("truncated hunk while reading {ctx}")))?;
        self.pos = end;
        Ok(slice)
    }
}

pub fn parse_amiga_hunk(bytes: &[u8]) -> Result<AmigaHunkImage, AssetError> {
    let mut cur = Cursor::new(bytes);
    let magic = cur.read_u32_be("HUNK_HEADER magic")?;
    if magic != HUNK_HEADER {
        return Err(AssetError::InvalidFormat(format!(
            "invalid HUNK_HEADER magic 0x{magic:08x}"
        )));
    }

    // Skip resident library name strings (length in longs, terminated by 0).
    loop {
        let name_longs = cur.read_u32_be("resident library name length")? as usize;
        if name_longs == 0 {
            break;
        }
        let byte_len = name_longs
            .checked_mul(4)
            .ok_or_else(|| AssetError::InvalidFormat("resident library name overflow".into()))?;
        cur.read_bytes(byte_len, "resident library name")?;
    }

    let table_size = cur.read_u32_be("table_size")?;
    let first_hunk = cur.read_u32_be("first_hunk")?;
    let last_hunk = cur.read_u32_be("last_hunk")?;
    if first_hunk > last_hunk || last_hunk >= table_size {
        return Err(AssetError::InvalidFormat(format!(
            "invalid hunk range {first_hunk}..={last_hunk} (table_size={table_size})"
        )));
    }
    let num_hunks = last_hunk
        .checked_sub(first_hunk)
        .and_then(|d| d.checked_add(1))
        .ok_or_else(|| AssetError::InvalidFormat("hunk count overflow".into()))?;
    if num_hunks > table_size || num_hunks > MAX_HUNKS {
        return Err(AssetError::InvalidFormat(format!(
            "invalid hunk count {num_hunks} (table_size={table_size})"
        )));
    }

    let mut alloc_table = Vec::with_capacity(num_hunks as usize);
    for _ in 0..num_hunks {
        let raw = cur.read_u32_be("hunk size table entry")?;
        let mem_flags = raw & HUNK_MEM_FLAGS_MASK;
        let alloc_longs = raw & HUNK_SIZE_MASK;
        let alloc_size = alloc_longs
            .checked_mul(4)
            .ok_or_else(|| AssetError::InvalidFormat("hunk alloc size overflow".into()))?;
        let extra_flags = if mem_flags == HUNKF_ADVISORY {
            cur.read_u32_be("advisory memory flags")?
        } else {
            mem_flags
        };
        alloc_table.push((alloc_size, extra_flags));
    }

    let mut sections = Vec::with_capacity(num_hunks as usize);
    for (slot_idx, (alloc_size, mem_flags)) in alloc_table.into_iter().enumerate() {
        let hunk_index = first_hunk + slot_idx as u32;
        let mut section: Option<HunkSection> = None;

        loop {
            let block_off = cur.pos;
            let raw_tag = cur.read_u32_be("hunk block tag")?;
            let tag = raw_tag & HUNK_SIZE_MASK;
            match tag {
                HUNK_CODE | HUNK_DATA => {
                    if section.is_some() {
                        return Err(AssetError::InvalidFormat(format!(
                            "duplicate payload block in hunk {hunk_index}"
                        )));
                    }
                    let nlongs = cur.read_u32_be("section length")? as usize;
                    let byte_len = nlongs.checked_mul(4).ok_or_else(|| {
                        AssetError::InvalidFormat("section byte length overflow".into())
                    })?;
                    let payload_off = cur.pos;
                    let data = cur.read_bytes(byte_len, "section payload")?.to_vec();
                    let kind = if tag == HUNK_CODE {
                        HunkSectionKind::Code
                    } else {
                        HunkSectionKind::Data
                    };
                    section = Some(HunkSection {
                        index: hunk_index,
                        kind,
                        mem_flags,
                        file_header_off: block_off,
                        payload_off,
                        alloc_size,
                        bss_size: 0,
                        data,
                        relocs: Vec::new(),
                    });
                }
                HUNK_BSS => {
                    if section.is_some() {
                        return Err(AssetError::InvalidFormat(format!(
                            "duplicate BSS block in hunk {hunk_index}"
                        )));
                    }
                    let nlongs = cur.read_u32_be("BSS length")?;
                    let bss_size = nlongs
                        .checked_mul(4)
                        .ok_or_else(|| AssetError::InvalidFormat("BSS size overflow".into()))?;
                    section = Some(HunkSection {
                        index: hunk_index,
                        kind: HunkSectionKind::Bss,
                        mem_flags,
                        file_header_off: block_off,
                        payload_off: cur.pos,
                        alloc_size,
                        bss_size,
                        data: Vec::new(),
                        relocs: Vec::new(),
                    });
                }
                HUNK_RELOC32 => {
                    let Some(sec) = section.as_mut() else {
                        return Err(AssetError::InvalidFormat(
                            "HUNK_RELOC32 appeared before section payload".into(),
                        ));
                    };
                    loop {
                        let count = cur.read_u32_be("RELOC32 count")? as usize;
                        if count == 0 {
                            break;
                        }
                        let target_hunk = cur.read_u32_be("RELOC32 target hunk")?;
                        if target_hunk >= table_size {
                            return Err(AssetError::InvalidFormat(format!(
                                "RELOC32 target hunk {target_hunk} >= table_size {table_size}"
                            )));
                        }
                        let byte_len = count.checked_mul(4).ok_or_else(|| {
                            AssetError::InvalidFormat("RELOC32 table overflow".into())
                        })?;
                        if byte_len > cur.remaining() {
                            return Err(AssetError::InvalidFormat(
                                "truncated HUNK_RELOC32 entries".into(),
                            ));
                        }
                        let mut offsets = Vec::with_capacity(count);
                        for _ in 0..count {
                            offsets.push(cur.read_u32_be("RELOC32 offset")?);
                        }
                        sec.relocs.push(HunkReloc32 {
                            target_hunk,
                            offsets,
                        });
                    }
                }
                HUNK_END => {
                    let sec = section.take().ok_or_else(|| {
                        AssetError::InvalidFormat(format!(
                            "HUNK_END with no section for hunk {hunk_index}"
                        ))
                    })?;
                    sections.push(sec);
                    break;
                }
                other => {
                    return Err(AssetError::UnsupportedLayout(format!(
                        "unsupported Amiga hunk block type 0x{other:08x}"
                    )));
                }
            }
        }
    }

    Ok(AmigaHunkImage {
        table_size,
        first_hunk,
        last_hunk,
        sections,
    })
}

/// Structurally classifies a `populous.prg` Hunk 0 image without decrypting or
/// modifying any CopyLock wrapper code.
pub fn detect_populous_prg_layout(image: &AmigaHunkImage) -> Result<PopulousPrgLayout, AssetError> {
    let Some(code) = image
        .sections
        .first()
        .filter(|s| s.kind == HunkSectionKind::Code)
    else {
        return Err(AssetError::UnsupportedLayout(
            "populous.prg image missing leading HUNK_CODE section".into(),
        ));
    };

    let len = code.data.len();
    if len == POPULOUS_PRG_UNPROTECTED_CODE_LEN && code.data.starts_with(&[0x4e, 0xf9]) {
        Ok(PopulousPrgLayout::Unprotected {
            base_delta: 0,
            icons_off: len - POPULOUS_PRG_ICONS_END_OFFSET,
            font_off: len - POPULOUS_PRG_FONT_END_OFFSET,
        })
    } else if len == POPULOUS_PRG_WRAPPED_CODE_LEN && code.data.starts_with(&[0x60, 0x00]) {
        Ok(PopulousPrgLayout::CopyLockWrapped {
            base_delta: len - POPULOUS_PRG_UNPROTECTED_CODE_LEN,
            icons_off: len - POPULOUS_PRG_ICONS_END_OFFSET,
            font_off: len - POPULOUS_PRG_FONT_END_OFFSET,
        })
    } else {
        Err(AssetError::UnsupportedLayout(format!(
            "unrecognized populous.prg Hunk 0 layout (len=0x{len:x})"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_u32(out: &mut Vec<u8>, val: u32) {
        out.extend_from_slice(&val.to_be_bytes());
    }

    fn make_synthetic_hunk() -> Vec<u8> {
        let mut out = Vec::new();
        push_u32(&mut out, 0x3f3);
        push_u32(&mut out, 0);
        push_u32(&mut out, 3);
        push_u32(&mut out, 0);
        push_u32(&mut out, 2);
        push_u32(&mut out, 0x4000_0002);
        push_u32(&mut out, 0x8000_0004);
        push_u32(&mut out, 0x0000_0001);

        push_u32(&mut out, 0x3e9);
        push_u32(&mut out, 2);
        out.extend_from_slice(&[0x4e, 0xf9, 0x00, 0x00, 0x00, 0x00, 0x4e, 0x75]);
        push_u32(&mut out, 0x3ec);
        push_u32(&mut out, 1);
        push_u32(&mut out, 1);
        push_u32(&mut out, 2);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0x3f2);

        push_u32(&mut out, 0x3ea);
        push_u32(&mut out, 1);
        out.extend_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
        push_u32(&mut out, 0x3f2);

        push_u32(&mut out, 0x3eb);
        push_u32(&mut out, 1);
        push_u32(&mut out, 0x3f2);
        out
    }

    #[test]
    fn synthetic_hunk_parses_cleanly() {
        let bytes = make_synthetic_hunk();
        let img = parse_amiga_hunk(&bytes).expect("parse synthetic hunk");
        assert_eq!(img.table_size, 3);
        assert_eq!(img.first_hunk, 0);
        assert_eq!(img.last_hunk, 2);
        assert_eq!(img.sections.len(), 3);

        let code = &img.sections[0];
        assert_eq!(code.kind, HunkSectionKind::Code);
        assert_eq!(code.mem_flags, 0x4000_0000);
        assert_eq!(code.file_header_off, 0x20);
        assert_eq!(code.payload_off, 0x28);
        assert_eq!(code.alloc_size, 8);
        assert_eq!(code.data.len(), 8);
        assert_eq!(
            code.relocs,
            vec![HunkReloc32 {
                target_hunk: 1,
                offsets: vec![2],
            }]
        );

        let data = &img.sections[1];
        assert_eq!(data.kind, HunkSectionKind::Data);
        assert_eq!(data.mem_flags, 0x8000_0000);
        assert_eq!(data.alloc_size, 16);
        assert_eq!(data.data, vec![0xde, 0xad, 0xbe, 0xef]);

        let bss = &img.sections[2];
        assert_eq!(bss.kind, HunkSectionKind::Bss);
        assert_eq!(bss.bss_size, 4);
        assert!(bss.data.is_empty());
    }

    #[test]
    fn truncated_and_invalid_hunks_error_cleanly() {
        assert!(matches!(
            parse_amiga_hunk(&[]),
            Err(AssetError::InvalidFormat(_))
        ));
        let good = make_synthetic_hunk();
        for len in [4, 20, 32, 42, good.len() - 1] {
            assert!(
                parse_amiga_hunk(&good[..len]).is_err(),
                "expected err for truncated len {len}"
            );
        }

        let mut bad_magic = good.clone();
        bad_magic[3] = 0xf4;
        assert!(matches!(
            parse_amiga_hunk(&bad_magic),
            Err(AssetError::InvalidFormat(_))
        ));

        let mut bad_reloc = Vec::new();
        for w in [0x3f3u32, 0, 1, 0, 0, 1, 0x3e9, 1, 0x4e75_4e75, 0x3ec, u32::MAX, 0] {
            push_u32(&mut bad_reloc, w);
        }
        assert!(matches!(
            parse_amiga_hunk(&bad_reloc),
            Err(AssetError::InvalidFormat(_))
        ));

        let mut bad_type = Vec::new();
        for w in [0x3f3u32, 0, 1, 0, 0, 1, 0x3ff, 0x3f2] {
            push_u32(&mut bad_type, w);
        }
        assert!(matches!(
            parse_amiga_hunk(&bad_type),
            Err(AssetError::UnsupportedLayout(_))
        ));

        // last_hunk >= table_size must be rejected even when num_hunks <= table_size.
        let mut oob_range = Vec::new();
        for w in [
            0x3f3u32, 0, 2, 1, 2, 1, 1, 0x3eb, 1, 0x3f2, 0x3eb, 1, 0x3f2,
        ] {
            push_u32(&mut oob_range, w);
        }
        assert!(matches!(
            parse_amiga_hunk(&oob_range),
            Err(AssetError::InvalidFormat(_))
        ));

        let mut max_range = Vec::new();
        for w in [0x3f3u32, 0, 1, u32::MAX, u32::MAX, 1, 0x3eb, 1, 0x3f2] {
            push_u32(&mut max_range, w);
        }
        assert!(matches!(
            parse_amiga_hunk(&max_range),
            Err(AssetError::InvalidFormat(_))
        ));
    }

    #[test]
    fn detect_populous_prg_layout_variants() {
        let mk = |sig: [u8; 2], len: usize| {
            let mut data = vec![0u8; len];
            data[..2].copy_from_slice(&sig);
            AmigaHunkImage {
                table_size: 1,
                first_hunk: 0,
                last_hunk: 0,
                sections: vec![HunkSection {
                    index: 0,
                    kind: HunkSectionKind::Code,
                    mem_flags: 0,
                    file_header_off: 0x20,
                    payload_off: 0x28,
                    alloc_size: len as u32,
                    bss_size: 0,
                    data,
                    relocs: Vec::new(),
                }],
            }
        };

        assert_eq!(
            detect_populous_prg_layout(&mk([0x4e, 0xf9], POPULOUS_PRG_UNPROTECTED_CODE_LEN)),
            Ok(PopulousPrgLayout::Unprotected {
                base_delta: 0,
                icons_off: 0x0fc76,
                font_off: 0x115e6,
            })
        );
        assert_eq!(
            detect_populous_prg_layout(&mk([0x60, 0x00], POPULOUS_PRG_WRAPPED_CODE_LEN)),
            Ok(PopulousPrgLayout::CopyLockWrapped {
                base_delta: 0x126c,
                icons_off: 0x10ee2,
                font_off: 0x12852,
            })
        );
        assert!(matches!(
            detect_populous_prg_layout(&mk([0x4e, 0x71], 0x100)),
            Err(AssetError::UnsupportedLayout(_))
        ));
    }

    #[test]
    fn local_adf_parses_intro_and_prg_hunks() {
        let path = crate::test_util::local_adf_path();
        if !path.exists() {
            return;
        }
        let adf_bytes = std::fs::read(&path).expect("read local ADF");
        let adf = crate::ofs::AdfImage::parse(&adf_bytes).expect("parse local ADF");

        let intro_raw = adf.read_file("populous").expect("populous present");
        let intro_hunk =
            crate::pp20::unpack_hunk_if_packed(&intro_raw).expect("unpack populous");
        let intro = parse_amiga_hunk(&intro_hunk).expect("parse populous.hunk");
        assert_eq!(intro.sections.len(), 3);
        assert_eq!(intro.sections[0].payload_off, 0x28);
        assert_eq!(intro.sections[0].data.len(), 27_944);
        assert_eq!(intro.sections[0].relocs.len(), 2);
        let reloc_total: usize = intro.sections[0].relocs.iter().map(|r| r.offsets.len()).sum();
        assert_eq!(reloc_total, 136);
        assert_eq!(intro.sections[1].payload_off, 0x6f94);
        assert_eq!(intro.sections[1].data.len(), 536);
        assert_eq!(intro.sections[1].alloc_size, 29_320);
        assert_eq!(intro.sections[2].kind, HunkSectionKind::Bss);
        assert_eq!(intro.sections[2].bss_size, 4);

        let prg_raw = adf.read_file("populous.prg").expect("populous.prg present");
        let prg_hunk =
            crate::pp20::unpack_hunk_if_packed(&prg_raw).expect("unpack populous.prg");
        let prg = parse_amiga_hunk(&prg_hunk).expect("parse populous.prg.hunk");
        assert_eq!(prg.sections.len(), 3);
        assert_eq!(prg.sections[0].payload_off, 0x28);
        assert_eq!(prg.sections[0].data.len(), 82_888);
        assert_eq!(prg.sections[1].payload_off, 0x143fc);
        assert_eq!(prg.sections[1].data.len(), 6_136);
        assert_eq!(prg.sections[1].alloc_size, 46_388);
        assert_eq!(prg.sections[2].kind, HunkSectionKind::Bss);
        assert_eq!(prg.sections[2].bss_size, 4);

        assert_eq!(
            detect_populous_prg_layout(&prg),
            Ok(PopulousPrgLayout::CopyLockWrapped {
                base_delta: 0x126c,
                icons_off: 0x10ee2,
                font_off: 0x12852,
            })
        );
    }
}
