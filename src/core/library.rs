//! Locates and loads the `pdfium` shared library at runtime.
//!
//! Lookup order (first hit wins) — every location is user-writable, so the
//! app never needs admin rights:
//!
//! 1. `PDFIUM_LIBRARY` env var (explicit override; dev/CI convenience)
//! 2. `<exe_dir>/pdfium.<ext>`        — shipped beside the binary (the norm)
//! 3. `<exe_dir>/lib/libpdfium.<ext>` — the bblanchon tarball layout used by CI
//! 4. `<exe_dir>/../lib/…`            — cargo `target/debug|release/..` dev runs
//! 5. system loader fallback (`pdfium` on the default search path)

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pdfium_render::prelude::Pdfium;

#[derive(Debug)]
pub enum LoadError {
    /// No candidate file existed anywhere.
    NotFound(Vec<PathBuf>),
    /// A candidate existed but the OS loader rejected it.
    Load(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::NotFound(paths) => write!(
                f,
                "pdfium shared library not found. Looked in: {}. \
                 Install it next to PDFium.exe (see README) and try again.",
                paths
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            LoadError::Load(msg) => write!(f, "failed to load pdfium: {msg}"),
        }
    }
}
impl std::error::Error for LoadError {}

/// File name pdfium uses on this platform (`pdfium.dll` / `libpdfium.so`).
pub fn platform_library_name() -> OsString {
    // `library_filename("pdfium")` yields "pdfium.dll"/"libpdfium.so"…
    // Reuse pdfium-render’s own helper for exact parity.
    Pdfium::pdfium_platform_library_name()
}

/// Candidate library paths for the given executable directory.
pub fn candidate_paths(exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let name = platform_library_name();
    let mut out = Vec::new();
    if let Ok(explicit) = std::env::var("PDFIUM_LIBRARY") {
        if !explicit.is_empty() {
            out.push(PathBuf::from(explicit));
        }
    }
    // Android: the APK installs libpdfium.so next to libpdfiumviewer.so in
    // the package's nativeLibraryDir. platform_android.rs registers that
    // directory before anything tries to load; this candidate is first so
    // we never touch the device's search path (no root, no extras).
    #[cfg(target_os = "android")]
    {
        let name = name.to_str().unwrap_or("libpdfium.so");
        if let Some(dir) = android_native_dir() {
            out.push(dir.join(name));
        }
    }
    // Dev/test layout: the repo keeps prebuilt pdfium binaries under
    // .vendor/ (downloaded by scripts/setup_vendor.py and CI). Probing them
    // here makes `cargo run` and `cargo test` work with zero configuration.
    #[cfg(target_os = "android")]
    {
        out.push(PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/.vendor/pdfium-android-arm64/lib/libpdfium.so"
        )));
    }
    #[cfg(target_os = "windows")]
    {
        out.push(PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/.vendor/pdfium-win-x64/bin/pdfium.dll"
        )));
    }
    #[cfg(target_os = "macos")]
    {
        out.push(PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/.vendor/pdfium-macos-univ/lib/libpdfium.dylib"
        )));
    }
    #[cfg(all(unix, not(any(target_os = "android", target_os = "macos"))))]
    {
        out.push(PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/.vendor/pdfium-linux-x64/lib/libpdfium.so"
        )));
    }
    if let Some(dir) = exe_dir {
        out.push(dir.join(&name)); // .\pdfium.dll
        out.push(dir.join("lib").join(&name)); // .\lib\libpdfium.so (tarball)
        if let Some(parent) = dir.parent() {
            out.push(parent.join("lib").join(&name)); // ..\lib\…
        }
    }
    out
}

/// Load the pdfium bindings, trying every candidate location in order.
///
/// The engine is a process-wide pinned singleton. Two reasons:
///
/// * pdfium's C library is initialized exactly once per process, and a
///   `Pdfium`'s `Drop` tears it down (`FPDF_DestroyLibrary`) — with any
///   other thread still holding a live page handle that is a
///   use-after-free segfault (an Android activity ending while its
///   render workers drain, a text-row fetch racing a tab close). The
///   static `Arc` is never dropped, so the C library is never destroyed
///   mid-use; the OS reclaims everything at process exit.
/// * Android delivers one `android_main` per activity in the SAME
///   process, so sharing a PDF into an already-running app re-enters
///   here: callers get the same engine instead of the
///   `PdfiumLibraryBindingsAlreadyInitialized` error, which used to make
///   every later open die on a "library not found" screen.
///
/// Every caller shares the one engine (`Arc` clone); pdfium-render's
/// `thread_safe` feature serializes its use across threads.
pub fn load_bindings() -> Result<Arc<Pdfium>, LoadError> {
    load_bindings_from(current_exe_dir().as_deref())
}

/// The pinned engine. `OnceLock` picks one winner if calls race.
static PINNED: std::sync::OnceLock<Arc<Pdfium>> = std::sync::OnceLock::new();

pub fn load_bindings_from(exe_dir: Option<&Path>) -> Result<Arc<Pdfium>, LoadError> {
    if let Some(engine) = PINNED.get() {
        // Already up (a second activity in this process, or a later call
        // from the test harness): share it. The static Arc keeps the
        // ref-count above zero, so the caller's drop never destroys the
        // C library.
        return Ok(Arc::clone(engine));
    }
    let engine = load_fresh(exe_dir)?;
    let _ = PINNED.set(Arc::clone(&engine));
    Ok(engine)
}

/// Find and bind the library on this system (first call only).
fn load_fresh(exe_dir: Option<&Path>) -> Result<Arc<Pdfium>, LoadError> {
    let candidates = candidate_paths(exe_dir);
    let mut failures = Vec::new();

    for path in &candidates {
        if !path.is_file() {
            continue;
        }
        log::info!("loading pdfium from {}", path.display());
        match Pdfium::bind_to_library(path) {
            Ok(bindings) => return Ok(Arc::new(Pdfium::new(bindings))),
            Err(err) => {
                log::warn!("{} exists but failed to load: {err}", path.display());
                failures.push(format!("{}: {err}", path.display()));
            }
        }
    }

    // System search path (last resort; still no admin needed if pdfium is
    // already installed for the user).
    match Pdfium::bind_to_system_library() {
        Ok(bindings) => {
            log::info!("loaded pdfium from the system search path");
            Ok(Arc::new(Pdfium::new(bindings)))
        }
        Err(err) => {
            let _ = err;
            if failures.is_empty() {
                Err(LoadError::NotFound(candidates))
            } else {
                Err(LoadError::Load(failures.join("; ")))
            }
        }
    }
}

fn current_exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

// --- Android native-library directory -------------------------------
//
// Set once by platform_android.rs from
// `applicationInfo.nativeLibraryDir`. Stored in a static so the loader can
// be called from anywhere (tests included) without threading state.

#[cfg(target_os = "android")]
static ANDROID_NATIVE_DIR: parking_lot::RwLock<Option<PathBuf>> = parking_lot::RwLock::new(None);

#[cfg(target_os = "android")]
pub fn set_android_native_dir(dir: Option<PathBuf>) {
    log::info!("pdfium native dir: {:?}", dir);
    *ANDROID_NATIVE_DIR.write() = dir;
}

#[cfg(target_os = "android")]
fn android_native_dir() -> Option<PathBuf> {
    ANDROID_NATIVE_DIR.read().clone()
}
