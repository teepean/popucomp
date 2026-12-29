use std::collections::BTreeMap;

use crate::AssetError;

pub const ADF_BLOCK_SIZE: usize = 512;
pub const ADF_BLOCK_COUNT: usize = 1760;
pub const ADF_SIZE: usize = ADF_BLOCK_SIZE * ADF_BLOCK_COUNT;

const ROOT_BLOCK: u32 = 880;
const T_SHORT: u32 = 2;
const T_DATA: u32 = 8;
const T_LIST: u32 = 16;
const ST_ROOT: u32 = 1;
const ST_USERDIR: u32 = 2;
const ST_FILE: u32 = (-3i32) as u32;
const HT_SIZE: usize = 72;
const OFS_DATA_BYTES: usize = 488;
const FFS_DATA_BYTES: usize = 512;
const MAX_NAME_LEN: usize = 30;
const MAX_DIR_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesystemKind {
    Ofs,
    Ffs,
}

#[derive(Debug, Clone)]
pub struct AdfImage {
    filesystem: FilesystemKind,
    volume_name: String,
    files: BTreeMap<String, (String, Vec<u8>)>,
}

impl AdfImage {
    pub fn parse(bytes: &[u8]) -> Result<Self, AssetError> {
        if bytes.len() != ADF_SIZE {
            return Err(AssetError::InvalidFormat(format!(
                "expected {ADF_SIZE}-byte DD ADF image, got {} bytes",
                bytes.len()
            )));
        }
        if &bytes[0..3] != b"DOS" {
            return Err(AssetError::InvalidFormat("missing AmigaDOS boot magic".into()));
        }
        let filesystem = match bytes[3] {
            0 => FilesystemKind::Ofs,
            1 => FilesystemKind::Ffs,
            other => {
                return Err(AssetError::InvalidFormat(format!(
                    "unsupported AmigaDOS filesystem flags byte 0x{other:02x}"
                )));
            }
        };

        let mut visited = [false; ADF_BLOCK_COUNT];
        visited[ROOT_BLOCK as usize] = true;
        let root = block_slice(bytes, ROOT_BLOCK)?;
        if read_u32_be(root, 0x000)? != T_SHORT || read_u32_be(root, 0x1fc)? != ST_ROOT {
            return Err(AssetError::InvalidFormat("invalid ADF root block type".into()));
        }
        let ht_size = read_u32_be(root, 0x00c)? as usize;
        if ht_size != HT_SIZE {
            return Err(AssetError::InvalidFormat(format!(
                "unexpected ADF hash table size {ht_size} (expected {HT_SIZE})"
            )));
        }
        let volume_name = read_bcpl_name(root, 0x1b0)?;

        let mut files = BTreeMap::new();
        walk_dir(bytes, filesystem, root, "", 0, &mut visited, &mut files)?;

        Ok(Self {
            filesystem,
            volume_name,
            files,
        })
    }

    pub fn filesystem(&self) -> FilesystemKind {
        self.filesystem
    }

    pub fn volume_name(&self) -> &str {
        &self.volume_name
    }

    pub fn list_files(&self) -> Vec<String> {
        self.files.values().map(|(name, _)| name.clone()).collect()
    }

    pub fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        let key = normalize_key(path);
        self.files.get(&key).map(|(_, data)| data.clone())
    }
}

fn normalize_key(path: &str) -> String {
    path.trim_start_matches('/').to_ascii_lowercase()
}

fn block_slice(bytes: &[u8], blk: u32) -> Result<&[u8], AssetError> {
    let idx = blk as usize;
    if !(2..ADF_BLOCK_COUNT).contains(&idx) {
        return Err(AssetError::InvalidFormat(format!(
            "ADF block index {blk} out of bounds"
        )));
    }
    let start = idx * ADF_BLOCK_SIZE;
    bytes
        .get(start..start + ADF_BLOCK_SIZE)
        .ok_or_else(|| AssetError::InvalidFormat(format!("ADF block {blk} truncated")))
}

fn read_u32_be(block: &[u8], off: usize) -> Result<u32, AssetError> {
    let raw = block
        .get(off..off + 4)
        .ok_or_else(|| AssetError::InvalidFormat("ADF block field out of bounds".into()))?;
    Ok(u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn read_bcpl_name(block: &[u8], off: usize) -> Result<String, AssetError> {
    let len = *block
        .get(off)
        .ok_or_else(|| AssetError::InvalidFormat("ADF name length out of bounds".into()))?
        as usize;
    if len == 0 || len > MAX_NAME_LEN {
        return Err(AssetError::InvalidFormat(format!(
            "invalid ADF entry name length {len}"
        )));
    }
    let raw = block
        .get(off + 1..off + 1 + len)
        .ok_or_else(|| AssetError::InvalidFormat("ADF entry name truncated".into()))?;
    Ok(raw.iter().map(|&b| b as char).collect())
}

fn mark_visited(visited: &mut [bool; ADF_BLOCK_COUNT], blk: u32) -> Result<(), AssetError> {
    let idx = blk as usize;
    if !(2..ADF_BLOCK_COUNT).contains(&idx) {
        return Err(AssetError::InvalidFormat(format!(
            "ADF block index {blk} out of bounds"
        )));
    }
    if visited[idx] {
        return Err(AssetError::InvalidFormat(format!(
            "cycle or duplicate reference at ADF block {blk}"
        )));
    }
    visited[idx] = true;
    Ok(())
}

fn walk_dir(
    bytes: &[u8],
    fs: FilesystemKind,
    dir_block: &[u8],
    prefix: &str,
    depth: usize,
    visited: &mut [bool; ADF_BLOCK_COUNT],
    files: &mut BTreeMap<String, (String, Vec<u8>)>,
) -> Result<(), AssetError> {
    if depth > MAX_DIR_DEPTH {
        return Err(AssetError::InvalidFormat("ADF directory depth exceeded".into()));
    }
    for slot in 0..HT_SIZE {
        let mut entry_blk = read_u32_be(dir_block, 0x18 + slot * 4)?;
        while entry_blk != 0 {
            mark_visited(visited, entry_blk)?;
            let entry = block_slice(bytes, entry_blk)?;
            if read_u32_be(entry, 0x000)? != T_SHORT {
                return Err(AssetError::InvalidFormat(format!(
                    "ADF entry block {entry_blk} is not T_SHORT"
                )));
            }
            let name = read_bcpl_name(entry, 0x1b0)?;
            if name.contains('/') {
                return Err(AssetError::InvalidFormat(format!(
                    "ADF entry name contains '/': {name}"
                )));
            }
            let full_path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let next_chain = read_u32_be(entry, 0x1f0)?;
            match read_u32_be(entry, 0x1fc)? {
                ST_USERDIR => {
                    walk_dir(bytes, fs, entry, &full_path, depth + 1, visited, files)?;
                }
                ST_FILE => {
                    let data = read_file_blocks(bytes, fs, entry_blk, entry, visited)?;
                    let key = normalize_key(&full_path);
                    files.insert(key, (full_path, data));
                }
                other => {
                    return Err(AssetError::UnsupportedLayout(format!(
                        "unsupported ADF secondary block type 0x{other:08x} at block {entry_blk}"
                    )));
                }
            }
            entry_blk = next_chain;
        }
    }
    Ok(())
}

fn read_file_blocks(
    bytes: &[u8],
    fs: FilesystemKind,
    hdr_blk: u32,
    hdr_bytes: &[u8],
    visited: &mut [bool; ADF_BLOCK_COUNT],
) -> Result<Vec<u8>, AssetError> {
    let byte_size = read_u32_be(hdr_bytes, 0x144)? as usize;
    if byte_size > ADF_SIZE {
        return Err(AssetError::InvalidFormat(format!(
            "ADF file at block {hdr_blk} declares invalid size {byte_size}"
        )));
    }
    let mut out = Vec::with_capacity(byte_size);
    let mut cur = hdr_bytes;
    let mut expected_type = T_SHORT;

    loop {
        let cur_type = read_u32_be(cur, 0x000)?;
        let sec_type = read_u32_be(cur, 0x1fc)?;
        if cur_type != expected_type || sec_type != ST_FILE {
            return Err(AssetError::InvalidFormat(format!(
                "invalid ADF file header/extension block (type={cur_type}, sec_type=0x{sec_type:08x})"
            )));
        }
        let high_seq = read_u32_be(cur, 0x008)? as usize;
        if high_seq > HT_SIZE {
            return Err(AssetError::InvalidFormat(format!(
                "ADF file block high_seq {high_seq} exceeds {HT_SIZE}"
            )));
        }

        for i in 0..high_seq {
            let dblk = read_u32_be(cur, 0x134 - i * 4)?;
            mark_visited(visited, dblk)?;
            let dbytes = block_slice(bytes, dblk)?;
            match fs {
                FilesystemKind::Ofs => {
                    if read_u32_be(dbytes, 0x000)? != T_DATA {
                        return Err(AssetError::InvalidFormat(format!(
                            "OFS data block {dblk} is not T_DATA"
                        )));
                    }
                    if read_u32_be(dbytes, 0x004)? != hdr_blk {
                        return Err(AssetError::InvalidFormat(format!(
                            "OFS data block {dblk} header_key mismatch"
                        )));
                    }
                    let data_size = read_u32_be(dbytes, 0x00c)? as usize;
                    if data_size > OFS_DATA_BYTES {
                        return Err(AssetError::InvalidFormat(format!(
                            "OFS data block {dblk} data_size {data_size} exceeds {OFS_DATA_BYTES}"
                        )));
                    }
                    if out.len().saturating_add(data_size) > byte_size {
                        return Err(AssetError::InvalidFormat(format!(
                            "OFS file at block {hdr_blk} exceeds declared byte_size {byte_size}"
                        )));
                    }
                    out.extend_from_slice(&dbytes[0x18..0x18 + data_size]);
                }
                FilesystemKind::Ffs => {
                    let rem = byte_size.saturating_sub(out.len());
                    let take = rem.min(FFS_DATA_BYTES);
                    out.extend_from_slice(&dbytes[..take]);
                }
            }
        }

        let ext_blk = read_u32_be(cur, 0x1f8)?;
        if ext_blk == 0 {
            break;
        }
        mark_visited(visited, ext_blk)?;
        cur = block_slice(bytes, ext_blk)?;
        expected_type = T_LIST;
    }

    if out.len() != byte_size {
        return Err(AssetError::InvalidFormat(format!(
            "ADF file at block {hdr_blk} truncated: got {} of {byte_size} bytes",
            out.len()
        )));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_u32_be(buf: &mut [u8], blk: u32, off: usize, val: u32) {
        let base = blk as usize * ADF_BLOCK_SIZE + off;
        buf[base..base + 4].copy_from_slice(&val.to_be_bytes());
    }

    fn write_bcpl_name(buf: &mut [u8], blk: u32, name: &str) {
        let base = blk as usize * ADF_BLOCK_SIZE + 0x1b0;
        let raw = name.as_bytes();
        buf[base] = raw.len() as u8;
        buf[base + 1..base + 1 + raw.len()].copy_from_slice(raw);
    }

    fn write_amiga_chksum(buf: &mut [u8], blk: u32) {
        let base = blk as usize * ADF_BLOCK_SIZE;
        buf[base + 0x14..base + 0x18].copy_from_slice(&0u32.to_be_bytes());
        let mut sum = 0u32;
        for off in (0..ADF_BLOCK_SIZE).step_by(4) {
            let w = u32::from_be_bytes([
                buf[base + off],
                buf[base + off + 1],
                buf[base + off + 2],
                buf[base + off + 3],
            ]);
            sum = sum.wrapping_add(w);
        }
        let chksum = 0u32.wrapping_sub(sum);
        buf[base + 0x14..base + 0x18].copy_from_slice(&chksum.to_be_bytes());
    }

    fn hash_name(name: &str) -> usize {
        let mut h = name.len() as u32;
        for b in name.bytes() {
            let upper = b.to_ascii_uppercase() as u32;
            h = h.wrapping_mul(13).wrapping_add(upper) & 0x7ff;
        }
        (h % (HT_SIZE as u32)) as usize
    }

    fn make_synthetic_adf(fs: FilesystemKind, nested_payload: &[u8], large_payload: &[u8]) -> Vec<u8> {
        let mut img = vec![0u8; ADF_SIZE];
        img[0..3].copy_from_slice(b"DOS");
        img[3] = match fs {
            FilesystemKind::Ofs => 0,
            FilesystemKind::Ffs => 1,
        };

        // Root block
        write_u32_be(&mut img, ROOT_BLOCK, 0x000, T_SHORT);
        write_u32_be(&mut img, ROOT_BLOCK, 0x00c, HT_SIZE as u32);
        write_u32_be(&mut img, ROOT_BLOCK, 0x138, 0xffff_ffff);
        write_bcpl_name(&mut img, ROOT_BLOCK, "SynthVol");
        write_u32_be(&mut img, ROOT_BLOCK, 0x1fc, ST_ROOT);

        // Directory "s" at block 881
        let dir_s = 881u32;
        write_u32_be(&mut img, dir_s, 0x000, T_SHORT);
        write_u32_be(&mut img, dir_s, 0x004, dir_s);
        write_bcpl_name(&mut img, dir_s, "s");
        write_u32_be(&mut img, dir_s, 0x1f4, ROOT_BLOCK);
        write_u32_be(&mut img, dir_s, 0x1fc, ST_USERDIR);

        let root_slot = hash_name("s");
        write_u32_be(&mut img, ROOT_BLOCK, 0x18 + root_slot * 4, dir_s);

        let mut next_blk = 882u32;
        let mut add_file = |parent: u32, name: &str, payload: &[u8]| -> u32 {
            let hdr_blk = next_blk;
            next_blk += 1;

            let data_cap = match fs {
                FilesystemKind::Ofs => OFS_DATA_BYTES,
                FilesystemKind::Ffs => FFS_DATA_BYTES,
            };
            let chunks: Vec<&[u8]> = if payload.is_empty() {
                Vec::new()
            } else {
                payload.chunks(data_cap).collect()
            };

            let mut data_blks = Vec::with_capacity(chunks.len());
            for (idx, chunk) in chunks.iter().enumerate() {
                let dblk = next_blk;
                next_blk += 1;
                data_blks.push(dblk);

                let base = dblk as usize * ADF_BLOCK_SIZE;
                match fs {
                    FilesystemKind::Ofs => {
                        write_u32_be(&mut img, dblk, 0x000, T_DATA);
                        write_u32_be(&mut img, dblk, 0x004, hdr_blk);
                        write_u32_be(&mut img, dblk, 0x008, (idx + 1) as u32);
                        write_u32_be(&mut img, dblk, 0x00c, chunk.len() as u32);
                        let next_d = if idx + 1 < chunks.len() { next_blk } else { 0 };
                        write_u32_be(&mut img, dblk, 0x010, next_d);
                        img[base + 0x18..base + 0x18 + chunk.len()].copy_from_slice(chunk);
                        write_amiga_chksum(&mut img, dblk);
                    }
                    FilesystemKind::Ffs => {
                        img[base..base + chunk.len()].copy_from_slice(chunk);
                    }
                }
            }

            // Build file header block
            write_u32_be(&mut img, hdr_blk, 0x000, T_SHORT);
            write_u32_be(&mut img, hdr_blk, 0x004, hdr_blk);
            let first_chunk_len = data_blks.len().min(HT_SIZE);
            write_u32_be(&mut img, hdr_blk, 0x008, first_chunk_len as u32);
            if let Some(&first) = data_blks.first() {
                write_u32_be(&mut img, hdr_blk, 0x010, first);
            }
            for (i, &dblk) in data_blks.iter().take(HT_SIZE).enumerate() {
                write_u32_be(&mut img, hdr_blk, 0x134 - i * 4, dblk);
            }
            write_u32_be(&mut img, hdr_blk, 0x144, payload.len() as u32);
            write_bcpl_name(&mut img, hdr_blk, name);
            write_u32_be(&mut img, hdr_blk, 0x1f4, parent);
            write_u32_be(&mut img, hdr_blk, 0x1fc, ST_FILE);

            // Extension blocks if > 72 data blocks
            let mut prev_owner = hdr_blk;
            let mut remaining = &data_blks[first_chunk_len..];
            while !remaining.is_empty() {
                let ext_blk = next_blk;
                next_blk += 1;
                write_u32_be(&mut img, prev_owner, 0x1f8, ext_blk);
                write_amiga_chksum(&mut img, prev_owner);

                let take = remaining.len().min(HT_SIZE);
                write_u32_be(&mut img, ext_blk, 0x000, T_LIST);
                write_u32_be(&mut img, ext_blk, 0x004, ext_blk);
                write_u32_be(&mut img, ext_blk, 0x008, take as u32);
                for (i, &dblk) in remaining.iter().take(take).enumerate() {
                    write_u32_be(&mut img, ext_blk, 0x134 - i * 4, dblk);
                }
                write_u32_be(&mut img, ext_blk, 0x1f4, hdr_blk);
                write_u32_be(&mut img, ext_blk, 0x1fc, ST_FILE);
                prev_owner = ext_blk;
                remaining = &remaining[take..];
            }
            write_amiga_chksum(&mut img, prev_owner);
            hdr_blk
        };

        let nested_hdr = add_file(dir_s, "test.txt", nested_payload);
        // Second file in root with >72 data blocks to exercise T_LIST extension blocks.
        let large_hdr = add_file(ROOT_BLOCK, "big.bin", large_payload);
        // Empty file in s/
        let empty_hdr = add_file(dir_s, "empty", b"");

        let dir_slot = hash_name("test.txt");
        write_u32_be(&mut img, dir_s, 0x18 + dir_slot * 4, nested_hdr);

        let large_slot = hash_name("big.bin");
        let existing = {
            let base = ROOT_BLOCK as usize * ADF_BLOCK_SIZE + 0x18 + large_slot * 4;
            u32::from_be_bytes([img[base], img[base + 1], img[base + 2], img[base + 3]])
        };
        if existing != 0 {
            write_u32_be(&mut img, large_hdr, 0x1f0, existing);
            write_amiga_chksum(&mut img, large_hdr);
        }
        write_u32_be(&mut img, ROOT_BLOCK, 0x18 + large_slot * 4, large_hdr);

        let empty_slot = hash_name("empty");
        let prev = {
            let base = dir_s as usize * ADF_BLOCK_SIZE + 0x18 + empty_slot * 4;
            u32::from_be_bytes([img[base], img[base + 1], img[base + 2], img[base + 3]])
        };
        if prev != 0 {
            write_u32_be(&mut img, empty_hdr, 0x1f0, prev);
            write_amiga_chksum(&mut img, empty_hdr);
        }
        write_u32_be(&mut img, dir_s, 0x18 + empty_slot * 4, empty_hdr);

        write_amiga_chksum(&mut img, dir_s);
        write_amiga_chksum(&mut img, ROOT_BLOCK);
        img
    }

    #[test]
    fn ofs_synthetic_round_trip() {
        let nested = b"Hello Amiga OFS!\n";
        let large: Vec<u8> = (0..40_000).map(|i| (i * 37 + 11) as u8).collect();
        let bytes = make_synthetic_adf(FilesystemKind::Ofs, nested, &large);
        let adf = AdfImage::parse(&bytes).expect("parse synthetic OFS");

        assert_eq!(adf.filesystem(), FilesystemKind::Ofs);
        assert_eq!(adf.volume_name(), "SynthVol");
        assert_eq!(adf.list_files(), vec!["big.bin", "s/empty", "s/test.txt"]);
        assert_eq!(adf.read_file("s/test.txt").as_deref(), Some(nested.as_slice()));
        assert_eq!(adf.read_file("S/TEST.TXT").as_deref(), Some(nested.as_slice()));
        assert_eq!(adf.read_file("/s/Test.Txt").as_deref(), Some(nested.as_slice()));
        assert_eq!(adf.read_file("big.bin").as_deref(), Some(large.as_slice()));
        assert_eq!(adf.read_file("s/empty").as_deref(), Some(&[][..]));
        assert_eq!(adf.read_file("missing"), None);
    }

    #[test]
    fn ffs_synthetic_round_trip() {
        let nested = b"Hello Amiga FFS!\n";
        let large: Vec<u8> = (0..40_000).map(|i| (i * 53 + 7) as u8).collect();
        let bytes = make_synthetic_adf(FilesystemKind::Ffs, nested, &large);
        let adf = AdfImage::parse(&bytes).expect("parse synthetic FFS");

        assert_eq!(adf.filesystem(), FilesystemKind::Ffs);
        assert_eq!(adf.volume_name(), "SynthVol");
        assert_eq!(adf.list_files(), vec!["big.bin", "s/empty", "s/test.txt"]);
        assert_eq!(adf.read_file("s/test.txt").as_deref(), Some(nested.as_slice()));
        assert_eq!(adf.read_file("BIG.BIN").as_deref(), Some(large.as_slice()));
    }

    #[test]
    fn truncated_wrong_magic_and_cyclic_adfs_error_cleanly() {
        assert!(matches!(AdfImage::parse(&[]), Err(AssetError::InvalidFormat(_))));
        assert!(matches!(
            AdfImage::parse(&vec![0u8; 512]),
            Err(AssetError::InvalidFormat(_))
        ));
        assert!(matches!(
            AdfImage::parse(&vec![0u8; ADF_SIZE - 1]),
            Err(AssetError::InvalidFormat(_))
        ));
        assert!(matches!(
            AdfImage::parse(&vec![0u8; ADF_SIZE + 1]),
            Err(AssetError::InvalidFormat(_))
        ));

        let mut bad_magic = make_synthetic_adf(FilesystemKind::Ofs, b"ok", b"");
        bad_magic[3] = 2;
        assert!(matches!(
            AdfImage::parse(&bad_magic),
            Err(AssetError::InvalidFormat(_))
        ));

        let mut bad_root = make_synthetic_adf(FilesystemKind::Ofs, b"ok", b"");
        write_u32_be(&mut bad_root, ROOT_BLOCK, 0x1fc, 99);
        assert!(matches!(
            AdfImage::parse(&bad_root),
            Err(AssetError::InvalidFormat(_))
        ));

        // Hash chain cycle on directory "s" pointing back to itself.
        let mut cycle_hash = make_synthetic_adf(FilesystemKind::Ofs, b"ok", b"");
        write_u32_be(&mut cycle_hash, 881, 0x1f0, 881);
        assert!(matches!(
            AdfImage::parse(&cycle_hash),
            Err(AssetError::InvalidFormat(_))
        ));

        // Out-of-bounds block pointer in root hash table.
        let mut oob_ptr = make_synthetic_adf(FilesystemKind::Ofs, b"ok", b"");
        write_u32_be(&mut oob_ptr, ROOT_BLOCK, 0x18, 9999);
        assert!(matches!(
            AdfImage::parse(&oob_ptr),
            Err(AssetError::InvalidFormat(_))
        ));

        // Cyclic extension block on large file.
        let large: Vec<u8> = vec![0xaa; 40_000];
        let mut cycle_ext = make_synthetic_adf(FilesystemKind::Ffs, b"ok", &large);
        let big_hdr = {
            let slot = hash_name("big.bin");
            let base = ROOT_BLOCK as usize * ADF_BLOCK_SIZE + 0x18 + slot * 4;
            u32::from_be_bytes([
                cycle_ext[base],
                cycle_ext[base + 1],
                cycle_ext[base + 2],
                cycle_ext[base + 3],
            ])
        };
        let ext_blk = {
            let base = big_hdr as usize * ADF_BLOCK_SIZE + 0x1f8;
            u32::from_be_bytes([
                cycle_ext[base],
                cycle_ext[base + 1],
                cycle_ext[base + 2],
                cycle_ext[base + 3],
            ])
        };
        write_u32_be(&mut cycle_ext, ext_blk, 0x1f8, ext_blk);
        assert!(matches!(
            AdfImage::parse(&cycle_ext),
            Err(AssetError::InvalidFormat(_))
        ));
    }

    #[test]
    fn local_adf_reads_all_34_files() {
        let path = crate::test_util::local_adf_path();
        if !path.exists() {
            return;
        }
        let bytes = std::fs::read(&path).expect("read local ADF");
        let adf = AdfImage::parse(&bytes).expect("parse local ADF");
        assert_eq!(adf.filesystem(), FilesystemKind::Ofs);
        assert_eq!(adf.volume_name(), "Populous");
        let files = adf.list_files();
        assert_eq!(files.len(), 34, "files: {files:?}");
        for f in &files {
            assert!(adf.read_file(f).is_some(), "failed reading {f}");
        }
        assert!(adf.read_file("POPULOUS").is_some());
        assert!(adf.read_file("populous.prg").is_some());
    }
}
