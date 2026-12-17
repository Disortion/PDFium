//! In-app file browser.
//!
//! Android has no native file dialog we can reach from a pure-native app
//! (the system picker returns its result through Java's `onActivityResult`),
//! so the app brings its own: a touch-sized list of folders and PDFs drawn
//! straight into the central panel. It is platform-agnostic; permission
//! handling lives in [`crate::storage`].

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::{vec2, FontId, RichText, Sense, Stroke, Ui};

use crate::storage;
use crate::ui::icons::{self, Icon};
use crate::ui::osk::{self, OskState};
use crate::ui::theme::{Theme, TOUCH_TARGET};

/// One visible row: a sub-folder or a `.pdf` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    /// File size in bytes (0 for folders).
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Lower-cased, diacritic-free name, so the search box matches Arabic
    /// and Latin names however they were typed.
    pub key: String,
}

fn match_key(name: &str) -> String {
    crate::text::normalize_for_match(name).to_lowercase()
}

/// What the list is ordered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    #[default]
    Name,
    Date,
    Size,
}

/// Which way: ascending (A to Z, oldest, smallest) or descending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortDir {
    #[default]
    Asc,
    Desc,
}

impl SortDir {
    fn flipped(self) -> Self {
        match self {
            SortDir::Asc => SortDir::Desc,
            SortDir::Desc => SortDir::Asc,
        }
    }
}

/// The direction people expect first for each key: A to Z, newest, largest.
fn default_dir(key: SortKey) -> SortDir {
    match key {
        SortKey::Name => SortDir::Asc,
        SortKey::Date | SortKey::Size => SortDir::Desc,
    }
}

/// The words on the direction button.
fn dir_label(key: SortKey, dir: SortDir) -> &'static str {
    match (key, dir) {
        (SortKey::Name, SortDir::Asc) => "\u{2191} A\u{2013}Z",
        (SortKey::Name, SortDir::Desc) => "\u{2193} Z\u{2013}A",
        (SortKey::Date, SortDir::Asc) => "\u{2191} Oldest",
        (SortKey::Date, SortDir::Desc) => "\u{2193} Newest",
        (SortKey::Size, SortDir::Asc) => "\u{2191} Smallest",
        (SortKey::Size, SortDir::Desc) => "\u{2193} Largest",
    }
}

/// What the picker shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    /// Every PDF on the device, in one flat list.
    #[default]
    AllPdfs,
    /// The classic folder browser.
    Folders,
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .and_then(|x| x.to_str())
        .is_some_and(|x| x.eq_ignore_ascii_case("pdf"))
}

/// Order `v` by `key` in direction `dir`. With `dirs_first`, folders stay
/// above files.
pub fn sort_entries(v: &mut [Entry], key: SortKey, dir: SortDir, dirs_first: bool) {
    v.sort_by(|a, b| {
        let by_name = a.name.to_lowercase().cmp(&b.name.to_lowercase());
        let ord = match key {
            SortKey::Name => by_name,
            SortKey::Date => a.modified.cmp(&b.modified).then(by_name),
            SortKey::Size => a.size.cmp(&b.size).then(by_name),
        };
        let ord = if dir == SortDir::Desc {
            ord.reverse()
        } else {
            ord
        };
        if dirs_first {
            b.is_dir.cmp(&a.is_dir).then(ord)
        } else {
            ord
        }
    });
}

/// Hard stop for the device-wide scan, so a huge disk cannot stall the list.
const SCAN_LIMIT: usize = 20_000;
const SCAN_DEPTH: usize = 8;

/// Every `.pdf` under `root` (hidden folders and symlinks skipped).
/// `skip` names folders that are never worth entering.
pub fn scan_pdfs(root: &Path, skip: &[PathBuf]) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            let path = e.path();
            if ft.is_dir() {
                if depth < SCAN_DEPTH && !skip.contains(&path) {
                    stack.push((path, depth + 1));
                }
            } else if ft.is_file() && is_pdf(&path) {
                let meta = e.metadata().ok();
                out.push(Entry {
                    key: match_key(&name),
                    name,
                    path,
                    is_dir: false,
                    size: meta.as_ref().map_or(0, |m| m.len()),
                    modified: meta.and_then(|m| m.modified().ok()),
                });
                if out.len() >= SCAN_LIMIT {
                    return out;
                }
            }
        }
    }
    out
}

/// `1.4 MB`, `820 KB`, `12 B`.
pub fn fmt_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= KB * KB * KB {
        format!("{:.1} GB", b / (KB * KB * KB))
    } else if b >= KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// `2026-12-16` (UTC), or an empty string when the time is unknown.
pub fn fmt_date(t: Option<SystemTime>) -> String {
    let Some(secs) = t
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
    else {
        return String::new();
    };
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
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
        if is_dir || is_pdf(&path) {
            let meta = e.metadata().ok();
            out.push(Entry {
                key: match_key(&name),
                name,
                path,
                is_dir,
                size: if is_dir {
                    0
                } else {
                    meta.as_ref().map_or(0, |m| m.len())
                },
                modified: meta.and_then(|m| m.modified().ok()),
            });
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
    mode: Mode,
    sort: SortKey,
    dir: SortDir,
    /// The search box: filters by name, Arabic or Latin.
    query: String,
    /// The on-screen keyboard (Arabic never arrives from the phone keyboard).
    osk: OskState,
    /// Every PDF found by the device-wide scan.
    all: Vec<Entry>,
    scan_rx: Option<Receiver<Vec<Entry>>>,
    scan_done: bool,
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
        self.mode = Mode::AllPdfs;
        self.query.clear();
        self.osk.open = false;
        self.start_scan();
    }

    /// Look for every PDF on the device in the background.
    fn start_scan(&mut self) {
        self.all.clear();
        self.scan_done = false;
        let roots = storage::scan_roots();
        let skip = storage::scan_skip();
        let (tx, rx) = channel();
        self.scan_rx = Some(rx);
        std::thread::spawn(move || {
            let mut found = Vec::new();
            for root in roots {
                found.extend(scan_pdfs(&root, &skip));
                if found.len() >= SCAN_LIMIT {
                    break;
                }
            }
            let _ = tx.send(found);
        });
    }

    fn resort(&mut self) {
        let (key, dir) = (self.sort, self.dir);
        sort_entries(&mut self.all, key, dir, false);
        sort_entries(&mut self.entries, key, dir, true);
    }

    fn go(&mut self, dir: PathBuf) {
        match list_dir(&dir) {
            Ok(entries) => {
                self.entries = entries;
                sort_entries(&mut self.entries, self.sort, self.dir, true);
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

        // Collect the background scan when it lands.
        if let Some(rx) = &self.scan_rx {
            if let Ok(found) = rx.try_recv() {
                self.all = found;
                self.scan_done = true;
                self.scan_rx = None;
                self.resort();
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(120));
            }
        }

        // After the user flips the Settings toggle and returns, notice it.
        if !self.has_access {
            let now = ui.input(|i| i.time);
            if now - self.last_check > 0.7 {
                self.last_check = now;
                if storage::has_access() {
                    self.has_access = true;
                    nav = Some(self.cwd.clone());
                    self.start_scan();
                }
            }
            ui.ctx().request_repaint_after(Duration::from_millis(700));
        }

        let text_col = ui.visuals().text_color();
        let all_mode = self.mode == Mode::AllPdfs;

        // Header: up · title · close.
        egui::Frame::new()
            .fill(theme.bar_bg)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let parent = if all_mode {
                        None
                    } else {
                        self.cwd.parent().map(Path::to_path_buf)
                    };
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
                    let title = if all_mode {
                        "All PDFs".to_owned()
                    } else {
                        self.cwd
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| self.cwd.display().to_string())
                    };
                    // Leave room for the close button on the right.
                    let w = (ui.available_width() - TOUCH_TARGET * 0.8 - 12.0).max(40.0);
                    ui.allocate_ui_with_layout(
                        vec2(w, TOUCH_TARGET * 0.8),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(title)
                                        .color(theme.bar_text)
                                        .size(18.0)
                                        .strong(),
                                )
                                .truncate(),
                            );
                        },
                    );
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

        ui.add_space(6.0);

        // The search box: name filter, with a clear button and the keyboard.
        let hint = if self.query.is_empty() {
            if self.osk.open && self.osk.arabic {
                "ابحث…"
            } else {
                "Search PDFs…"
            }
        } else {
            ""
        };
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            let clear = !self.query.is_empty();
            let reserve = if clear { 130.0 } else { 80.0 };
            let field_w = (ui.available_width() - reserve).max(80.0);
            ui.add_sized(
                [field_w, 44.0],
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(hint)
                    .font(FontId::proportional(15.0)),
            );
            if clear
                && icons::button(
                    ui,
                    Icon::Close,
                    theme.bar_text_muted,
                    egui::Color32::TRANSPARENT,
                    44.0,
                    true,
                )
                .on_hover_text("Clear")
                .clicked()
            {
                self.query.clear();
            }
            // Arabic from the phone keyboard never reaches this app, so the
            // box carries its own keys: Arabic, Latin and digits.
            let (kb_color, kb_fill) = if self.osk.open {
                (theme.on_accent, theme.accent)
            } else {
                (theme.bar_text_muted, egui::Color32::TRANSPARENT)
            };
            if icons::button(ui, Icon::Keyboard, kb_color, kb_fill, 44.0, true)
                .on_hover_text("Keyboard: Arabic / Latin / digits")
                .clicked()
            {
                self.osk.open = !self.osk.open;
            }
        });

        // View and order: all PDFs or folders, then name / date / size and
        // the direction.
        let mut new_mode: Option<Mode> = None;
        let mut new_sort: Option<SortKey> = None;
        let mut flip_dir = false;
        ui.horizontal_wrapped(|ui| {
            ui.add_space(8.0);
            for (m, label) in [(Mode::AllPdfs, "All PDFs"), (Mode::Folders, "Folders")] {
                let b = egui::Button::new(RichText::new(label).size(14.0))
                    .selected(self.mode == m)
                    .min_size(vec2(0.0, TOUCH_TARGET * 0.8));
                if ui.add(b).clicked() {
                    new_mode = Some(m);
                }
            }
            ui.add_space(8.0);
            for (k, label) in [
                (SortKey::Name, "Name"),
                (SortKey::Date, "Date"),
                (SortKey::Size, "Size"),
            ] {
                let b = egui::Button::new(RichText::new(label).size(14.0))
                    .selected(self.sort == k)
                    .min_size(vec2(0.0, TOUCH_TARGET * 0.8));
                if ui.add(b).clicked() {
                    new_sort = Some(k);
                }
            }
            let b = egui::Button::new(RichText::new(dir_label(self.sort, self.dir)).size(14.0))
                .min_size(vec2(0.0, TOUCH_TARGET * 0.8));
            if ui.add(b).on_hover_text("Reverse the order").clicked() {
                flip_dir = true;
            }
        });

        if !all_mode {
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
        }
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
                    if icons::text_button(ui, Icon::Shield, "Allow file access", theme, true)
                        .on_hover_text("Opens the system storage-settings page")
                        .clicked()
                    {
                        storage::request_access();
                    }
                });
        }

        // What the search box lets through.
        let q = crate::text::normalize_for_match(&self.query).to_lowercase();
        let source = if all_mode { &self.all } else { &self.entries };
        let list: Vec<&Entry> = source
            .iter()
            .filter(|e| q.is_empty() || e.key.contains(&q))
            .collect();

        if all_mode {
            if !self.scan_done {
                ui.label(RichText::new("Looking for PDFs\u{2026}").color(theme.bar_text_muted));
            } else if self.all.is_empty() {
                ui.label(
                    RichText::new("No PDFs found on this device.").color(theme.bar_text_muted),
                );
            } else if list.is_empty() {
                ui.label(RichText::new("No PDFs match.").color(theme.bar_text_muted));
            } else {
                ui.label(
                    RichText::new(format!("{} PDFs", list.len()))
                        .color(theme.bar_text_muted)
                        .size(12.0),
                );
            }
        } else if let Some(err) = &self.error {
            ui.colored_label(egui::Color32::RED, err);
        } else if self.entries.is_empty() {
            ui.label(RichText::new("No folders or PDFs here.").color(theme.bar_text_muted));
        } else if list.is_empty() {
            ui.label(RichText::new("Nothing matches.").color(theme.bar_text_muted));
        }

        // The list fills the whole width: one column on a phone, a grid of
        // cards as the screen gets wider.
        let osk_open = self.osk.open;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let avail = ui.available_width();
                let cols = ((avail / 360.0).floor() as usize).clamp(1, 5);
                let cell_w = avail / cols as f32;
                for chunk in list.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for e in chunk {
                            let icon = if e.is_dir { Icon::Folder } else { Icon::File };
                            let detail = if e.is_dir {
                                String::new()
                            } else {
                                let mut parts = Vec::new();
                                if all_mode {
                                    if let Some(dir) = e.path.parent().and_then(|p| p.file_name())
                                    {
                                        parts.push(dir.to_string_lossy().into_owned());
                                    }
                                }
                                parts.push(fmt_size(e.size));
                                let d = fmt_date(e.modified);
                                if !d.is_empty() {
                                    parts.push(d);
                                }
                                parts.join(" \u{b7} ")
                            };
                            if row(ui, theme, text_col, icon, &e.name, &detail, cell_w) {
                                if e.is_dir {
                                    nav = Some(e.path.clone());
                                } else {
                                    picked = Some(e.path.clone());
                                }
                            }
                        }
                    });
                }
                // Keep the last rows clear of the keyboard while it is up.
                if osk_open {
                    ui.add_space(280.0);
                }
            });

        // The keyboard floats over the bottom of the screen.
        if self.osk.open {
            let half = ui.ctx().input(|i| i.content_rect().width()) * 0.5 + 1.0;
            let (ev, _) = osk::show(ui.ctx(), theme, &mut self.osk, &mut self.query, half);
            if let Some(osk::OskEvent::Close) = ev {
                self.osk.open = false;
            }
        }

        if let Some(m) = new_mode {
            self.mode = m;
        }
        if let Some(k) = new_sort {
            self.sort = k;
            self.dir = default_dir(k);
            self.resort();
        }
        if flip_dir {
            self.dir = self.dir.flipped();
            self.resort();
        }
        if let Some(dir) = nav {
            // Opening a folder (or the access poll) means browsing folders.
            if !(all_mode && dir == self.cwd) {
                self.mode = Mode::Folders;
            }
            self.go(dir);
        }
        if close || picked.is_some() {
            self.open = false;
            self.osk.open = false;
        }
        picked
    }
}

/// A full-width, touch-sized list row: a name (one line, ellipsised) and
/// an optional muted detail line. Returns `true` when tapped.
fn row(
    ui: &mut Ui,
    theme: &Theme,
    col: egui::Color32,
    icon: Icon,
    label: &str,
    detail: &str,
    width: f32,
) -> bool {
    let h = if detail.is_empty() {
        TOUCH_TARGET * 1.1
    } else {
        TOUCH_TARGET * 1.35
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        if resp.is_pointer_button_down_on() || resp.hovered() {
            p.rect_filled(rect, 0.0, theme.hairline.gamma_multiply(0.5));
        }
        icons::paint(ui, icon, rect.left_center() + vec2(26.0, 0.0), 9.0, col);
        let text_w = (rect.width() - 52.0 - 12.0).max(20.0);
        let one_line = |text: &str, size: f32, color: egui::Color32| {
            let mut job = egui::text::LayoutJob::simple_singleline(
                text.to_owned(),
                FontId::proportional(size),
                color,
            );
            job.wrap.max_width = text_w;
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            p.layout_job(job)
        };
        let name = one_line(label, 16.0, col);
        if detail.is_empty() {
            let pos = rect.left_center() + vec2(52.0, -name.size().y / 2.0);
            p.galley(pos, name, col);
        } else {
            let sub = one_line(detail, 12.0, theme.bar_text_muted);
            let total = name.size().y + 2.0 + sub.size().y;
            let top = rect.center().y - total / 2.0;
            let x = rect.left() + 52.0;
            let sub_y = top + name.size().y + 2.0;
            p.galley(egui::pos2(x, top), name, col);
            p.galley(egui::pos2(x, sub_y), sub, theme.bar_text_muted);
        }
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

    fn entry(name: &str, size: u64, secs: u64) -> Entry {
        Entry {
            key: match_key(name),
            name: name.to_owned(),
            path: PathBuf::from(name),
            is_dir: false,
            size,
            modified: Some(UNIX_EPOCH + Duration::from_secs(secs)),
        }
    }

    #[test]
    fn sorts_by_name_date_and_size() {
        let mut v = vec![
            entry("b.pdf", 5, 30),
            entry("A.pdf", 50, 10),
            entry("c.pdf", 1, 20),
        ];
        sort_entries(&mut v, SortKey::Name, SortDir::Asc, false);
        assert_eq!(
            v.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["A.pdf", "b.pdf", "c.pdf"]
        );
        sort_entries(&mut v, SortKey::Name, SortDir::Desc, false);
        assert_eq!(v[0].name, "c.pdf");
        sort_entries(&mut v, SortKey::Date, SortDir::Desc, false);
        assert_eq!(v[0].name, "b.pdf");
        sort_entries(&mut v, SortKey::Date, SortDir::Asc, false);
        assert_eq!(v[0].name, "A.pdf");
        sort_entries(&mut v, SortKey::Size, SortDir::Desc, false);
        assert_eq!(v[0].name, "A.pdf");
        sort_entries(&mut v, SortKey::Size, SortDir::Asc, false);
        assert_eq!(v[0].name, "c.pdf");
    }

    #[test]
    fn search_key_matches_arabic_and_latin() {
        let name = match_key("كتاب الفيزياء Physics 12.pdf");
        for q in ["الفيزياء", "physics", "كتاب"] {
            let q = crate::text::normalize_for_match(q).to_lowercase();
            assert!(name.contains(&q), "{q}");
        }
    }

    #[test]
    fn scan_finds_nested_pdfs_and_skips_hidden() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::create_dir_all(d.join(".hid")).unwrap();
        std::fs::write(d.join("top.pdf"), b"%PDF").unwrap();
        std::fs::write(d.join("a/b/deep.PDF"), b"%PDF").unwrap();
        std::fs::write(d.join(".hid/no.pdf"), b"%PDF").unwrap();
        std::fs::write(d.join("a/x.txt"), b"x").unwrap();
        let mut names: Vec<_> = scan_pdfs(d, &[]).into_iter().map(|e| e.name).collect();
        names.sort();
        assert_eq!(names, ["deep.PDF", "top.pdf"]);
    }

    #[test]
    fn formats_size_and_date() {
        assert_eq!(fmt_size(12), "12 B");
        assert_eq!(fmt_size(2048), "2 KB");
        assert_eq!(fmt_size(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(fmt_date(Some(UNIX_EPOCH)), "1970-01-01");
        assert_eq!(
            fmt_date(Some(UNIX_EPOCH + Duration::from_secs(1_765_843_200))),
            "2025-12-16"
        );
        assert_eq!(fmt_date(None), "");
    }
}
