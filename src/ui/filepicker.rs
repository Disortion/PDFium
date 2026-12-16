//! In-app file browser.
//!
//! Android has no native file dialog we can reach from a pure-native app
//! (the system picker returns its result through Java's `onActivityResult`),
//! so the app brings its own: a touch-sized list of folders and PDFs drawn
//! straight into the central panel. It is platform-agnostic; permission
//! handling lives in [`crate::storage`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use egui::{vec2, Align2, FontId, RichText, Sense, Stroke, Ui};

use crate::storage;
use crate::ui::icons::{self, Icon};
use crate::ui::theme::{Theme, TOUCH_TARGET};

/// One visible row: a sub-folder or a `.pdf` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

/// Folders and PDFs directly inside `dir` (hidden entries skipped),
/// folders first, then case-insensitive by name.
pub fn list_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let Ok(e) = e else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = e.path();
        let is_dir = path.is_dir();
        let is_pdf = path
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| x.eq_ignore_ascii_case("pdf"));
        if is_dir || is_pdf {
            out.push(Entry { name, path, is_dir });
        }
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(out)
}

#[derive(Default)]
pub struct FilePicker {
    open: bool,
    cwd: PathBuf,
    entries: Vec<Entry>,
    error: Option<String>,
    has_access: bool,
    last_check: f64,
    shortcuts: Vec<(String, PathBuf)>,
}

impl FilePicker {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Show the picker, starting in `start` (falls back to the default
    /// start folder if `start` is not a directory).
    pub fn open(&mut self, start: PathBuf) {
        self.open = true;
        self.has_access = storage::has_access();
        self.shortcuts = storage::shortcuts();
        let dir = if start.is_dir() {
            start
        } else {
            storage::start_dir()
        };
        self.go(dir);
    }

    fn go(&mut self, dir: PathBuf) {
        match list_dir(&dir) {
            Ok(entries) => {
                self.entries = entries;
                self.error = None;
            }
            Err(e) => {
                self.entries.clear();
                self.error = Some(format!("Can't read this folder ({e})."));
            }
        }
        self.cwd = dir;
    }

    /// Draw into `ui` (the central panel). Returns the PDF the user tapped.
    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme) -> Option<PathBuf> {
        let mut picked: Option<PathBuf> = None;
        let mut nav: Option<PathBuf> = None;
        let mut close = false;

        // After the user flips the Settings toggle and returns, notice it.
        if !self.has_access {
            let now = ui.input(|i| i.time);
            if now - self.last_check > 0.7 {
                self.last_check = now;
                if storage::has_access() {
                    self.has_access = true;
                    nav = Some(self.cwd.clone());
                }
            }
            ui.ctx().request_repaint_after(Duration::from_millis(700));
        }

        let text_col = ui.visuals().text_color();

        // Header: up · folder name · close.
        egui::Frame::new()
            .fill(theme.bar_bg)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let parent = self.cwd.parent().map(Path::to_path_buf);
                    if icons::button(
                        ui,
                        Icon::Up,
                        theme.bar_text,
                        egui::Color32::TRANSPARENT,
                        TOUCH_TARGET * 0.8,
                        parent.is_some(),
                    )
                    .clicked()
                    {
                        nav = parent;
                    }
                    let title = self
                        .cwd
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| self.cwd.display().to_string());
                    ui.add(
                        egui::Label::new(
                            RichText::new(title)
                                .color(theme.bar_text)
                                .size(18.0)
                                .strong(),
                        )
                        .truncate(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icons::button(
                            ui,
                            Icon::Close,
                            theme.bar_text,
                            egui::Color32::TRANSPARENT,
                            TOUCH_TARGET * 0.8,
                            true,
                        )
                        .clicked()
                        {
                            close = true;
                        }
                    });
                });
            });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(8.0);
            for (name, path) in &self.shortcuts {
                let b = egui::Button::new(RichText::new(name).size(14.0))
                    .min_size(vec2(0.0, TOUCH_TARGET * 0.8));
                if ui.add(b).clicked() {
                    nav = Some(path.clone());
                }
            }
        });
        ui.add(
            egui::Label::new(
                RichText::new(self.cwd.display().to_string())
                    .color(theme.bar_text_muted)
                    .size(12.0),
            )
            .truncate(),
        );
        ui.add_space(4.0);

        if !self.has_access {
            egui::Frame::new()
                .fill(theme.panel_bg)
                .stroke(Stroke::new(1.0, theme.hairline))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.label(
                        "To browse your files, allow ButterPDF to access storage. \
                         Turn the switch on in the Settings page that opens, \
                         then come back.",
                    );
                    if ui
                        .add(
                            egui::Button::new("Allow file access")
                                .min_size(vec2(0.0, TOUCH_TARGET * 0.8)),
                        )
                        .clicked()
                    {
                        storage::request_access();
                    }
                });
        }

        if let Some(err) = &self.error {
            ui.colored_label(egui::Color32::RED, err);
        } else if self.entries.is_empty() {
            ui.label(RichText::new("No folders or PDFs here.").color(theme.bar_text_muted));
        }

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for e in &self.entries {
                    let icon = if e.is_dir { Icon::Folder } else { Icon::File };
                    if row(ui, theme, text_col, icon, &e.name) {
                        if e.is_dir {
                            nav = Some(e.path.clone());
                        } else {
                            picked = Some(e.path.clone());
                        }
                    }
                }
            });

        if let Some(dir) = nav {
            self.go(dir);
        }
        if close || picked.is_some() {
            self.open = false;
        }
        picked
    }
}

/// A full-width, touch-sized list row. Returns `true` when tapped.
fn row(ui: &mut Ui, theme: &Theme, col: egui::Color32, icon: Icon, label: &str) -> bool {
    let h = TOUCH_TARGET * 1.1;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        if resp.is_pointer_button_down_on() || resp.hovered() {
            p.rect_filled(rect, 0.0, theme.hairline.gamma_multiply(0.5));
        }
        icons::paint(ui, icon, rect.left_center() + vec2(26.0, 0.0), 9.0, col);
        p.text(
            rect.left_center() + vec2(52.0, 0.0),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(16.0),
            col,
        );
        p.line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            Stroke::new(1.0, theme.hairline),
        );
    }
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_folders_then_pdfs_and_skips_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::create_dir(d.join("beta")).unwrap();
        std::fs::create_dir(d.join("Alpha")).unwrap();
        std::fs::create_dir(d.join(".hidden")).unwrap();
        std::fs::write(d.join("z.pdf"), b"%PDF").unwrap();
        std::fs::write(d.join("B.PDF"), b"%PDF").unwrap();
        std::fs::write(d.join("notes.txt"), b"x").unwrap();
        std::fs::write(d.join(".secret.pdf"), b"%PDF").unwrap();

        let names: Vec<_> = list_dir(d)
            .unwrap()
            .into_iter()
            .map(|e| (e.name, e.is_dir))
            .collect();
        assert_eq!(
            names,
            vec![
                ("Alpha".to_owned(), true),
                ("beta".to_owned(), true),
                ("B.PDF".to_owned(), false),
                ("z.pdf".to_owned(), false),
            ]
        );
    }

    #[test]
    fn unreadable_dir_is_an_error() {
        assert!(list_dir(Path::new("/definitely/not/here")).is_err());
    }
}
