//! PDFium — desktop entry point.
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

use pdfium_viewer::app;

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp_millis()
        .init();
    // Every file argument opens in its own tab: `pdfium a.pdf b.pdf` starts
    // a session with both documents (a single argument behaves exactly as
    // it always did).
    let start_files: Vec<std::path::PathBuf> = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    eframe::run_native(
        "PDFium",
        app::native_options(),
        Box::new(move |cc| {
            let files = start_files.clone();
            Ok(match app::bootstrap(files, cc) {
                Ok(a) => Box::new(a),
                // Desktop: show what failed, then let the window display it.
                Err(err) => {
                    eprintln!("PDFium: {err}");
                    show_error_dialog(&err.to_string());
                    Box::new(app::FatalApp {
                        message: err.to_string(),
                    })
                }
            })
        }),
    )
}

/// Native modal on Windows so a double-click launch without pdfium.dll
/// gets a visible message; other desktops print to stderr.
fn show_error_dialog(msg: &str) {
    #[cfg(target_os = "windows")]
    {
        use std::os::raw::c_int;
        extern "system" {
            fn MessageBoxA(
                hwnd: *mut core::ffi::c_void,
                text: *const u8,
                caption: *const u8,
                utype: c_int,
            ) -> c_int;
        }

        unsafe {
            let text = format!("{msg}\0");
            MessageBoxA(
                std::ptr::null_mut(),
                text.as_ptr(),
                b"PDFium\0".as_ptr(),
                0x10,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = msg;
    }
}
