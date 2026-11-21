//! Copy-on-write tiled rasters.
//!
//! A raster is a grid of 32×32 tiles held in `Arc`s. Cloning a raster copies
//! only tile pointers, and the first write to a shared tile copies that tile.
//! Document snapshots for undo are therefore cheap and retain only the tiles
//! that actually changed.

use std::sync::Arc;

use crate::heightfield::Rect;

pub const TILE: u32 = 32;
const TA: usize = (TILE * TILE) as usize;

#[derive(Clone)]
pub struct TiledRaster<T: Copy> {
    cols: u32,
    rows: u32,
    tx: u32,
    ty: u32,
    tiles: Vec<Arc<[T; TA]>>,
}

impl<T: Copy + PartialEq + std::fmt::Debug> std::fmt::Debug for TiledRaster<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TiledRaster({}x{})", self.cols, self.rows)
    }
}

impl<T: Copy + PartialEq> TiledRaster<T> {
    pub fn new(cols: u32, rows: u32, fill: T) -> Self {
        let tx = cols.div_ceil(TILE);
        let ty = rows.div_ceil(TILE);
        let shared = Arc::new([fill; TA]);
        Self { cols, rows, tx, ty, tiles: vec![shared; (tx * ty) as usize] }
    }

    /// Builds from a row-major slice of `cols * rows` values.
    pub fn from_slice(cols: u32, rows: u32, data: &[T]) -> Self {
        assert_eq!(data.len(), cols as usize * rows as usize);
        let mut r = Self::new(cols, rows, data[0]);
        r.update_rect(Rect { x0: 0, y0: 0, x1: cols, y1: rows }, |i, j, v| *v = data[j as usize * cols as usize + i as usize]);
        r
    }

    pub fn dims(&self) -> (u32, u32) {
        (self.cols, self.rows)
    }

    #[inline]
    fn loc(&self, i: u32, j: u32) -> (usize, usize) {
        let t = (j / TILE) * self.tx + i / TILE;
        let o = (j % TILE) * TILE + i % TILE;
        (t as usize, o as usize)
    }

    #[inline]
    pub fn get(&self, i: u32, j: u32) -> T {
        let (t, o) = self.loc(i, j);
        self.tiles[t][o]
    }

    pub fn set(&mut self, i: u32, j: u32, v: T) {
        let (t, o) = self.loc(i, j);
        Arc::make_mut(&mut self.tiles[t])[o] = v;
    }

    /// Calls `f(i, j, &mut value)` for every cell in `rect`, copying each touched tile once.
    pub fn update_rect(&mut self, rect: Rect, mut f: impl FnMut(u32, u32, &mut T)) {
        let rect = rect.intersect(Rect { x0: 0, y0: 0, x1: self.cols, y1: self.rows });
        if rect.is_empty() {
            return;
        }
        for ty in rect.y0 / TILE..=(rect.y1 - 1) / TILE {
            for tx in rect.x0 / TILE..=(rect.x1 - 1) / TILE {
                let tile = Arc::make_mut(&mut self.tiles[(ty * self.tx + tx) as usize]);
                let (bx, by) = (tx * TILE, ty * TILE);
                for j in rect.y0.max(by)..rect.y1.min(by + TILE) {
                    for i in rect.x0.max(bx)..rect.x1.min(bx + TILE) {
                        f(i, j, &mut tile[((j - by) * TILE + (i - bx)) as usize]);
                    }
                }
            }
        }
    }

    /// Appends the values of `rect` (row-major) to `out`.
    pub fn read_rect_into(&self, rect: Rect, out: &mut Vec<T>) {
        out.reserve(rect.width() as usize * rect.height() as usize);
        for j in rect.y0..rect.y1 {
            for i in rect.x0..rect.x1 {
                out.push(self.get(i, j));
            }
        }
    }

    pub fn read_rect(&self, rect: Rect) -> Vec<T> {
        let mut v = Vec::new();
        self.read_rect_into(rect, &mut v);
        v
    }

    pub fn to_vec(&self) -> Vec<T> {
        self.read_rect(Rect { x0: 0, y0: 0, x1: self.cols, y1: self.rows })
    }

    /// Sets every cell to `v`, sharing a single tile.
    pub fn fill(&mut self, v: T) {
        // Keep storage (and therefore change tracking) untouched when nothing would change.
        if self.constant_value() != Some(v) {
            *self = Self::new(self.cols, self.rows, v);
        }
    }

    /// `Some(v)` when every cell holds the same value.
    pub fn constant_value(&self) -> Option<T> {
        let v = self.get(0, 0);
        let first = &self.tiles[0];
        // Exact check over valid cells only (padding is never read).
        let all = Rect { x0: 0, y0: 0, x1: self.cols, y1: self.rows };
        let mut same = true;
        for ty in 0..self.ty {
            for tx in 0..self.tx {
                let tile = &self.tiles[(ty * self.tx + tx) as usize];
                if Arc::ptr_eq(tile, first) && tile.iter().all(|x| *x == v) {
                    continue;
                }
                let (bx, by) = (tx * TILE, ty * TILE);
                for j in by..(by + TILE).min(all.y1) {
                    for i in bx..(bx + TILE).min(all.x1) {
                        if tile[((j - by) * TILE + (i - bx)) as usize] != v {
                            same = false;
                        }
                    }
                }
            }
        }
        same.then_some(v)
    }

    pub fn tile_rect(&self, tx: u32, ty: u32) -> Rect {
        Rect { x0: tx * TILE, y0: ty * TILE, x1: ((tx + 1) * TILE).min(self.cols), y1: ((ty + 1) * TILE).min(self.rows) }
    }

    /// Union of tiles whose storage differs from `other` (same dimensions), or the full rect otherwise.
    pub fn changed_rect(&self, other: &Self) -> Option<Rect> {
        if self.dims() != other.dims() {
            return Some(Rect { x0: 0, y0: 0, x1: self.cols, y1: self.rows });
        }
        let mut out: Option<Rect> = None;
        for ty in 0..self.ty {
            for tx in 0..self.tx {
                let k = (ty * self.tx + tx) as usize;
                if !Arc::ptr_eq(&self.tiles[k], &other.tiles[k]) {
                    let r = self.tile_rect(tx, ty);
                    out = Some(out.map_or(r, |o| o.union(r)));
                }
            }
        }
        out
    }

    /// Number of tiles not shared with `other` (bytes = count × tile bytes).
    pub fn unshared_tiles(&self, other: Option<&Self>) -> usize {
        match other {
            Some(o) if o.dims() == self.dims() => {
                self.tiles.iter().zip(&o.tiles).filter(|(a, b)| !Arc::ptr_eq(a, b)).count()
            }
            _ => {
                // Count distinct allocations.
                let mut ptrs: Vec<*const [T; TA]> = self.tiles.iter().map(Arc::as_ptr).collect();
                ptrs.sort();
                ptrs.dedup();
                ptrs.len()
            }
        }
    }

    pub const fn tile_bytes() -> usize {
        TA * std::mem::size_of::<T>()
    }

    pub fn same_storage(&self, other: &Self) -> bool {
        self.dims() == other.dims() && self.tiles.iter().zip(&other.tiles).all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cow_and_change_tracking() {
        let mut a = TiledRaster::new(70, 40, 0.0f32);
        let snap = a.clone();
        a.set(65, 39, 2.0);
        assert_eq!(a.get(65, 39), 2.0);
        assert_eq!(snap.get(65, 39), 0.0, "snapshot unaffected");
        let r = a.changed_rect(&snap).unwrap();
        assert_eq!(r, Rect { x0: 64, y0: 32, x1: 70, y1: 40 });
        assert_eq!(a.unshared_tiles(Some(&snap)), 1);
        assert_eq!(snap.constant_value(), Some(0.0));
        assert_eq!(a.constant_value(), None);
        let v: Vec<f32> = (0..70 * 40).map(|k| k as f32).collect();
        let b = TiledRaster::from_slice(70, 40, &v);
        assert_eq!(b.to_vec(), v);
        assert_eq!(b.read_rect(Rect { x0: 31, y0: 1, x1: 34, y1: 2 }), vec![101.0, 102.0, 103.0]);
    }
}
