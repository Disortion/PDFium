//! Worker pool that turns tile jobs into RGBA buffers.
//!
//! Threading model: one `flume` channel pair; one OS thread per worker.
//! Each worker keeps its *own* MuPDF document open for the file it is
//! currently rendering. MuPDF contexts are thread-local (every thread
//! clones the process-wide base context and shares its store and lock
//! set), so an independent document handle per worker is exactly the
//! concurrency model the engine wants — no cross-thread sharing, no
//! serialization. The UI thread never blocks on MuPDF; it drains `Done`
//! messages once per frame.
//!
//! If a job arrives for a different file than the worker's open document,
//! the worker reopens — this also makes "follow the scroll position"
//! scheduling trivially safe.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use mupdf::{Colorspace, Device, IRect, Matrix, Pixmap};

use super::tile::{ladder_scale, Done, Job, RenderedTile, TileKey};
use parking_lot::RwLock;

/// Source of the PDF bytes for workers.
#[derive(Clone)]
pub enum Source {
    File(PathBuf),
    /// In-memory bytes (tests, embedded sample).
    Bytes(Arc<Vec<u8>>),
}

pub struct RenderPool {
    pub jobs_tx: flume::Sender<Job>,
    pub done_rx: flume::Receiver<Done>,
    wanted_tiles: Arc<RwLock<HashSet<TileKey>>>,
}

impl RenderPool {
    pub fn spawn(source: Source, workers: usize) -> Self {
        let worker_count = workers.max(1);
        let (jobs_tx, jobs_rx) = flume::bounded::<Job>(worker_count * 2);
        let (done_tx, done_rx) = flume::unbounded::<Done>();
        let wanted_tiles = Arc::new(RwLock::new(HashSet::new()));
        for _ in 0..worker_count {
            let rx = jobs_rx.clone();
            let tx = done_tx.clone();
            let source = source.clone();
            let wanted_tiles = Arc::clone(&wanted_tiles);
            std::thread::Builder::new()
                .name("butterpdf-tile".into())
                .spawn(move || worker_loop(source, rx, tx, wanted_tiles))
                .expect("spawn render worker");
        }
        Self {
            jobs_tx,
            done_rx,
            wanted_tiles,
        }
    }

    pub fn submit(&self, job: Job) -> bool {
        self.jobs_tx.try_send(job).is_ok()
    }

    pub fn set_wanted_tiles(&self, tiles: HashSet<TileKey>) {
        *self.wanted_tiles.write() = tiles;
    }
}

fn worker_loop(
    source: Source,
    jobs: flume::Receiver<Job>,
    done: flume::Sender<Done>,
    wanted_tiles: Arc<RwLock<HashSet<TileKey>>>,
) {
    // One document per worker for the life of the pool: MuPDF renders pages
    // on demand, so an idle handle costs almost nothing (the thread's own
    // context is created lazily on first use).
    let doc: mupdf::Document = match open(&source) {
        Ok(d) => d,
        Err(e) => {
            // Drain jobs, reporting the open failure for each.
            while let Ok(job) = jobs.recv() {
                if let Job::Render { key, .. } = job {
                    let _ = done.send(Done::Failed {
                        key,
                        reason: format!("open: {e}"),
                    });
                } else if matches!(job, Job::Drain) {
                    break;
                }
            }
            return;
        }
    };

    while let Ok(job) = jobs.recv() {
        match job {
            Job::Drain => break,
            Job::Render {
                key,
                page_w,
                page_h,
                preview,
            } => {
                if !wanted_tiles.read().contains(&key) {
                    continue;
                }
                let out = render_tile(&doc, key, page_w, page_h, preview);
                match out {
                    Ok(tile) => {
                        let _ = done.send(Done::Ready(tile));
                    }
                    Err(reason) => {
                        let _ = done.send(Done::Failed { key, reason });
                    }
                }
            }
        }
    }
}

fn open(source: &Source) -> Result<mupdf::Document, mupdf::Error> {
    match source {
        Source::File(path) => crate::core::document::engine_open(path),
        Source::Bytes(b) => mupdf::Document::from_bytes(b.as_slice(), "pdf"),
    }
}

/// Render one tile of the currently open document.
/// `page_w/page_h`: full page size in px at the tile's ladder scale.
///
/// This is the offset-render config rebuilt on MuPDF: the page
/// is run through a draw device under a scale matrix, into a pixmap whose
/// bounding box *is* the tile — MuPDF clips everything outside the pixmap
/// box, so only the tile's pixels are rasterized. The pixmap's samples come
/// out as RGB rows; they are widened to RGBA here.
pub fn render_tile(
    doc: &mupdf::Document,
    key: TileKey,
    page_w: u32,
    page_h: u32,
    _preview: bool,
) -> Result<RenderedTile, String> {
    let _ = ladder_scale(key.scale_step); // scale already baked into page_w/h
    let page = doc
        .load_page(key.page as i32)
        .map_err(|e| format!("page {}: {e}", key.page))?;

    let tile = super::tile::TILE as i32;
    let x0 = key.tx as i32 * tile;
    let y0 = key.ty as i32 * tile;
    let x1 = (x0 + tile).min(page_w as i32);
    let y1 = (y0 + tile).min(page_h as i32);
    if x1 <= x0 || y1 <= y0 {
        return Err(format!("tile {key:?} outside page"));
    }
    let tw = (x1 - x0) as u32;
    let th = (y1 - y0) as u32;

    // Page bounds in points (already rotated by MuPDF); the matrix maps
    // points to the page-sized pixel grid the tile grid was computed for.
    let bounds = page.bounds().map_err(|e| format!("bounds: {e}"))?;
    let bw = bounds.width().max(1.0);
    let bh = bounds.height().max(1.0);
    let ctm = Matrix::new_scale(page_w as f32 / bw, page_h as f32 / bh);

    // The pixmap's bbox *is* the crop: MuPDF's draw device maps device
    // coordinates straight onto pixmap pixels, so the page content that
    // lands in [x0..x1) x [y0..y1) is exactly what the tile sees.
    let cs = Colorspace::device_rgb();
    let rect = IRect { x0, y0, x1, y1 };
    let mut pix = Pixmap::new_with_rect(&cs, rect, false).map_err(|e| format!("pixmap: {e}"))?;
    // The old renderer painted onto a white background; match that so PDFs
    // without an explicit background fill still read as paper.
    pix.clear_with(0xff).map_err(|e| format!("clear: {e}"))?;

    {
        let dev = Device::from_pixmap(&pix).map_err(|e| format!("device: {e}"))?;
        // fz_run_page = contents + annotations + widgets (the old
        // engine's render_annotations(true) equivalent).
        page.run(&dev, &ctm).map_err(|e| format!("render: {e}"))?;
        // Dropping the device closes it, flushing every queued draw.
    }

    let rgba = rgb_to_rgba(&pix, tw, th);
    Ok(RenderedTile {
        key,
        width: tw,
        height: th,
        rgba: Arc::new(rgba),
    })
}

/// Render one whole page, `width_px` wide, to RGBA. Returns the size and the
/// pixels. The Liquid Glass frontend shows a page as one image; the classic
/// viewer renders tiles instead.
pub fn render_page_rgba(
    doc: &mupdf::Document,
    page_index: usize,
    width_px: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let page = doc
        .load_page(page_index as i32)
        .map_err(|e| format!("page {page_index}: {e}"))?;
    let bounds = page.bounds().map_err(|e| format!("bounds: {e}"))?;
    let bw = bounds.width().max(1.0);
    let bh = bounds.height().max(1.0);
    let w = width_px.max(1);
    let h = ((w as f32) * bh / bw).round().max(1.0) as u32;
    let ctm = Matrix::new_scale(w as f32 / bw, h as f32 / bh);
    let cs = Colorspace::device_rgb();
    let rect = IRect {
        x0: 0,
        y0: 0,
        x1: w as i32,
        y1: h as i32,
    };
    let mut pix = Pixmap::new_with_rect(&cs, rect, false).map_err(|e| format!("pixmap: {e}"))?;
    pix.clear_with(0xff).map_err(|e| format!("clear: {e}"))?;
    {
        let dev = Device::from_pixmap(&pix).map_err(|e| format!("device: {e}"))?;
        page.run(&dev, &ctm).map_err(|e| format!("render: {e}"))?;
    }
    Ok((w, h, rgb_to_rgba(&pix, w, h)))
}

/// Widen a pixmap's interleaved RGB samples into RGBA rows.
fn rgb_to_rgba(pix: &Pixmap, w: u32, h: u32) -> Vec<u8> {
    let n = pix.n() as usize;
    let stride = pix.stride() as usize;
    let samples = pix.samples();
    let mut out = Vec::with_capacity((w as usize) * (h as usize) * 4);
    if n == 3 {
        for row in 0..h as usize {
            let line = &samples[row * stride..row * stride + w as usize * 3];
            #[allow(clippy::chunks_exact_to_as_chunks)]
            for px in line.chunks_exact(3) {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
    } else {
        // Defensive: an unexpected channel count still produces a filled
        // tile instead of a panic.
        out.resize((w as usize) * (h as usize) * 4, 255);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_reports_open_failure() {
        let pool = RenderPool::spawn(Source::File(PathBuf::from("/nonexistent/whatever.pdf")), 1);
        let key = TileKey {
            page: 0,
            tx: 0,
            ty: 0,
            scale_step: 4,
        };
        pool.set_wanted_tiles([key].into_iter().collect());
        pool.submit(Job::Render {
            key,
            page_w: 512,
            page_h: 512,
            preview: false,
        });
        match pool
            .done_rx
            .recv_timeout(std::time::Duration::from_secs(20))
        {
            Ok(Done::Failed { key, .. }) => assert_eq!(key.page, 0),
            other => panic!("expected Failed, got {other:?}"),
        }
        pool.submit(Job::Drain);
    }
}
