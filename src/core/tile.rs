//! Page-tile cache: renders pages at a *tile* granularity off the UI thread.
//!
//! Design (mirrors what makes Edge's viewer feel instant):
//!
//! * The visible band of the document is covered by [`TILE`]×[`TILE`] pixel
//!   tiles keyed `(page, tile_x, tile_y, scale)`.
//! * The UI thread only ever *schedules* renders (a flume channel) and
//!   *blits* finished RGBA buffers — zero pdfium calls on the UI thread
//!   after a page's first paint.
//! * A true LRU caps cached RGBA tiles; the budget is live and follows the
//!   memory governor (see `core::memory`).
//! * Scales are snapped to a ladder (½, ⅔, 1, 1½, 2 …) so a tile rendered
//!   for zoom 1.00 also serves 1.03 without a re-render.

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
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

struct Entry {
    tile: Arc<RenderedTile>,
    /// Logical clock value of the last `get`/`insert`; smallest is evicted.
    last_used: AtomicU64,
}

/// Decoded-tile cache with a *live* byte budget.
///
/// Eviction is true least-recently-used: every `get` stamps the tile, so a
/// tile that is on screen right now is never the victim, however old it is.
/// The budget can be changed at any time ([`TileCache::set_budget`]), which
/// is how the memory governor keeps the whole app under its ceiling.
pub struct TileCache {
    store: RwLock<HashMap<TileKey, Entry>>,
    clock: AtomicU64,
    used: AtomicUsize,
    budget: AtomicUsize,
    /// Clock value at the start of the current frame. Tiles stamped after
    /// it were painted (or just inserted) this frame and are never evicted:
    /// a full cache must not throw away what is on screen right now.
    /// 0 = no frame begun yet, nothing is protected.
    frame_floor: AtomicU64,
}

impl TileCache {
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            store: RwLock::new(HashMap::new()),
            clock: AtomicU64::new(0),
            used: AtomicUsize::new(0),
            budget: AtomicUsize::new(budget_bytes),
            frame_floor: AtomicU64::new(0),
        }
    }

    /// Start a frame: everything `get` or `insert`ed from now on is
    /// protected from eviction until the next call.
    pub fn begin_frame(&self) {
        let now = self.clock.load(Ordering::Relaxed);
        self.frame_floor.store(now, Ordering::Relaxed);
    }

    /// Is this tile cached? Unlike `get`, does not count as a use, so
    /// bookkeeping passes cannot disturb the eviction order.
    pub fn contains(&self, key: &TileKey) -> bool {
        self.store.read().contains_key(key)
    }

    fn tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn get(&self, key: &TileKey) -> Option<Arc<RenderedTile>> {
        let store = self.store.read();
        let entry = store.get(key)?;
        entry.last_used.store(self.tick(), Ordering::Relaxed);
        Some(Arc::clone(&entry.tile))
    }

    pub fn insert(&self, tile: RenderedTile) {
        let key = tile.key;
        let size = tile.rgba.len();
        let entry = Entry {
            tile: Arc::new(tile),
            last_used: AtomicU64::new(self.tick()),
        };
        {
            let mut store = self.store.write();
            if let Some(old) = store.insert(key, entry) {
                self.used.fetch_sub(old.tile.rgba.len(), Ordering::Relaxed);
            }
            self.used.fetch_add(size, Ordering::Relaxed);
        }
        self.trim_to(self.budget_bytes());
    }

    pub fn clear(&self) {
        self.store.write().clear();
        self.used.store(0, Ordering::Relaxed);
    }

    pub fn bytes_used(&self) -> usize {
        self.used.load(Ordering::Relaxed)
    }

    pub fn budget_bytes(&self) -> usize {
        self.budget.load(Ordering::Relaxed)
    }

    /// Change the budget and evict immediately if the cache is now over it.
    pub fn set_budget(&self, bytes: usize) {
        self.budget.store(bytes, Ordering::Relaxed);
        self.trim_to(bytes);
    }

    /// Evict least-recently-used tiles until at most `limit` bytes remain.
    pub fn trim_to(&self, limit: usize) {
        if self.bytes_used() <= limit {
            return;
        }
        let floor = self.frame_floor.load(Ordering::Relaxed);
        let mut store = self.store.write();
        while self.used.load(Ordering::Relaxed) > limit {
            let victim = store
                .iter()
                .filter(|(_, e)| floor == 0 || e.last_used.load(Ordering::Relaxed) <= floor)
                .min_by_key(|(_, e)| e.last_used.load(Ordering::Relaxed))
                .map(|(k, _)| *k);
            let Some(victim) = victim else { break };
            if let Some(e) = store.remove(&victim) {
                self.used.fetch_sub(e.tile.rgba.len(), Ordering::Relaxed);
            }
        }
    }

    /// Drop tiles at scale steps far from `current` — during a pinch the
    /// intermediate states are garbage the moment the gesture ends.
    pub fn purge_far_scales(&self, current_step: u8) {
        self.purge_scales(&[current_step]);
    }

    pub fn purge_scales(&self, current_steps: &[u8]) {
        let mut store = self.store.write();
        store.retain(|k, e| {
            let keep = current_steps
                .iter()
                .any(|step| k.scale_step.abs_diff(*step) <= 1);
            if !keep {
                self.used.fetch_sub(e.tile.rgba.len(), Ordering::Relaxed);
            }
            keep
        });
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
    fn tiles_used_this_frame_survive_eviction() {
        let cache = TileCache::new(1024 * 1024); // 1 MiB
        let tile = |i: u32| RenderedTile {
            key: dummy_key(0, i, 0, 4),
            width: 512,
            height: 256, // 512 KiB
            rgba: rgba_of(512 * 256 * 4),
        };
        cache.insert(tile(0));
        cache.insert(tile(1));
        cache.begin_frame();
        // Tile 0 is on screen this frame; tile 1 is not touched.
        assert!(cache.get(&dummy_key(0, 0, 0, 4)).is_some());
        assert!(cache.contains(&dummy_key(0, 1, 0, 4)));
        cache.insert(tile(2));
        assert!(cache.contains(&dummy_key(0, 0, 0, 4)), "painted tile kept");
        assert!(!cache.contains(&dummy_key(0, 1, 0, 4)), "idle tile evicted");
        assert!(cache.contains(&dummy_key(0, 2, 0, 4)));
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
