//! Raster sampling of schema §2.1 in f64, exact operation order (WorldForger matches it).

use crate::heightfield::TerrainSpec;

/// The exported grid: spec plus heights relative to the datum (row-major, f32 as in the payload).
#[derive(Clone, Copy)]
pub struct Grid<'a> {
    pub ox: f64,
    pub oz: f64,
    pub spacing: f64,
    pub cols: u32,
    pub rows: u32,
    pub heights: &'a [f32],
}

impl<'a> Grid<'a> {
    pub fn new(spec: &TerrainSpec, heights: &'a [f32]) -> Self {
        assert_eq!(heights.len(), spec.sample_count(), "height raster does not match the spec");
        Self { ox: spec.origin[0] as f64, oz: spec.origin[2] as f64, spacing: spec.spacing as f64, cols: spec.columns, rows: spec.rows, heights }
    }

    #[inline]
    fn h(&self, i: u32, j: u32) -> f64 {
        self.heights[(j * self.cols + i) as usize] as f64
    }

    /// Bilinear height and squared gradient (slope as tan²), §2.1.
    pub fn height_g2(&self, x: f64, z: f64) -> (f64, f64) {
        let mut u = (x - self.ox) / self.spacing - 0.5;
        let mut v = (z - self.oz) / self.spacing - 0.5;
        u = u.clamp(0.0, (self.cols - 1) as f64);
        v = v.clamp(0.0, (self.rows - 1) as f64);
        let i0 = u.floor().min((self.cols - 2) as f64);
        let j0 = v.floor().min((self.rows - 2) as f64);
        let fx = u - i0;
        let fz = v - j0;
        let (i, j) = (i0 as u32, j0 as u32);
        let (h00, h10, h01, h11) = (self.h(i, j), self.h(i + 1, j), self.h(i, j + 1), self.h(i + 1, j + 1));
        let a = h00 + (h10 - h00) * fx;
        let b = h01 + (h11 - h01) * fx;
        let h = a + (b - a) * fz;
        let gx = ((h10 - h00) + ((h11 - h01) - (h10 - h00)) * fz) / self.spacing;
        let gz = (b - a) / self.spacing;
        (h, gx * gx + gz * gz)
    }

    /// Nearest-sample index, §2.1: `clamp(floor((x − ox)/spacing), 0, cols − 1)`.
    #[inline]
    pub fn nearest(&self, x: f64, z: f64) -> (u32, u32) {
        let i = ((x - self.ox) / self.spacing).floor().clamp(0.0, (self.cols - 1) as f64) as u32;
        let j = ((z - self.oz) / self.spacing).floor().clamp(0.0, (self.rows - 1) as f64) as u32;
        (i, j)
    }

    #[inline]
    pub fn index(&self, i: u32, j: u32) -> usize {
        (j * self.cols + i) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilinear_and_gradient() {
        // 3 × 2 grid at 4 studs, origin (0, 0): h = 2·i + 10·j.
        let hs = [0.0, 2.0, 4.0, 10.0, 12.0, 14.0];
        let g = Grid { ox: 0.0, oz: 0.0, spacing: 4.0, cols: 3, rows: 2, heights: &hs };
        let (h, g2) = g.height_g2(2.0, 2.0); // sample (0, 0) centre
        assert_eq!(h, 0.0);
        assert_eq!(g2, (0.5f64 * 0.5) + (2.5 * 2.5));
        let (h, _) = g.height_g2(4.0, 4.0); // halfway between all four of the first quad
        assert_eq!(h, 6.0);
        // Clamped outside, and the last row/column uses the last quad.
        assert_eq!(g.height_g2(-50.0, -50.0).0, 0.0);
        assert_eq!(g.height_g2(100.0, 100.0).0, 14.0);
        assert_eq!(g.nearest(11.99, 7.99), (2, 1));
        assert_eq!(g.nearest(-1.0, 100.0), (0, 1));
    }
}
