//! ButterPDF's Liquid Glass interface (experimental), drawn with `rust-glass`.
//!
//! On the desktop it is a second program (`butterpdf-glass`, see
//! `src/glass_main.rs`) beside the classic egui one; on Android both
//! interfaces live inside the one `libbutterpdf.so` and `android_main`
//! starts whichever `crate::ui_mode` names. Pages are rendered by the same
//! MuPDF code the classic interface uses, on a worker thread, one image per
//! page.
//!
//! It reads and zooms PDFs for now; ink, tabs and the whiteboard stay in
//! the classic interface, one tap away ("Classic" on the bar). Glass needs
//! a GPU with Vulkan (what the Android build uses), DirectX 12 or Metal; if
//! the interface cannot start it hands control back to the classic one.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "android"))]
use std::sync::mpsc::TryRecvError;
use std::sync::mpsc::{channel, Receiver, Sender};
#[cfg(not(target_os = "android"))]
use std::time::Duration;

#[cfg(target_os = "android")]
use rust_glass::context::HostCommand;
use rust_glass::prelude::*;
#[cfg(not(target_os = "android"))]
use rust_glass::widgets::scroll::set_scroll_offset;
#[cfg(target_os = "android")]
use rust_glass::widgets::scroll::{scroll_offset, set_scroll_offset};
use rust_glass::Waker;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
use android::Browser;

use crate::core::document::{engine_open, Document};
use crate::core::render::render_page_rgba;
#[cfg(not(target_os = "android"))]
use crate::ui::filedialog::FileDialog;
use crate::ui_mode::{self, UiMode};

/// Gap under every page, in points.
const GAP: f32 = 18.0;
/// Pages never render wider than this many pixels; zooming past it enlarges.
const MAX_RENDER_W: u32 = 3072;
/// Most page images kept on the GPU.
const KEEP_IMAGES: usize = 16;
/// The glass bar floats at the top; on Android, drags that start below it
/// scroll the pages (there is no wheel to do it for us).
#[cfg(target_os = "android")]
const BAR_BOTTOM: f32 = 100.0;

struct Job {
    generation: u32,
    path: PathBuf,
    page: usize,
    width: u32,
}

struct Done {
    generation: u32,
    page: usize,
    width: u32,
    result: Result<(u32, u32, Vec<u8>), String>,
}

/// Renders pages on its own thread. MuPDF contexts are per thread, so the
/// worker opens the document itself; the UI thread never touches MuPDF.
fn spawn_worker(waker: Option<Waker>) -> (Sender<Job>, Receiver<Done>) {
    let (job_tx, job_rx) = channel::<Job>();
    let (done_tx, done_rx) = channel::<Done>();
    std::thread::Builder::new()
        .name("glass-render".into())
        .spawn(move || {
            let mut open: Option<(PathBuf, mupdf::Document)> = None;
            while let Ok(job) = job_rx.recv() {
                let same = open.as_ref().is_some_and(|(p, _)| *p == job.path);
                if !same {
                    open = engine_open(&job.path).ok().map(|d| (job.path.clone(), d));
                }
                let result = match &open {
                    Some((_, doc)) => render_page_rgba(doc, job.page, job.width),
                    None => Err("the file could not be opened".to_owned()),
                };
                let _ = done_tx.send(Done {
                    generation: job.generation,
                    page: job.page,
                    width: job.width,
                    result,
                });
                if let Some(w) = &waker {
                    w.wake();
                }
            }
        })
        .expect("spawn glass-render thread");
    (job_tx, done_rx)
}

/// Round a pixel width up to a multiple of 128, so a zoom gesture does not
/// ask for a new render on every frame.
fn quantize(width_px: f32) -> u32 {
    let w = width_px.max(128.0) as u32;
    (w.div_ceil(128) * 128).min(MAX_RENDER_W)
}

/// Where a widget sits, for logcat: the Android smoke test reads these
/// and taps (`x,y,w,h` in points; a native window exposes no widget tree
/// to uiautomator). Latest line wins — it is the settled layout.
fn log_rect(what: &str, r: Rect) {
    log::info!(
        "glass rect {what} {:.0},{:.0},{:.0},{:.0}",
        r.min.x,
        r.min.y,
        r.width(),
        r.height()
    );
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.intersects(&b)
}

struct GlassApp {
    start: Vec<PathBuf>,
    started: bool,
    path: Option<PathBuf>,
    doc: Option<Document>,
    /// 1.0 fits the page to the window width.
    zoom: f32,
    page: usize,
    goto: Option<usize>,
    generation: u32,
    images: HashMap<(usize, u32), ImageId>,
    pending: HashSet<(usize, u32)>,
    jobs: Option<Sender<Job>>,
    done: Option<Receiver<Done>>,
    #[cfg(not(target_os = "android"))]
    dialog: Option<FileDialog>,
    /// The Android file browser, while it is open (the desktop uses the
    /// native dialog of the system instead).
    #[cfg(target_os = "android")]
    browser: Option<Browser>,
    message: Option<String>,
}

impl GlassApp {
    fn new(start: Vec<PathBuf>) -> Self {
        Self {
            start,
            started: false,
            path: None,
            doc: None,
            zoom: 1.0,
            page: 0,
            goto: None,
            generation: 0,
            images: HashMap::new(),
            pending: HashSet::new(),
            jobs: None,
            done: None,
            #[cfg(not(target_os = "android"))]
            dialog: None,
            #[cfg(target_os = "android")]
            browser: None,
            message: None,
        }
    }

    fn clear_images(&mut self, ctx: &mut Context) {
        for id in self.images.values() {
            ctx.remove_image(*id);
        }
        self.images.clear();
        self.pending.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    fn open(&mut self, ctx: &mut Context, path: &Path) {
        match Document::open(path) {
            Ok(doc) => {
                log::info!(
                    "glass: opened {} pages from {}",
                    doc.pages.len(),
                    path.display()
                );
                self.clear_images(ctx);
                self.doc = Some(doc);
                self.path = Some(path.to_path_buf());
                self.page = 0;
                self.goto = Some(0);
                self.zoom = 1.0;
                self.message = None;
            }
            Err(e) => {
                log::warn!("glass: could not open {}: {e}", path.display());
                self.message = Some(format!("Could not open that file: {e}"));
            }
        }
    }

    /// Take finished renders and upload them.
    fn pump(&mut self, ctx: &mut Context) {
        let mut finished = Vec::new();
        if let Some(rx) = &self.done {
            while let Ok(d) = rx.try_recv() {
                finished.push(d);
            }
        }
        for d in finished {
            if d.generation != self.generation {
                continue;
            }
            self.pending.remove(&(d.page, d.width));
            match d.result {
                Ok((w, h, rgba)) => {
                    let id = ctx.add_image(w, h, rgba);
                    if let Some(old) = self.images.insert((d.page, d.width), id) {
                        ctx.remove_image(old);
                    }
                }
                Err(e) => self.message = Some(e),
            }
            ctx.request_repaint();
        }
        // Keep memory bounded: drop the pages furthest from the one in view.
        while self.images.len() > KEEP_IMAGES {
            let current = self.page;
            let far = self
                .images
                .keys()
                .copied()
                .max_by_key(|(p, _)| p.abs_diff(current));
            match far {
                Some(key) => {
                    if let Some(id) = self.images.remove(&key) {
                        ctx.remove_image(id);
                    }
                }
                None => break,
            }
        }
    }

    /// The best image already rendered for `page`: the wanted width if there
    /// is one, otherwise the widest, shown scaled until the sharp one lands.
    fn image_for(&self, page: usize, width: u32) -> Option<ImageId> {
        if let Some(id) = self.images.get(&(page, width)) {
            return Some(*id);
        }
        self.images
            .iter()
            .filter(|((p, _), _)| *p == page)
            .max_by_key(|((_, w), _)| *w)
            .map(|(_, id)| *id)
    }

    fn request(&mut self, page: usize, width: u32) {
        let key = (page, width);
        if self.images.contains_key(&key) || self.pending.contains(&key) || self.pending.len() >= 3
        {
            return;
        }
        let (Some(jobs), Some(path)) = (&self.jobs, &self.path) else {
            return;
        };
        let job = Job {
            generation: self.generation,
            path: path.clone(),
            page,
            width,
        };
        if jobs.send(job).is_ok() {
            self.pending.insert(key);
        }
    }

    /// Width of a page on screen, in points.
    fn page_width(&self, screen_w: f32) -> f32 {
        (screen_w - 32.0).clamp(240.0, 1100.0) * self.zoom
    }

    /// The scrolling column of pages.
    fn pages(&mut self, ui: &mut Ui) {
        // Android has no wheel: a finger drag scrolls the pages. A drag that
        // starts on the bar leaves the bar alone.
        #[cfg(target_os = "android")]
        {
            let (down, origin, delta) = {
                let input = &ui.ctx.input;
                (input.down, input.press_origin, input.delta)
            };
            if down && origin.y > BAR_BOTTOM {
                let off = scroll_offset(ui, "pages");
                set_scroll_offset(ui, "pages", off - delta);
            }
        }
        let screen = ui.ctx.screen;
        let ppp = ui.ctx.pixels_per_point;
        let Some(doc) = self.doc.as_ref() else {
            return;
        };
        let infos: Vec<(f32, f32)> = doc
            .pages
            .iter()
            .map(|p| (p.width_pt, p.height_pt))
            .collect();
        let w_pt = self.page_width(screen.width());
        let content_w = (w_pt + 32.0).max(screen.width());
        let heights: Vec<f32> = infos.iter().map(|(w, h)| w_pt * h / w.max(1.0)).collect();
        let qw = quantize(w_pt * ppp);

        if let Some(target) = self.goto.take() {
            let y: f32 = heights.iter().take(target).map(|h| h + GAP).sum();
            set_scroll_offset(ui, "pages", vec2(0.0, y));
        }

        let area = if content_w > screen.width() + 0.5 {
            ScrollArea::both().content_width(content_w)
        } else {
            ScrollArea::new()
        };
        let near = screen.expand(screen.height() * 0.5);
        let mid = screen.center().y;
        let mut closest = (f32::MAX, self.page);
        let mut wanted: Vec<usize> = Vec::new();
        let whole = Rect::from_min_size(vec2(0.0, 0.0), vec2(1.0, 1.0));

        let this = &*self;
        area.id("pages").insets(92.0, 40.0).show(ui, |ui| {
            for (i, h) in heights.iter().enumerate() {
                let slot = ui.allocate(vec2(content_w, h + GAP));
                let page = Rect::from_min_size(
                    vec2(slot.min.x + (content_w - w_pt) / 2.0, slot.min.y),
                    vec2(w_pt, *h),
                );
                let d = (page.center().y - mid).abs();
                if d < closest.0 {
                    closest = (d, i);
                }
                if !overlaps(slot, near) {
                    continue;
                }
                wanted.push(i);
                let image = this.image_for(i, qw);
                let mut p = ui.painter();
                p.shadow(page, 6.0, 22.0, Color::rgba(0.0, 0.0, 0.0, 0.35));
                match image {
                    Some(id) => p.image(page, 6.0, id, whole, Color::WHITE),
                    None => p.fill(page, 6.0, Color::WHITE),
                }
            }
        });
        self.page = closest.1;
        for i in wanted {
            self.request(i, qw);
        }
    }
}

impl App for GlassApp {
    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        if !self.started {
            self.started = true;
            let (jobs, done) = spawn_worker(ctx.waker());
            self.jobs = Some(jobs);
            self.done = Some(done);
            if let Some(first) = self.start.first().cloned() {
                self.open(ctx, &first);
            }
        }
        self.pump(ctx);

        #[cfg(not(target_os = "android"))]
        if let Some(dialog) = self.dialog.take() {
            match dialog.poll() {
                Ok(Some(path)) => self.open(ctx, &path),
                Ok(None) | Err(TryRecvError::Disconnected) => {}
                Err(TryRecvError::Empty) => {
                    self.dialog = Some(dialog);
                    ctx.request_repaint_after(Duration::from_millis(150));
                }
            }
        }

        // Something colourful for the glass to bend.
        let screen = ctx.screen;
        ctx.background().gradient(
            screen.expand(64.0),
            0.0,
            Color::INDIGO,
            Color::ORANGE,
            vec2(0.5, 0.5),
        );

        let mut open_clicked = false;
        let mut zoom_by = 1.0_f32;
        let mut step: i32 = 0;
        let mut classic = false;

        if self.doc.is_some() {
            region(ctx, "page-region", screen, |ui| self.pages(ui));

            let width = (screen.width() - 24.0).min(600.0);
            let bar =
                Rect::from_center_size(vec2(screen.center().x, 14.0 + 28.0), vec2(width, 56.0));
            let total = self.doc.as_ref().map_or(0, |d| d.pages.len());
            let label = format!("{} / {}", self.page + 1, total);
            let zoom_label = format!("{:.0}%", self.zoom * 100.0);
            // Five icons, the two labels and "Classic" do not fit a narrow
            // screen (a phone in portrait is ~390 points): the Classic
            // button ended up off screen entirely. On narrow screens the
            // labels go — the icons stay.
            let narrow = screen.width() < 420.0;
            Panel::new("glass-bar", bar).padding(8.0).show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    if ui.icon_button(Icon::Folder).clicked() {
                        open_clicked = true;
                    }
                    if ui.icon_button(Icon::Minus).clicked() {
                        zoom_by = 0.8;
                    }
                    if !narrow {
                        ui.label(&zoom_label);
                    }
                    if ui.icon_button(Icon::Plus).clicked() {
                        zoom_by = 1.25;
                    }
                    if ui.icon_button(Icon::ChevronLeft).clicked() {
                        step = -1;
                    }
                    if !narrow {
                        ui.label(&label);
                    }
                    if ui.icon_button(Icon::ChevronRight).clicked() {
                        step = 1;
                    }
                    let classic_button = ui.button("Classic");
                    if classic_button.clicked() {
                        classic = true;
                    }
                    log_rect("bar-classic", classic_button.rect);
                });
            });
        } else {
            let card = Rect::from_center_size(screen.center(), vec2(360.0, 230.0));
            let note = self.message.clone();
            let (mut open_rect, mut classic_rect) = (None, None);
            Panel::new("welcome", card).padding(24.0).show(ctx, |ui| {
                ui.heading("ButterPDF");
                ui.secondary("Liquid Glass edition");
                ui.space(14.0);
                let open = ui.prominent_button("Open a PDF");
                if open.clicked() {
                    open_clicked = true;
                }
                open_rect = Some(open.rect);
                let classic_button = ui.button("Classic interface");
                if classic_button.clicked() {
                    classic = true;
                }
                classic_rect = Some(classic_button.rect);
                if let Some(n) = &note {
                    ui.space(8.0);
                    ui.caption(n);
                }
            });
            if let (Some(o), Some(c)) = (open_rect, classic_rect) {
                log_rect("open", o);
                log_rect("welcome-classic", c);
            }
        }

        if open_clicked {
            #[cfg(target_os = "android")]
            {
                self.browser = Some(Browser::open());
            }
            #[cfg(not(target_os = "android"))]
            if self.dialog.is_none() {
                self.dialog = Some(FileDialog::open());
                ctx.request_repaint_after(Duration::from_millis(150));
            }
        }

        #[cfg(target_os = "android")]
        {
            let browser = self.browser.as_mut().map(|b| (b.show(ctx), b.closed()));
            if let Some((picked, closed)) = browser {
                if picked.is_some() || closed {
                    if let Some(path) = picked {
                        self.open(ctx, &path);
                    }
                    self.browser = None;
                }
            }
        }

        if (zoom_by - 1.0).abs() > f32::EPSILON {
            self.zoom = (self.zoom * zoom_by).clamp(0.5, 4.0);
        }
        if step != 0 {
            let last = self
                .doc
                .as_ref()
                .map_or(0, |d| d.pages.len().saturating_sub(1));
            let target = (self.page as i32 + step).clamp(0, last as i32) as usize;
            self.goto = Some(target);
        }
        if classic {
            let files: Vec<PathBuf> = self.path.iter().cloned().collect();
            // On Android both interfaces are this process: remember the
            // choice, bring the classic activity up, and end this one.
            #[cfg(target_os = "android")]
            {
                ui_mode::switch_to(UiMode::Classic, &files);
                ctx.host_commands.push(HostCommand::Close);
            }
            #[cfg(not(target_os = "android"))]
            if ui_mode::switch_to(UiMode::Classic, &files) {
                std::process::exit(0);
            }
            #[cfg(not(target_os = "android"))]
            {
                self.message =
                    Some("The classic interface was not found next to this program.".into());
            }
        }
    }

    fn file_dropped(&mut self, ctx: &mut Context, path: &Path) {
        self.open(ctx, path);
    }

    fn renderer_reset(&mut self, ctx: &mut Context) {
        // The renderer's textures died with it: forget the rendered pages
        // and let the pages ask the worker for them again.
        self.clear_images(ctx);
    }
}

/// Runs the interface in a window of its own (the desktop program).
pub fn run(files: Vec<PathBuf>, options: Options) -> Result<(), String> {
    rust_glass::run(options, GlassApp::new(files))
}

/// Runs the interface inside `android_main`. On Android the event loop must
/// be built from the AndroidApp the framework passes in, which only
/// `rust_glass::run_android` can do.
#[cfg(target_os = "android")]
pub fn run_android(
    android_app: android_activity::AndroidApp,
    files: Vec<PathBuf>,
) -> Result<(), String> {
    let options = Options {
        title: "ButterPDF".into(),
        ..Options::default()
    };
    rust_glass::run_android(android_app, options, GlassApp::new(files))
}
