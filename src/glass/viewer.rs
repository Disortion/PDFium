//! The PDF canvas on glass: scroll/zoom state, tile scheduling, painting,
//! ink layer. A faithful port of the classic `ui::viewer` — the state
//! machine, the tile pipeline and the gesture handling are the same code
//! (the gesture engine even runs unmodified, fed with egui-shaped events
//! synthesized from glass input); only the painting goes through the
//! glass painter and the tiles upload as glass images.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rust_glass::prelude::*;

use crate::core::layout::{LaidOutPage, PageLayout};
use crate::core::render::{render_tile, RenderPool, Source};
use crate::core::tile::{self, Done, Job, RenderedTile, TileCache, TileKey};
use crate::search::SearchHit;
use crate::ui::gestures::{Gesture, GestureEngine, InkStroke};
use crate::ui::ink::{original_index, stroke_hit, InkEdit, InkStyle, Tool, UNDO_LIMIT};
use crate::ui::shapes::{shape_anchors, shape_outline};
use crate::ui::theme::Theme;
use crate::ui::viewer::{event_in_canvas, event_on_floating, RenderOpts};

use super::theme::{eg, gc, gr, gv};

/// (page index, fraction down that page) of a document-space y.
fn anchor_at(layout: &PageLayout, y: f32) -> (usize, f32) {
    match layout.page_at_y(y) {
        Some(p) => (p.index, ((y - p.top) / p.height.max(1.0)).clamp(0.0, 1.0)),
        None => {
            let last = layout.pages.len().saturating_sub(1);
            (layout.pages.partition_point(|p| p.top < y).min(last), 0.0)
        }
    }
}

fn y_from_anchor(layout: &PageLayout, (index, frac): (usize, f32)) -> f32 {
    layout
        .pages
        .get(index)
        .map(|p| p.top + frac * p.height)
        .unwrap_or(0.0)
}

/// Glass images for tiles, kept alive while the cache holds the bytes.
type TextureCache = HashMap<TileKey, (Arc<Vec<u8>>, ImageId)>;

/// A text-row fetch in flight: which page it is for, and the worker's
/// answer channel. The answer is (page, char boxes in PDF points, y-up).
type RowFetch = (usize, flume::Receiver<RowFetchResult>);
type RowFetchResult = (usize, Vec<(f32, f32, f32, f32)>);

/// How close (screen px) a shape point must be to an anchor dot to snap.
const SNAP_RADIUS: f32 = 20.0;

/// In-frame tile renders while the zoom is settled (scrolling): at most
/// this many tiles per frame…
const SYNC_TILES_PER_FRAME: usize = 8;
/// …and at most this much wall time inside MuPDF before the rest of the
/// missing tiles falls back to the async pool + coarse placeholder.
const SYNC_FRAME_BUDGET: Duration = Duration::from_millis(6);
/// A single tile slower than this smells like hardware MuPDF cannot keep
/// up on; `sync_overruns` counts these and eventually parks the pass.
const SYNC_TILE_OVERRUN: Duration = Duration::from_millis(12);
const SYNC_OVERRUN_LIMIT: u8 = 3;

/// One frame's in-frame tile-render pass. Created at the top of `ui()`;
/// disabled from the start while a pinch is animating or when no document
/// is open, and it stops once either budget runs out.
#[derive(Debug)]
struct SyncPass {
    enabled: bool,
    tiles: usize,
    deadline: Instant,
}

impl SyncPass {
    fn new(enabled: bool) -> Self {
        Self {
            enabled,
            tiles: 0,
            deadline: Instant::now() + SYNC_FRAME_BUDGET,
        }
    }

    fn can_render(&self) -> bool {
        self.enabled && self.tiles < SYNC_TILES_PER_FRAME && Instant::now() < self.deadline
    }

    fn record(&mut self) {
        self.tiles += 1;
    }
}

/// One live snap-highlighter drag: which pages the sweep has visited and
/// the band the pointer has covered so far (document space, y-down).
#[derive(Debug, Clone)]
struct SnapDrag {
    pages: Vec<usize>,
    band: egui::Rect,
}

impl SnapDrag {
    /// The rows the sweep has covered so far.
    fn band_rects(&self, rows: &HashMap<usize, Vec<egui::Rect>>) -> Vec<egui::Rect> {
        let mut out = Vec::new();
        for &page in &self.pages {
            if let Some(page_rows) = rows.get(&page) {
                for r in page_rows {
                    let v_hit = self.band.bottom() + ROW_TOLERANCE >= r.top()
                        && self.band.top() - ROW_TOLERANCE <= r.bottom();
                    let h_hit = self.band.right() + ROW_TOLERANCE >= r.left()
                        && self.band.left() - ROW_TOLERANCE <= r.right();
                    if v_hit && h_hit {
                        out.push(*r);
                    }
                }
            }
        }
        out
    }
}

/// Coalesce the char boxes of one page into the text *rows* the snap
/// highlighter snaps to (document space, y-down).
fn text_rows_from_char_boxes(
    boxes: &[(f32, f32, f32, f32)],
    page_top: f32,
    height_pt: f32,
) -> Vec<egui::Rect> {
    // 1. PDF-space boxes (y-up) -> document-space rects (y-down).
    let mut doc: Vec<egui::Rect> = boxes
        .iter()
        .filter(|&&(x0, _, x1, _)| x1 > x0)
        .map(|&(x0, y0, x1, y1)| {
            let top = page_top + (height_pt - y1);
            let bottom = page_top + (height_pt - y0);
            egui::Rect::from_min_max(egui::pos2(x0, top), egui::pos2(x1, bottom.max(top + 1.0)))
        })
        .collect();
    doc.sort_by_key(|r| (r.top() as i32, r.left() as i32));
    // 2. Glue boxes into rows.
    let mut rows: Vec<egui::Rect> = Vec::new();
    for r in doc {
        let Some(last) = rows.last_mut() else {
            rows.push(r);
            continue;
        };
        let overlap = last.bottom().min(r.bottom()) - last.top().max(r.top());
        let same_line = overlap > 0.5 * last.height().min(r.height()).max(1.0);
        let gap_x = r.left() - last.right();
        let near_x = gap_x <= (last.height() + r.height()) * 0.25 + 2.0;
        if same_line && near_x {
            *last = last.union(r);
        } else {
            rows.push(r);
        }
    }
    rows
}

/// Vertical tolerance (document space) around a text row.
const ROW_TOLERANCE: f32 = 2.0;

/// Glass input, as the gesture engine's egui-shaped events: the pointer
/// stream (mouse, and the first finger through glass's single-pointer
/// view) plus every finger the touchscreen reported this frame. The
/// engine ignores the mouse stream while touch contacts exist, so both
/// can be forwarded together.
pub(crate) fn egui_events(input: &rust_glass::input::Input) -> Vec<egui::Event> {
    let mut out = Vec::new();
    if let Some(p) = input.pointer {
        out.push(egui::Event::PointerMoved(egui::pos2(p.x, p.y)));
    }
    if input.pressed {
        let pos = input
            .pointer
            .unwrap_or(rust_glass::geometry::vec2(-1.0, -1.0));
        out.push(egui::Event::PointerButton {
            pos: egui::pos2(pos.x, pos.y),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
    }
    if input.released {
        let pos = input
            .pointer
            .unwrap_or(rust_glass::geometry::vec2(-1.0, -1.0));
        out.push(egui::Event::PointerButton {
            pos: egui::pos2(pos.x, pos.y),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
    }
    for (id, phase, pos, force) in &input.fingers {
        let phase = match phase {
            rust_glass::input::FingerPhase::Down => egui::TouchPhase::Start,
            rust_glass::input::FingerPhase::Move => egui::TouchPhase::Move,
            rust_glass::input::FingerPhase::Up => egui::TouchPhase::End,
            rust_glass::input::FingerPhase::Cancel => egui::TouchPhase::Cancel,
        };
        out.push(egui::Event::Touch {
            device_id: egui::TouchDeviceId(0),
            id: egui::TouchId(*id),
            phase,
            pos: egui::pos2(pos.x, pos.y),
            force: *force,
        });
    }
    out
}

pub struct Viewer {
    pub doc: Option<Arc<crate::core::document::Document>>,
    pub layout: PageLayout,
    pub pool: Option<RenderPool>,
    /// The source the pool was spawned from.
    source: Source,
    /// This (UI) thread's private engine handle for the in-frame tile
    /// renders.
    sync_doc: Option<mupdf::Document>,
    sync_overruns: u8,
    pub cache: TileCache,
    /// Scroll offset: document-space y of the top of the viewport.
    pub scroll_top: f32,
    /// Scroll velocity for inertia after a fling (doc px/frame).
    velocity: f32,
    pub zoom: f32,
    /// Pending zoom from an in-flight pinch, applied smoothly.
    zoom_display: f32,
    /// Finished strokes, in document space.
    pub ink: Vec<InkStroke>,
    ink_dirty: bool,
    undo_stack: Vec<InkEdit>,
    redo_stack: Vec<InkEdit>,
    erase_group: Vec<(usize, InkStroke)>,
    /// Text rows per page (document space, y-down), for the snap
    /// highlighter.
    text_rows: HashMap<usize, Vec<egui::Rect>>,
    text_rows_pending: HashSet<usize>,
    text_rows_rx: Vec<RowFetch>,
    snap_drag: Option<SnapDrag>,
    shape_origin: egui::Pos2,
    snap_hint: Option<egui::Pos2>,
    pub show_ink: bool,
    /// Active tool, colour and size.
    pub style: InkStyle,
    /// Stroke being drawn right now.
    live: Option<InkStroke>,
    last_erase: Option<egui::Pos2>,
    /// Horizontal pan in screen px.
    scroll_x: f32,
    canvas_w: f32,
    canvas_h: f32,
    textures: TextureCache,
    /// Highlight boxes for the active search hit (page -> boxes in pt).
    pub active_hit: Option<SearchHit>,
    pub hit_boxes: Vec<(f32, f32, f32, f32)>,
    pub gestures: GestureEngine,
    /// Render/optimization switches (from the settings page).
    pub render: RenderOpts,
    /// Tiles scheduled this frame (dedup across frames).
    inflight: HashSet<TileKey>,
    /// Smooth-scroll target (doc y); eased toward each frame.
    scroll_target: Option<f32>,
    /// Screen rects of the floating chrome this frame. Presses that start
    /// inside them are button taps, not strokes.
    pub floating_rects: Vec<egui::Rect>,
    workers: usize,
}

impl Viewer {
    pub fn new(cache_budget_bytes: usize) -> Self {
        Self {
            doc: None,
            layout: PageLayout::from_infos(&[], 1.0, Default::default(), 24.0, 12.0),
            pool: None,
            source: Source::Bytes(Arc::new(Vec::new())),
            sync_doc: None,
            sync_overruns: 0,
            cache: TileCache::new(cache_budget_bytes),
            scroll_top: 0.0,
            velocity: 0.0,
            zoom: 1.0,
            zoom_display: 1.0,
            ink: Vec::new(),
            ink_dirty: false,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            erase_group: Vec::new(),
            text_rows: HashMap::new(),
            text_rows_pending: HashSet::new(),
            text_rows_rx: Vec::new(),
            snap_drag: None,
            shape_origin: egui::Pos2::ZERO,
            snap_hint: None,
            show_ink: true,
            style: InkStyle::default(),
            live: None,
            last_erase: None,
            scroll_x: 0.0,
            canvas_w: 0.0,
            canvas_h: 0.0,
            textures: HashMap::new(),
            active_hit: None,
            hit_boxes: Vec::new(),
            gestures: GestureEngine::new(Default::default()),
            render: RenderOpts::default(),
            inflight: HashSet::new(),
            scroll_target: None,
            floating_rects: Vec::new(),
            workers: 1,
        }
    }

    /// Open a document (replacing any previous one) and spin up its pool.
    pub fn open(
        &mut self,
        ctx: &mut Context,
        doc: crate::core::document::Document,
        workers: usize,
    ) {
        if let Some(pool) = self.pool.take() {
            pool.set_wanted_tiles(HashSet::new());
        }
        self.cache.clear();
        self.drop_images(ctx);
        self.inflight.clear();
        self.ink.clear();
        self.reset_history();
        self.ink_dirty = false;
        self.live = None;
        self.scroll_x = 0.0;
        self.active_hit = None;
        self.hit_boxes.clear();
        self.text_rows.clear();
        self.text_rows_pending.clear();
        self.text_rows_rx.clear();
        self.snap_drag = None;
        self.scroll_top = 0.0;
        self.velocity = 0.0;
        self.zoom = 1.0;
        self.zoom_display = 1.0;
        let doc = Arc::new(doc);
        let source = match doc.path.as_ref() {
            Some(p) => Source::File(p.clone()),
            None => Source::File(std::path::PathBuf::from("in-memory.pdf")),
        };
        self.layout = PageLayout::compute(&doc, 1.0, Default::default(), 24.0, 12.0);
        self.pool = Some(RenderPool::spawn(source.clone(), workers));
        self.source = source;
        self.sync_doc = None;
        self.sync_overruns = 0;
        self.workers = workers;
        self.doc = Some(doc);
    }

    /// Replace the provisional page geometry with the measured one,
    /// keeping the reader exactly where they were.
    pub fn set_page_infos(
        &mut self,
        ctx: &mut Context,
        infos: Vec<crate::core::document::PageInfo>,
    ) {
        let Some(doc) = self.doc.clone() else { return };
        if infos.len() != doc.pages.len() || infos == doc.pages {
            return;
        }
        let top_anchor = anchor_at(&self.layout, self.scroll_top);
        let target_anchor = self.scroll_target.map(|y| anchor_at(&self.layout, y));
        let new_doc = Arc::new(doc.with_pages(infos));
        self.layout = PageLayout::compute(&new_doc, 1.0, Default::default(), 24.0, 12.0);
        self.doc = Some(new_doc.clone());
        self.scroll_top = y_from_anchor(&self.layout, top_anchor);
        self.scroll_target = target_anchor.map(|a| y_from_anchor(&self.layout, a));
        self.clamp_scroll();
        self.cache.clear();
        self.drop_images(ctx);
        self.inflight.clear();
        if let Some(new_doc_path) = new_doc.path.clone() {
            if let Some(old) = self.pool.take() {
                old.set_wanted_tiles(HashSet::new());
            }
            let source = Source::File(new_doc_path);
            self.pool = Some(RenderPool::spawn(source.clone(), self.workers));
            self.source = source;
            self.sync_doc = None;
            self.sync_overruns = 0;
        }
    }

    /// Free every GPU image; the RGBA tiles survive in the cache.
    pub fn drop_images(&mut self, ctx: &mut Context) {
        for (_, (_, id)) in self.textures.drain() {
            ctx.remove_image(id);
        }
    }

    /// Zoom so the widest page fills the canvas (with a small margin).
    pub fn fit_width(&mut self) {
        let page = self.current_page(self.canvas_h.max(1.0));
        let avail = (self.canvas_w - 48.0).max(120.0);
        self.set_zoom(avail / self.layout.content_width.max(1.0));
        self.scroll_to_page(page, 0.0);
    }

    /// Zoom so the current page fits the canvas entirely.
    pub fn fit_page(&mut self) {
        let page = self.current_page(self.canvas_h.max(1.0));
        let Some(p) = self.layout.pages.get(page) else {
            return;
        };
        let by_h = (self.canvas_h - 48.0).max(120.0) / p.height.max(1.0);
        let by_w = (self.canvas_w - 48.0).max(120.0) / p.width.max(1.0);
        self.set_zoom(by_h.min(by_w));
        self.scroll_to_page(page, 0.0);
    }

    /// Reset to 100 %.
    pub fn actual_size(&mut self) {
        let page = self.current_page(self.canvas_h.max(1.0));
        self.set_zoom(1.0);
        self.scroll_to_page(page, 0.0);
    }

    /// Park this viewer as a background tab without a context at hand:
    /// the pool stops scheduling and the cache trims, but the GPU images
    /// stay (they come back instantly when the tab returns).
    pub fn pause_for_switch(&mut self) {
        if let Some(pool) = &self.pool {
            pool.set_wanted_tiles(HashSet::new());
        }
        self.inflight.clear();
        self.cache
            .trim_to(crate::core::memory::BACKGROUND_TILE_BUDGET);
    }

    /// Bring a parked viewer back to the front.
    pub fn resume(&mut self, budget_bytes: usize) {
        self.cache.set_budget(budget_bytes);
    }

    /// Is anything still animating or rendering?
    pub fn is_animating(&self) -> bool {
        (self.zoom_display - self.zoom).abs() >= 0.005
            || self.scroll_target.is_some()
            || self.velocity.abs() > 0.4
            || self.live.is_some()
            || self.gestures.has_pending()
            || !self.inflight.is_empty()
            || !self.text_rows_rx.is_empty()
    }

    pub fn has_unsaved_ink(&self) -> bool {
        self.ink_dirty
    }

    pub fn load_ink(&mut self, ink: Vec<InkStroke>) {
        self.ink = ink;
        self.reset_history();
        self.ink_dirty = false;
    }

    pub fn mark_ink_saved(&mut self) {
        self.ink_dirty = false;
    }

    pub fn page_count(&self) -> usize {
        self.doc.as_ref().map(|d| d.page_count()).unwrap_or(0)
    }

    /// The canvas height of the last painted frame (logical px).
    pub fn canvas_height(&self) -> f32 {
        self.canvas_h
    }

    pub fn current_page(&self, view_h: f32) -> usize {
        self.layout
            .dominant_page(
                self.scroll_top,
                self.scroll_top + view_h / self.zoom_display,
            )
            .unwrap_or(0)
    }

    /// The page to remember for this document.
    pub fn resume_page(&self) -> usize {
        self.current_page(self.canvas_h.max(1.0))
    }

    /// Put the top of page `index` at the top of the view, at once.
    pub fn jump_to_page_now(&mut self, index: usize) {
        if let Some(top) = self.layout.page_top(index) {
            self.scroll_target = None;
            self.velocity = 0.0;
            self.scroll_top = (top - 8.0).max(0.0);
            self.clamp_scroll();
        }
    }

    pub fn zoom_about(&mut self, factor: f32, center: egui::Pos2, canvas: egui::Rect) {
        let new_zoom = (self.zoom * factor).clamp(PageLayout::MIN_ZOOM, PageLayout::MAX_ZOOM);
        if new_zoom == self.zoom {
            return;
        }
        let (bx, by) = self.screen_to_doc(center, canvas);
        self.zoom = new_zoom;
        self.zoom_display = new_zoom;
        self.scroll_top = by - (center.y - canvas.top()) / new_zoom;
        let spare = (canvas.width() - self.layout.content_width * new_zoom).max(0.0) / 2.0;
        self.scroll_x = canvas.left() + spare + bx * new_zoom - center.x;
        self.clamp_scroll();
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(PageLayout::MIN_ZOOM, PageLayout::MAX_ZOOM);
        self.clamp_scroll();
    }

    pub fn scroll_by(&mut self, delta: egui::Vec2) {
        self.scroll_target = None;
        self.scroll_top -= delta.y / self.zoom_display;
        self.scroll_x -= delta.x;
        self.clamp_scroll();
        self.velocity = -delta.y / self.zoom_display;
    }

    pub fn scroll_to_page(&mut self, index: usize, view_h: f32) {
        if let Some(top) = self.layout.page_top(index) {
            self.scroll_target = Some((top - 8.0).max(0.0));
            self.velocity = 0.0;
            let _ = view_h;
        }
    }

    fn clamp_scroll(&mut self) {
        let view_h = if self.canvas_h > 0.0 {
            self.canvas_h
        } else {
            600.0
        };
        let max_y = (self.layout.content_height - view_h / self.zoom_display + 24.0).max(0.0);
        self.scroll_top = self.scroll_top.clamp(0.0, max_y);
        let max_x = (self.layout.content_width * self.zoom_display - self.canvas_w).max(0.0);
        self.scroll_x = self.scroll_x.clamp(0.0, max_x);
    }

    /// Screen x of document x = 0: page centring plus horizontal pan.
    fn origin_x(&self, canvas: egui::Rect) -> f32 {
        let content_w = self.layout.content_width * self.zoom_display;
        let spare = (canvas.width() - content_w).max(0.0) / 2.0;
        canvas.left() + spare - self.scroll_x
    }

    /// Screen (canvas) point -> document space.
    pub fn screen_to_doc(&self, p: egui::Pos2, canvas: egui::Rect) -> (f32, f32) {
        let x = (p.x - self.origin_x(canvas)) / self.zoom_display;
        let y = self.scroll_top + (p.y - canvas.top()) / self.zoom_display;
        (x, y)
    }

    /// Document point -> screen.
    pub fn doc_to_screen(&self, x: f32, y: f32, canvas: egui::Rect) -> egui::Pos2 {
        egui::pos2(
            self.origin_x(canvas) + x * self.zoom_display,
            canvas.top() + (y - self.scroll_top) * self.zoom_display,
        )
    }

    pub fn page_screen_rect(&self, page: &LaidOutPage, canvas: egui::Rect) -> egui::Rect {
        let left = self.origin_x(canvas);
        let top = canvas.top() + (page.top - self.scroll_top) * self.zoom_display;
        egui::Rect::from_min_size(
            egui::pos2(left, top),
            egui::vec2(
                page.width * self.zoom_display,
                page.height * self.zoom_display,
            ),
        )
    }

    fn point_on_page(&self, p: egui::Pos2, canvas: egui::Rect) -> bool {
        let (x, y) = self.screen_to_doc(p, canvas);
        self.layout
            .page_at_y(y)
            .is_some_and(|page| (0.0..=page.width).contains(&x))
    }

    /// Draw + interact, inside `canvas` (glass points). Returns nothing;
    /// input becomes gestures handled internally.
    pub fn ui(&mut self, ui: &mut Ui, canvas_g: rust_glass::geometry::Rect, theme: &Theme) {
        let canvas = eg(canvas_g);
        self.canvas_w = canvas.width();
        self.canvas_h = canvas.height();
        let time = ui.ctx.time;
        let dt = ui.ctx.dt;

        let Some(doc) = self.doc.clone() else {
            return;
        };

        // Smooth display zoom toward real zoom (pinch feels fluid).
        self.zoom_display += (self.zoom - self.zoom_display) * 0.35;
        if (self.zoom_display - self.zoom).abs() < 0.005 {
            self.zoom_display = self.zoom;
        }

        // Snap-highlighter row fetches landing this frame become rows.
        self.poll_rows_impl();

        // Inertia + eased target scroll.
        if let Some(target) = self.scroll_target {
            self.scroll_top += (target - self.scroll_top) * 0.22;
            self.clamp_scroll();
            let clamped_target = target.min(
                (self.layout.content_height - self.canvas_h.max(1.0) / self.zoom_display + 24.0)
                    .max(0.0),
            );
            if (self.scroll_top - clamped_target).abs() < 0.5 || self.scroll_top == clamped_target {
                self.scroll_top = clamped_target;
                self.scroll_target = None;
            }
        } else if self.velocity.abs() > 0.4 {
            self.scroll_top += self.velocity;
            let dt = dt.min(0.1);
            self.velocity *= (-5.0 * dt).exp();
            self.clamp_scroll();
        } else {
            self.velocity = 0.0;
        }
        self.clamp_scroll();

        // Collect finished tiles.
        if let Some(pool) = &self.pool {
            while let Ok(done) = pool.done_rx.try_recv() {
                match done {
                    Done::Ready(t) => {
                        self.inflight.remove(&t.key);
                        self.cache.insert(t);
                    }
                    Done::Failed { key, .. } => {
                        self.inflight.remove(&key);
                    }
                }
            }
        }

        // Whatever is painted from here on is protected from eviction.
        self.cache.begin_frame();

        // ---- Paint visible pages ----
        let view_h_doc = canvas.height() / self.zoom_display;
        let scroll_direction = self
            .scroll_target
            .map(|target| target - self.scroll_top)
            .unwrap_or(self.velocity);
        let (prefetch_before, prefetch_after) = prefetch_extents(view_h_doc, scroll_direction);
        let (vy0, vy1) = (
            self.scroll_top - prefetch_before - 40.0,
            self.scroll_top + view_h_doc + prefetch_after + 40.0,
        );
        let prefetch_before_rect = egui::Rect::from_min_max(
            egui::pos2(
                canvas.left(),
                canvas.top() - prefetch_before * self.zoom_display,
            ),
            canvas.min,
        );
        let prefetch_after_rect = egui::Rect::from_min_max(
            egui::pos2(canvas.left(), canvas.bottom()),
            egui::pos2(
                canvas.right(),
                canvas.bottom() + prefetch_after * self.zoom_display,
            ),
        );

        let render_zoom = (self.zoom * ui.ctx.pixels_per_point).min(4.0);
        let target_step = tile::snap_scale(render_zoom);
        let preview_step = target_step.min(tile::snap_scale(0.25));
        self.cache.purge_scales(&[target_step, preview_step]);
        let mut preview_jobs: Vec<(f32, Job)> = Vec::new();
        let mut target_jobs: Vec<(f32, Job)> = Vec::new();
        let mut prefetch_jobs: Vec<Job> = Vec::new();
        let mut wanted_tiles = HashSet::new();
        let zoom_settled = (self.zoom - self.zoom_display).abs() < 0.005;
        let mut sync = SyncPass::new(
            zoom_settled
                && self.render.crisp_scrolling
                && self.pool.is_some()
                && self.sync_overruns < SYNC_OVERRUN_LIMIT,
        );
        for page_index in self.layout.visible_range(vy0, vy1) {
            let page = &self.layout.pages[page_index];
            let rect = self.page_screen_rect(page, canvas);
            let is_visible = rect.intersects(canvas);
            let prefetch_before_page = rect.intersects(prefetch_before_rect);
            let prefetch_after_page = rect.intersects(prefetch_after_rect);
            if !is_visible && !prefetch_before_page && !prefetch_after_page {
                continue;
            }
            {
                let mut p = ui.painter();
                if is_visible {
                    p.fill(
                        gr(rect.expand(1.0)),
                        Corner::Radius(2.0),
                        gc(theme.page_shadow),
                    );
                    p.fill(gr(rect), Corner::Radius(2.0), gc(theme.paper));
                }
            }

            let pi = &doc.pages[page.index];
            let grid =
                tile::PageTileGrid::new(page.index as u32, pi.width_pt, pi.height_pt, render_zoom);
            let preview_grid = tile::PageTileGrid::new(
                page.index as u32,
                pi.width_pt,
                pi.height_pt,
                tile::ladder_scale(preview_step),
            );
            let visible_keys = if is_visible {
                visible_tile_keys(&grid, pi.rotation, rect, canvas, self.zoom_display)
            } else {
                Vec::new()
            };
            // In-frame pass: render this page's missing visible tiles now.
            if sync.can_render() {
                let missing: Vec<TileKey> = visible_keys
                    .iter()
                    .filter(|k| !self.cache.contains(k) && !self.inflight.contains(k))
                    .copied()
                    .collect();
                if !missing.is_empty() && self.sync_doc.is_none() {
                    self.sync_doc = open_sync_doc(&self.source);
                }
                for key in missing {
                    if !sync.can_render() {
                        break;
                    }
                    let Some(sync_doc) = self.sync_doc.as_ref() else {
                        sync.enabled = false;
                        break;
                    };
                    let started = Instant::now();
                    match render_tile(sync_doc, key, grid.w, grid.h, false) {
                        Ok(t) => {
                            self.cache.insert(t);
                            sync.record();
                            if started.elapsed() > SYNC_TILE_OVERRUN {
                                self.sync_overruns += 1;
                            }
                        }
                        Err(_) => {
                            sync.enabled = false;
                            break;
                        }
                    }
                }
            }
            let mut target_missing = false;
            for key in visible_keys {
                let t_rect = tile_screen_rect(&grid, &key, rect.min, self.zoom_display);
                match self.cache.get(&key) {
                    Some(t) => {
                        let id = tile_image(ui.ctx, &mut self.textures, &t);
                        let mut p = ui.painter();
                        p.image(gr(t_rect), 0.0, id, image_uv(), gc(egui::Color32::WHITE));
                    }
                    None => {
                        target_missing = true;
                        wanted_tiles.insert(key);
                        if self.render.placeholders {
                            for step in (0..key.scale_step).rev() {
                                let g0 = tile::PageTileGrid::new(
                                    page.index as u32,
                                    pi.width_pt,
                                    pi.height_pt,
                                    tile::ladder_scale(step),
                                );
                                let mut found = false;
                                for fk in lower_scale_tiles(&key, &grid, &g0) {
                                    if let Some(ft) = self.cache.get(&fk) {
                                        let fr =
                                            tile_screen_rect(&g0, &fk, rect.min, self.zoom_display);
                                        let id = tile_image(ui.ctx, &mut self.textures, &ft);
                                        let mut p = ui.painter();
                                        p.image(
                                            gr(fr),
                                            0.0,
                                            id,
                                            image_uv(),
                                            gc(egui::Color32::WHITE),
                                        );
                                        found = true;
                                    }
                                }
                                if found {
                                    break;
                                }
                            }
                        }
                        let preview_ready = !self.render.placeholders
                            || preview_step == target_step
                            || lower_scale_tiles(&key, &grid, &preview_grid)
                                .iter()
                                .all(|preview_key| self.cache.get(preview_key).is_some());
                        if preview_ready && !self.inflight.contains(&key) {
                            self.inflight.insert(key);
                            target_jobs.push((
                                t_rect.center().distance_sq(canvas.center()),
                                Job::Render {
                                    key,
                                    page_w: grid.w,
                                    page_h: grid.h,
                                    preview: false,
                                },
                            ));
                        }
                    }
                }
            }
            let mut preview_keys = Vec::new();
            if target_missing && preview_step < target_step && self.render.placeholders {
                preview_keys.extend(visible_tile_keys(
                    &preview_grid,
                    pi.rotation,
                    rect,
                    canvas,
                    self.zoom_display,
                ));
            }
            if prefetch_before_page
                && self.render.prefetch
                && (pi.rotation == 0 || pi.rotation == 180)
            {
                preview_keys.extend(visible_tile_keys(
                    &preview_grid,
                    pi.rotation,
                    rect,
                    prefetch_before_rect,
                    self.zoom_display,
                ));
            }
            if prefetch_after_page
                && self.render.prefetch
                && (pi.rotation == 0 || pi.rotation == 180)
            {
                preview_keys.extend(visible_tile_keys(
                    &preview_grid,
                    pi.rotation,
                    rect,
                    prefetch_after_rect,
                    self.zoom_display,
                ));
            }
            preview_keys.sort_unstable();
            preview_keys.dedup();
            for key in preview_keys {
                if self.cache.get(&key).is_some() {
                    continue;
                }
                wanted_tiles.insert(key);
                if !self.inflight.contains(&key) {
                    self.inflight.insert(key);
                    let rect = tile_screen_rect(&preview_grid, &key, rect.min, self.zoom_display);
                    preview_jobs.push((
                        rect.center().distance_sq(canvas.center()),
                        Job::Render {
                            key,
                            page_w: preview_grid.w,
                            page_h: preview_grid.h,
                            preview: preview_step < target_step,
                        },
                    ));
                }
            }

            // Search hit highlight (boxes are PDF points, y-up).
            if is_visible && !self.hit_boxes.is_empty() {
                let pt_per_doc = 1.0;
                let mut p = ui.painter();
                for &(x0, y0, x1, y1) in &self.hit_boxes {
                    let doc_x0 = x0 * pt_per_doc;
                    let doc_x1 = x1 * pt_per_doc;
                    let doc_y0 = page.top + (pi.height_pt - y1) * pt_per_doc;
                    let doc_y1 = page.top + (pi.height_pt - y0) * pt_per_doc;
                    let a = self.doc_to_screen(doc_x0, doc_y0, canvas);
                    let b = self.doc_to_screen(
                        doc_x1.max(doc_x0 + 1.0),
                        doc_y1.max(doc_y0 + 1.0),
                        canvas,
                    );
                    let r = egui::Rect::from_two_pos(a, b);
                    p.fill(gr(r), Corner::Radius(1.5), gc(theme.find_highlight));
                }
            }
        }

        // Drop images of tiles the cache has evicted.
        let cache = &self.cache;
        let mut evicted = Vec::new();
        self.textures.retain(|k, (_, id)| {
            if cache.contains(k) {
                true
            } else {
                evicted.push(*id);
                false
            }
        });
        for id in evicted {
            ui.ctx.remove_image(id);
        }

        // ---- Whole-page prefetch: make page turns instant ----
        if (self.zoom - self.zoom_display).abs() < 0.005 && self.render.prefetch {
            let dominant = self.current_page(canvas.height().max(1.0));
            let forward = scroll_direction >= 0.0;
            let mut headroom = self
                .cache
                .budget_bytes()
                .saturating_sub(self.cache.bytes_used());
            for page_index in neighbor_pages(dominant, self.layout.pages.len(), forward) {
                if page_index == dominant {
                    continue;
                }
                let Some(pi) = doc.pages.get(page_index) else {
                    continue;
                };
                let grid = tile::PageTileGrid::new(
                    page_index as u32,
                    pi.width_pt,
                    pi.height_pt,
                    render_zoom,
                );
                let missing: Vec<TileKey> = grid
                    .all_tiles()
                    .into_iter()
                    .filter(|k| !self.cache.contains(k) && !self.inflight.contains(k))
                    .collect();
                let cost = missing.len() * tile::TILE as usize * tile::TILE as usize * 4;
                if cost > headroom {
                    continue;
                }
                headroom -= cost;
                for key in missing {
                    wanted_tiles.insert(key);
                    self.inflight.insert(key);
                    prefetch_jobs.push(Job::Render {
                        key,
                        page_w: grid.w,
                        page_h: grid.h,
                        preview: false,
                    });
                }
            }
        }

        self.inflight.retain(|key| wanted_tiles.contains(key));

        if let Some(pool) = &self.pool {
            pool.set_wanted_tiles(wanted_tiles);
            preview_jobs.sort_by(|a, b| a.0.total_cmp(&b.0));
            target_jobs.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, job) in preview_jobs
                .into_iter()
                .chain(target_jobs)
                .chain(prefetch_jobs.into_iter().map(|job| (0.0, job)))
            {
                let key = match &job {
                    Job::Render { key, .. } => *key,
                    Job::Drain => continue,
                };
                if !pool.submit(job) {
                    self.inflight.remove(&key);
                }
            }
        }

        // ---- Ink layer (document space -> screen) ----
        if self.show_ink {
            let mut p = ui.painter();
            for stroke in self.ink.iter().chain(self.live.iter()) {
                if !stroke.rects.is_empty() {
                    for r in &stroke.rects {
                        let a = self.doc_to_screen(r.left(), r.top(), canvas);
                        let b = self.doc_to_screen(r.right(), r.bottom(), canvas);
                        let corner = (r.height() * self.zoom_display * 0.22).clamp(1.5, 5.0);
                        p.fill(
                            gr(egui::Rect::from_two_pos(a, b)),
                            Corner::Radius(corner),
                            gc(stroke.color),
                        );
                    }
                    continue;
                }
                let pts: Vec<rust_glass::geometry::Vec2> = stroke
                    .points
                    .iter()
                    .map(|(pt, _)| gv(self.doc_to_screen(pt.x, pt.y, canvas)))
                    .collect();
                super::theme::polyline(
                    &mut p,
                    &pts,
                    stroke.width * self.zoom_display,
                    gc(stroke.color),
                );
            }
            // Connect mode: anchor dots and the snap ring.
            if self.style.snap && self.style.tool.is_shape() {
                for stroke in &self.ink {
                    for a in &stroke.anchors {
                        let c = self.doc_to_screen(a.x, a.y, canvas);
                        super::theme::circle(&mut p, gv(c), 5.0, gc(theme.accent));
                        super::theme::ring(&mut p, gv(c), 5.0, 1.5, gc(egui::Color32::WHITE));
                    }
                }
                if let Some(h) = self.snap_hint {
                    let c = self.doc_to_screen(h.x, h.y, canvas);
                    super::theme::ring(&mut p, gv(c), 11.0, 2.5, gc(theme.accent));
                }
            }
        }

        // ---- Interaction ----
        self.gestures.set_drawing(self.style.drawing_enabled());
        let blocked = self.floating_rects.clone();
        let events = egui_events(&ui.ctx.input);
        for ev in &events {
            if !event_in_canvas(ev, canvas) || event_on_floating(ev, &blocked) {
                continue;
            }
            if let Some(pos) = event_start_pos(ev) {
                self.gestures
                    .set_draw_allowed(self.point_on_page(pos, canvas));
            }
            for g in self.gestures.on_event(ev, time) {
                self.apply_gesture(g, canvas);
            }
        }
        let pointer = ui.ctx.input.pointer.map(|p| egui::pos2(p.x, p.y));
        for g in self.gestures.on_frame(pointer, time) {
            self.apply_gesture(g, canvas);
        }
        if self.gestures.has_pending() {
            ui.ctx.request_repaint();
        }

        // Wheel zoom (Ctrl+wheel) and plain-wheel scroll.
        let wheel_blocked = pointer.is_some_and(|p| blocked.iter().any(|r| r.contains(p)));
        let scroll = if wheel_blocked {
            egui::Vec2::ZERO
        } else {
            egui::vec2(ui.ctx.input.scroll.x, ui.ctx.input.scroll.y)
        };
        if scroll.y.abs() > 0.5 {
            if ui.ctx.input.modifiers.ctrl {
                let factor = if scroll.y > 0.0 { 1.1 } else { 1.0 / 1.1 };
                let c = pointer.unwrap_or_else(|| canvas.center());
                self.zoom_about(factor, c, canvas);
            } else {
                self.velocity = 0.0;
                self.scroll_target = None;
                self.scroll_top -= scroll.y / self.zoom_display;
                self.clamp_scroll();
            }
        }
        if scroll.x.abs() > 0.5 && !ui.ctx.input.modifiers.ctrl {
            self.scroll_x -= scroll.x;
            self.clamp_scroll();
        }
    }

    fn apply_gesture(&mut self, g: Gesture, canvas: egui::Rect) {
        match g {
            Gesture::Pan(d) => {
                self.scroll_by(d);
            }
            Gesture::Pinch { factor, center } => {
                self.zoom_about(factor, center, canvas);
            }
            Gesture::PenDown { pos, pressure } => self.begin_stroke(pos, pressure, canvas),
            Gesture::PenMove { pos, pressure } => self.extend_stroke(pos, pressure, canvas),
            Gesture::PenUp { .. } => self.end_stroke(),
            Gesture::PenCancel => {
                self.live = None;
                self.last_erase = None;
                self.snap_hint = None;
                self.snap_drag = None;
            }
            Gesture::Tap { .. } | Gesture::LongPress { .. } => {}
        }
    }

    fn doc_point(&self, pos: egui::Pos2, canvas: egui::Rect) -> egui::Pos2 {
        let (x, y) = self.screen_to_doc(pos, canvas);
        egui::pos2(x, y)
    }

    /// Make sure the page under `p` has its text rows ready for the snap
    /// highlighter.
    fn ensure_text_rows(&mut self, p: egui::Pos2) {
        let Some(page) = self
            .layout
            .page_at_y(p.y)
            .map(|lp| lp.index)
            .filter(|&i| self.doc.as_ref().is_some_and(|d| i < d.pages.len()))
        else {
            return;
        };
        if let Some(drag) = &mut self.snap_drag {
            if !drag.pages.contains(&page) {
                drag.pages.push(page);
            }
        }
        if self.text_rows.contains_key(&page) || self.text_rows_pending.contains(&page) {
            return;
        }
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let Some(path) = doc.path.clone() else {
            return;
        };
        self.text_rows_pending.insert(page);
        let (tx, rx) = flume::bounded::<RowFetchResult>(1);
        self.text_rows_rx.push((page, rx));
        std::thread::spawn(move || {
            let boxes = match crate::core::document::engine_open(&path) {
                Ok(d) => match d.load_page(page as i32) {
                    Ok(pg) => {
                        let pt = crate::search::extract_page_text(&pg, page);
                        let boxes = pt.char_boxes;
                        drop(pg);
                        drop(d);
                        boxes
                    }
                    Err(_) => Vec::new(),
                },
                Err(_) => Vec::new(),
            };
            let _ = tx.send((page, boxes));
        });
    }

    fn poll_rows_impl(&mut self) {
        if self.text_rows_rx.is_empty() {
            return;
        }
        let mut arrived: Vec<(usize, Vec<egui::Rect>)> = Vec::new();
        let mut lost: Vec<usize> = Vec::new();
        self.text_rows_rx
            .retain(|(fetched_page, rx)| match rx.try_recv() {
                Ok((page, boxes)) => {
                    let height = self
                        .doc
                        .as_ref()
                        .and_then(|d| d.pages.get(page))
                        .map(|pi| pi.height_pt)
                        .unwrap_or(0.0);
                    let top = self.layout.pages.get(page).map(|p| p.top).unwrap_or(0.0);
                    let rows = text_rows_from_char_boxes(&boxes, top, height);
                    arrived.push((page, rows));
                    false
                }
                Err(flume::TryRecvError::Disconnected) => {
                    lost.push(*fetched_page);
                    false
                }
                Err(flume::TryRecvError::Empty) => true,
            });
        for (page, rows) in arrived {
            self.text_rows.insert(page, rows);
            self.text_rows_pending.remove(&page);
        }
        for page in lost {
            self.text_rows_pending.remove(&page);
        }
    }

    fn begin_stroke(&mut self, pos: egui::Pos2, pressure: f32, canvas: egui::Rect) {
        let p = self.doc_point(pos, canvas);
        self.show_ink = true;
        if self.style.tool == Tool::Eraser {
            self.last_erase = Some(p);
            self.erase_between(p, p);
        } else if self.style.tool == Tool::SnapHighlighter {
            self.live = None;
            self.snap_drag = Some(SnapDrag {
                pages: Vec::new(),
                band: egui::Rect::from_min_size(p, egui::Vec2::ZERO),
            });
            self.ensure_text_rows(p);
        } else {
            let (p, hit) = self.snapped(p);
            self.shape_origin = p;
            self.snap_hint = hit.then_some(p);
            self.live = Some(InkStroke {
                points: vec![(p, pressure)],
                color: self.style.stroke_color(),
                width: self.style.width_at_zoom(self.zoom_display),
                anchors: Vec::new(),
                rects: Vec::new(),
            });
        }
    }

    fn extend_stroke(&mut self, pos: egui::Pos2, pressure: f32, canvas: egui::Rect) {
        let p = self.doc_point(pos, canvas);
        let tool = self.style.tool;
        if tool == Tool::Eraser {
            let from = self.last_erase.unwrap_or(p);
            self.erase_between(from, p);
            self.last_erase = Some(p);
        } else if tool == Tool::SnapHighlighter {
            self.ensure_text_rows(p);
            if let Some(drag) = &mut self.snap_drag {
                drag.band = drag
                    .band
                    .union(egui::Rect::from_min_size(p, egui::Vec2::ZERO));
                let rects = drag.band_rects(&self.text_rows);
                self.live = Some(InkStroke {
                    points: Vec::new(),
                    color: self.style.stroke_color(),
                    width: self.style.width_at_zoom(self.zoom_display),
                    anchors: Vec::new(),
                    rects,
                });
            }
        } else if tool.is_shape() {
            let origin = self.shape_origin;
            let (end, hit) = self.snapped(p);
            self.snap_hint = hit.then_some(end);
            if let Some(s) = &mut self.live {
                s.points = shape_outline(tool, origin, end, pressure);
                s.anchors = shape_anchors(tool, origin, end);
            }
        } else if let Some(s) = &mut self.live {
            s.points.push((p, pressure));
        }
    }

    /// With connect on, a shape point near another shape's anchor dot
    /// jumps onto it.
    fn snapped(&self, p: egui::Pos2) -> (egui::Pos2, bool) {
        if !self.style.snap || !self.style.tool.is_shape() {
            return (p, false);
        }
        let reach = SNAP_RADIUS / self.zoom_display.max(0.1);
        let mut best_distance = f32::INFINITY;
        let mut best = None;
        for stroke in &self.ink {
            for &anchor in &stroke.anchors {
                let d = anchor.distance(p);
                if d <= reach && d < best_distance {
                    best_distance = d;
                    best = Some(anchor);
                }
            }
        }
        match best {
            Some(anchor) => (anchor, true),
            None => (p, false),
        }
    }

    fn end_stroke(&mut self) {
        self.last_erase = None;
        self.snap_hint = None;
        self.snap_drag = None;
        if !self.erase_group.is_empty() {
            let group = std::mem::take(&mut self.erase_group);
            self.push_undo(InkEdit::Insert(group));
        }
        if let Some(s) = self.live.take() {
            if !s.points.is_empty() || !s.rects.is_empty() {
                self.ink.push(s);
                self.ink_dirty = true;
                self.push_undo(InkEdit::RemoveLast);
            }
        }
    }

    /// Remove every stroke the eraser disc touches while moving a -> b.
    fn erase_between(&mut self, a: egui::Pos2, b: egui::Pos2) {
        let r = self.style.width_at_zoom(self.zoom_display);
        let steps = ((a.distance(b) / (r * 0.5)).ceil() as usize).max(1);
        for i in 0..=steps {
            let c = a + (b - a) * (i as f32 / steps as f32);
            self.erase_strokes_at(c, r);
        }
    }

    /// Take every stroke the eraser disc (centre `c`, radius `r`) touches
    /// off the page, remembering where each one sat for undo.
    fn erase_strokes_at(&mut self, c: egui::Pos2, r: f32) {
        let mut hits = Vec::new();
        for (i, s) in self.ink.iter().enumerate() {
            if stroke_hit(s, c, r) {
                hits.push(i);
            }
        }
        for &current in hits.iter().rev() {
            let stroke = self.ink.remove(current);
            let orig = original_index(&self.erase_group, current);
            let at = self.erase_group.partition_point(|(o, _)| *o < orig);
            self.erase_group.insert(at, (orig, stroke));
        }
        self.ink_dirty |= !hits.is_empty();
    }

    fn push_undo(&mut self, edit: InkEdit) {
        if self.undo_stack.len() >= UNDO_LIMIT {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(edit);
        self.redo_stack.clear();
    }

    fn reset_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.erase_group.clear();
    }

    pub fn clear_ink(&mut self) {
        self.ink_dirty |= !self.ink.is_empty() || self.live.is_some();
        if !self.ink.is_empty() {
            let strokes = std::mem::take(&mut self.ink);
            let all: Vec<(usize, InkStroke)> = strokes.into_iter().enumerate().collect();
            self.push_undo(InkEdit::Insert(all));
        }
        self.live = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Step the ink back.
    pub fn undo_ink(&mut self) {
        let Some(edit) = self.undo_stack.pop() else {
            return;
        };
        if let Some(reverse) = edit.apply(&mut self.ink) {
            self.redo_stack.push(reverse);
            self.ink_dirty = true;
        }
    }

    /// Put back what the last undo took away.
    pub fn redo_ink(&mut self) {
        let Some(edit) = self.redo_stack.pop() else {
            return;
        };
        if let Some(reverse) = edit.apply(&mut self.ink) {
            self.undo_stack.push(reverse);
            self.ink_dirty = true;
        }
    }

    pub fn set_hit(&mut self, hit: Option<SearchHit>, boxes: Vec<(f32, f32, f32, f32)>) {
        self.active_hit = hit;
        self.hit_boxes = boxes;
    }
}

fn image_uv() -> rust_glass::geometry::Rect {
    // The whole tile, 0 to 1.
    rust_glass::geometry::Rect::from_min_size(
        rust_glass::geometry::vec2(0.0, 0.0),
        rust_glass::geometry::vec2(1.0, 1.0),
    )
}

fn prefetch_extents(view_height: f32, direction: f32) -> (f32, f32) {
    if direction > 0.4 {
        (view_height * 0.25, view_height)
    } else if direction < -0.4 {
        (view_height, view_height * 0.25)
    } else {
        (view_height * 0.5, view_height * 0.5)
    }
}

/// The pages to prefetch whole while `dominant` is showing.
fn neighbor_pages(dominant: usize, page_count: usize, forward: bool) -> [usize; 2] {
    let ahead = dominant.saturating_add(1).min(page_count.saturating_sub(1));
    let behind = dominant.saturating_sub(1);
    if forward {
        [ahead, behind]
    } else {
        [behind, ahead]
    }
}

/// Open the UI thread's own engine handle for the in-frame tile renders.
fn open_sync_doc(source: &Source) -> Option<mupdf::Document> {
    match source {
        Source::File(p) => crate::core::document::engine_open(p).ok(),
        Source::Bytes(b) => mupdf::Document::from_bytes(b.as_slice(), "pdf").ok(),
    }
}

fn visible_tile_keys(
    grid: &tile::PageTileGrid,
    rotation: u16,
    page_rect: egui::Rect,
    canvas: egui::Rect,
    zoom: f32,
) -> Vec<TileKey> {
    if rotation == 90 || rotation == 270 {
        return grid.all_tiles();
    }
    let visible = page_rect.intersect(canvas);
    let raster_per_screen = grid.scale / zoom;
    let x0 = ((visible.left() - page_rect.left()) * raster_per_screen)
        .floor()
        .max(0.0) as u32;
    let y0 = ((visible.top() - page_rect.top()) * raster_per_screen)
        .floor()
        .max(0.0) as u32;
    let x1 = (((visible.right() - page_rect.left()) * raster_per_screen).ceil() as u32)
        .saturating_sub(1)
        .min(grid.w.saturating_sub(1));
    let y1 = (((visible.bottom() - page_rect.top()) * raster_per_screen).ceil() as u32)
        .saturating_sub(1)
        .min(grid.h.saturating_sub(1));
    grid.tiles_in(x0, y0, x1, y1)
}

fn lower_scale_tiles(
    key: &TileKey,
    grid: &tile::PageTileGrid,
    lower_grid: &tile::PageTileGrid,
) -> Vec<TileKey> {
    let (ox, oy) = key.origin();
    let ratio = lower_grid.scale / grid.scale;
    let x0 = (ox * ratio) as u32;
    let y0 = (oy * ratio) as u32;
    let x1 = (((ox + tile::TILE as f32) * ratio) as u32)
        .saturating_sub(1)
        .max(x0);
    let y1 = (((oy + tile::TILE as f32) * ratio) as u32)
        .saturating_sub(1)
        .max(y0);
    lower_grid.tiles_in(x0, y0, x1, y1)
}

/// On-screen rect (points) of one tile.
fn tile_screen_rect(
    grid: &tile::PageTileGrid,
    key: &TileKey,
    origin: egui::Pos2,
    zoom: f32,
) -> egui::Rect {
    let (ox, oy) = key.origin();
    let k = zoom / grid.scale;
    let tw = (grid.w as f32 - ox).clamp(1.0, tile::TILE as f32);
    let th = (grid.h as f32 - oy).clamp(1.0, tile::TILE as f32);
    egui::Rect::from_min_size(
        egui::pos2(origin.x + ox * k, origin.y + oy * k),
        egui::vec2(tw * k, th * k),
    )
}

/// Upload (or reuse) the glass image for a tile. The image stays in
/// `textures` until the cache evicts its bytes.
fn tile_image(ctx: &mut Context, textures: &mut TextureCache, t: &RenderedTile) -> ImageId {
    if let Some((rgba, id)) = textures.get(&t.key) {
        if Arc::ptr_eq(rgba, &t.rgba) {
            return *id;
        }
    }
    let id = ctx.add_image(t.width, t.height, (*t.rgba).clone());
    textures.insert(t.key, (Arc::clone(&t.rgba), id));
    id
}

fn event_start_pos(ev: &egui::Event) -> Option<egui::Pos2> {
    match ev {
        egui::Event::Touch {
            phase: egui::TouchPhase::Start,
            pos,
            ..
        }
        | egui::Event::PointerButton {
            pressed: true,
            button: egui::PointerButton::Primary,
            pos,
            ..
        } => Some(*pos),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_clamps() {
        let mut v = Viewer::new(64 << 20);
        v.set_zoom(100.0);
        assert_eq!(v.zoom, PageLayout::MAX_ZOOM);
        v.set_zoom(0.001);
        assert_eq!(v.zoom, PageLayout::MIN_ZOOM);
    }

    #[test]
    fn char_boxes_merge_into_text_rows() {
        let boxes = [
            (60.0, 192.0, 70.0, 204.0),
            (70.0, 192.0, 80.0, 204.0),
            (81.0, 192.0, 92.0, 204.0),
            (60.0, 160.0, 90.0, 172.0),
        ];
        let rows = text_rows_from_char_boxes(&boxes, 12.0, 300.0);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!((rows[0].left() - 60.0).abs() < f32::EPSILON);
        assert!((rows[0].right() - 92.0).abs() < f32::EPSILON);
        assert!(rows[1].center().y > rows[0].center().y);
    }

    #[test]
    fn target_tiles_map_to_the_coarse_preview_tiles() {
        let target = tile::PageTileGrid::new(0, 1000.0, 1000.0, 1.5);
        let preview = tile::PageTileGrid::new(0, 1000.0, 1000.0, 0.25);
        let key = TileKey {
            page: 0,
            tx: 1,
            ty: 1,
            scale_step: target.scale_step,
        };
        assert_eq!(
            lower_scale_tiles(&key, &target, &preview),
            vec![TileKey {
                page: 0,
                tx: 0,
                ty: 0,
                scale_step: preview.scale_step,
            }]
        );
    }

    #[test]
    fn strokes_stay_attached_to_the_page_when_scrolling() {
        let mut v = Viewer::new(64 << 20);
        let canvas = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 600.0));
        let a = v.screen_to_doc(egui::pos2(100.0, 100.0), canvas);
        v.scroll_top = 50.0;
        let b = v.screen_to_doc(egui::pos2(100.0, 100.0), canvas);
        assert!((b.1 - a.1 - 50.0).abs() < 0.01);
        let back = v.doc_to_screen(b.0, b.1, canvas);
        assert!((back.x - 100.0).abs() < 0.01 && (back.y - 100.0).abs() < 0.01);
    }

    #[test]
    fn glass_events_carry_the_fingers_the_engine_expects() {
        use rust_glass::input::FingerPhase;
        let mut input = rust_glass::input::Input::new();
        input.fingers = vec![
            (
                2,
                FingerPhase::Down,
                rust_glass::geometry::vec2(10.0, 20.0),
                Some(0.5),
            ),
            (
                5,
                FingerPhase::Down,
                rust_glass::geometry::vec2(80.0, 20.0),
                None,
            ),
        ];
        let events = egui_events(&input);
        let touches: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Touch {
                    id, phase, force, ..
                } => Some((*id, *phase, *force)),
                _ => None,
            })
            .collect();
        assert_eq!(touches.len(), 2, "both fingers");
        assert_eq!(touches[0].0, egui::TouchId(2));
        assert!(matches!(touches[0].1, egui::TouchPhase::Start));
        assert_eq!(touches[0].2, Some(0.5));
    }
}
