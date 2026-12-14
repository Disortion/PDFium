//! Native "open a PDF" dialog that never blocks the UI thread.
//!
//! The previous implementation spawned `powershell` with a WinForms
//! `OpenFileDialog` and `.output()`-waited for it **on the UI thread**.
//! That froze the egui/winit event loop for as long as the dialog was open
//! ("not responding"), and under `panic = "abort"` any hiccup in that chain
//! killed the app outright — the crash on the folder icon. It also popped a
//! console window of its own.
//!
//! Now the dialog runs on a plain worker thread and the app polls a channel
//! once per frame ([`FileDialog::poll`]). On Windows the dialog is the real
//! Win32 common dialog (`GetOpenFileNameW` from comdlg32) declared right
//! here — no PowerShell, no console, no blocking, and no dependency on the
//! `windows` crate's feature list. Other desktops keep zenity/yad, now also
//! off the UI thread. Android uses the in-app picker in
//! [`crate::ui::filepicker`] instead of this module.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

// ---------------------------------------------------------------------------
// Public surface
// ---------------------------------------------------------------------------

/// A file dialog that is running on its own thread.
///
/// Poll it every frame; the answer arrives once, then the struct can be
/// dropped. (The app repaints continuously, so polling is free.)
pub struct FileDialog {
    rx: Receiver<Option<PathBuf>>,
}

impl FileDialog {
    /// Open the "pick a PDF" dialog on a background thread.
    pub fn open() -> FileDialog {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("file-dialog".into())
            .spawn(move || {
                // The receiver may be gone (app closed) — that is fine.
                let _ = tx.send(run_dialog());
            })
            .expect("spawn file-dialog thread");
        FileDialog { rx }
    }

    /// `Ok(Some(path))` — the user picked a file.
    /// `Ok(None)` — the user cancelled.
    /// `Err(TryRecvError::Empty)` — still running; poll again next frame.
    pub fn poll(&self) -> Result<Option<PathBuf>, TryRecvError> {
        self.rx.try_recv()
    }
}

fn run_dialog() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        win32_open_dialog()
    }
    #[cfg(not(target_os = "windows"))]
    {
        posix_open_dialog()
    }
}

// `GetOpenFileNameW` from comdlg32, at module level so it is in scope for
// `win32_open_dialog`. Returns nonzero when the user picked a file.
// `comdlg32` is not in the default link set, hence the explicit `#[link]`.
#[cfg(target_os = "windows")]
#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(lpofn: *mut win::OpenFileNameW) -> i32;
}

// ---------------------------------------------------------------------------
// Windows: the common dialog, on the worker thread
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::c_void;

    /// `OPENFILENAMEW`, declared locally so nothing depends on a bindings
    /// crate's feature list. The layout is the documented x64 one
    /// (`lStructSize` = 152); `#[repr(C)]` reproduces it.
    #[repr(C)]
    #[allow(non_snake_case, dead_code)]
    pub struct OpenFileNameW {
        pub lStructSize: u32,
        pub hwndOwner: *mut c_void,
        pub hInstance: *mut c_void,
        pub lpstrFilter: *const u16,
        pub lpstrCustomFilter: *mut u16,
        pub nMaxCustFilter: u32,
        pub nFilterIndex: u32,
        pub lpstrFile: *mut u16,
        pub nMaxFile: u32,
        pub lpstrFileTitle: *mut u16,
        pub nMaxFileTitle: u32,
        pub lpstrInitialDir: *const u16,
        pub lpstrTitle: *const u16,
        pub Flags: u32,
        pub nFileOffset: u16,
        pub nFileExtension: u16,
        pub lpstrDefExt: *const u16,
        pub lCustData: isize,
        pub lpfnHook: *const c_void,
        pub lpTemplateName: *const u16,
        pub pvReserved: *mut c_void,
        pub dwReserved: u32,
        pub flagsEx: u32,
    }

    pub const OFN_HIDEREADONLY: u32 = 0x4;
    pub const OFN_PATHMUSTEXIST: u32 = 0x800;
    pub const OFN_FILEMUSTEXIST: u32 = 0x1000;
}

#[cfg(target_os = "windows")]
fn win32_open_dialog() -> Option<PathBuf> {
    use win::{OpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_PATHMUSTEXIST};

    // Wide strings, nul-terminated, as the common dialog wants them. The
    // filter is display-entry / pattern pairs, each pair nul-terminated.
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let filter = wide("PDF files (*.pdf)\0*.pdf\0All files (*.*)\0*.*\0");
    let title = wide("Open a PDF");
    let mut file_buf = [0u16; 1024];

    let mut ofn = OpenFileNameW {
        lStructSize: std::mem::size_of::<OpenFileNameW>() as u32,
        hwndOwner: std::ptr::null_mut(),
        hInstance: std::ptr::null_mut(),
        lpstrFilter: filter.as_ptr(),
        lpstrCustomFilter: std::ptr::null_mut(),
        nMaxCustFilter: 0,
        nFilterIndex: 1,
        lpstrFile: file_buf.as_mut_ptr(),
        nMaxFile: file_buf.len() as u32,
        lpstrFileTitle: std::ptr::null_mut(),
        nMaxFileTitle: 0,
        lpstrInitialDir: std::ptr::null(),
        lpstrTitle: title.as_ptr(),
        Flags: OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_HIDEREADONLY,
        nFileOffset: 0,
        nFileExtension: 0,
        lpstrDefExt: std::ptr::null(),
        lCustData: 0,
        lpfnHook: std::ptr::null(),
        lpTemplateName: std::ptr::null(),
        pvReserved: std::ptr::null_mut(),
        dwReserved: 0,
        flagsEx: 0,
    };

    // GetOpenFileNameW pumps its own modal loop on this worker thread; the
    // UI thread keeps rendering meanwhile.
    let picked = unsafe { GetOpenFileNameW(&mut ofn) } != 0;
    if !picked {
        // Cancelled, or the dialog could not be created.
        return None;
    }
    let len = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
    if len == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&file_buf[..len])))
}

// ---------------------------------------------------------------------------
// Linux & the rest: zenity / yad on the worker thread
// ---------------------------------------------------------------------------

#[cfg(not(target_os = "windows"))]
fn posix_open_dialog() -> Option<PathBuf> {
    for tool in ["zenity", "yad"] {
        if let Ok(out) = std::process::Command::new(tool)
            .args(["--file-selection", "--file-filter", "PDF files | *.pdf"])
            .output()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(PathBuf::from(s));
            }
        }
    }
    None
}
