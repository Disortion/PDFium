//! ButterPDF, Liquid Glass edition (experimental) — desktop entry point.
//!
//! The interface itself lives in `butterpdf::glass` (`src/glass/`), so the
//! Android build runs the same code inside `android_main` (see
//! `src/platform_android.rs`). Android's entry point is `android_main`;
//! this file is not compiled into the Android build (see Cargo.toml:
//! the `butterpdf-glass` bin needs the `desktop-bin` feature).

// No console window on Windows — in every build. The PE header marks the
// exe as a GUI application, so double-clicking it never pops the black
// terminal; when started from an existing console (`cargo run`) it inherits
// that console and env_logger output still shows. Release or debug, no
// terminal of its own ever appears.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;

use butterpdf::glass;
use butterpdf::ui_mode::{self, UiMode};
use rust_glass::Options;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp_millis()
        .init();
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let options = Options {
        title: "ButterPDF".into(),
        size: (1100.0, 800.0),
        min_size: (420.0, 360.0),
        ..Default::default()
    };
    if let Err(e) = glass::run(files.clone(), options) {
        // No usable GPU, or the window could not be created: go classic.
        log::error!("the glass interface could not start: {e}");
        ui_mode::switch_to(UiMode::Classic, &files);
    }
}
