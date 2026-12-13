//! Page-tile cache: renders pages at a *tile* granularity off the UI thread.
//!
//! Design (mirrors what makes Edge's viewer feel instant):
//!
//! * The visible band of the document is covered by [`TILE`]×[`TILE`] pixel
//!   tiles keyed `(page, tile_x, tile_y, scale)`.
//! * The UI thread only ever *schedules* renders (a flume channel) and
//!   *blits* finished RGBA buffers — zero pdfium calls on the UI thread
//!   after a page's first paint.
//! * An LRU caps cached RGBA tiles; the app configures a 32 MiB budget.
//!   Eviction happens on the worker side so the UI never stalls on a free().
//! * Scales are snapped to a ladder (½, ⅔, 1, 1½, 2 …) so a tile rendered
//!   for zoom 1.00 also serves 1.03 without a re-render.

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::Arc;

use parking_lot::RwLock;

/// Edge of a tile in CSS-pixels *at the tile's render scale*.
pub const TILE: u32 = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileKey {
    pub page: u32,
    pub tx: u32,
    pub ty: u32,
    /// Index into the scale ladder, not the raw zoom.
    pub scale_step: u8,
}

impl TileKey {
    /// Document-space origin (in px at ladder scale) of this tile.
    pub fn origin(&self) -> (f32, f32) {
        (self.tx as f32 * TILE as f32, self.ty as f32 * TILE as f32)
    }
}

#[derive(Debug)]
pub struct RenderedTile {
    pub key: TileKey,
    /// Width/height in *this tile's* pixels; edge tiles are cropped.
    pub width: u32,
    pub height: u32,
    /// Premultiplied-none, straight RGBA8.
    pub rgba: Arc<Vec<u8>>,
}

/// The zoom ladder. Snapping avoids tile invalidation on every frame of a
/// pinch-zoom animation: intermediate zooms are nearest-neighbour scaled
/// (cheap GPU texture stretch) and re-snap when the gesture settles.
pub fn snap_scale(zoom: f32) -> u8 {
    // Steps: 0.25 0.35 0.5 0.75 1.0 1.25 1.5 2.0 3.0 4.0 6.0
    const LADDER: [f32; 11] = [0.25, 0.3535, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0];
    let mut best = 0;
    let mut best_err = f32::INFINITY;
    for (i, s) in LADDER.iter().enumerate() {
        let err = (zoom - s).abs();
        if err < best_err {
            best_err = err;
            best = i as u8;
        }
    }
    best
}

pub fn ladder_scale(step: u8) -> f32 {
    const LADDER: [f32; 11] = [0.25, 0.3535, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0];
    LADDER[step as usize % LADDER.len()]
}

/// A tile the UI wants painted. Workers pull these.
#[derive(Debug)]
pub enum Job {
    Render {
        key: TileKey,
        page_w: u32,
        page_h: u32,
        preview: bool,
    },
    /// Internal: stop everything (document closed).
    Drain,
}

/// Finished work handed back to the UI thread.
#[derive(Debug)]
pub enum Done {
    Ready(RenderedTile),
    Failed { key: TileKey, reason: String },
}

pub struct TileCache {
    /// scale_step -> (key -> tile)
    store: RwLock<HashMap<u8, HashMap<TileKey, Arc<RenderedTile>>>>,
    /// LRU order (front = oldest). Guarded by `store`'s write lock.
    lru: RwLock<Vec<TileKey>>,
    budget_bytes: usize,
    pub bytes_used: RwLock<usize>,
}

impl TileCache {
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            store: RwLock::new(HashMap::new()),
            lru: RwLock::new(Vec::new()),
            budget_bytes,
            bytes_used: RwLock::new(0),
        }
    }

    pub fn get(&self, key: &TileKey) -> Option<Arc<RenderedTile>> {
        self.store.read().get(&key.scale_step)?.get(key).cloned()
    }

    pub fn insert(&self, tile: RenderedTile) {
        let key = tile.key;
        let size = tile.rgba.len();
        let tile = Arc::new(tile);
        {
            let mut store = self.store.write();
            store.entry(key.scale_step).or_default().insert(key, tile);
            let mut used = self.bytes_used.write();
            *used += size;
        }
        self.lru.write().push(key);
        self.evict_locked();
    }

    pub fn clear(&self) {
        let mut store = self.store.write();
        store.clear();
        self.lru.write().clear();
        *self.bytes_used.write() = 0;
    }

    pub fn bytes_used(&self) -> usize {
        *self.bytes_used.read()
    }

    pub fn budget_bytes(&self) -> usize {
        self.budget_bytes
    }

    /// Drop tiles at scale steps far from `current` — during a pinch the
    /// intermediate states are garbage the moment the gesture ends.
    pub fn purge_far_scales(&self, current_step: u8) {
        self.purge_scales(&[current_step]);
    }

    pub fn purge_scales(&self, current_steps: &[u8]) {
        let mut store = self.store.write();
        let dead: Vec<u8> = store
            .keys()
            .copied()
            .filter(|scale| {
                !current_steps
                    .iter()
                    .any(|step| (*scale).abs_diff(*step) <= 1)
            })
            .collect();
        for s in dead {
            if let Some(map) = store.remove(&s) {
                for (k, t) in map {
                    *self.bytes_used.write() -= t.rgba.len();
                    let _ = k;
                }
            }
        }
        self.lru
            .write()
            .retain(|k| store.contains_key(&k.scale_step));
    }

    fn evict_locked(&self) {
        let mut lru = self.lru.write();
        let mut used = self.bytes_used.write();
        while *used > self.budget_bytes {
            let Some(victim) = lru.first().copied() else {
                break;
            };
            lru.remove(0);
            let mut store = self.store.write();
            let mut freed = 0;
            if let Some(map) = store.get_mut(&victim.scale_step) {
                if let Some(tile) = map.remove(&victim) {
                    freed = tile.rgba.len();
                }
            }
            *used -= freed;
            if freed == 0 {
                // Entry vanished concurrently; avoid spinning.
                break;
            }
        }
    }
}

/// Tile-grid geometry for one page at one ladder scale.
#[derive(Debug, Clone, Copy)]
pub struct PageTileGrid {
    pub page: u32,
    pub scale_step: u8,
    pub scale: f32,
    /// Page size in px at this scale.
    pub w: u32,
    pub h: u32,
    pub cols: u32,
    pub rows: u32,
}

impl PageTileGrid {
    pub fn new(page: u32, page_w_pt: f32, page_h_pt: f32, zoom: f32) -> Self {
        let scale_step = snap_scale(zoom);
        let scale = ladder_scale(scale_step);
        let w = ((page_w_pt * scale).ceil() as u32).max(1);
        let h = ((page_h_pt * scale).ceil() as u32).max(1);
        Self {
            page,
            scale_step,
            scale,
            w,
            h,
            cols: w.div_ceil(TILE),
            rows: h.div_ceil(TILE),
        }
    }

    /// All tiles overlapping the rectangle (in px at this scale).
    pub fn tiles_in(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> Vec<TileKey> {
        let mut out = Vec::new();
        let c0 = (x0 / TILE).min(self.cols.saturating_sub(1));
        let r0 = (y0 / TILE).min(self.rows.saturating_sub(1));
        let c1 = (x1 / TILE).min(self.cols.saturating_sub(1));
        let r1 = (y1 / TILE).min(self.rows.saturating_sub(1));
        for ty in r0..=r1 {
            for tx in c0..=c1 {
                out.push(TileKey {
                    page: self.page,
                    tx,
                    ty,
                    scale_step: self.scale_step,
                });
            }
        }
        out
    }

    /// Full-page tile list (used when pre-rendering the next page).
    pub fn all_tiles(&self) -> Vec<TileKey> {
        self.tiles_in(0, 0, self.w.saturating_sub(1), self.h.saturating_sub(1))
    }
}

/// LRU helper re-exported for tests.
#[allow(dead_code)]
pub type LruList = Vec<TileKey>;

#[allow(dead_code)]
pub fn dummy_key(page: u32, tx: u32, ty: u32, scale_step: u8) -> TileKey {
    TileKey {
        page,
        tx,
        ty,
        scale_step,
    }
}

#[allow(dead_code)]
pub fn tile_bytes(w: u32, h: u32) -> Option<NonZeroU64> {
    NonZeroU64::new(w as u64 * h as u64 * 4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    fn rgba_of(len: usize) -> Arc<Vec<u8>> {
        Arc::new(vec![0u8; len])
    }

    #[test]
    fn scale_snapping_is_stable() {
        assert_eq!(snap_scale(1.0), snap_scale(0.99));
        assert_eq!(snap_scale(1.0), snap_scale(1.02));
        assert_eq!(snap_scale(5.9), 10); // snaps to the 6.0 step
        assert_ne!(snap_scale(0.4), snap_scale(0.5));
    }

    #[test]
    fn grid_covers_page() {
        let g = PageTileGrid::new(0, 595.0, 842.0, 1.0);
        assert_eq!(g.cols, 2, "595px @1x needs 2 tiles of 512");
        assert_eq!(g.rows, 2);
        let tiles = g.all_tiles();
        assert_eq!(tiles.len(), 4);
        assert!(tiles.contains(&dummy_key(0, 0, 0, g.scale_step)));
    }

    #[test]
    fn viewport_can_select_tiles_without_enumerating_full_page() {
        let g = PageTileGrid::new(0, 100_000.0, 100_000.0, 1.0);
        let visible = g.tiles_in(0, 0, TILE - 1, TILE - 1);
        assert_eq!(visible, vec![dummy_key(0, 0, 0, g.scale_step)]);
    }

    #[test]
    fn cache_evicts_over_budget() {
        let cache = TileCache::new(1024 * 1024); // 1 MiB
        let mut expected = HashSet::new();
        for i in 0..8u32 {
            let key = dummy_key(0, i, 0, 4);
            cache.insert(RenderedTile {
                key,
                width: 512,
                height: 256, // 512*256*4 = 512 KiB each
                rgba: rgba_of(512 * 256 * 4),
            });
            if i >= 6 {
                expected.insert(key);
            }
        }
        // budget 1 MiB -> only the newest ~2 tiles survive
        assert!(cache.bytes_used() <= 1024 * 1024);
        assert!(
            cache.get(&dummy_key(0, 0, 0, 4)).is_none(),
            "oldest evicted"
        );
        assert!(cache.get(&dummy_key(0, 7, 0, 4)).is_some(), "newest kept");
        let _ = expected;
    }

    #[test]
    fn purge_far_scales_drops_distant_steps() {
        let cache = TileCache::new(64 * 1024 * 1024);
        for step in [0u8, 4, 10] {
            cache.insert(RenderedTile {
                key: dummy_key(0, 0, 0, step),
                width: 8,
                height: 8,
                rgba: rgba_of(8 * 8 * 4),
            });
        }
        cache.purge_far_scales(4);
        assert!(cache.get(&dummy_key(0, 0, 0, 0)).is_none());
        assert!(cache.get(&dummy_key(0, 0, 0, 4)).is_some());
        assert!(cache.get(&dummy_key(0, 0, 0, 10)).is_none());
    }

    #[test]
    fn purge_scales_keeps_preview_and_target_bands() {
        let cache = TileCache::new(64 * 1024 * 1024);
        for step in [1u8, 2, 3, 5, 6, 7, 9] {
            cache.insert(RenderedTile {
                key: dummy_key(0, 0, 0, step),
                width: 8,
                height: 8,
                rgba: rgba_of(8 * 8 * 4),
            });
        }
        cache.purge_scales(&[2, 6]);
        for step in [1u8, 2, 3, 5, 6, 7] {
            assert!(cache.get(&dummy_key(0, 0, 0, step)).is_some());
        }
        assert!(cache.get(&dummy_key(0, 0, 0, 9)).is_none());
    }
}
