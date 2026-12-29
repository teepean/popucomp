use crate::prng::Prng;
use crate::types::{Side, MAP_SIZE, SPIRAL_25, TILE_COUNT, VERTEX_COUNT, VERTEX_GRID};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlatlandEval {
    pub score: i16,
    pub has_unclaimed_flat: bool,
    pub castle_wall_count: i16,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TerrainGrid {
    pub heightmap: [i16; VERTEX_COUNT],
    pub tile_terrain: [u8; TILE_COUNT],
    pub tile_height: [u8; TILE_COUNT],
    pub tile_object: [u8; TILE_COUNT],
    pub tile_entity: [u8; TILE_COUNT],
    pub tile_visits: [u16; TILE_COUNT],
    pub dirty_min_x: i16,
    pub dirty_max_x: i16,
    pub dirty_min_y: i16,
    pub dirty_max_y: i16,
}

impl Default for TerrainGrid {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for TerrainGrid {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TerrainGrid")
            .field("dirty_min_x", &self.dirty_min_x)
            .field("dirty_max_x", &self.dirty_max_x)
            .field("dirty_min_y", &self.dirty_min_y)
            .field("dirty_max_y", &self.dirty_max_y)
            .finish_non_exhaustive()
    }
}

const MAX_HEIGHT: i16 = 8;
const VERTEX_MAX: i16 = (VERTEX_GRID - 1) as i16;
const TILE_MAX: i16 = (MAP_SIZE - 1) as i16;
const PASSES: [(i16, i16); 3] = [(2, 4), (4, 2), (3, 3)];

/// Clockwise 8-neighbor vertex offsets: E, SE, S, SW, W, NW, N, NE.
const VERTEX_NEIGHBORS_CW: [(i16, i16); 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];

impl TerrainGrid {
    pub fn new() -> Self {
        Self {
            heightmap: [0; VERTEX_COUNT],
            tile_terrain: [0; TILE_COUNT],
            tile_height: [0; TILE_COUNT],
            tile_object: [0; TILE_COUNT],
            tile_entity: [0; TILE_COUNT],
            tile_visits: [0; TILE_COUNT],
            dirty_min_x: VERTEX_GRID as i16,
            dirty_max_x: -1,
            dirty_min_y: VERTEX_GRID as i16,
            dirty_max_y: -1,
        }
    }

    pub fn clear(&mut self) {
        self.heightmap.fill(0);
        self.tile_terrain.fill(0);
        self.tile_height.fill(0);
        self.tile_object.fill(0);
        self.tile_entity.fill(0);
        self.tile_visits.fill(0);
        self.reset_dirty_bbox();
    }

    pub fn reset_dirty_bbox(&mut self) {
        self.dirty_min_x = VERTEX_GRID as i16;
        self.dirty_max_x = -1;
        self.dirty_min_y = VERTEX_GRID as i16;
        self.dirty_max_y = -1;
    }

    pub fn dirty_bbox(&self) -> (i16, i16, i16, i16) {
        (
            self.dirty_min_x,
            self.dirty_max_x,
            self.dirty_min_y,
            self.dirty_max_y,
        )
    }

    #[inline]
    fn expand_dirty(&mut self, x: i16, y: i16) {
        if x < self.dirty_min_x {
            self.dirty_min_x = x;
        }
        if x > self.dirty_max_x {
            self.dirty_max_x = x;
        }
        if y < self.dirty_min_y {
            self.dirty_min_y = y;
        }
        if y > self.dirty_max_y {
            self.dirty_max_y = y;
        }
    }

    pub fn compile_dirty(&mut self) -> Option<(i16, i16, i16, i16)> {
        if self.dirty_min_x > self.dirty_max_x || self.dirty_min_y > self.dirty_max_y {
            return None;
        }
        let x0 = (self.dirty_min_x - 1).clamp(0, TILE_MAX);
        let y0 = (self.dirty_min_y - 1).clamp(0, TILE_MAX);
        let x1 = self.dirty_max_x.clamp(0, TILE_MAX);
        let y1 = self.dirty_max_y.clamp(0, TILE_MAX);
        self.compile_tiles(x0, y0, x1, y1);
        self.reset_dirty_bbox();
        Some((x0, y0, x1, y1))
    }

    pub fn raise_vertex(&mut self, x: i16, y: i16) -> (i16, i16) {
        if !(0..=VERTEX_MAX).contains(&x) || !(0..=VERTEX_MAX).contains(&y) {
            return (0, 0);
        }
        let vidx = (y as usize) * VERTEX_GRID + (x as usize);
        let h = self.heightmap[vidx];
        if h >= MAX_HEIGHT {
            return (h, 0);
        }
        let new_h = h + 1;
        self.heightmap[vidx] = new_h;
        self.expand_dirty(x, y);
        let mut modified = 1i16;
        for (dx, dy) in VERTEX_NEIGHBORS_CW {
            let nx = x + dx;
            let ny = y + dy;
            if (0..=VERTEX_MAX).contains(&nx) && (0..=VERTEX_MAX).contains(&ny) {
                let nidx = (ny as usize) * VERTEX_GRID + (nx as usize);
                if new_h - self.heightmap[nidx] > 1 {
                    modified += self.raise_vertex(nx, ny).1;
                }
            }
        }
        (new_h, modified)
    }

    pub fn lower_vertex(&mut self, x: i16, y: i16) -> (i16, i16) {
        if !(0..=VERTEX_MAX).contains(&x) || !(0..=VERTEX_MAX).contains(&y) {
            return (0, 0);
        }
        let vidx = (y as usize) * VERTEX_GRID + (x as usize);
        let h = self.heightmap[vidx];
        if h <= 0 {
            return (h, 0);
        }
        let new_h = h - 1;
        self.heightmap[vidx] = new_h;
        self.expand_dirty(x, y);
        let mut modified = 1i16;
        for (dx, dy) in VERTEX_NEIGHBORS_CW {
            let nx = x + dx;
            let ny = y + dy;
            if (0..=VERTEX_MAX).contains(&nx) && (0..=VERTEX_MAX).contains(&ny) {
                let nidx = (ny as usize) * VERTEX_GRID + (nx as usize);
                if self.heightmap[nidx] - new_h > 1 {
                    modified += self.lower_vertex(nx, ny).1;
                }
            }
        }
        (new_h, modified)
    }

    pub fn compile_tiles(&mut self, min_x: i16, min_y: i16, max_x: i16, max_y: i16) {
        let x0 = min_x.max(0);
        let y0 = min_y.max(0);
        let x1 = max_x.min(TILE_MAX);
        let y1 = max_y.min(TILE_MAX);
        if x0 > x1 || y0 > y1 {
            return;
        }
        for y in y0 as usize..=y1 as usize {
            for x in x0 as usize..=x1 as usize {
                let h00 = self.heightmap[y * VERTEX_GRID + x];
                let h10 = self.heightmap[y * VERTEX_GRID + x + 1];
                let h11 = self.heightmap[(y + 1) * VERTEX_GRID + x + 1];
                let h01 = self.heightmap[(y + 1) * VERTEX_GRID + x];

                let mut avg = (h00 + h10 + h11 + h01) >> 2;
                let mask = u8::from(h00 > avg)
                    | (u8::from(h10 > avg) << 1)
                    | (u8::from(h11 > avg) << 2)
                    | (u8::from(h01 > avg) << 3);

                let idx = y * MAP_SIZE + x;
                let keep_rock = self.tile_terrain[idx] == 0x2f && (mask != 0 || avg != 0);
                let mut tile_id = if keep_rock { 0x2f } else { mask };

                if avg != 0 && tile_id == 0 {
                    avg -= 1;
                    tile_id = 0x0f;
                }
                if avg == 0 && tile_id != 0x0f && tile_id != 0 {
                    tile_id += 0x10;
                }

                self.tile_height[idx] = avg as u8;
                self.tile_terrain[idx] = if keep_rock { 0x2f } else { tile_id };
                if tile_id == 0 {
                    self.tile_object[idx] = 0;
                }
                self.tile_visits[idx] = 0;
            }
        }
    }

    fn walk_raise(&mut self, prng: &mut Prng, rx: i16, ry: i16) {
        let mut x = (prng.next() % MAP_SIZE as u16) as i16;
        let mut y = (prng.next() % MAP_SIZE as u16) as i16;
        let span_x = (2 * rx + 1) as u16;
        let span_y = (2 * ry + 1) as u16;
        while self.raise_vertex(x, y).0 != 6 {
            let dx = (prng.next() % span_x) as i16 - rx;
            let dy = (prng.next() % span_y) as i16 - ry;
            x = (x + dx).clamp(0, VERTEX_MAX);
            y = (y + dy).clamp(0, VERTEX_MAX);
        }
    }

    pub fn generate_world(&mut self, prng: &mut Prng) {
        self.clear();
        for (rx, ry) in PASSES {
            self.walk_raise(prng, rx, ry);
        }
        self.compile_tiles(0, 0, TILE_MAX, TILE_MAX);
        self.reset_dirty_bbox();

        for cluster in 0..22 {
            let ax = (prng.next() % 59) as i16;
            let ay = (prng.next() % 59) as i16;
            for _ in 0..30 {
                let tx = ax + (prng.next() % 9) as i16;
                let ty = ay + (prng.next() % 9) as i16;
                if (0..=TILE_MAX).contains(&tx) && (0..=TILE_MAX).contains(&ty) {
                    let idx = (ty as usize) * MAP_SIZE + (tx as usize);
                    let terr = self.tile_terrain[idx];
                    if terr != 0x00 && terr != 0x2f {
                        if cluster < 7 {
                            self.tile_terrain[idx] = 0x2f + (prng.next() % 3) as u8;
                        } else {
                            self.tile_object[idx] = 0x32 + (prng.next() % 3) as u8;
                        }
                    }
                }
            }
        }
    }

    pub fn check_walkable(&self, pos: u16, delta: i16) -> u8 {
        let p = pos as i32;
        if p >= TILE_COUNT as i32 {
            return 1;
        }
        let dest = p + delta as i32;
        if !(0..TILE_COUNT as i32).contains(&dest) {
            return 1;
        }
        if ((dest & 63) - (p & 63)).abs() > 31 {
            return 1;
        }
        match self.tile_terrain[dest as usize] {
            0x00 => 3,
            0x2f => 2,
            _ => 0,
        }
    }

    pub fn eval_flatland(&self, owner: Side, center: u16) -> FlatlandEval {
        if center as usize >= TILE_COUNT {
            return FlatlandEval::default();
        }
        let own_farm = owner.index() as u8 + 0x1f;
        let center_obj = self.tile_object[center as usize];
        let mut score: i16 = 0;
        let mut has_unclaimed_flat = false;
        let mut castle_wall_count: i16 = 0;

        for (i, &delta) in SPIRAL_25[..17].iter().enumerate() {
            let rc = self.check_walkable(center, delta);
            if rc == 2 {
                if i == 0 {
                    return FlatlandEval::default();
                }
                score -= 15;
                continue;
            }
            if rc != 0 {
                if i == 0 {
                    return FlatlandEval::default();
                }
                continue;
            }
            let t = (center as i32 + delta as i32) as usize;
            let terr = self.tile_terrain[t];
            if terr == own_farm || terr == 0x0f {
                if terr == 0x0f {
                    has_unclaimed_flat = true;
                }
                if score == 0 {
                    score = 50;
                }
                score += 15;
            } else if i == 0 {
                return FlatlandEval::default();
            }

            let obj = self.tile_object[t];
            if i < 9 && center_obj == 0x2a && (0x29..=0x2c).contains(&obj) {
                castle_wall_count += 1;
            } else if i != 0 && (0x21..=0x2c).contains(&obj) {
                return FlatlandEval::default();
            }
        }

        if score < 35 {
            return FlatlandEval::default();
        }
        if score == 305 {
            score = 3050;
        }
        FlatlandEval {
            score,
            has_unclaimed_flat,
            castle_wall_count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile_idx(x: usize, y: usize) -> usize {
        y * MAP_SIZE + x
    }

    fn vidx(x: usize, y: usize) -> usize {
        y * VERTEX_GRID + x
    }

    fn assert_slope_invariant(grid: &TerrainGrid) {
        for y in 0..VERTEX_GRID {
            for x in 0..VERTEX_GRID {
                let h = grid.heightmap[vidx(x, y)];
                assert!((0..=8).contains(&h), "vertex ({x},{y}) out of range: {h}");
                for dy in -1i16..=1 {
                    for dx in -1i16..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = x as i16 + dx;
                        let ny = y as i16 + dy;
                        if (0..VERTEX_GRID as i16).contains(&nx)
                            && (0..VERTEX_GRID as i16).contains(&ny)
                        {
                            let nh = grid.heightmap[vidx(nx as usize, ny as usize)];
                            assert!(
                                (h - nh).abs() <= 1,
                                "slope violation between ({x},{y})={h} and ({nx},{ny})={nh}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn raise_and_lower_cascade_and_edge_clamping() {
        let mut grid = TerrainGrid::new();

        // Raise (10,10) from 0 -> 1 -> 2 -> 3
        assert_eq!(grid.raise_vertex(10, 10), (1, 1));
        assert_eq!(grid.dirty_bbox(), (10, 10, 10, 10));
        assert_eq!(grid.raise_vertex(10, 10), (2, 9));
        assert_eq!(grid.dirty_bbox(), (9, 11, 9, 11));
        assert_eq!(grid.raise_vertex(10, 10), (3, 25));
        assert_eq!(grid.dirty_bbox(), (8, 12, 8, 12));
        assert_eq!(grid.heightmap[vidx(10, 10)], 3);
        assert_eq!(grid.heightmap[vidx(9, 10)], 2);
        assert_eq!(grid.heightmap[vidx(8, 10)], 1);
        assert_eq!(grid.heightmap[vidx(7, 10)], 0);
        assert_slope_invariant(&grid);

        // Lower (10,10) back down 3 -> 2 -> 1 -> 0
        grid.reset_dirty_bbox();
        assert_eq!(grid.lower_vertex(10, 10), (2, 1));
        assert_eq!(grid.lower_vertex(10, 10), (1, 1));
        assert_eq!(grid.lower_vertex(10, 10), (0, 9));
        assert_eq!(grid.heightmap[vidx(10, 10)], 0);
        assert_eq!(grid.heightmap[vidx(9, 10)], 1);
        assert_eq!(grid.dirty_bbox(), (9, 11, 9, 11));
        assert_slope_invariant(&grid);

        // Edge vertices and out-of-bounds vertices never panic and cap at [0..=8]
        assert_eq!(grid.lower_vertex(0, 0), (0, 0));
        assert_eq!(grid.raise_vertex(-1, 0), (0, 0));
        assert_eq!(grid.raise_vertex(65, 65), (0, 0));
        assert_eq!(grid.lower_vertex(-1, 0), (0, 0));
        assert_eq!(grid.lower_vertex(65, 65), (0, 0));

        for expected_h in 1..=8 {
            let (h, count) = grid.raise_vertex(0, 0);
            assert_eq!(h, expected_h);
            assert!(count >= 1);
        }
        assert_eq!(grid.raise_vertex(0, 0), (8, 0));
        assert_slope_invariant(&grid);

        for expected_h in 1..=8 {
            let (h, count) = grid.raise_vertex(64, 64);
            assert_eq!(h, expected_h);
            assert!(count >= 1);
        }
        assert_eq!(grid.raise_vertex(64, 64), (8, 0));
        assert_slope_invariant(&grid);

        for expected_h in (0..8).rev() {
            let (h, count) = grid.lower_vertex(0, 0);
            assert_eq!(h, expected_h);
            assert!(count >= 1);
        }
        assert_eq!(grid.lower_vertex(0, 0), (0, 0));
        assert_slope_invariant(&grid);

        for expected_h in (0..8).rev() {
            let (h, count) = grid.lower_vertex(64, 64);
            assert_eq!(h, expected_h);
            assert!(count >= 1);
        }
        assert_eq!(grid.lower_vertex(64, 64), (0, 0));
        assert_slope_invariant(&grid);
    }

    #[test]
    fn tile_compiler_flat_slope_coastal_and_permanent_rock() {
        let mut grid = TerrainGrid::new();

        // Elevated flat tile h=(1,1,1,1) -> terrain 0x0f, height 0
        grid.heightmap[vidx(2, 2)] = 1;
        grid.heightmap[vidx(3, 2)] = 1;
        grid.heightmap[vidx(3, 3)] = 1;
        grid.heightmap[vidx(2, 3)] = 1;
        grid.tile_visits[tile_idx(2, 2)] = 42;
        grid.compile_tiles(2, 2, 2, 2);
        assert_eq!(grid.tile_terrain[tile_idx(2, 2)], 0x0f);
        assert_eq!(grid.tile_height[tile_idx(2, 2)], 0);
        assert_eq!(grid.tile_visits[tile_idx(2, 2)], 0);

        // Coastal slope h=(1,0,0,0) -> terrain 0x11, height 0
        grid.heightmap[vidx(5, 5)] = 1;
        grid.compile_tiles(5, 5, 5, 5);
        assert_eq!(grid.tile_terrain[tile_idx(5, 5)], 0x11);
        assert_eq!(grid.tile_height[tile_idx(5, 5)], 0);

        // Inland slope h=(2,1,1,1) -> terrain 0x01, height 1
        grid.heightmap[vidx(8, 8)] = 2;
        grid.heightmap[vidx(9, 8)] = 1;
        grid.heightmap[vidx(9, 9)] = 1;
        grid.heightmap[vidx(8, 9)] = 1;
        grid.compile_tiles(8, 8, 8, 8);
        assert_eq!(grid.tile_terrain[tile_idx(8, 8)], 0x01);
        assert_eq!(grid.tile_height[tile_idx(8, 8)], 1);

        // Permanent rock 0x2f preserved above water (even at coastal slope), cleared when submerged
        grid.tile_terrain[tile_idx(5, 5)] = 0x2f;
        grid.tile_object[tile_idx(5, 5)] = 0x32;
        grid.compile_tiles(5, 5, 5, 5);
        assert_eq!(grid.tile_terrain[tile_idx(5, 5)], 0x2f);
        assert_eq!(grid.tile_height[tile_idx(5, 5)], 0);
        assert_eq!(grid.tile_object[tile_idx(5, 5)], 0x32);

        // Peak rock at h=(8,8,8,8) retains height 8
        grid.heightmap[vidx(12, 12)] = 8;
        grid.heightmap[vidx(13, 12)] = 8;
        grid.heightmap[vidx(13, 13)] = 8;
        grid.heightmap[vidx(12, 13)] = 8;
        grid.tile_terrain[tile_idx(12, 12)] = 0x2f;
        grid.compile_tiles(12, 12, 12, 12);
        assert_eq!(grid.tile_terrain[tile_idx(12, 12)], 0x2f);
        assert_eq!(grid.tile_height[tile_idx(12, 12)], 8);

        // Submerge rock at (5,5) to (0,0,0,0) -> cleared to 0x00 and object cleared
        grid.heightmap[vidx(5, 5)] = 0;
        grid.compile_tiles(5, 5, 5, 5);
        assert_eq!(grid.tile_terrain[tile_idx(5, 5)], 0x00);
        assert_eq!(grid.tile_height[tile_idx(5, 5)], 0);
        assert_eq!(grid.tile_object[tile_idx(5, 5)], 0x00);

        // Secondary rock 0x30, swamp 0x35, scorched 0x42 cleared on compile
        grid.tile_terrain[tile_idx(2, 2)] = 0x30;
        grid.compile_tiles(2, 2, 2, 2);
        assert_eq!(grid.tile_terrain[tile_idx(2, 2)], 0x0f);
        grid.tile_terrain[tile_idx(2, 2)] = 0x35;
        grid.compile_tiles(2, 2, 2, 2);
        assert_eq!(grid.tile_terrain[tile_idx(2, 2)], 0x0f);
        grid.tile_terrain[tile_idx(2, 2)] = 0x42;
        grid.compile_tiles(2, 2, 2, 2);
        assert_eq!(grid.tile_terrain[tile_idx(2, 2)], 0x0f);

        // Edge vertex (64,64) compile_dirty updates tile (63,63)
        grid.reset_dirty_bbox();
        assert_eq!(grid.raise_vertex(64, 64), (1, 1));
        assert_eq!(grid.compile_dirty(), Some((63, 63, 63, 63)));
        assert_eq!(grid.tile_terrain[tile_idx(63, 63)], 0x14);
        assert_eq!(grid.compile_dirty(), None);
    }

    #[test]
    fn flatland_evaluator_star_rocks_and_castle() {
        let mut grid = TerrainGrid::new();
        let center = tile_idx(20, 20) as u16;

        // Water center is invalid
        assert_eq!(grid.eval_flatland(Side::Good, center).score, 0);

        // 1 flat center -> 50 + 15 = 65
        grid.tile_terrain[center as usize] = 0x0f;
        let eval = grid.eval_flatland(Side::Good, center);
        assert_eq!(eval.score, 65);
        assert!(eval.has_unclaimed_flat);
        assert_eq!(eval.castle_wall_count, 0);

        // Owned farm only -> score 65, has_unclaimed_flat false
        grid.tile_terrain[center as usize] = 0x1f;
        let eval = grid.eval_flatland(Side::Good, center);
        assert_eq!(eval.score, 65);
        assert!(!eval.has_unclaimed_flat);

        // 0x2f rocks subtract 15 each: 2 rocks -> 35 (viable), 3 rocks -> 20 (<35 => 0)
        grid.tile_terrain[(center as i16 + SPIRAL_25[1]) as usize] = 0x2f;
        grid.tile_terrain[(center as i16 + SPIRAL_25[2]) as usize] = 0x2f;
        assert_eq!(grid.eval_flatland(Side::Good, center).score, 35);
        grid.tile_terrain[(center as i16 + SPIRAL_25[3]) as usize] = 0x2f;
        assert_eq!(grid.eval_flatland(Side::Good, center).score, 0);

        // 5x5 flat -> 17-tile star all flat -> 305 -> 3050 Castle
        grid.clear();
        for dy in -2i16..=2 {
            for dx in -2i16..=2 {
                let idx = tile_idx((20 + dx) as usize, (20 + dy) as usize);
                grid.tile_terrain[idx] = 0x0f;
            }
        }
        assert_eq!(grid.eval_flatland(Side::Evil, center).score, 3050);

        // Castle wall counting when center object is 0x2a
        grid.tile_object[center as usize] = 0x2a;
        for &delta in &SPIRAL_25[1..5] {
            grid.tile_object[(center as i16 + delta) as usize] = 0x2c;
        }
        for &delta in &SPIRAL_25[5..9] {
            grid.tile_object[(center as i16 + delta) as usize] = 0x29;
        }
        let castle_eval = grid.eval_flatland(Side::Evil, center);
        assert_eq!(castle_eval.score, 3050);
        assert_eq!(castle_eval.castle_wall_count, 9);

        // Overlapping enemy/competing building returns 0
        grid.tile_object[center as usize] = 0x00;
        grid.tile_object[(center as i16 + SPIRAL_25[1]) as usize] = 0x21;
        assert_eq!(grid.eval_flatland(Side::Good, center).score, 0);

        // check_walkable blocks X-wrap across 63 <-> 0 and classifies rock/water/land
        let right_edge = tile_idx(63, 10) as u16;
        let left_edge = tile_idx(0, 10) as u16;
        assert_eq!(grid.check_walkable(right_edge, 1), 1);
        assert_eq!(grid.check_walkable(right_edge, 2), 1);
        assert_eq!(grid.check_walkable(right_edge, 65), 1);
        assert_eq!(grid.check_walkable(left_edge, -1), 1);
        assert_eq!(grid.check_walkable(left_edge, -2), 1);
        assert_eq!(grid.check_walkable(left_edge, 63), 1);
        assert_eq!(grid.check_walkable(left_edge, -65), 1);
        assert_eq!(grid.check_walkable(tile_idx(0, 0) as u16, -64), 1);
        assert_eq!(grid.check_walkable(tile_idx(63, 63) as u16, 64), 1);
        assert_eq!(grid.check_walkable(center, 0), 0);
        assert_eq!(grid.check_walkable(tile_idx(0, 0) as u16, 0), 3);
        grid.tile_terrain[tile_idx(21, 20)] = 0x2f;
        assert_eq!(grid.check_walkable(center, 1), 2);
        // Secondary rocks, swamp, and scorched tiles are passable (0)
        grid.tile_terrain[tile_idx(21, 20)] = 0x30;
        assert_eq!(grid.check_walkable(center, 1), 0);
        grid.tile_terrain[tile_idx(21, 20)] = 0x35;
        assert_eq!(grid.check_walkable(center, 1), 0);
        grid.tile_terrain[tile_idx(21, 20)] = 0x42;
        assert_eq!(grid.check_walkable(center, 1), 0);
    }

    #[test]
    fn worldgen_deterministic_from_seed() {
        let mut g1 = TerrainGrid::new();
        let mut p1 = Prng::new(0x24df);
        g1.generate_world(&mut p1);

        let mut g2 = TerrainGrid::new();
        let mut p2 = Prng::new(0x24df);
        g2.generate_world(&mut p2);

        assert_eq!(p1, p2);
        assert_eq!(g1.heightmap, g2.heightmap);
        assert_eq!(g1.tile_terrain, g2.tile_terrain);
        assert_eq!(g1.tile_height, g2.tile_height);
        assert_eq!(g1.tile_object, g2.tile_object);

        assert_slope_invariant(&g1);
        let max_h = *g1.heightmap.iter().max().unwrap();
        assert!(
            (1..=6).contains(&max_h),
            "expected max_h in 1..=6, got {max_h}"
        );
        assert!(g1.tile_terrain.iter().any(|&t| t != 0x00));
        assert!(g1.tile_terrain.iter().any(|&t| (0x2f..=0x31).contains(&t)));
        assert!(g1.tile_object.iter().any(|&o| (0x32..=0x34).contains(&o)));
    }
}
