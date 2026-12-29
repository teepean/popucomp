use crate::AssetError;

pub const PP20_STUB_LEN: usize = 524;

const HUNK_HEADER: u32 = 0x0000_03f3;
const HUNK_CODE: u32 = 0x0000_03e9;
const HUNK_DATA: u32 = 0x0000_03ea;
const STUB_OFF: usize = 0x024;
const STUB_PACKED_LEN_OFF: usize = 0x158;
const STUB_EFF_OFF: usize = 0x204;
const HUNK1_HDR_OFF: usize = STUB_OFF + PP20_STUB_LEN; // 0x230
const STREAM_OFF: usize = HUNK1_HDR_OFF + 8; // 0x238
const PP20_DEFAULT_EFF: [u8; 4] = [9, 10, 12, 13];
const MAX_PP20_UNPACKED_SIZE: usize = 16 * 1024 * 1024;

fn read_u32_be(bytes: &[u8], off: usize) -> Option<u32> {
    let raw = bytes.get(off..off + 4)?;
    Some(u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

pub fn unpack_hunk_if_packed(bytes: &[u8]) -> Result<Vec<u8>, AssetError> {
    if bytes.starts_with(b"PP20") {
        if bytes.len() < 16 {
            return Err(AssetError::InvalidFormat("truncated raw PP20 data".into()));
        }
        let eff = [bytes[4], bytes[5], bytes[6], bytes[7]];
        return decrunch_pp20_stream(&bytes[8..], eff);
    }

    let Some(magic) = read_u32_be(bytes, 0) else {
        return Err(AssetError::InvalidFormat(
            "input too short for Amiga Hunk or PP20".into(),
        ));
    };
    if magic != HUNK_HEADER {
        return Err(AssetError::InvalidFormat(format!(
            "unrecognized executable magic 0x{magic:08x}"
        )));
    }

    if let Some(stream) = detect_pp20_stub_stream(bytes)? {
        return decrunch_pp20_stream(stream, PP20_DEFAULT_EFF);
    }

    Ok(bytes.to_vec())
}

fn detect_pp20_stub_stream(bytes: &[u8]) -> Result<Option<&[u8]>, AssetError> {
    if bytes.len() < STREAM_OFF {
        return Ok(None);
    }
    let Some(lib_zero) = read_u32_be(bytes, 0x004) else {
        return Ok(None);
    };
    let table_size = read_u32_be(bytes, 0x008).unwrap_or(0);
    let first_hunk = read_u32_be(bytes, 0x00c).unwrap_or(u32::MAX);
    let last_hunk = read_u32_be(bytes, 0x010).unwrap_or(0);
    let hunk0_type = read_u32_be(bytes, 0x01c).unwrap_or(0);
    let hunk0_longs = read_u32_be(bytes, 0x020).unwrap_or(0);
    let hunk1_type = read_u32_be(bytes, HUNK1_HDR_OFF).unwrap_or(0);
    let hunk1_longs = read_u32_be(bytes, HUNK1_HDR_OFF + 4).unwrap_or(0);
    let stub = &bytes[STUB_OFF..STUB_OFF + PP20_STUB_LEN];

    if lib_zero != 0
        || table_size != 2
        || first_hunk != 0
        || last_hunk != 1
        || hunk0_type != HUNK_CODE
        || hunk0_longs.saturating_mul(4) != PP20_STUB_LEN as u32
        || hunk1_type != HUNK_DATA
        || stub[STUB_EFF_OFF..STUB_EFF_OFF + 4] != PP20_DEFAULT_EFF
    {
        return Ok(None);
    }

    let packed_len = read_u32_be(stub, STUB_PACKED_LEN_OFF)
        .ok_or_else(|| AssetError::InvalidFormat("missing PP20 stub packed_len".into()))?
        as usize;
    let hunk1_len = (hunk1_longs as usize)
        .checked_mul(4)
        .ok_or_else(|| AssetError::InvalidFormat("PP20 hunk1 size overflow".into()))?;
    if packed_len != hunk1_len {
        return Ok(None);
    }
    let end = STREAM_OFF
        .checked_add(packed_len)
        .ok_or_else(|| AssetError::InvalidFormat("PP20 stream end overflow".into()))?;
    let stream = bytes
        .get(STREAM_OFF..end)
        .ok_or_else(|| AssetError::InvalidFormat("truncated PP20 hunk stream".into()))?;
    Ok(Some(stream))
}

struct BitReader<'a> {
    stream: &'a [u8],
    pos: usize,
    bitbuf: u32,
    bits_left: u32,
}

impl<'a> BitReader<'a> {
    fn new(stream: &'a [u8], skip_bits: u32) -> Result<Self, AssetError> {
        if stream.len() < 8 {
            return Err(AssetError::InvalidFormat("truncated PP20 bitstream".into()));
        }
        let pos = stream.len() - 8;
        let raw = read_u32_be(stream, pos)
            .ok_or_else(|| AssetError::InvalidFormat("truncated PP20 bitstream".into()))?;
        Ok(Self {
            stream,
            pos,
            bitbuf: raw >> skip_bits,
            bits_left: 32 - skip_bits,
        })
    }

    fn get_bits(&mut self, n: u8) -> Result<u32, AssetError> {
        let mut res = 0u32;
        for _ in 0..n {
            if self.bits_left == 0 {
                if self.pos < 4 {
                    return Err(AssetError::InvalidFormat("truncated PP20 bitstream".into()));
                }
                self.pos -= 4;
                self.bitbuf = read_u32_be(self.stream, self.pos)
                    .ok_or_else(|| AssetError::InvalidFormat("truncated PP20 bitstream".into()))?;
                self.bits_left = 32;
            }
            res = (res << 1) | (self.bitbuf & 1);
            self.bitbuf >>= 1;
            self.bits_left -= 1;
        }
        Ok(res)
    }
}

pub fn decrunch_pp20_stream(stream: &[u8], eff: [u8; 4]) -> Result<Vec<u8>, AssetError> {
    if !eff.iter().all(|&b| (9..=13).contains(&b)) {
        return Err(AssetError::InvalidFormat(format!(
            "invalid PP20 efficiency table: {eff:?}"
        )));
    }
    if stream.len() < 8 {
        return Err(AssetError::InvalidFormat("truncated PP20 bitstream".into()));
    }
    let trail = read_u32_be(stream, stream.len() - 4)
        .ok_or_else(|| AssetError::InvalidFormat("truncated PP20 trailer".into()))?;
    let skip_bits = trail & 0xff;
    if skip_bits >= 32 {
        return Err(AssetError::InvalidFormat(format!(
            "invalid PP20 skip_bits {skip_bits}"
        )));
    }
    let unpacked_len = (trail >> 8) as usize;
    if unpacked_len > MAX_PP20_UNPACKED_SIZE {
        return Err(AssetError::InvalidFormat(format!(
            "PP20 unpacked length {unpacked_len} exceeds safety limit"
        )));
    }
    if unpacked_len == 0 {
        return Ok(Vec::new());
    }

    let mut br = BitReader::new(stream, skip_bits)?;
    let mut out = vec![0u8; unpacked_len];
    let mut out_pos = unpacked_len;

    while out_pos > 0 {
        if br.get_bits(1)? == 0 {
            let mut count: usize = 1;
            loop {
                let x = br.get_bits(2)? as usize;
                count = count
                    .checked_add(x)
                    .ok_or_else(|| AssetError::InvalidFormat("PP20 literal count overflow".into()))?;
                if count > out_pos {
                    return Err(AssetError::InvalidFormat(
                        "PP20 literal run exceeds output size".into(),
                    ));
                }
                if x != 3 {
                    break;
                }
            }
            for _ in 0..count {
                let byte = br.get_bits(8)? as u8;
                out_pos -= 1;
                out[out_pos] = byte;
            }
            if out_pos == 0 {
                break;
            }
        }

        let idx = br.get_bits(2)? as usize;
        let n_bits = eff[idx];
        let mut length = idx + 2;
        let offset = if idx == 3 {
            let off_bits = if br.get_bits(1)? == 0 { 7 } else { n_bits };
            let off = br.get_bits(off_bits)? as usize + 1;
            loop {
                let x = br.get_bits(3)? as usize;
                length = length
                    .checked_add(x)
                    .ok_or_else(|| AssetError::InvalidFormat("PP20 match length overflow".into()))?;
                if length > out_pos {
                    return Err(AssetError::InvalidFormat(
                        "PP20 match length exceeds remaining output".into(),
                    ));
                }
                if x != 7 {
                    break;
                }
            }
            off
        } else {
            if length > out_pos {
                return Err(AssetError::InvalidFormat(
                    "PP20 match length exceeds remaining output".into(),
                ));
            }
            br.get_bits(n_bits)? as usize + 1
        };

        for _ in 0..length {
            out_pos -= 1;
            let src = out_pos
                .checked_add(offset)
                .ok_or_else(|| AssetError::InvalidFormat("PP20 match offset overflow".into()))?;
            let val = *out
                .get(src)
                .ok_or_else(|| AssetError::InvalidFormat("PP20 match offset out of bounds".into()))?;
            out[out_pos] = val;
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reverse-ordered PP20 bitstream encoder for synthetic unit tests.
    /// Records operations forward (from output end to output start), then packs
    /// them into the exact LSB-first-read / MSB-first-accumulated 32-bit BE word stream.
    struct Pp20BitWriter {
        bits: Vec<u8>,
    }

    impl Pp20BitWriter {
        fn new() -> Self {
            Self { bits: Vec::new() }
        }

        fn push_bits(&mut self, val: u32, n: u8) {
            for shift in (0..n).rev() {
                self.bits.push(((val >> shift) & 1) as u8);
            }
        }

        fn emit_literal_run(&mut self, bytes_rev: &[u8]) {
            assert!(!bytes_rev.is_empty());
            self.push_bits(0, 1);
            let mut rem = bytes_rev.len() - 1;
            while rem >= 3 {
                self.push_bits(3, 2);
                rem -= 3;
            }
            self.push_bits(rem as u32, 2);
            for &b in bytes_rev {
                self.push_bits(b as u32, 8);
            }
        }

        fn emit_match(&mut self, eff: [u8; 4], offset: usize, length: usize) {
            assert!(length >= 2 && offset >= 1);
            if length <= 4 && offset <= (1 << eff[length - 2]) {
                let idx = (length - 2) as u32;
                self.push_bits(idx, 2);
                self.push_bits((offset - 1) as u32, eff[idx as usize]);
            } else {
                self.push_bits(3, 2);
                if offset <= 128 {
                    self.push_bits(0, 1);
                    self.push_bits((offset - 1) as u32, 7);
                } else {
                    self.push_bits(1, 1);
                    self.push_bits((offset - 1) as u32, eff[3]);
                }
                let mut rem = length - 5;
                while rem >= 7 {
                    self.push_bits(7, 3);
                    rem -= 7;
                }
                self.push_bits(rem as u32, 3);
            }
        }

        fn finish(self, unpacked_len: usize) -> Vec<u8> {
            // Decoder reads `32 - skip_bits` LSBs from words[0] (the word right before
            // the trailer) after `>> skip_bits`, then full 32-bit words moving backward.
            let num_words = self.bits.len().div_ceil(32).max(1);
            let skip_bits = num_words * 32 - self.bits.len();

            let mut words = vec![0u32; num_words];
            for (i, &bit) in self.bits.iter().enumerate() {
                if bit != 0 {
                    let abs_bit = i + skip_bits;
                    let word_idx = abs_bit / 32;
                    let bit_in_word = abs_bit % 32;
                    words[word_idx] |= 1u32 << bit_in_word;
                }
            }

            let mut stream = Vec::with_capacity((num_words + 1) * 4);
            for w in words.iter().rev() {
                stream.extend_from_slice(&w.to_be_bytes());
            }
            let trail = ((unpacked_len as u32) << 8) | (skip_bits as u32);
            stream.extend_from_slice(&trail.to_be_bytes());
            stream
        }
    }

    fn wrap_raw_pp20(eff: [u8; 4], stream: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + stream.len());
        out.extend_from_slice(b"PP20");
        out.extend_from_slice(&eff);
        out.extend_from_slice(stream);
        out
    }

    fn wrap_stub_pp20(eff: [u8; 4], stream: &[u8]) -> Vec<u8> {
        let packed_len = stream.len() as u32;
        assert_eq!(packed_len % 4, 0);
        let mut out = Vec::new();
        for w in [0x3f3u32, 0, 2, 0, 1, 0x83, packed_len / 4] {
            out.extend_from_slice(&w.to_be_bytes());
        }
        out.extend_from_slice(&0x3e9u32.to_be_bytes());
        out.extend_from_slice(&0x83u32.to_be_bytes());
        let mut stub = vec![0u8; PP20_STUB_LEN];
        stub[0x158..0x15c].copy_from_slice(&packed_len.to_be_bytes());
        stub[0x204..0x208].copy_from_slice(&eff);
        out.extend_from_slice(&stub);
        out.extend_from_slice(&0x3eau32.to_be_bytes());
        out.extend_from_slice(&(packed_len / 4).to_be_bytes());
        out.extend_from_slice(stream);
        out
    }

    #[test]
    fn raw_pp20_literal_match_and_overlapping_rle() {
        let eff = [9, 10, 12, 13];
        let expected = b"ZABCDEABCDEAAAAAA";
        let mut bw = Pp20BitWriter::new();
        bw.emit_literal_run(b"A");
        bw.emit_match(eff, 1, 5);
        bw.emit_literal_run(b"EDCBA");
        bw.emit_match(eff, 5, 5);
        bw.emit_literal_run(b"Z");
        let raw = wrap_raw_pp20(eff, &bw.finish(expected.len()));
        assert_eq!(unpack_hunk_if_packed(&raw).unwrap(), expected);

        let mut expected2 = vec![b'Q'; 300];
        expected2[0] = b'H';
        expected2[1] = b'I';
        expected2[298] = b'H';
        expected2[299] = b'I';
        let mut bw2 = Pp20BitWriter::new();
        bw2.emit_literal_run(b"IHQ");
        bw2.emit_match(eff, 1, 295);
        bw2.push_bits(1, 1);
        bw2.emit_match(eff, 298, 2);
        let stub_wrapped = wrap_stub_pp20(eff, &bw2.finish(expected2.len()));
        assert_eq!(unpack_hunk_if_packed(&stub_wrapped).unwrap(), expected2);

        // Exercise idx=3 with 13-bit offset (> 128) and extended length.
        let mut expected3 = vec![b'X'; 220];
        expected3[210..216].copy_from_slice(b"ABCDEF");
        expected3[0..6].copy_from_slice(b"ABCDEF");
        let mut bw3 = Pp20BitWriter::new();
        bw3.emit_literal_run(b"XXXXFEDCBAX"); // out[209..220] = "XABCDEFXXXX"
        bw3.emit_match(eff, 1, 203); // out[6..209] = 'X' * 203
        bw3.push_bits(1, 1);
        bw3.emit_match(eff, 210, 6); // out[0..6] = out[210..216] = "ABCDEF"
        let long_off = wrap_raw_pp20(eff, &bw3.finish(expected3.len()));
        assert_eq!(unpack_hunk_if_packed(&long_off).unwrap(), expected3);
    }

    #[test]
    fn uncompressed_hunk_passes_through_unchanged() {
        let mut hunk = Vec::new();
        for w in [0x3f3u32, 0, 1, 0, 0, 1, 0x3e9, 1, 0x4e75_4e75, 0x3f2] {
            hunk.extend_from_slice(&w.to_be_bytes());
        }
        assert_eq!(unpack_hunk_if_packed(&hunk).unwrap(), hunk);
    }

    #[test]
    fn truncated_and_invalid_pp20_return_err_without_panic() {
        assert!(matches!(
            unpack_hunk_if_packed(&[]),
            Err(AssetError::InvalidFormat(_))
        ));
        assert!(matches!(
            unpack_hunk_if_packed(b"PP20\x09\x0a\x0c\x0d"),
            Err(AssetError::InvalidFormat(_))
        ));
        let valid_eff = [9, 10, 12, 13];
        let mut bw = Pp20BitWriter::new();
        bw.emit_literal_run(b"A");
        let good_stream = bw.finish(1);
        for bad_eff in [
            [0, 10, 12, 13],
            [8, 10, 12, 13],
            [9, 14, 12, 13],
            [9, 10, 12, 32],
        ] {
            let bad = wrap_raw_pp20(bad_eff, &good_stream);
            assert!(matches!(
                unpack_hunk_if_packed(&bad),
                Err(AssetError::InvalidFormat(_))
            ));
        }

        let mut trunc = wrap_raw_pp20(valid_eff, &good_stream);
        trunc.truncate(trunc.len() - 5);
        assert!(matches!(
            unpack_hunk_if_packed(&trunc),
            Err(AssetError::InvalidFormat(_))
        ));

        let mut bad_skip = vec![0u8; 16];
        bad_skip[0..4].copy_from_slice(b"PP20");
        bad_skip[4..8].copy_from_slice(&valid_eff);
        bad_skip[12..16].copy_from_slice(&((1u32 << 8) | 32).to_be_bytes());
        assert!(matches!(
            unpack_hunk_if_packed(&bad_skip),
            Err(AssetError::InvalidFormat(_))
        ));

        let mut trunc_stub = wrap_stub_pp20(valid_eff, &good_stream);
        trunc_stub.pop();
        assert!(matches!(
            unpack_hunk_if_packed(&trunc_stub),
            Err(AssetError::InvalidFormat(_))
        ));

        let mut oob_bw = Pp20BitWriter::new();
        oob_bw.push_bits(1, 1);
        oob_bw.emit_match(valid_eff, 10, 2);
        let oob = wrap_raw_pp20(valid_eff, &oob_bw.finish(2));
        assert!(matches!(
            unpack_hunk_if_packed(&oob),
            Err(AssetError::InvalidFormat(_))
        ));
    }

    #[test]
    fn local_adf_unpacks_populous_and_populous_prg() {
        let path = crate::test_util::local_adf_path();
        if !path.exists() {
            return;
        }
        let adf_bytes = std::fs::read(&path).expect("read local ADF");
        let adf = crate::ofs::AdfImage::parse(&adf_bytes).expect("parse local ADF");

        let packed_intro = adf.read_file("populous").expect("populous present");
        assert_eq!(packed_intro.len(), 15_592);
        let unpacked_intro = unpack_hunk_if_packed(&packed_intro).expect("unpack populous");
        assert_eq!(unpacked_intro.len(), 29_116);
        let intro_sha = crate::test_util::hex_encode(&crate::test_util::sha256(&unpacked_intro));
        assert!(
            intro_sha.starts_with("e3c04d4331ebb20d"),
            "unexpected populous.hunk sha256: {intro_sha}"
        );

        let packed_prg = adf.read_file("populous.prg").expect("populous.prg present");
        assert_eq!(packed_prg.len(), 41_984);
        let unpacked_prg = unpack_hunk_if_packed(&packed_prg).expect("unpack populous.prg");
        assert_eq!(unpacked_prg.len(), 89_092);
        let prg_sha = crate::test_util::hex_encode(&crate::test_util::sha256(&unpacked_prg));
        assert!(
            prg_sha.starts_with("e02283051ca202e6"),
            "unexpected populous.prg.hunk sha256: {prg_sha}"
        );
    }
}
