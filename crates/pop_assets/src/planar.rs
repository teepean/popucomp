use crate::AssetError;

pub const TRANSPARENT: u8 = 0xff;

pub const AMIGA_GAMEPLAY_PALETTE_12BIT: [u16; 16] = [
    0x000, 0x444, 0x666, 0x888, 0xaaa, 0xccc, 0x620, 0x840, 0xa00, 0xa60, 0xaa0, 0x4a0, 0x280,
    0x262, 0x248, 0x26c,
];

pub const DOS_GAMEPLAY_PALETTE_6BIT: [[u8; 3]; 16] = [
    [1, 1, 1],
    [16, 16, 16],
    [24, 24, 24],
    [32, 32, 32],
    [40, 40, 40],
    [48, 48, 48],
    [24, 8, 0],
    [32, 16, 0],
    [40, 0, 0],
    [40, 24, 0],
    [40, 40, 0],
    [16, 40, 0],
    [8, 32, 0],
    [8, 24, 8],
    [8, 16, 32],
    [8, 24, 48],
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Surface {
    pub w: u16,
    pub h: u16,
    pub pixels: Vec<u8>,
}

impl Surface {
    pub fn transparent(w: u16, h: u16) -> Self {
        Self {
            w,
            h,
            pixels: vec![TRANSPARENT; w as usize * h as usize],
        }
    }

    pub fn solid(w: u16, h: u16, color: u8) -> Self {
        Self {
            w,
            h,
            pixels: vec![color; w as usize * h as usize],
        }
    }

    #[inline]
    pub fn get(&self, x: u16, y: u16) -> u8 {
        if x < self.w && y < self.h {
            self.pixels[y as usize * self.w as usize + x as usize]
        } else {
            TRANSPARENT
        }
    }

    #[inline]
    pub fn set(&mut self, x: u16, y: u16, val: u8) {
        if x < self.w && y < self.h {
            self.pixels[y as usize * self.w as usize + x as usize] = val;
        }
    }

    pub fn has_opaque_pixel(&self) -> bool {
        self.pixels.iter().any(|&p| p != TRANSPARENT)
    }

    pub fn blit_from(&mut self, src: &Surface, dx: i32, dy: i32) {
        for sy in 0..src.h as i32 {
            let ty = dy + sy;
            if ty < 0 || ty >= self.h as i32 {
                continue;
            }
            for sx in 0..src.w as i32 {
                let tx = dx + sx;
                if tx < 0 || tx >= self.w as i32 {
                    continue;
                }
                let p = src.pixels[sy as usize * src.w as usize + sx as usize];
                if p != TRANSPARENT {
                    self.pixels[ty as usize * self.w as usize + tx as usize] = p;
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette(pub [u32; 256]);

impl Default for Palette {
    fn default() -> Self {
        Self([0x0000_00ff; 256])
    }
}

impl Palette {
    #[inline]
    pub const fn rgba(r: u8, g: u8, b: u8) -> u32 {
        ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | 0xff
    }

    pub fn color(&self, idx: u8) -> u32 {
        if idx == TRANSPARENT {
            0
        } else {
            self.0[idx as usize]
        }
    }

    pub fn from_amiga_12bit(words: &[u16]) -> Result<Self, AssetError> {
        if words.len() > 256 {
            return Err(AssetError::InvalidFormat(format!(
                "Amiga palette has {} entries (max 256)",
                words.len()
            )));
        }
        let mut pal = Self::default();
        for (i, &w) in words.iter().enumerate() {
            let r = (((w >> 8) & 0x0f) as u8) * 0x11;
            let g = (((w >> 4) & 0x0f) as u8) * 0x11;
            let b = ((w & 0x0f) as u8) * 0x11;
            pal.0[i] = Self::rgba(r, g, b);
        }
        Ok(pal)
    }

    pub fn from_amiga_12bit_bytes(bytes: &[u8]) -> Result<Self, AssetError> {
        if !bytes.len().is_multiple_of(2) || bytes.len() > 512 {
            return Err(AssetError::InvalidFormat(format!(
                "invalid Amiga 12-bit palette byte length {}",
                bytes.len()
            )));
        }
        let words: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_be_bytes(pair))
            .collect();
        Self::from_amiga_12bit(&words)
    }

    pub fn from_dos_6bit_bytes(bytes: &[u8]) -> Result<Self, AssetError> {
        if !bytes.len().is_multiple_of(3) || bytes.len() > 768 {
            return Err(AssetError::InvalidFormat(format!(
                "invalid DOS 6-bit palette byte length {}",
                bytes.len()
            )));
        }
        let mut pal = Self::default();
        for (i, &rgb) in bytes.as_chunks::<3>().0.iter().enumerate() {
            let r = (rgb[0] & 0x3f) * 4;
            let g = (rgb[1] & 0x3f) * 4;
            let b = (rgb[2] & 0x3f) * 4;
            pal.0[i] = Self::rgba(r, g, b);
        }
        Ok(pal)
    }

    pub fn amiga_gameplay() -> Self {
        let mut pal = Self::from_amiga_12bit(&AMIGA_GAMEPLAY_PALETTE_12BIT)
            .expect("static 16-entry Amiga palette");
        for i in 0..16 {
            pal.0[16 + i] = pal.0[i];
        }
        pal
    }

    pub fn dos_gameplay() -> Self {
        let mut pal = Self::default();
        for (i, rgb) in DOS_GAMEPLAY_PALETTE_6BIT.iter().enumerate() {
            let c = Self::rgba(rgb[0] * 4, rgb[1] * 4, rgb[2] * 4);
            pal.0[i] = c;
            pal.0[16 + i] = c;
        }
        pal
    }
}

fn check_exact_len(bytes: &[u8], expected: usize, label: &str) -> Result<(), AssetError> {
    if bytes.len() != expected {
        return Err(AssetError::InvalidFormat(format!(
            "{label}: expected {expected} bytes, got {}",
            bytes.len()
        )));
    }
    Ok(())
}

pub fn decode_amiga_planar_seq(
    bytes: &[u8],
    w: u16,
    h: u16,
    planes: u8,
) -> Result<Surface, AssetError> {
    if w == 0 || h == 0 || !w.is_multiple_of(8) || !(1..=8).contains(&planes) {
        return Err(AssetError::InvalidFormat(format!(
            "invalid sequential planar dimensions {w}x{h}x{planes}"
        )));
    }
    let row_bytes = (w / 8) as usize;
    let plane_bytes = row_bytes
        .checked_mul(h as usize)
        .ok_or_else(|| AssetError::InvalidFormat("planar size overflow".into()))?;
    let expected = plane_bytes
        .checked_mul(planes as usize)
        .ok_or_else(|| AssetError::InvalidFormat("planar size overflow".into()))?;
    check_exact_len(bytes, expected, "sequential planar image")?;

    let mut surf = Surface::solid(w, h, 0);
    for y in 0..h as usize {
        for x_byte in 0..row_bytes {
            for pl in 0..planes as usize {
                let b = bytes[pl * plane_bytes + y * row_bytes + x_byte];
                let bit_val = 1u8 << pl;
                let base_x = x_byte * 8;
                let row_off = y * w as usize + base_x;
                for bx in 0..8usize {
                    if (b >> (7 - bx)) & 1 != 0 {
                        surf.pixels[row_off + bx] |= bit_val;
                    }
                }
            }
        }
    }
    Ok(surf)
}

pub fn decode_amiga_row_interleaved(
    bytes: &[u8],
    w: u16,
    h: u16,
    planes: u8,
) -> Result<Surface, AssetError> {
    if w == 0 || h == 0 || !w.is_multiple_of(8) || !(1..=8).contains(&planes) {
        return Err(AssetError::InvalidFormat(format!(
            "invalid row-interleaved planar dimensions {w}x{h}x{planes}"
        )));
    }
    let row_bytes = (w / 8) as usize;
    let stride = row_bytes * planes as usize;
    let expected = stride
        .checked_mul(h as usize)
        .ok_or_else(|| AssetError::InvalidFormat("row-interleaved size overflow".into()))?;
    check_exact_len(bytes, expected, "row-interleaved planar image")?;

    let mut surf = Surface::solid(w, h, 0);
    for y in 0..h as usize {
        let row_src = y * stride;
        let row_dst = y * w as usize;
        for pl in 0..planes as usize {
            let bit_val = 1u8 << pl;
            let pl_src = row_src + pl * row_bytes;
            for x_byte in 0..row_bytes {
                let b = bytes[pl_src + x_byte];
                let base_x = row_dst + x_byte * 8;
                for bx in 0..8usize {
                    if (b >> (7 - bx)) & 1 != 0 {
                        surf.pixels[base_x + bx] |= bit_val;
                    }
                }
            }
        }
    }
    Ok(surf)
}

pub fn decode_amiga_chunk_interleaved(
    bytes: &[u8],
    w: u16,
    h: u16,
    planes: u8,
) -> Result<Surface, AssetError> {
    if w == 0 || h == 0 || !w.is_multiple_of(16) || !(1..=8).contains(&planes) {
        return Err(AssetError::InvalidFormat(format!(
            "invalid chunk-interleaved planar dimensions {w}x{h}x{planes}"
        )));
    }
    let chunks_per_row = (w / 16) as usize;
    let chunk_bytes = planes as usize * 2;
    let expected = (h as usize)
        .checked_mul(chunks_per_row)
        .and_then(|v| v.checked_mul(chunk_bytes))
        .ok_or_else(|| AssetError::InvalidFormat("chunk-interleaved size overflow".into()))?;
    check_exact_len(bytes, expected, "chunk-interleaved planar image")?;

    let mut surf = Surface::solid(w, h, 0);
    for y in 0..h as usize {
        for chunk in 0..chunks_per_row {
            let src = (y * chunks_per_row + chunk) * chunk_bytes;
            let dst = y * w as usize + chunk * 16;
            for pl in 0..planes as usize {
                let word = u16::from_be_bytes([bytes[src + pl * 2], bytes[src + pl * 2 + 1]]);
                let bit_val = 1u8 << pl;
                for bx in 0..16usize {
                    if (word >> (15 - bx)) & 1 != 0 {
                        surf.pixels[dst + bx] |= bit_val;
                    }
                }
            }
        }
    }
    Ok(surf)
}

fn read_u32_be(bytes: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

fn read_u16_be(bytes: &[u8], off: usize) -> u16 {
    u16::from_be_bytes([bytes[off], bytes[off + 1]])
}

pub fn decode_amiga_tile_32x24(bytes: &[u8]) -> Result<Surface, AssetError> {
    check_exact_len(bytes, 480, "Amiga 32x24 tile")?;
    let mut surf = Surface::transparent(32, 24);
    for y in 0..24usize {
        let base = y * 20;
        let mask = read_u32_be(bytes, base);
        let p0 = read_u32_be(bytes, base + 4);
        let p1 = read_u32_be(bytes, base + 8);
        let p2 = read_u32_be(bytes, base + 12);
        let p3 = read_u32_be(bytes, base + 16);
        let dst = y * 32;
        for x in 0..32usize {
            let shift = 31 - x;
            if (mask >> shift) & 1 == 0 {
                let c = ((p0 >> shift) & 1)
                    | (((p1 >> shift) & 1) << 1)
                    | (((p2 >> shift) & 1) << 2)
                    | (((p3 >> shift) & 1) << 3);
                surf.pixels[dst + x] = c as u8;
            }
        }
    }
    Ok(surf)
}

fn decode_amiga_masked_words(bytes: &[u8], h: usize, label: &str) -> Result<Surface, AssetError> {
    check_exact_len(bytes, h * 10, label)?;
    let mut surf = Surface::transparent(16, h as u16);
    for y in 0..h {
        let base = y * 10;
        let mask = read_u16_be(bytes, base);
        let p0 = read_u16_be(bytes, base + 2);
        let p1 = read_u16_be(bytes, base + 4);
        let p2 = read_u16_be(bytes, base + 6);
        let p3 = read_u16_be(bytes, base + 8);
        let dst = y * 16;
        for x in 0..16usize {
            let shift = 15 - x;
            if (mask >> shift) & 1 == 0 {
                let c = ((p0 >> shift) & 1)
                    | (((p1 >> shift) & 1) << 1)
                    | (((p2 >> shift) & 1) << 2)
                    | (((p3 >> shift) & 1) << 3);
                surf.pixels[dst + x] = c as u8;
            }
        }
    }
    Ok(surf)
}

pub fn decode_amiga_sprite_16x16(bytes: &[u8]) -> Result<Surface, AssetError> {
    decode_amiga_masked_words(bytes, 16, "Amiga 16x16 sprite")
}

pub fn decode_amiga_sprite_16x32(bytes: &[u8]) -> Result<Surface, AssetError> {
    decode_amiga_masked_words(bytes, 32, "Amiga 16x32 sprite")
}

pub fn decode_amiga_monster_32x32(bytes: &[u8]) -> Result<Surface, AssetError> {
    check_exact_len(bytes, 640, "Amiga 32x32 monster")?;
    let mut surf = Surface::transparent(32, 32);
    for y in 0..32usize {
        for half in 0..2usize {
            let base = y * 20 + half * 10;
            let mask = read_u16_be(bytes, base);
            let p0 = read_u16_be(bytes, base + 2);
            let p1 = read_u16_be(bytes, base + 4);
            let p2 = read_u16_be(bytes, base + 6);
            let p3 = read_u16_be(bytes, base + 8);
            let dst = y * 32 + half * 16;
            for bx in 0..16usize {
                let shift = 15 - bx;
                if (mask >> shift) & 1 == 0 {
                    let c = ((p0 >> shift) & 1)
                        | (((p1 >> shift) & 1) << 1)
                        | (((p2 >> shift) & 1) << 2)
                        | (((p3 >> shift) & 1) << 3);
                    surf.pixels[dst + bx] = c as u8;
                }
            }
        }
    }
    Ok(surf)
}

pub fn decode_unmasked_icon_16x16(bytes: &[u8]) -> Result<Surface, AssetError> {
    check_exact_len(bytes, 128, "unmasked 16x16 icon")?;
    decode_amiga_chunk_interleaved(bytes, 16, 16, 4)
}

pub fn decode_font_glyph_8x8(bytes: &[u8]) -> Result<Surface, AssetError> {
    check_exact_len(bytes, 40, "8x8 font glyph")?;
    let mut surf = Surface::transparent(8, 8);
    for y in 0..8usize {
        let base = y * 5;
        let mask = bytes[base];
        let p0 = bytes[base + 1];
        let p1 = bytes[base + 2];
        let p2 = bytes[base + 3];
        let p3 = bytes[base + 4];
        let dst = y * 8;
        for x in 0..8usize {
            let shift = 7 - x;
            if (mask >> shift) & 1 == 0 {
                let c = ((p0 >> shift) & 1)
                    | (((p1 >> shift) & 1) << 1)
                    | (((p2 >> shift) & 1) << 2)
                    | (((p3 >> shift) & 1) << 3);
                surf.pixels[dst + x] = c;
            }
        }
    }
    Ok(surf)
}

fn decode_dos_chunks(
    bytes: &[u8],
    w: u16,
    h: u16,
    chunks_per_row: usize,
    label: &str,
) -> Result<Surface, AssetError> {
    check_exact_len(bytes, h as usize * chunks_per_row * 5, label)?;
    let mut surf = Surface::transparent(w, h);
    for y in 0..h as usize {
        for chunk in 0..chunks_per_row {
            let base = (y * chunks_per_row + chunk) * 5;
            let mask = bytes[base];
            let p0 = bytes[base + 1];
            let p1 = bytes[base + 2];
            let p2 = bytes[base + 3];
            let p3 = bytes[base + 4];
            let dst = y * w as usize + chunk * 8;
            for bx in 0..8usize {
                let shift = 7 - bx;
                if (mask >> shift) & 1 != 0 {
                    let c = ((p0 >> shift) & 1)
                        | (((p1 >> shift) & 1) << 1)
                        | (((p2 >> shift) & 1) << 2)
                        | (((p3 >> shift) & 1) << 3);
                    surf.pixels[dst + bx] = c;
                }
            }
        }
    }
    Ok(surf)
}

pub fn decode_dos_tile_32x24(bytes: &[u8]) -> Result<Surface, AssetError> {
    decode_dos_chunks(bytes, 32, 24, 4, "DOS 32x24 tile")
}

pub fn decode_dos_sprite_16x16(bytes: &[u8]) -> Result<Surface, AssetError> {
    decode_dos_chunks(bytes, 16, 16, 2, "DOS 16x16 sprite")
}

pub fn stitch_2x2_sprites_32x32(quads: [&Surface; 4]) -> Result<Surface, AssetError> {
    for (i, q) in quads.iter().enumerate() {
        if (q.w, q.h) != (16, 16) {
            return Err(AssetError::InvalidFormat(format!(
                "monster quad {i} expected 16x16, got {}x{}",
                q.w, q.h
            )));
        }
    }
    let mut out = Surface::transparent(32, 32);
    out.blit_from(quads[0], 0, 0);
    out.blit_from(quads[1], 16, 0);
    out.blit_from(quads[2], 0, 16);
    out.blit_from(quads[3], 16, 16);
    Ok(out)
}

/// Clean-room hand-authored 5x7 monochrome ASCII bitmap font (mapped into 8x8
/// transparent `Surface`s using color index 5), for fallback UI rendering when
/// neither DOS `VGAFONT.DAT` nor Amiga `font.dat`/`populous.prg` is available.
pub fn clean_room_fallback_font() -> Vec<Surface> {
    const GLYPHS: [[u8; 7]; 64] = [
        // 0x20..0x2f: ' ' ! " # $ % & ' ( ) * + , - . /
        [0, 0, 0, 0, 0, 0, 0],
        [4, 4, 4, 4, 4, 0, 4],
        [10, 10, 0, 0, 0, 0, 0],
        [10, 31, 10, 10, 31, 10, 0],
        [4, 15, 20, 14, 5, 30, 4],
        [25, 25, 2, 4, 8, 19, 19],
        [12, 18, 20, 8, 21, 18, 13],
        [4, 4, 8, 0, 0, 0, 0],
        [2, 4, 8, 8, 8, 4, 2],
        [8, 4, 2, 2, 2, 4, 8],
        [0, 4, 21, 14, 21, 4, 0],
        [0, 4, 4, 31, 4, 4, 0],
        [0, 0, 0, 0, 4, 4, 8],
        [0, 0, 0, 31, 0, 0, 0],
        [0, 0, 0, 0, 0, 4, 0],
        [1, 1, 2, 4, 8, 16, 16],
        // 0x30..0x39: '0'..'9'
        [14, 17, 19, 21, 25, 17, 14],
        [4, 12, 4, 4, 4, 4, 14],
        [14, 17, 1, 2, 4, 8, 31],
        [30, 1, 1, 14, 1, 1, 30],
        [2, 6, 10, 18, 31, 2, 2],
        [31, 16, 30, 1, 1, 17, 14],
        [6, 8, 16, 30, 17, 17, 14],
        [31, 1, 2, 4, 8, 8, 8],
        [14, 17, 17, 14, 17, 17, 14],
        [14, 17, 17, 15, 1, 2, 12],
        // 0x3a..0x3f: : ; < = > ?
        [0, 4, 0, 0, 0, 4, 0],
        [0, 4, 0, 0, 4, 4, 8],
        [2, 4, 8, 16, 8, 4, 2],
        [0, 0, 31, 0, 31, 0, 0],
        [8, 4, 2, 1, 2, 4, 8],
        [14, 17, 1, 2, 4, 0, 4],
        // 0x40..0x5a: '@' 'A'..'Z'
        [14, 17, 23, 21, 23, 16, 14],
        [14, 17, 17, 31, 17, 17, 17],
        [30, 17, 17, 30, 17, 17, 30],
        [14, 17, 16, 16, 16, 17, 14],
        [28, 18, 17, 17, 17, 18, 28],
        [31, 16, 16, 30, 16, 16, 31],
        [31, 16, 16, 30, 16, 16, 16],
        [14, 17, 16, 23, 17, 17, 15],
        [17, 17, 17, 31, 17, 17, 17],
        [14, 4, 4, 4, 4, 4, 14],
        [7, 2, 2, 2, 18, 18, 12],
        [17, 18, 20, 24, 20, 18, 17],
        [16, 16, 16, 16, 16, 16, 31],
        [17, 27, 21, 21, 17, 17, 17],
        [17, 25, 21, 19, 17, 17, 17],
        [14, 17, 17, 17, 17, 17, 14],
        [30, 17, 17, 30, 16, 16, 16],
        [14, 17, 17, 17, 21, 18, 13],
        [30, 17, 17, 30, 20, 18, 17],
        [15, 16, 16, 14, 1, 1, 30],
        [31, 4, 4, 4, 4, 4, 4],
        [17, 17, 17, 17, 17, 17, 14],
        [17, 17, 17, 17, 10, 10, 4],
        [17, 17, 17, 21, 21, 27, 17],
        [17, 17, 10, 4, 10, 17, 17],
        [17, 17, 10, 4, 4, 4, 4],
        [31, 1, 2, 4, 8, 16, 31],
        // 0x5b..0x5f: [ \ ] ^ _
        [14, 8, 8, 8, 8, 8, 14],
        [16, 16, 8, 4, 2, 1, 1],
        [14, 2, 2, 2, 2, 2, 14],
        [4, 10, 17, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0, 31],
    ];

    let mut out = Vec::with_capacity(106);
    let render_5x7 = |rows: [u8; 7]| -> Surface {
        let mut s = Surface::transparent(8, 8);
        for (y, &bits) in rows.iter().enumerate() {
            for x in 0..5usize {
                if (bits >> (4 - x)) & 1 != 0 {
                    s.set((x + 1) as u16, y as u16, 5);
                }
            }
        }
        s
    };

    for rows in GLYPHS {
        out.push(render_5x7(rows));
    }
    // 0x60..0x7f: backtick + uppercase-folded lowercase + braces/tilde/DEL.
    out.push(render_5x7([8, 4, 2, 0, 0, 0, 0])); // '`'
    for i in 0..26usize {
        out.push(out[0x41 - 0x20 + i].clone());
    }
    out.push(render_5x7([6, 4, 4, 8, 4, 4, 6])); // '{'
    out.push(render_5x7([4, 4, 4, 4, 4, 4, 4])); // '|'
    out.push(render_5x7([12, 4, 4, 2, 4, 4, 12])); // '}'
    out.push(render_5x7([0, 0, 9, 21, 18, 0, 0])); // '~'
    out.push(Surface::transparent(8, 8)); // 0x7f
    while out.len() < 106 {
        out.push(Surface::transparent(8, 8));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_amiga_tile(surf: &Surface) -> Vec<u8> {
        assert_eq!((surf.w, surf.h), (32, 24));
        let mut out = vec![0u8; 480];
        for y in 0..24usize {
            let mut mask = 0u32;
            let mut planes = [0u32; 4];
            for x in 0..32usize {
                let p = surf.pixels[y * 32 + x];
                let bit = 1u32 << (31 - x);
                if p == TRANSPARENT {
                    mask |= bit;
                } else {
                    for (pl, slot) in planes.iter_mut().enumerate() {
                        if (p >> pl) & 1 != 0 {
                            *slot |= bit;
                        }
                    }
                }
            }
            let base = y * 20;
            out[base..base + 4].copy_from_slice(&mask.to_be_bytes());
            for pl in 0..4 {
                out[base + 4 + pl * 4..base + 8 + pl * 4].copy_from_slice(&planes[pl].to_be_bytes());
            }
        }
        out
    }

    fn encode_dos_tile(surf: &Surface) -> Vec<u8> {
        assert_eq!((surf.w, surf.h), (32, 24));
        let mut out = vec![0u8; 480];
        for y in 0..24usize {
            for chunk in 0..4usize {
                let mut mask = 0u8;
                let mut planes = [0u8; 4];
                for bx in 0..8usize {
                    let x = chunk * 8 + bx;
                    let p = surf.pixels[y * 32 + x];
                    let bit = 1u8 << (7 - bx);
                    if p != TRANSPARENT {
                        mask |= bit;
                        for (pl, slot) in planes.iter_mut().enumerate() {
                            if (p >> pl) & 1 != 0 {
                                *slot |= bit;
                            }
                        }
                    }
                }
                let base = y * 20 + chunk * 5;
                out[base] = mask;
                out[base + 1..base + 5].copy_from_slice(&planes);
            }
        }
        out
    }

    fn encode_amiga_sprite16(surf: &Surface) -> Vec<u8> {
        assert_eq!((surf.w, surf.h), (16, 16));
        let mut out = vec![0u8; 160];
        for y in 0..16usize {
            let mut mask = 0u16;
            let mut planes = [0u16; 4];
            for x in 0..16usize {
                let p = surf.pixels[y * 16 + x];
                let bit = 1u16 << (15 - x);
                if p == TRANSPARENT {
                    mask |= bit;
                } else {
                    for (pl, slot) in planes.iter_mut().enumerate() {
                        if (p >> pl) & 1 != 0 {
                            *slot |= bit;
                        }
                    }
                }
            }
            let base = y * 10;
            out[base..base + 2].copy_from_slice(&mask.to_be_bytes());
            for pl in 0..4 {
                out[base + 2 + pl * 2..base + 4 + pl * 2].copy_from_slice(&planes[pl].to_be_bytes());
            }
        }
        out
    }

    fn encode_dos_sprite16(surf: &Surface) -> Vec<u8> {
        assert_eq!((surf.w, surf.h), (16, 16));
        let mut out = vec![0u8; 160];
        for y in 0..16usize {
            for chunk in 0..2usize {
                let mut mask = 0u8;
                let mut planes = [0u8; 4];
                for bx in 0..8usize {
                    let x = chunk * 8 + bx;
                    let p = surf.pixels[y * 16 + x];
                    let bit = 1u8 << (7 - bx);
                    if p != TRANSPARENT {
                        mask |= bit;
                        for (pl, slot) in planes.iter_mut().enumerate() {
                            if (p >> pl) & 1 != 0 {
                                *slot |= bit;
                            }
                        }
                    }
                }
                let base = y * 10 + chunk * 5;
                out[base] = mask;
                out[base + 1..base + 5].copy_from_slice(&planes);
            }
        }
        out
    }

    #[test]
    fn amiga_and_dos_tile_and_sprite_decoders_match() {
        let mut tile = Surface::transparent(32, 24);
        for y in 0..24u16 {
            for x in 0..32u16 {
                if (x + y) % 3 != 0 {
                    tile.set(x, y, ((x * 5 + y * 3) & 0x0f) as u8);
                }
            }
        }
        let amiga_t = decode_amiga_tile_32x24(&encode_amiga_tile(&tile)).unwrap();
        let dos_t = decode_dos_tile_32x24(&encode_dos_tile(&tile)).unwrap();
        assert_eq!(amiga_t, tile);
        assert_eq!(dos_t, tile);

        let mut spr = Surface::transparent(16, 16);
        for y in 0..16u16 {
            for x in 0..16u16 {
                if (x ^ y) & 1 == 0 {
                    spr.set(x, y, ((x + y * 2) & 0x0f) as u8);
                }
            }
        }
        let amiga_s = decode_amiga_sprite_16x16(&encode_amiga_sprite16(&spr)).unwrap();
        let dos_s = decode_dos_sprite_16x16(&encode_dos_sprite16(&spr)).unwrap();
        assert_eq!(amiga_s, spr);
        assert_eq!(dos_s, spr);
    }

    #[test]
    fn palettes_match_spec_conversions() {
        let ap = Palette::amiga_gameplay();
        assert_eq!(ap.color(0), 0x0000_00ff);
        assert_eq!(ap.color(6), 0x6622_00ff);
        assert_eq!(ap.color(8), 0xaa00_00ff);
        assert_eq!(ap.color(14), 0x2244_88ff);
        assert_eq!(ap.color(15), 0x2266_ccff);
        assert_eq!(ap.color(TRANSPARENT), 0);

        let p32 = Palette::from_amiga_12bit(&[0x000, 0xeca, 0xfa0, 0x26c]).unwrap();
        assert_eq!(p32.color(0), 0x0000_00ff);
        assert_eq!(p32.color(1), 0xeecc_aaff);
        assert_eq!(p32.color(2), 0xffaa_00ff);
        assert_eq!(p32.color(3), 0x2266_ccff);

        let dp = Palette::dos_gameplay();
        assert_eq!(dp.color(0), 0x0404_04ff);
        assert_eq!(dp.color(5), 0xc0c0_c0ff);
        assert_eq!(dp.color(8), 0xa000_00ff);
        assert_eq!(dp.color(15), 0x2060_c0ff);

        let d_raw = [0u8, 0, 0, 63, 32, 16];
        let parsed = Palette::from_dos_6bit_bytes(&d_raw).unwrap();
        assert_eq!(parsed.color(0), 0x0000_00ff);
        assert_eq!(parsed.color(1), 0xfc80_40ff);
    }

    #[test]
    fn clean_room_fallback_font_covers_ascii_without_empty_letters() {
        let font = clean_room_fallback_font();
        assert!(font.len() >= 96);
        assert!(!font[0].has_opaque_pixel());
        for ch in b'A'..=b'Z' {
            assert!(
                font[(ch - 0x20) as usize].has_opaque_pixel(),
                "missing glyph '{}'",
                ch as char
            );
        }
        for ch in b'0'..=b'9' {
            assert!(
                font[(ch - 0x20) as usize].has_opaque_pixel(),
                "missing glyph '{}'",
                ch as char
            );
        }
    }

    #[test]
    fn decoders_reject_wrong_lengths_cleanly() {
        assert!(decode_amiga_tile_32x24(&[0; 10]).is_err());
        assert!(decode_dos_tile_32x24(&[0; 10]).is_err());
        assert!(decode_amiga_sprite_16x16(&[0; 10]).is_err());
        assert!(decode_dos_sprite_16x16(&[0; 10]).is_err());
        assert!(decode_amiga_sprite_16x32(&[0; 10]).is_err());
        assert!(decode_amiga_monster_32x32(&[0; 10]).is_err());
        assert!(decode_unmasked_icon_16x16(&[0; 10]).is_err());
        assert!(decode_font_glyph_8x8(&[0; 10]).is_err());
        assert!(decode_amiga_planar_seq(&[0; 10], 16, 16, 4).is_err());
        assert!(decode_amiga_row_interleaved(&[0; 10], 48, 35, 4).is_err());
        assert!(decode_amiga_chunk_interleaved(&[0; 10], 64, 64, 4).is_err());
        assert!(Palette::from_amiga_12bit_bytes(&[0; 3]).is_err());
        assert!(Palette::from_dos_6bit_bytes(&[0; 4]).is_err());
    }

    #[test]
    fn row_and_chunk_interleaved_and_monster_decoders_work() {
        let row_bytes = [
            0x00, 0x01, 0x80, 0x00, 0x00, 0x01, 0x80, 0x00, // row 0 P0..P3
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // row 1 P0..P3
        ];
        let r = decode_amiga_row_interleaved(&row_bytes, 16, 2, 4).unwrap();
        assert_eq!(r.get(0, 0), 10);
        assert_eq!(r.get(15, 0), 5);
        assert_eq!(r.get(1, 0), 0);

        let chunk_bytes = [0x00, 0x01, 0x80, 0x00, 0x00, 0x01, 0x80, 0x00];
        let c = decode_amiga_chunk_interleaved(&chunk_bytes, 16, 1, 4).unwrap();
        assert_eq!(c.get(0, 0), 10);
        assert_eq!(c.get(15, 0), 5);

        let mut mon = vec![0u8; 640];
        mon[0..2].copy_from_slice(&0x7fffu16.to_be_bytes());
        mon[2..4].copy_from_slice(&0x8000u16.to_be_bytes());
        mon[4..6].copy_from_slice(&0x8000u16.to_be_bytes());
        mon[10..12].copy_from_slice(&0xfffeu16.to_be_bytes());
        mon[16..18].copy_from_slice(&0x0001u16.to_be_bytes());
        mon[18..20].copy_from_slice(&0x0001u16.to_be_bytes());
        let ms = decode_amiga_monster_32x32(&mon).unwrap();
        assert_eq!(ms.get(0, 0), 3);
        assert_eq!(ms.get(1, 0), TRANSPARENT);
        assert_eq!(ms.get(31, 0), 12);
    }
}
