//! Worker pool that turns tile jobs into RGBA buffers.
//!
//! Threading model: one `flume` channel pair; one OS thread per worker.
//! Each worker keeps its *own* `PdfDocument` open for the file it is
//! currently rendering (pdfium's document handle is not shared across
//! threads, but independent handles for the same file are fine, and the
//! underlying file pages are mapped lazily by the OS). The UI thread never
//! blocks on pdfium; it drains `Done` messages once per frame.
//!
//! If a job arrives for a different file than the worker's open document,
//! the worker reopens — this also makes "follow the scroll position"
//! scheduling trivially safe.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use pdfium_render::prelude::*;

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
    pub fn spawn(engine: Arc<Pdfium>, source: Source, workers: usize) -> Self {
        let worker_count = workers.max(1);
        let (jobs_tx, jobs_rx) = flume::bounded::<Job>(worker_count * 2);
        let (done_tx, done_rx) = flume::unbounded::<Done>();
        let wanted_tiles = Arc::new(RwLock::new(HashSet::new()));
        for _ in 0..worker_count {
            let rx = jobs_rx.clone();
            let tx = done_tx.clone();
            let engine = Arc::clone(&engine);
            let source = source.clone();
            let wanted_tiles = Arc::clone(&wanted_tiles);
            std::thread::Builder::new()
                .name("pdfium-tile".into())
                .spawn(move || worker_loop(engine, source, rx, tx, wanted_tiles))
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
    engine: Arc<Pdfium>,
    source: Source,
    jobs: flume::Receiver<Job>,
    done: flume::Sender<Done>,
    wanted_tiles: Arc<RwLock<HashSet<TileKey>>>,
) {
    // One document per worker for the life of the pool: pdfium renders pages
    // on demand, so an idle handle costs almost nothing.
    let doc: PdfDocument<'_> = match open(engine.as_ref(), &source) {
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

fn open<'e>(engine: &'e Pdfium, source: &'e Source) -> Result<PdfDocument<'e>, PdfiumError> {
    match source {
        Source::File(path) => engine.load_pdf_from_file(path, None),
        Source::Bytes(b) => engine.load_pdf_from_byte_slice(b.as_slice(), None),
    }
}

/// Render one tile of the currently open document.
/// `page_w/page_h`: full page size in px at the tile's ladder scale.
pub fn render_tile(
    doc: &PdfDocument<'_>,
    key: TileKey,
    page_w: u32,
    page_h: u32,
    preview: bool,
) -> Result<RenderedTile, String> {
    let _ = ladder_scale(key.scale_step); // scale already baked into page_w/h
    let page = doc
        .pages()
        .get(key.page as PdfPageIndex)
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

    let mut bitmap = PdfBitmap::empty(tw as Pixels, th as Pixels, PdfBitmapFormat::BGRA)
        .map_err(|e| format!("bitmap: {e}"))?;

    // Whole page at this scale, positioned so our crop lands at (0,0).
    let config = PdfRenderConfig::new()
        .set_target_width(page_w as Pixels)
        .set_target_height(page_h as Pixels)
        .set_origin(-x0, -y0)
        .use_lcd_text_rendering(!preview)
        .render_annotations(true);

    page.render_into_bitmap_with_config(&mut bitmap, &config)
        .map_err(|e| format!("render: {e}"))?;

    let rgba = bitmap.as_rgba_bytes();
    Ok(RenderedTile {
        key,
        width: tw,
        height: th,
        rgba: Arc::new(rgba),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::library;

    #[test]
    fn pool_reports_open_failure() {
        let engine = Arc::new(library::load_bindings().expect("test pdfium"));
        let pool = RenderPool::spawn(
            engine,
            Source::File(PathBuf::from("/nonexistent/whatever.pdf")),
            1,
        );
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
