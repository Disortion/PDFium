//! The PDF engine: MuPDF, statically compiled into the binary.
//!
//! The previous engine was dlopened as a shared library beside the
//! executable; with MuPDF the engine (and its third-party stack:
//! FreeType, HarfBuzz, OpenJPEG, ...) is built from source into the
//! program itself by `mupdf-sys` at `cargo build` time. There is nothing
//! to find, load or ship at runtime — the viewer is a single executable,
//! still without any admin rights.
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
//! The memory governor (`core::memory`) watches total process RSS; the
//! tile cache it manages owns the big share of the RAM budget, MuPDF's
//! own store stays modest in practice.

use std::sync::Arc;

/// The PDF engine.
///
/// A marker handle: MuPDF needs no per-process state from us, but the app
/// keeps an `Arc<Engine>` around so the architecture stays honest (one
/// engine per process, every subsystem borrowing it) and a future engine
/// can introduce real state without churning every call site.
#[derive(Debug, Clone, Copy)]
pub struct Engine;

/// Bring the engine up and hand out the handle.
///
/// Cannot fail: the engine is compiled in, there is nothing to find or
/// load. Every entry point funnels through `bootstrap`, which calls this
/// first thing.
pub fn load_engine() -> Arc<Engine> {
    log::info!("MuPDF engine compiled in (MuPDF 1.27 via mupdf-sys)");
    Arc::new(Engine)
}
