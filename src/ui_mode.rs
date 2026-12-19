//! Which interface starts: the classic egui one, or the Liquid Glass one.
//!
//! The two interfaces are separate programs that ship side by side
//! (`butterpdf` and `butterpdf-glass`). The choice is a tiny file in the
//! user's config folder; switching saves it and starts the other program
//! with the same files. Glass needs a GPU with Vulkan, DirectX 12 or Metal,
//! so if it cannot start it hands control back to the classic interface.

use std::path::PathBuf;

/// The two interfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiMode {
    /// The egui interface: tabs, ink, whiteboard, everything.
    Classic,
    /// The Liquid Glass interface (experimental).
    Glass,
}

impl UiMode {
    /// File name of this interface's program, next to the running one.
    pub fn exe_name(self) -> &'static str {
        match (self, cfg!(windows)) {
            (UiMode::Classic, true) => "butterpdf.exe",
            (UiMode::Classic, false) => "butterpdf",
            (UiMode::Glass, true) => "butterpdf-glass.exe",
            (UiMode::Glass, false) => "butterpdf-glass",
        }
    }

    fn word(self) -> &'static str {
        match self {
            UiMode::Classic => "classic",
            UiMode::Glass => "glass",
        }
    }
}

fn pref_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "ButterPDF").map(|d| d.config_dir().join("ui_mode"))
}

/// The interface the user chose last (classic when nothing is saved).
pub fn saved() -> UiMode {
    let text = pref_path().and_then(|p| std::fs::read_to_string(p).ok());
    match text.as_deref().map(str::trim) {
        Some("glass") => UiMode::Glass,
        _ => UiMode::Classic,
    }
}

/// Remember the choice. Failing to write only means it is not remembered.
pub fn save(mode: UiMode) {
    if let Some(p) = pref_path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, mode.word());
    }
}

/// The program of `mode`, if it sits next to the running one.
pub fn sibling(mode: UiMode) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join(mode.exe_name());
    path.is_file().then_some(path)
}

/// Is the other interface installed? (The settings only offer it when so.)
pub fn available(mode: UiMode) -> bool {
    sibling(mode).is_some()
}

/// Save `mode` and start its program with `files`. Returns `false` (and
/// leaves the saved choice alone) when it could not be started; the caller
/// closes its own window only on `true`.
pub fn switch_to(mode: UiMode, files: &[PathBuf]) -> bool {
    let Some(exe) = sibling(mode) else {
        return false;
    };
    let started = std::process::Command::new(exe).args(files).spawn().is_ok();
    if started {
        save(mode);
    }
    started
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_have_distinct_names() {
        assert_ne!(UiMode::Classic.exe_name(), UiMode::Glass.exe_name());
        assert!(UiMode::Glass.exe_name().starts_with("butterpdf-glass"));
    }
}
