use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;

use pop_assets::planar::{Palette, Surface, TRANSPARENT};

pub const FB_WIDTH: usize = 320;
pub const FB_HEIGHT: usize = 200;

/// 320x200 indexed-color software framebuffer paired with an active `Palette`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Framebuffer {
    pub pixels: Vec<u8>,
    pub palette: Palette,
}

impl Framebuffer {
    pub fn new(palette: Palette) -> Self {
        Self {
            pixels: vec![0; FB_WIDTH * FB_HEIGHT],
            palette,
        }
    }

    pub fn clear(&mut self, color: u8) {
        self.pixels.fill(color);
    }

    #[inline]
    pub fn set_pixel(&mut self, x: i32, y: i32, color: u8) {
        if (0..FB_WIDTH as i32).contains(&x) && (0..FB_HEIGHT as i32).contains(&y) {
            self.pixels[y as usize * FB_WIDTH + x as usize] = color;
        }
    }

    #[inline]
    pub fn get_pixel(&self, x: i32, y: i32) -> Option<u8> {
        if (0..FB_WIDTH as i32).contains(&x) && (0..FB_HEIGHT as i32).contains(&y) {
            Some(self.pixels[y as usize * FB_WIDTH + x as usize])
        } else {
            None
        }
    }

    /// Unmasked blit copying all pixels verbatim, clipped to framebuffer bounds.
    pub fn blit_surface(&mut self, src: &Surface, dx: i32, dy: i32) {
        let w = src.w as i32;
        let h = src.h as i32;
        let x0 = dx.max(0);
        let y0 = dy.max(0);
        let x1 = (dx + w).min(FB_WIDTH as i32);
        let y1 = (dy + h).min(FB_HEIGHT as i32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let copy_len = (x1 - x0) as usize;
        let sx_start = (x0 - dx) as usize;
        for ty in y0..y1 {
            let sy = (ty - dy) as usize;
            let src_off = sy * src.w as usize + sx_start;
            let dst_off = ty as usize * FB_WIDTH + x0 as usize;
            self.pixels[dst_off..dst_off + copy_len]
                .copy_from_slice(&src.pixels[src_off..src_off + copy_len]);
        }
    }

    /// Masked blit skipping `TRANSPARENT`, clipped to framebuffer bounds.
    pub fn blit_surface_masked(&mut self, src: &Surface, dx: i32, dy: i32) {
        self.blit_surface_masked_clipped(src, dx, dy, 0, 0, FB_WIDTH as i32, FB_HEIGHT as i32);
    }

    /// Masked blit skipping `TRANSPARENT`, clipped to `[min_x, max_x) x [min_y, max_y)`
    /// intersected with framebuffer bounds.
    #[allow(clippy::too_many_arguments)]
    pub fn blit_surface_masked_clipped(
        &mut self,
        src: &Surface,
        dx: i32,
        dy: i32,
        min_x: i32,
        min_y: i32,
        max_x: i32,
        max_y: i32,
    ) {
        let cx0 = min_x.max(0);
        let cy0 = min_y.max(0);
        let cx1 = max_x.min(FB_WIDTH as i32);
        let cy1 = max_y.min(FB_HEIGHT as i32);
        let x0 = dx.max(cx0);
        let y0 = dy.max(cy0);
        let x1 = (dx + src.w as i32).min(cx1);
        let y1 = (dy + src.h as i32).min(cy1);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let sx_start = (x0 - dx) as usize;
        let span = (x1 - x0) as usize;
        for ty in y0..y1 {
            let sy = (ty - dy) as usize;
            let src_row = sy * src.w as usize + sx_start;
            let dst_row = ty as usize * FB_WIDTH + x0 as usize;
            for i in 0..span {
                let p = src.pixels[src_row + i];
                if p != TRANSPARENT {
                    self.pixels[dst_row + i] = p;
                }
            }
        }
    }

    /// XORs bitplane 0 (`^= 0x01`) across a 32x16 isometric diamond whose top-left is `(x, y)`
    /// (matching Amiga `0x1deba` active HUD button highlighting).
    pub fn xor_diamond_plane0(&mut self, x: i32, y: i32) {
        for row in 0..16i32 {
            let ty = y + row;
            if !(0..FB_HEIGHT as i32).contains(&ty) {
                continue;
            }
            let half = if row < 8 {
                (row + 1) * 2
            } else {
                (16 - row) * 2
            };
            let rx0 = (x + 16 - half).max(0);
            let rx1 = (x + 16 + half).min(FB_WIDTH as i32);
            if rx0 >= rx1 {
                continue;
            }
            let off = ty as usize * FB_WIDTH;
            for tx in rx0..rx1 {
                self.pixels[off + tx as usize] ^= 0x01;
            }
        }
    }

    pub fn draw_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u8) {
        if w <= 0 || h <= 0 {
            return;
        }
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(FB_WIDTH as i32);
        let y1 = (y + h).min(FB_HEIGHT as i32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for ty in y0..y1 {
            let off = ty as usize * FB_WIDTH;
            self.pixels[off + x0 as usize..off + x1 as usize].fill(color);
        }
    }

    pub fn draw_rect_outline(&mut self, x: i32, y: i32, w: i32, h: i32, color: u8) {
        if w <= 0 || h <= 0 {
            return;
        }
        self.draw_rect(x, y, w, 1, color);
        if h > 1 {
            self.draw_rect(x, y + h - 1, w, 1, color);
        }
        if h > 2 {
            self.draw_rect(x, y + 1, 1, h - 2, color);
            if w > 1 {
                self.draw_rect(x + w - 1, y + 1, 1, h - 2, color);
            }
        }
    }

    /// Draws ASCII text at `(x, y)` with 8px character advance using `font` (`glyph 0 = ' '`).
    pub fn draw_text(
        &mut self,
        font: &[Surface],
        x: i32,
        y: i32,
        text: &str,
        color_override: Option<u8>,
    ) {
        let mut cx = x;
        let mut cy = y;
        for ch in text.bytes() {
            if ch == b'\n' {
                cx = x;
                cy += 8;
                continue;
            }
            if ch < 0x20 {
                cx += 8;
                continue;
            }
            let idx = (ch - 0x20) as usize;
            if let Some(glyph) = font.get(idx) {
                if let Some(color) = color_override {
                    for gy in 0..glyph.h as i32 {
                        let ty = cy + gy;
                        if !(0..FB_HEIGHT as i32).contains(&ty) {
                            continue;
                        }
                        for gx in 0..glyph.w as i32 {
                            let tx = cx + gx;
                            if !(0..FB_WIDTH as i32).contains(&tx) {
                                continue;
                            }
                            if glyph.pixels[gy as usize * glyph.w as usize + gx as usize]
                                != TRANSPARENT
                            {
                                self.pixels[ty as usize * FB_WIDTH + tx as usize] = color;
                            }
                        }
                    }
                } else {
                    self.blit_surface_masked(glyph, cx, cy);
                }
            }
            cx += 8;
        }
    }

    /// Shifts framebuffer scanlines vertically by `y_shift` rows (Earthquake `±3`),
    /// filling newly exposed rows with color `0`.
    pub fn apply_vertical_shake(&mut self, y_shift: i32) {
        if y_shift == 0 {
            return;
        }
        let abs_shift = y_shift.unsigned_abs() as usize;
        if abs_shift >= FB_HEIGHT {
            self.pixels.fill(0);
            return;
        }
        let delta = abs_shift * FB_WIDTH;
        if y_shift > 0 {
            self.pixels.copy_within(0..FB_WIDTH * FB_HEIGHT - delta, delta);
            self.pixels[0..delta].fill(0);
        } else {
            self.pixels.copy_within(delta..FB_WIDTH * FB_HEIGHT, 0);
            self.pixels[FB_WIDTH * FB_HEIGHT - delta..].fill(0);
        }
    }

    /// Expands the indexed framebuffer into tightly packed `[R, G, B, A]` bytes.
    pub fn to_rgba8888(&self, out: &mut [u8]) {
        let needed = FB_WIDTH * FB_HEIGHT * 4;
        assert!(
            out.len() >= needed,
            "RGBA output buffer too small: got {}, need {needed}",
            out.len()
        );
        for (i, &idx) in self.pixels.iter().enumerate() {
            let rgba = self.palette.color(idx).to_be_bytes();
            let off = i * 4;
            out[off..off + 4].copy_from_slice(&rgba);
        }
    }

    /// Writes a binary PPM (`P6`) image for headless verification and debugging.
    pub fn write_ppm(&self, path: &Path) -> io::Result<()> {
        let file = File::create(path)?;
        let mut w = BufWriter::new(file);
        write!(w, "P6\n{FB_WIDTH} {FB_HEIGHT}\n255\n")?;
        let mut rgb = Vec::with_capacity(FB_WIDTH * FB_HEIGHT * 3);
        for &idx in &self.pixels {
            let c = self.palette.color(idx).to_be_bytes();
            rgb.extend_from_slice(&c[0..3]);
        }
        w.write_all(&rgb)?;
        w.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pop_assets::planar::{clean_room_fallback_font, TRANSPARENT};
    use std::fs;

    #[test]
    fn blit_and_masked_clipped_respect_bounds_and_transparency() {
        let mut fb = Framebuffer::new(Palette::amiga_gameplay());
        fb.clear(2);

        let mut spr = Surface::transparent(16, 16);
        for y in 0..16u16 {
            for x in 0..16u16 {
                if (x + y) % 2 == 0 {
                    spr.set(x, y, 15);
                }
            }
        }
        // Clipping at min_x = 64 leaves columns 0..64 untouched.
        fb.blit_surface_masked_clipped(&spr, 58, 10, 64, 0, FB_WIDTH as i32, FB_HEIGHT as i32);
        for y in 10..26 {
            for x in 58..64 {
                assert_eq!(fb.get_pixel(x, y), Some(2), "clipped col {x} corrupted");
            }
        }
        assert_eq!(fb.get_pixel(64, 10), Some(15));
        assert_eq!(fb.get_pixel(65, 10), Some(2));

        // Unmasked blit copies opaque pixel including value 0 and TRANSPARENT literally.
        let mut icon = Surface::solid(2, 2, 7);
        icon.set(1, 0, 0);
        icon.set(0, 1, TRANSPARENT);
        fb.blit_surface(&icon, 319, 199);
        assert_eq!(fb.get_pixel(319, 199), Some(7));
        assert_eq!(fb.get_pixel(320, 199), None);

        fb.blit_surface(&icon, 10, 10);
        assert_eq!(fb.get_pixel(10, 10), Some(7));
        assert_eq!(fb.get_pixel(11, 10), Some(0));
        assert_eq!(fb.get_pixel(10, 11), Some(TRANSPARENT));

        fb.blit_surface_masked(&icon, 20, 10);
        assert_eq!(fb.get_pixel(20, 10), Some(7));
        assert_eq!(fb.get_pixel(20, 11), Some(2));
    }

    #[test]
    fn xor_diamond_plane0_is_exact_and_self_inverting() {
        let mut fb = Framebuffer::new(Palette::amiga_gameplay());
        fb.clear(6); // 0b0110 -> XOR bit 0 => 0b0111 (7)
        let before = fb.pixels.clone();

        fb.xor_diamond_plane0(100, 100);
        // Outside diamond corners unchanged.
        assert_eq!(fb.get_pixel(100, 100), Some(6));
        assert_eq!(fb.get_pixel(131, 100), Some(6));
        assert_eq!(fb.get_pixel(100, 115), Some(6));
        assert_eq!(fb.get_pixel(131, 115), Some(6));
        // Inside top apex (width 4: 114..118) and middle (width 32: 100..132) flipped.
        assert_eq!(fb.get_pixel(113, 100), Some(6));
        assert_eq!(fb.get_pixel(114, 100), Some(7));
        assert_eq!(fb.get_pixel(117, 100), Some(7));
        assert_eq!(fb.get_pixel(118, 100), Some(6));
        assert_eq!(fb.get_pixel(100, 107), Some(7));
        assert_eq!(fb.get_pixel(131, 108), Some(7));

        fb.xor_diamond_plane0(100, 100);
        assert_eq!(fb.pixels, before);
    }

    #[test]
    fn to_rgba8888_and_write_ppm_roundtrip() {
        let pal = Palette::amiga_gameplay();
        let mut fb = Framebuffer::new(pal);
        fb.clear(14); // #224488
        fb.set_pixel(10, 5, 15); // #2266cc
        fb.set_pixel(0, 0, 8); // #aa0000

        let mut rgba = vec![0u8; FB_WIDTH * FB_HEIGHT * 4];
        fb.to_rgba8888(&mut rgba);
        assert_eq!(&rgba[0..4], &[0xaa, 0x00, 0x00, 0xff]);
        let off = (5 * FB_WIDTH + 10) * 4;
        assert_eq!(&rgba[off..off + 4], &[0x22, 0x66, 0xcc, 0xff]);
        let bg_off = 4;
        assert_eq!(&rgba[bg_off..bg_off + 4], &[0x22, 0x44, 0x88, 0xff]);

        let tmp = std::env::temp_dir().join(format!("pop_fb_test_{}.ppm", std::process::id()));
        fb.write_ppm(&tmp).expect("write_ppm");
        let bytes = fs::read(&tmp).expect("read ppm");
        let _ = fs::remove_file(&tmp);

        let header = b"P6\n320 200\n255\n";
        assert!(bytes.starts_with(header));
        assert_eq!(bytes.len(), header.len() + FB_WIDTH * FB_HEIGHT * 3);
        let body = &bytes[header.len()..];
        assert_eq!(&body[0..3], &[0xaa, 0x00, 0x00]);
        let ppm_off = (5 * FB_WIDTH + 10) * 3;
        assert_eq!(&body[ppm_off..ppm_off + 3], &[0x22, 0x66, 0xcc]);
        assert_eq!(&body[3..6], &[0x22, 0x44, 0x88]);
    }

    #[test]
    fn draw_text_and_rect_and_shake_clip_cleanly() {
        let mut fb = Framebuffer::new(Palette::amiga_gameplay());
        fb.draw_rect(-2, 10, 10, 5, 11);
        assert_eq!(fb.get_pixel(0, 10), Some(11));
        assert_eq!(fb.get_pixel(7, 14), Some(11));
        assert_eq!(fb.get_pixel(8, 14), Some(0));

        fb.draw_rect_outline(20, 20, 6, 5, 5);
        assert_eq!(fb.get_pixel(20, 20), Some(5));
        assert_eq!(fb.get_pixel(25, 24), Some(5));
        assert_eq!(fb.get_pixel(22, 22), Some(0));

        let font = clean_room_fallback_font();
        fb.draw_text(&font, 30, 30, "A", Some(10));
        let lit = (30..38)
            .flat_map(|y| (30..38).map(move |x| (x, y)))
            .filter(|&(x, y)| fb.get_pixel(x, y) == Some(10))
            .count();
        assert!(lit > 0);

        fb.apply_vertical_shake(3);
        assert_eq!(fb.get_pixel(0, 13), Some(11));
        assert_eq!(fb.get_pixel(0, 10), Some(0));
        assert_eq!(fb.get_pixel(0, 0), Some(0));

        fb.apply_vertical_shake(-3);
        assert_eq!(fb.get_pixel(0, 10), Some(11));
        assert_eq!(fb.get_pixel(0, 199), Some(0));
    }
}
