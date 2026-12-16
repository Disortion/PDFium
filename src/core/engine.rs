//! The PDF engine: MuPDF, statically compiled into the binary.
//!
//! With pdfium the app dlopened a shared library beside the executable;
//! with MuPDF the engine (and its third-party stack: FreeType, HarfBuzz,
//! OpenJPEG, ...) is built from source into the program itself by
//! `mupdf-sys` at `cargo build` time. There is nothing to find, load or
//! ship at runtime — the viewer is a single executable, still without any
//! admin rights.
//!
//! MuPDF threading model (a good fit for this app's worker pools):
//!
//! * every thread that touches MuPDF gets its own *cloned context* from the
//!   process-wide base context — the crate does this automatically behind
//!   `context()`, so no handle needs to be threaded through the app;
//! * a context family shares one store (decoded fonts/glyphs/images) and
//!   one lock set, so the render workers, the loader thread and the text
//!   row fetcher all run truly concurrently without serializing;
//! * contexts are dropped with their thread, so a worker exiting cleans
//!   up after itself.
//!
//! The only process-wide knob is the MuPDF store size, which
//! [`load_engine`] pins before the first context exists (see the memory
//! budget in `core::memory`: the tile cache gets the big share of RAM,
//! MuPDF's decoded-font/image store gets a modest slice).

use std::sync::Arc;

/// Cap on MuPDF's internal store (decoded fonts, glyphs, images) in bytes.
/// The tile cache owns the lion's share of the memory budget (see
/// `core::memory`); this keeps the engine's own caching modest but useful.
const STORE_MAX_BYTES: usize = 64 * 1024 * 1024;

/// The PDF engine.
///
/// A marker handle: MuPDF needs no per-process state from us, but the app
/// keeps an `Arc<Engine>` around so the architecture stays honest (one
/// engine per process, every subsystem borrowing it) and a future engine
/// can introduce real state without churning every call site.
#[derive(Debug, Clone, Copy)]
pub struct Engine;

/// Bring the engine up: pin the store size, then hand out the handle.
///
/// Must run before any other MuPDF use in the process (the store limit
/// cannot change once the base context exists); `bootstrap` calls it first
/// thing, which every entry point funnels through. Never fails: the engine
/// is compiled in, there is nothing to find or load.
pub fn load_engine() -> Arc<Engine> {
    if let Err(err) = mupdf::set_store_max_size(STORE_MAX_BYTES) {
        // The base context already exists (a test harness or a second
        // activity beat us to it) — fine, the default store limit stands.
        log::info!("mupdf store size already pinned: {err}");
    }
    log::info!("mupdf engine compiled in (MuPDF 1.27 via mupdf-sys)");
    Arc::new(Engine)
}
