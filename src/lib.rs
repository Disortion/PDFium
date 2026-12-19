//! ButterPDF — a fast, lightweight, MuPDF-powered PDF viewer.
//!
//! * `app` — the egui application shared by every platform.
//! * `platform` — per-platform entry points (`main` on desktop,
//!   `android_main` on Android).
//! * `core` — PDF engine wrapper, tile renderer, document model.
//! * `glass` — the Liquid Glass interface (`--features glass`): a second
//!   program on the desktop, the other face of the same app on Android.
//! * `search` — text extraction + BiDi/RTL-aware search.
//! * `text` — BiDi helpers.
//! * `ui` — Edge-inspired interface, touch/ink handling, Arabic shaping.

pub mod app;
pub mod core;
#[cfg(feature = "glass")]
pub mod glass;
#[cfg(target_os = "android")]
pub mod platform_android;
pub mod search;
pub mod storage;
pub mod text;
pub mod ui;
pub mod ui_mode;

/// Semantic version reported in the About dialog and logs.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
