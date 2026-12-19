//! ButterPDF — a fast, lightweight, MuPDF-powered PDF viewer.
//!
//! * `app` — the egui application shared by every platform.
//! * `platform` — per-platform entry points (`main` on desktop,
//!   `android_main` on Android).
//! * `core` — PDF engine wrapper, tile renderer, document model.
//! * `search` — text extraction + BiDi/RTL-aware search.
//! * `text` — BiDi helpers.
//! * `ui` — Edge-inspired interface, touch/ink handling, Arabic shaping.

pub mod app;
pub mod core;
#[cfg(target_os = "android")]
pub mod platform_android;
pub mod search;
pub mod storage;
pub mod text;
pub mod ui;
pub mod ui_mode;

/// Semantic version reported in the About dialog and logs.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
