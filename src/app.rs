//! PDFium — application shell (Rust, egui).
//!
//! Everything here is platform-agnostic. The desktop entry point lives in
//! `src/main.rs`; the Android entry point (`android_main`) lives in
//! `src/platform/android.rs`. Both create the same `App`.
use crate::core::library;
use crate::core::loader::{self, OpenEvent};
use crate::core::memory;
use crate::search;
use crate::ui::filedialog::FileDialog;
use crate::ui::filepicker::FilePicker;
use crate::ui::font as uifont;
use crate::ui::inkbar::InkBarAction;
use crate::ui::sidebar::{SidebarEvent, SidebarState};
use crate::ui::theme::{Mode, Theme, TOP_STRIP_HEIGHT};
use crate::ui::toolbar::{LedgeInk, LedgeView, ToolbarAction, ToolbarCtx, ToolbarState};
use crate::ui::Viewer;
use eframe::egui;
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
/// Persisted preferences. `dark` is a legacy flag from before themes were
/// explicit; it is only written for old settings-file compatibility and never
/// read for theme resolution — a missing/never-chosen `theme` means the
/// default (Light).
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct Settings {
    dark: bool,
    theme: Option<Mode>,
    sidebar_open: bool,
    last_dir: Option<String>,
    recent: Vec<String>,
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
    governor: memory::Governor,
    /// Native open-file dialog running on its own thread, if any.
    dialog: Option<FileDialog>,
    /// Answers from the background loader for the file being opened.
    open_rx: Option<flume::Receiver<loader::OpenMessage>>,
    /// Bumped per open request so stale loader answers are ignored.
    open_gen: u64,
    /// Display name of the file being opened (None when idle).
    opening: Option<String>,
    /// Path of the file being opened, recorded as "recent" once it loads.
    opening_path: Option<std::path::PathBuf>,
    theme_dirty: bool,
}

/// What the empty screen asked for.
enum EmptyAction {
    Open,
    Recent(String),
}

impl App {
    fn new(engine: Arc<Pdfium>) -> Self {
        let settings = Settings::load();
        // No explicit theme pick (never chosen, or a pre-theme settings
        // file) means the default: Light. Users who picked a theme keep it.
        let theme_mode = settings.theme.unwrap_or_default();
        let mut viewer = Viewer::new(memory::FALLBACK_TILE_BUDGET);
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
            dialog: None,
            find_debounce: 0.0,
            find_rx: None,
            exit_confirmation_open: false,
            exit_error: String::new(),
            allow_exit: false,
            governor: memory::Governor::new(),
            open_rx: None,
            open_gen: 0,
            opening: None,
            opening_path: None,
            theme_dirty: true,
        }
    }

    pub fn set_status_message(&mut self, message: String) {
        self.status_message = message;
    }

    /// Start opening `path`. Returns at once: a background thread reads the
    /// first page and the rest of the bookkeeping (see `core::loader`), and
    /// `poll_open` swaps the result in as it arrives.
    fn open_path(&mut self, path: std::path::PathBuf, engine: Arc<Pdfium>) {
        self.open_gen += 1;
        self.opening = Some(file_label(&path));
        self.opening_path = Some(path.clone());
        self.status_message.clear();
        self.open_rx = Some(loader::spawn(engine, path, self.open_gen));
    }

    fn poll_open(&mut self) {
        let Some(rx) = self.open_rx.clone() else {
            return;
        };
        while let Ok((generation, event)) = rx.try_recv() {
            if generation != self.open_gen {
                continue;
            }
            match event {
                OpenEvent::First { doc, preview, ink } => {
                    let workers = std::thread::available_parallelism()
                        .map(|n| n.get().clamp(1, 2))
                        .unwrap_or(2);
                    self.viewer.open(self.engine.clone(), doc, workers);
                    for tile in preview {
                        self.viewer.cache.insert(tile);
                    }
                    match ink {
                        Ok(strokes) => self.viewer.load_ink(strokes),
                        Err(e) => {
                            self.viewer.load_ink(Vec::new());
                            self.status_message =
                                format!("Your saved drawings could not be loaded: {e}");
                        }
                    }
                    self.sidebar.hits.clear();
                    self.sidebar.selected = None;
                    self.sidebar.last_query.clear();
                    if let Some(path) = self.opening_path.take() {
                        self.settings
                            .recent
                            .retain(|r| *r != path.display().to_string());
                        self.settings.recent.insert(0, path.display().to_string());
                        self.settings.recent.truncate(8);
                        self.settings.last_dir = path.parent().map(|p| p.display().to_string());
                        self.settings.save();
                    }
                    self.opening = None;
                }
                OpenEvent::Pages(infos) => {
                    self.viewer.set_page_infos(infos);
                    self.open_rx = None;
                }
                OpenEvent::Failed(reason) => {
                    let name = self.opening.take().unwrap_or_else(|| "that file".into());
                    self.opening_path = None;
                    self.open_rx = None;
                    self.status_message = format!("Couldn't open {name}. {reason}");
                }
            }
        }
    }

    /// Collect the answer from the native open-file dialog, if it has one.
    /// Called every frame; the UI thread is never blocked (see
    /// `ui::filedialog`).
    fn poll_dialog(&mut self) {
        if let Some(d) = &self.dialog {
            match d.poll() {
                Ok(Some(path)) => {
                    self.dialog = None;
                    self.open_path(path, self.engine.clone());
                }
                Ok(None) => self.dialog = None, // cancelled
                Err(std::sync::mpsc::TryRecvError::Empty) => {} // still open
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.dialog = None,
            }
        }
    }

    /// Open the native "pick a PDF" dialog off the UI thread.
    fn open_file_dialog(&mut self) {
        // Replacing any dialog still running is fine: the worker thread
        // outlives its receiver being dropped.
        self.dialog = Some(FileDialog::open());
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
        if self.theme_dirty {
            self.theme.apply(&ctx);
            self.theme_dirty = false;
        }
        self.poll_open();
        self.poll_dialog();
        let now = ctx.input(|i| i.time);
        if let Some(reading) = self.governor.poll(now, self.viewer.cache.bytes_used()) {
            self.viewer.apply_memory(reading);
        }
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
        // `floating` collects this frame's floating-chrome rects (ink
        // palette, ledges, keypad, OSK, status banner); it is declared
        // here at fn scope so it survives the draw block below and can
        // be published to the viewer afterwards.
        let mut floating: Vec<egui::Rect> = Vec::new();
        {
            let mut pending: Vec<ToolbarAction> = Vec::new();
            let title = match (&self.opening, &self.viewer.doc) {
                (Some(name), _) => format!("Opening {name}\u{2026}"),
                (None, Some(doc)) => doc.display_name(),
                (None, None) => "PDFium".to_owned(),
            };
            {
                let mut on_action = |a: ToolbarAction| pending.push(a);
                egui::Panel::top("toolbar-panel").show(ui, |ui| {
                    egui::Frame::new()
                        .fill(self.theme.bar_bg)
                        .stroke(egui::Stroke::new(1.0, self.theme.hairline))
                        .show(ui, |ui| {
                            crate::ui::toolbar::show_top(
                                ui,
                                &self.theme,
                                &title,
                                crate::ui::toolbar::TopState {
                                    search_open: self.search_open,
                                    mode: self.theme_mode,
                                    can_undo: self.viewer.can_undo(),
                                    can_redo: self.viewer.can_redo(),
                                },
                                self.viewer.zoom,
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
                                SidebarEvent::OskToggle => {
                                    self.sidebar.osk.open = !self.sidebar.osk.open;
                                }
                            }
                        }
                    });
            }

            let mut picked: Option<std::path::PathBuf> = None;
            let mut empty_action: Option<EmptyAction> = None;
            let mut ledge_actions: Vec<ToolbarAction> = Vec::new();
            let mut ink_action: Option<InkBarAction> = None;
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(self.theme.canvas_bg))
                .show(ui, |ui| {
                    if self.picker.is_open() {
                        picked = self.picker.ui(ui, &self.theme);
                    } else if self.viewer.doc.is_none() {
                        empty_action = empty_state(
                            ui,
                            &self.theme,
                            &self.settings.recent,
                            self.opening.as_deref(),
                        );
                    } else {
                        self.viewer.ui(ui, &self.theme);
                        let view = LedgeView {
                            page: self.viewer.current_page(600.0),
                            pages: self.viewer.page_count(),
                            ink_on: self.viewer.style.tool.draws(),
                            palette_open: self.viewer.style.palette_open(),
                            ink_color: self.viewer.style.color,
                        };
                        let mut push = |a: ToolbarAction| ledge_actions.push(a);
                        floating = crate::ui::toolbar::show_ledge(
                            &ctx,
                            ui.max_rect(),
                            &self.theme,
                            &mut self.toolbar,
                            view,
                            LedgeInk {
                                style: &mut self.viewer.style,
                                action: &mut ink_action,
                            },
                            ToolbarCtx {
                                on_action: &mut push,
                            },
                        );
                    }
                });
            for a in ledge_actions.drain(..) {
                self.apply_action(a);
            }
            // The ink palette lives inside the left ledge; its chips report
            // clear / done here.
            match ink_action {
                Some(InkBarAction::Clear) => self.viewer.clear_ink(),
                Some(InkBarAction::Done) => self.viewer.style.done(),
                None => {}
            }
            match empty_action {
                Some(EmptyAction::Open) => self.apply_action(ToolbarAction::Open),
                Some(EmptyAction::Recent(path)) => {
                    self.open_path(std::path::PathBuf::from(path), self.engine.clone())
                }
                None => {}
            }
            if let Some(p) = picked {
                self.open_path(p, self.engine.clone());
            }

            // On-screen keyboard for the find field (boards and tablets
            // have no keyboard egui could summon). Floats above the ledges.
            if self.search_open && self.sidebar.osk.open {
                let (ev, osk_rect) = crate::ui::osk::show(
                    &ctx,
                    &self.theme,
                    &mut self.sidebar.osk,
                    &mut self.sidebar.query,
                    280.0, // keep clear of the open find sidebar
                );
                floating.push(osk_rect);
                match ev {
                    Some(crate::ui::osk::OskEvent::Changed) => self.find_debounce = 0.25,
                    Some(crate::ui::osk::OskEvent::Search) => self.run_search(),
                    Some(crate::ui::osk::OskEvent::Close) => self.sidebar.osk.open = false,
                    None => {}
                }
            }

            if !self.status_message.is_empty() {
                let mut dismissed = false;
                let banner = egui::Area::new(egui::Id::unique("status-banner"))
                    .order(egui::Order::Foreground)
                    .anchor(egui::Align2::CENTER_TOP, [0.0, TOP_STRIP_HEIGHT + 20.0])
                    .show(&ctx, |ui| {
                        egui::Frame::new()
                            .fill(self.theme.panel_bg)
                            .stroke(egui::Stroke::new(1.5, self.theme.danger))
                            .corner_radius(14)
                            .inner_margin(egui::Margin::symmetric(16, 10))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(&self.status_message)
                                            .size(15.0)
                                            .color(self.theme.bar_text),
                                    );
                                    if ui.button("Dismiss").clicked() {
                                        dismissed = true;
                                    }
                                });
                            });
                    });
                floating.push(banner.response.rect);
                if dismissed {
                    self.status_message.clear();
                }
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
                        ui.label("You drew on this PDF and have not saved yet.");
                        ui.label("Save your drawings next to the PDF so they are here next time?");
                        if !self.exit_error.is_empty() {
                            ui.colored_label(egui::Color32::RED, &self.exit_error);
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Save").clicked() {
                                exit_action = Some(Some(true));
                            }
                            if ui.button("Don't save").clicked() {
                                exit_action = Some(Some(false));
                            }
                            if ui.button("Keep editing").clicked() {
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
        // Publish this frame's floating-chrome rects to the viewer (one
        // frame late at worst on the very first paint, which is fine:
        // they are static for a given palette/keypad/OSK state).
        self.viewer.floating_rects = floating;
        let ctrl = ctx.input(|i| i.modifiers.ctrl);
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::F)) {
            // Same path as the toolbar's find button, so the on-screen
            // keyboard can never outlive the find panel it edits.
            self.apply_action(ToolbarAction::SearchToggle(!self.search_open));
        }
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::O)) {
            self.open_file_dialog();
        }
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::P)) {
            print_current(self);
        }
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::G)) && self.viewer.doc.is_some() {
            self.toolbar.open_keypad();
        }
        // Zoom shortcuts back the toolbar tooltips: both the Equals row
        // (with or without Shift, i.e. "+" too) and Minus.
        if self.viewer.doc.is_some() {
            let zoom_in_key =
                ctx.input(|i| i.key_pressed(egui::Key::Equals) || i.key_pressed(egui::Key::Plus));
            if ctrl && zoom_in_key {
                self.apply_action(ToolbarAction::ZoomIn);
            }
            if ctrl && ctx.input(|i| i.key_pressed(egui::Key::Minus)) {
                self.apply_action(ToolbarAction::ZoomOut);
            }
        }
        if ctrl && self.viewer.doc.is_some() {
            let shift = ctx.input(|i| i.modifiers.shift);
            let key_z = ctx.input(|i| i.key_pressed(egui::Key::Z));
            let key_y = ctx.input(|i| i.key_pressed(egui::Key::Y));
            if key_y || (key_z && shift) {
                self.apply_action(ToolbarAction::Redo);
            } else if key_z {
                self.apply_action(ToolbarAction::Undo);
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            // Esc peels one layer at a time: keyboard first, then find.
            if self.sidebar.osk.open {
                self.sidebar.osk.open = false;
            } else if self.search_open {
                self.search_open = false;
            }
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
                } else {
                    self.open_file_dialog();
                }
            }
            ToolbarAction::Print => print_current(self),
            ToolbarAction::SearchToggle(v) => {
                self.search_open = v;
                if !v {
                    // No find field on screen, no keyboard for it either.
                    self.sidebar.osk.open = false;
                }
                self.settings.sidebar_open = v;
                self.settings.save();
            }
            ToolbarAction::ThemeNext => {
                self.theme_mode = self.theme_mode.next();
                self.theme = Theme::new(self.theme_mode);
                self.theme_dirty = true;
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
            ToolbarAction::FitWidth => self.viewer.fit_width(),
            ToolbarAction::FitPage => self.viewer.fit_page(),
            ToolbarAction::ActualSize => self.viewer.actual_size(),
            ToolbarAction::InkClear => self.viewer.clear_ink(),
            ToolbarAction::Undo => self.viewer.undo_ink(),
            ToolbarAction::Redo => self.viewer.redo_ink(),
            ToolbarAction::PenButton => self.viewer.style.pen_button(),
            ToolbarAction::InkDone => self.viewer.style.done(),
        }
    }
}

/// File name without the `.pdf` extension, for titles and the recent list.
fn file_label(path: &std::path::Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The screen with no document: one clear action, then recent files.
fn empty_state(
    ui: &mut egui::Ui,
    theme: &Theme,
    recent: &[String],
    opening: Option<&str>,
) -> Option<EmptyAction> {
    let mut action = None;
    let area = ui.max_rect();
    let column = (area.width() - 32.0).clamp(240.0, 460.0);
    let column_rect = egui::Rect::from_center_size(
        area.center(),
        egui::vec2(column, (area.height() - 32.0).max(200.0)),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(column_rect), |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space((column_rect.height() * 0.22).min(120.0));
            if let Some(name) = opening {
                ui.add(egui::Spinner::new().size(32.0).color(theme.accent));
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new(format!("Opening {name}\u{2026}"))
                        .size(18.0)
                        .color(theme.bar_text_muted),
                );
                return;
            }
            ui.label(
                egui::RichText::new("Open a PDF")
                    .font(egui::FontId::new(34.0, uifont::semibold()))
                    .color(theme.bar_text),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("Drop a file on this window, or choose one.")
                    .size(16.0)
                    .color(theme.bar_text_muted),
            );
            ui.add_space(20.0);
            let open = egui::Button::new(
                egui::RichText::new("Choose a PDF")
                    .size(18.0)
                    .color(theme.on_accent),
            )
            .fill(theme.accent)
            .corner_radius(14)
            .min_size(egui::vec2(240.0, 60.0));
            if ui.add(open).clicked() {
                action = Some(EmptyAction::Open);
            }
            if !recent.is_empty() {
                ui.add_space(28.0);
                ui.label(
                    egui::RichText::new("Recent")
                        .size(14.0)
                        .color(theme.bar_text_muted),
                );
                ui.add_space(4.0);
                for path in recent.iter().take(5) {
                    let p = std::path::Path::new(path);
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(column, 52.0), egui::Sense::click());
                    let painter = ui.painter_at(rect);
                    if resp.hovered() {
                        painter.rect_filled(rect, 12, theme.bar_bg);
                    }
                    painter.text(
                        rect.left_center() + egui::vec2(14.0, -9.0),
                        egui::Align2::LEFT_CENTER,
                        file_label(p),
                        egui::FontId::new(17.0, egui::FontFamily::Proportional),
                        theme.bar_text,
                    );
                    painter.text(
                        rect.left_center() + egui::vec2(14.0, 11.0),
                        egui::Align2::LEFT_CENTER,
                        p.parent()
                            .map(|d| d.display().to_string())
                            .unwrap_or_default(),
                        egui::FontId::new(13.0, egui::FontFamily::Proportional),
                        theme.bar_text_muted,
                    );
                    if resp.clicked() {
                        action = Some(EmptyAction::Recent(path.clone()));
                    }
                }
            }
        });
    });
    action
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
