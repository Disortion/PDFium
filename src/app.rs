//! PDFium — application shell (Rust, egui).
//!
//! Everything here is platform-agnostic. The desktop entry point lives in
//! `src/main.rs`; the Android entry point (`android_main`) lives in
//! `src/platform/android.rs`. Both create the same `App`.
use crate::core::document::Document;
use crate::core::library;
use crate::search;
use crate::ui::filepicker::FilePicker;
use crate::ui::font as uifont;
use crate::ui::inkbar::InkBarAction;
use crate::ui::sidebar::{SidebarEvent, SidebarState};
use crate::ui::theme::{Mode, Theme};
use crate::ui::toolbar::{ToolbarAction, ToolbarCtx, ToolbarState};
use crate::ui::Viewer;
use eframe::egui;
use eframe::egui::Pos2;
use pdfium_render::prelude::*;
use std::sync::Arc;

/// Shared viewport options for every entry point.
pub fn native_options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 780.0])
            .with_min_inner_size([480.0, 360.0])
            .with_icon(egui::IconData {
                rgba: icon_rgba(),
                width: ICON_SIZE,
                height: ICON_SIZE,
            })
            .with_app_id("pdfium-viewer"),
        ..Default::default()
    }
}

/// Common startup: install fonts, load the pdfium engine, build the `App`,
/// and open `start_file` (a PDF handed to us by the OS, if any).
///
/// Fails only when the pdfium engine cannot be loaded; each platform decides
/// how to surface that (dialog + exit on desktop, log line + notice app on
/// Android).
pub fn bootstrap(
    start_file: Option<std::path::PathBuf>,
    cc: &eframe::CreationContext,
) -> Result<App, library::LoadError> {
    let mut fonts = egui::FontDefinitions::default();
    uifont::install(&mut fonts);
    cc.egui_ctx.set_fonts(fonts);
    let engine: Arc<Pdfium> = Arc::new(library::load_bindings()?);
    let mut app = App::new(engine.clone());
    if let Some(f) = start_file {
        app.open_path(f, engine);
    }
    Ok(app)
}

/// Replacement `eframe::App` shown when the pdfium engine failed to load.
/// Keeps the process alive on Android instead of hard-crashing the activity.
pub struct FatalApp {
    pub message: String,
}

impl eframe::App for FatalApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.4);
                ui.heading("PDFium could not start");
                ui.colored_label(egui::Color32::RED, &self.message);
            });
        });
    }
}

const ICON_SIZE: u32 = 64;

fn icon_rgba() -> Vec<u8> {
    let png: &[u8] = include_bytes!("../assets/icons/icon-64.png");
    image::load_from_memory(png)
        .map(|img| img.to_rgba8().into_raw())
        .unwrap_or_else(|_| {
            // Solid brand-blue square so the window still gets an icon if the
            // PNG is missing (CI regenerates it; this is a safety net).
            let n = (ICON_SIZE * ICON_SIZE * 4) as usize;
            let mut v = Vec::with_capacity(n);
            for i in 0..n {
                v.push(match i % 4 {
                    0 => 37,
                    1 => 99,
                    2 => 235,
                    _ => 255,
                });
            }
            v
        })
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Settings {
    dark: bool,
    theme: Option<Mode>,
    sidebar_open: bool,
    last_dir: Option<String>,
    recent: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark: true,
            theme: None,
            sidebar_open: false,
            last_dir: None,
            recent: Vec::new(),
        }
    }
}
impl Settings {
    fn path() -> Option<std::path::PathBuf> {
        directories::ProjectDirs::from("", "", "PDFium").map(|d| d.data_dir().join("settings.json"))
    }
    fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self) {
        if let Some(p) = Self::path() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(json) = serde_json::to_vec_pretty(self) {
                let _ = std::fs::write(p, json);
            }
        }
    }
}

pub struct App {
    engine: Arc<Pdfium>,
    viewer: Viewer,
    toolbar: ToolbarState,
    sidebar: SidebarState,
    theme: Theme,
    theme_mode: Mode,
    search_open: bool,
    settings: Settings,
    status_message: String,
    picker: FilePicker,
    find_debounce: f64,
    find_rx: Option<flume::Receiver<Vec<search::SearchHit>>>,
    exit_confirmation_open: bool,
    exit_error: String,
    allow_exit: bool,
}

impl App {
    fn new(engine: Arc<Pdfium>) -> Self {
        let settings = Settings::load();
        let theme_mode = settings.theme.unwrap_or(if settings.dark {
            Mode::Dark
        } else {
            Mode::Light
        });
        let mut viewer = Viewer::new(32 * 1024 * 1024);
        viewer.theme_mode = theme_mode;
        Self {
            engine,
            viewer,
            toolbar: ToolbarState::default(),
            sidebar: SidebarState::default(),
            theme: Theme::new(theme_mode),
            theme_mode,
            search_open: settings.sidebar_open,
            settings,
            status_message: String::new(),
            picker: FilePicker::default(),
            find_debounce: 0.0,
            find_rx: None,
            exit_confirmation_open: false,
            exit_error: String::new(),
            allow_exit: false,
        }
    }

    pub fn set_status_message(&mut self, message: String) {
        self.status_message = message;
    }

    fn open_path(&mut self, path: std::path::PathBuf, engine: Arc<Pdfium>) {
        match Document::open(engine.as_ref(), &path) {
            Ok(doc) => {
                let annotations = crate::storage::load_annotations(&path);
                let workers = std::thread::available_parallelism()
                    .map(|n| n.get().clamp(1, 2))
                    .unwrap_or(2);
                self.viewer.open(self.engine.clone(), doc, workers);
                let annotation_error = match annotations {
                    Ok(ink) => {
                        self.viewer.load_ink(ink);
                        None
                    }
                    Err(e) => {
                        self.viewer.load_ink(Vec::new());
                        Some(format!("Could not load saved annotations: {e}"))
                    }
                };
                self.sidebar.hits.clear();
                self.sidebar.selected = None;
                self.sidebar.last_query.clear();
                self.settings.recent.insert(0, path.display().to_string());
                self.settings.recent.truncate(8);
                self.settings.last_dir = path.parent().map(|p| p.display().to_string());
                self.settings.save();
                self.status_message = annotation_error.unwrap_or_default();
            }
            Err(e) => self.status_message = format!("{e}"),
        }
    }

    fn run_search(&mut self) {
        let doc = match self.viewer.doc.clone() {
            Some(d) => d,
            None => return,
        };
        let q = self.sidebar.query.trim().to_string();
        self.sidebar.last_query = q.clone();
        self.sidebar.hits.clear();
        self.sidebar.selected = None;
        if q.is_empty() {
            self.viewer.set_hit(None, Vec::new());
            return;
        }
        let engine = self.engine.clone();
        let path = doc.path.clone();
        let (tx, rx) = flume::bounded::<Vec<search::SearchHit>>(1);
        self.find_rx = Some(rx);
        std::thread::spawn(move || {
            let hits = path
                .as_deref()
                .and_then(|p| engine.load_pdf_from_file(p, None).ok())
                .map(|d| search::find_all(&d, &q))
                .unwrap_or_default();
            let _ = tx.send(hits);
        });
    }

    fn select_hit(&mut self, hit: &search::SearchHit) {
        self.viewer.scroll_to_page(hit.page, 600.0);
        let Some(doc) = self.viewer.doc.clone() else {
            return;
        };
        let Some(path) = doc.path.clone() else { return };
        let engine = self.engine.clone();
        let boxes = match engine.load_pdf_from_file(&path, None) {
            Ok(d) => match d.pages().get(hit.page as PdfPageIndex) {
                Ok(page) => {
                    let pt = search::extract_page_text(&page, hit.page);
                    search::hit_boxes(&pt, hit)
                }
                Err(_) => Vec::new(),
            },
            Err(_) => Vec::new(),
        };
        self.viewer.set_hit(Some(hit.clone()), boxes);
    }

    fn tick(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let dt = ctx.input(|i| i.predicted_dt) as f64;
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_exit {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.viewer.has_unsaved_ink() {
                self.exit_confirmation_open = true;
                self.exit_error.clear();
            } else {
                self.allow_exit = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if let Some(rx) = self.find_rx.take() {
            if let Ok(hits) = rx.try_recv() {
                let first = hits.first().cloned();
                self.sidebar.hits = hits;
                if let Some(f) = first {
                    self.select_hit(&f);
                    self.sidebar.selected = Some(0);
                }
            } else {
                self.find_rx = Some(rx);
            }
        }
        // egui 0.38 invokes App::ui with the root Ui already borrowed.
        // Calling ctx.root_ui here panics ("root Ui was already borrowed"),
        // which under panic=abort is an instant SIGABRT on the first frame
        // — the on-device "keeps crashing". Draw into the Ui we were given.
        {
            let page = self.viewer.current_page(600.0);
            let pages = self.viewer.page_count();
            let mut pending: Vec<ToolbarAction> = Vec::new();
            {
                let mut on_action = |a: ToolbarAction| pending.push(a);
                egui::Panel::top("toolbar-panel").show(ui, |ui| {
                    egui::Frame::new().fill(self.theme.bar_bg).show(ui, |ui| {
                        crate::ui::toolbar::show(
                            ui,
                            &self.theme,
                            &mut self.toolbar,
                            page,
                            pages,
                            self.viewer.zoom,
                            self.search_open,
                            self.theme_mode,
                            self.viewer.style.tool.draws(),
                            self.viewer.doc.is_some(),
                            ToolbarCtx {
                                on_action: &mut on_action,
                            },
                        );
                    });
                });
            }
            for a in pending.drain(..) {
                self.apply_action(a);
            }

            if self.search_open {
                egui::Panel::left("sidebar")
                    .exact_size(280.0)
                    .frame(
                        egui::Frame::new()
                            .fill(self.theme.panel_bg)
                            .stroke(egui::Stroke::new(1.0, self.theme.hairline)),
                    )
                    .show(ui, |ui| {
                        let page = self.viewer.current_page(600.0);
                        let pages = self.viewer.page_count();
                        let meta = self.viewer.doc.as_ref().map(|d| d.meta.clone());
                        if let Some(ev) = crate::ui::sidebar::show(
                            ui,
                            &self.theme,
                            &mut self.sidebar,
                            page,
                            pages,
                            meta.as_ref(),
                        ) {
                            match ev {
                                SidebarEvent::QueryChanged(q) => {
                                    self.sidebar.query = q;
                                    self.find_debounce = 0.25;
                                }
                                SidebarEvent::HitSelected(i) => {
                                    let hit = self.sidebar.hits.get(i).cloned();
                                    if let Some(h) = hit {
                                        self.select_hit(&h);
                                    }
                                }
                                SidebarEvent::PageSelected(p) => {
                                    self.viewer.scroll_to_page(p, 600.0)
                                }
                            }
                        }
                    });
            }

            if self.viewer.style.tool.draws() && !self.picker.is_open() {
                let mut act = None;
                egui::Panel::bottom("ink-bar")
                    .frame(egui::Frame::new().fill(self.theme.bar_bg))
                    .show(ui, |ui| {
                        act = crate::ui::inkbar::show(ui, &self.theme, &mut self.viewer.style);
                    });
                match act {
                    Some(InkBarAction::Undo) => self.viewer.undo_ink(),
                    Some(InkBarAction::Clear) => self.viewer.clear_ink(),
                    Some(InkBarAction::Done) => self.viewer.style.toggle(),
                    None => {}
                }
            }

            let mut picked: Option<std::path::PathBuf> = None;
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(self.theme.canvas_bg))
                .show(ui, |ui| {
                    if self.picker.is_open() {
                        picked = self.picker.ui(ui, &self.theme);
                    } else {
                        self.viewer.ui(ui, &self.theme);
                    }
                });
            if let Some(p) = picked {
                self.open_path(p, self.engine.clone());
            }

            if !self.status_message.is_empty() {
                egui::Window::new("status")
                    .title_bar(false)
                    .fixed_pos(Pos2::new(24.0, 48.0))
                    .show(ui, |ui| {
                        ui.colored_label(egui::Color32::RED, &self.status_message);
                    });
            }

            if self.exit_confirmation_open {
                let mut exit_action = None;
                let mut confirmation_open = self.exit_confirmation_open;
                egui::Window::new("Save changes?")
                    .collapsible(false)
                    .resizable(false)
                    .open(&mut confirmation_open)
                    .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                    .show(ui, |ui| {
                        ui.label("Your annotations have not been saved.");
                        ui.label("Save them in PDFium's companion annotation file?");
                        if !self.exit_error.is_empty() {
                            ui.colored_label(egui::Color32::RED, &self.exit_error);
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Save").clicked() {
                                exit_action = Some(Some(true));
                            }
                            if ui.button("Discard").clicked() {
                                exit_action = Some(Some(false));
                            }
                            if ui.button("Cancel").clicked() {
                                exit_action = Some(None);
                            }
                        });
                    });
                self.exit_confirmation_open = confirmation_open;
                if let Some(action) = exit_action {
                    if let Some(save) = action {
                        if save {
                            match self.save_annotations() {
                                Ok(()) => {
                                    self.request_exit(&ctx);
                                    self.exit_confirmation_open = false;
                                }
                                Err(e) => self.exit_error = e,
                            }
                        } else {
                            self.request_exit(&ctx);
                            self.exit_confirmation_open = false;
                        }
                    } else {
                        self.exit_confirmation_open = false;
                    }
                }
            }
        }
        let ctrl = ctx.input(|i| i.modifiers.ctrl);
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::F)) {
            self.search_open = !self.search_open;
        }
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::O)) {
            if let Some(f) = pick_file() {
                self.open_path(f, self.engine.clone());
            }
        }
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::P)) {
            print_current(self);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.search_open {
            self.search_open = false;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::PageUp)) {
            let p = self.viewer.current_page(600.0);
            if p > 0 {
                self.viewer.scroll_to_page(p - 1, 600.0);
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::PageDown)) {
            let p = self.viewer.current_page(600.0);
            if p + 1 < self.viewer.page_count() {
                self.viewer.scroll_to_page(p + 1, 600.0);
            }
        }
        if self.find_debounce > 0.0 {
            self.find_debounce -= dt;
            if self.find_debounce <= 0.0 {
                self.run_search();
            }
        }
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if let Some(p) = dropped.into_iter().next() {
            self.open_path(p, self.engine.clone());
        }
    }

    fn save_annotations(&mut self) -> Result<(), String> {
        let path = self
            .viewer
            .doc
            .as_ref()
            .and_then(|doc| doc.path.as_deref())
            .ok_or_else(|| "Cannot save annotations without a source PDF.".to_owned())?;
        crate::storage::save_annotations(path, &self.viewer.ink)
            .map_err(|e| format!("Could not save annotations: {e}"))?;
        self.viewer.mark_ink_saved();
        Ok(())
    }

    fn request_exit(&mut self, ctx: &egui::Context) {
        self.allow_exit = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn apply_action(&mut self, a: ToolbarAction) {
        match a {
            ToolbarAction::Open => {
                if cfg!(target_os = "android") {
                    // No native dialog reachable from a pure-native app:
                    // use the in-app browser.
                    let start = self
                        .settings
                        .last_dir
                        .as_deref()
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(crate::storage::start_dir);
                    self.picker.open(start);
                } else if let Some(f) = pick_file() {
                    self.open_path(f, self.engine.clone());
                }
            }
            ToolbarAction::Print => print_current(self),
            ToolbarAction::SearchToggle(v) => {
                self.search_open = v;
                self.settings.sidebar_open = v;
                self.settings.save();
            }
            ToolbarAction::ThemeNext => {
                self.theme_mode = self.theme_mode.next();
                self.theme = Theme::new(self.theme_mode);
                self.viewer.theme_mode = self.theme_mode;
                self.settings.theme = Some(self.theme_mode);
                self.settings.dark = self.theme_mode.is_dark();
                self.settings.save();
            }
            ToolbarAction::PageEnter(n) => self.viewer.scroll_to_page(n, 600.0),
            ToolbarAction::PrevPage => {
                let p = self.viewer.current_page(600.0);
                if p > 0 {
                    self.viewer.scroll_to_page(p - 1, 600.0);
                }
            }
            ToolbarAction::NextPage => {
                let p = self.viewer.current_page(600.0);
                if p + 1 < self.viewer.page_count() {
                    self.viewer.scroll_to_page(p + 1, 600.0);
                }
            }
            ToolbarAction::ZoomIn => self.viewer.set_zoom(self.viewer.zoom * 1.25),
            ToolbarAction::ZoomOut => self.viewer.set_zoom(self.viewer.zoom / 1.25),
            ToolbarAction::FitWidth => self.viewer.set_zoom(1.35),
            ToolbarAction::FitPage => self.viewer.set_zoom(1.0),
            ToolbarAction::InkClear => self.viewer.clear_ink(),
            ToolbarAction::InkToggle => self.viewer.style.toggle(),
        }
    }
}

pub fn pick_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let ps = r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = 'PDF files (*.pdf)|*.pdf|All files (*.*)|*.*'
if ($d.ShowDialog() -eq 'OK') { Write-Output $d.FileName }
"#;
        if let Ok(out) = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", ps])
            .output()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(std::path::PathBuf::from(s));
            }
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        for tool in ["zenity", "yad"] {
            if let Ok(out) = std::process::Command::new(tool)
                .args(["--file-selection", "--file-filter", "PDF files | *.pdf"])
                .output()
            {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(std::path::PathBuf::from(s));
                }
            }
        }
        None
    }
}

fn print_current(app: &mut App) {
    if let Some(p) = app.viewer.doc.as_ref().and_then(|d| d.path.clone()) {
        #[cfg(target_os = "windows")]
        {
            let _ = std::process::Command::new("rundll32")
                .args(["mshtml.dll,PrintHTML", &p.display().to_string()])
                .spawn();
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = std::process::Command::new("lp").arg(&p).spawn();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.tick(ui);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
    }
}
