//! Instant open: show page 1 first, finish the bookkeeping afterwards.
//!
//! Opening used to parse every page on the UI thread before the first frame,
//! so a 1 500-page book froze the window for seconds. Now a short-lived
//! thread does the work in two steps and talks to the UI over a channel:
//!
//! 1. **First look** — page count, page 0 geometry, metadata, saved ink and a
//!    coarse preview of page 0 (one small tile, a few milliseconds). The UI
//!    swaps it in at once and the render workers start on sharp tiles.
//! 2. **Pages** — the geometry of every page. The UI replaces its provisional
//!    layout (all pages sized like page 0) and keeps the reader's place.
//!
//! Each event carries the generation it belongs to, so opening a second file
//! while the first is still loading simply ignores the stale answers.

use std::path::PathBuf;
use std::sync::Arc;

use pdfium_render::prelude::*;

use super::document::{first_look, gather_page_infos, Document, PageInfo};
use super::render::render_tile;
use super::tile::{ladder_scale, snap_scale, PageTileGrid, RenderedTile};
use crate::ui::gestures::InkStroke;

pub enum OpenEvent {
    First {
        /// Provisional document: every page sized like page 0.
        doc: Document,
        /// Coarse tiles of page 0, ready to paint.
        preview: Vec<RenderedTile>,
        /// Saved annotations, or why they could not be read.
        ink: Result<Vec<InkStroke>, String>,
    },
    /// Measured geometry for every page.
    Pages(Vec<PageInfo>),
    Failed(String),
}

pub type OpenMessage = (u64, OpenEvent);

/// Start loading `path` on a background thread.
pub fn spawn(engine: Arc<Pdfium>, path: PathBuf, generation: u64) -> flume::Receiver<OpenMessage> {
    let (tx, rx) = flume::unbounded();
    let spawned = std::thread::Builder::new()
        .name("pdfium-open".into())
        .spawn({
            let tx = tx.clone();
            move || run(engine.as_ref(), path, generation, &tx)
        });
    if spawned.is_err() {
        let _ = tx.send((
            generation,
            OpenEvent::Failed("Could not start the loader.".into()),
        ));
    }
    rx
}

fn run(engine: &Pdfium, path: PathBuf, generation: u64, tx: &flume::Sender<OpenMessage>) {
    let doc = match engine.load_pdf_from_file(&path, None) {
        Ok(d) => d,
        Err(e) => {
            let _ = tx.send((generation, OpenEvent::Failed(describe_error(&e))));
            return;
        }
    };
    let Some((count, first, meta)) = first_look(&doc) else {
        let _ = tx.send((
            generation,
            OpenEvent::Failed("This PDF has no pages.".into()),
        ));
        return;
    };

    let ink = crate::storage::load_annotations(&path).map_err(|e| e.to_string());
    let preview = preview_tiles(&doc, &first);
    let provisional = Document::provisional(Some(path), count, first, meta);
    if tx
        .send((
            generation,
            OpenEvent::First {
                doc: provisional,
                preview,
                ink,
            },
        ))
        .is_err()
    {
        return; // the app moved on; skip the expensive part
    }

    let _ = tx.send((generation, OpenEvent::Pages(gather_page_infos(&doc))));
}

/// Tiles of page 0 at the coarsest ladder step — the same keys the viewer
/// asks for as its placeholder, so they are painted from the cache directly.
fn preview_tiles(doc: &PdfDocument<'_>, first: &PageInfo) -> Vec<RenderedTile> {
    let step = snap_scale(0.25);
    let grid = PageTileGrid::new(0, first.width_pt, first.height_pt, ladder_scale(step));
    grid.all_tiles()
        .into_iter()
        .filter_map(|key| render_tile(doc, key, grid.w, grid.h, true).ok())
        .collect()
}

fn describe_error(e: &PdfiumError) -> String {
    let text = e.to_string();
    if text.to_lowercase().contains("password") {
        "This PDF is password-protected.".to_owned()
    } else {
        format!("This file could not be read as a PDF ({text}).")
    }
}
