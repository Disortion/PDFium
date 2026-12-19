//! ButterPDF — desktop entry point.
//!
//! Android's entry point is `android_main` in `src/platform_android.rs`;
//! this file is not compiled into the Android build (see Cargo.toml
//! `[[target]]` filtering via `src/main.rs` only building on non-Android).

// No console window on Windows — in every build. The PE header marks the
// exe as a GUI application, so double-clicking it never pops the black
// terminal; when started from an existing console (`cargo run`) it inherits
// that console and env_logger output still shows. Release or debug, no
// terminal of its own ever appears.
#![cfg_attr(windows, windows_subsystem = "windows")]

use butterpdf::app;

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp_millis()
        .init();
    // Every file argument opens in its own tab: `butterpdf a.pdf b.pdf` starts
    // a session with both documents (a single argument behaves exactly as
    // it always did).
    let start_files: Vec<std::path::PathBuf> = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    // The user chose the Liquid Glass interface last time: hand over to it
    // (if it is installed beside this program). Set BUTTERPDF_CLASSIC=1 to
    // force this interface once.
    if butterpdf::ui_mode::saved() == butterpdf::ui_mode::UiMode::Glass
        && std::env::var_os("BUTTERPDF_CLASSIC").is_none()
        && butterpdf::ui_mode::switch_to(butterpdf::ui_mode::UiMode::Glass, &start_files)
    {
        return Ok(());
    }
    eframe::run_native(
        "ButterPDF",
        app::native_options(),
        Box::new(move |cc| Ok(Box::new(app::bootstrap(start_files, cc)))),
    )
}
