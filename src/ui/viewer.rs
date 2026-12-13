//! The PDF canvas: scroll/zoom state, tile scheduling, painting, ink layer.
//!
//! Painting model per frame:
//! 1. Compute visible document-space band from scroll + zoom.
//! 2. For each visible page, ask the `TileCache` for each tile; missing
//!    tiles are (a) painted as paper-white placeholders now, (b) scheduled
//!    on the render pool, (c) a low-res *fallback* from a coarser ladder
//!    step (if cached) is upscaled meanwhile — this is what makes zooming
//!    feel continuous instead of flashing white.
//! 3. Ink strokes draw last, above page content.

use std::collections::HashSet;
use std::sync::Arc;

use egui::{Color32, Pos2, Rect, Response, Sense, Vec2};

use crate::core::layout::{LaidOutPage, PageLayout};
use crate::core::render::{RenderPool, Source};
use crate::core::tile::{self, Done, Job, RenderedTile, TileCache, TileKey};
use crate::search::SearchHit;
use crate::ui::gestures::{Gesture, GestureEngine};
use crate::ui::theme::Theme;

/// Zoom shown in the toolbar.
pub const FIT_WIDTH_LABEL: &str = "Fit width";

pub struct Viewer {
    pub doc: Option<Arc<crate::core::document::Document>>,
    pub layout: PageLayout,
    pub pool: Option<RenderPool>,
    pub cache: TileCache,
    /// Scroll offset: document-space y of the top of the viewport.
    pub scroll_top: f32,
    /// Scroll velocity for inertia after a fling (doc px/frame).
    velocity: f32,
    pub zoom: f32,
    /// Pending zoom from an in-flight pinch, applied smoothly.
    zoom_display: f32,
    pub theme_mode: crate::ui::theme::Mode,
    pub ink: Vec<crate::ui::gestures::InkStroke>,
    pub show_ink: bool,
    /// Highlight boxes for the active search hit (page -> boxes in pt).
    pub active_hit: Option<SearchHit>,
    pub hit_boxes: Vec<(f32, f32, f32, f32)>,
    pub gestures: GestureEngine,
    /// Tiles scheduled this frame (dedup across frames).
    inflight: HashSet<TileKey>,
    /// Smooth-scroll target (doc y); eased toward each frame.
    scroll_target: Option<f32>,
}

impl Viewer {
    pub fn new(cache_budget_bytes: usize) -> Self {
        Self {
            doc: None,
            layout: PageLayout::from_infos(&[], 1.0, Default::default(), 24.0, 12.0),
            pool: None,
            cache: TileCache::new(cache_budget_bytes),
            scroll_top: 0.0,
            velocity: 0.0,
            zoom: 1.0,
            zoom_display: 1.0,
            theme_mode: crate::ui::theme::Mode::Light,
            ink: Vec::new(),
            show_ink: true,
            active_hit: None,
            hit_boxes: Vec::new(),
            gestures: GestureEngine::new(Default::default()),
            inflight: HashSet::new(),
            scroll_target: None,
        }
    }

    /// Open a document (replacing any previous one) and spin up its pool.
    pub fn open(
        &mut self,
        engine: Arc<pdfium_render::prelude::Pdfium>,
        doc: crate::core::document::Document,
        workers: usize,
    ) {
        self.cache.clear();
        self.inflight.clear();
        self.ink.clear();
        self.active_hit = None;
        self.hit_boxes.clear();
        self.scroll_top = 0.0;
        self.velocity = 0.0;
        self.zoom = 1.0;
        self.zoom_display = 1.0;
        let doc = Arc::new(doc);
        let source = match doc.path.as_ref() {
            Some(p) => Source::File(p.clone()),
            None => Source::Bytes(Arc::new(Vec::new())), // replaced below for byte docs
        };
        self.layout = PageLayout::compute(&doc, 1.0, Default::default(), 24.0, 12.0);
        let source = if let Source::Bytes(_) = source {
            // In-memory documents: read back through the engine on open.
            Source::File(
                doc.path
                    .clone()
                    .unwrap_or_else(|| std::path::PathBuf::from("in-memory.pdf")),
            )
        } else {
            source
        };
        self.pool = Some(RenderPool::spawn(engine, source, workers));
        self.doc = Some(doc);
    }

    pub fn close(&mut self) {
        if let Some(pool) = &self.pool {
            for _ in 0..4 {
                pool.submit(Job::Drain);
            }
        }
        self.pool = None;
        self.doc = None;
        self.cache.clear();
        self.ink.clear();
    }

    pub fn page_count(&self) -> usize {
        self.doc.as_ref().map(|d| d.page_count()).unwrap_or(0)
    }

    pub fn current_page(&self, view_h: f32) -> usize {
        self.layout
            .dominant_page(
                self.scroll_top,
                self.scroll_top + view_h / self.zoom_display,
            )
            .unwrap_or(0)
    }

    pub fn zoom_about(&mut self, factor: f32, center: Pos2, canvas: Rect) {
        let new_zoom = (self.zoom * factor).clamp(PageLayout::MIN_ZOOM, PageLayout::MAX_ZOOM);
        if new_zoom == self.zoom {
            return;
        }
        // Keep the document point under `center` fixed.
        let before = self.screen_to_doc(center, canvas);
        self.zoom = new_zoom;
        let after = self.screen_to_doc(center, canvas);
        self.scroll_top += before.1 - after.1;
        self.clamp_scroll();
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(PageLayout::MIN_ZOOM, PageLayout::MAX_ZOOM);
        self.clamp_scroll();
    }

    pub fn scroll_by(&mut self, delta: Vec2) {
        // delta in screen px -> doc px, inverted (drag down = move view up).
        self.scroll_target = None;
        self.scroll_top -= delta.y / self.zoom_display;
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
        self.scroll_top = self.scroll_top.max(0.0);
        if let Some(doc) = &self.doc {
            let max = (self.layout.content_height * self.zoom_display - 200.0).max(0.0);
            self.scroll_top = self.scroll_top.min(max);
            let _ = doc;
        }
    }

    /// Screen (canvas) point -> document space.
    pub fn screen_to_doc(&self, p: Pos2, canvas: Rect) -> (f32, f32) {
        let x = (p.x - canvas.left()) / self.zoom_display;
        let y = self.scroll_top + (p.y - canvas.top()) / self.zoom_display;
        (x, y)
    }

    /// Document point -> screen.
    pub fn doc_to_screen(&self, x: f32, y: f32, canvas: Rect) -> Pos2 {
        Pos2::new(
            canvas.left() + x * self.zoom_display,
            canvas.top() + (y - self.scroll_top) * self.zoom_display,
        )
    }

    pub fn page_screen_rect(&self, page: &LaidOutPage, canvas: Rect) -> Rect {
        let content_w = self.layout.content_width * self.zoom_display;
        let spare = (canvas.width() - content_w).max(0.0) / 2.0;
        let left = canvas.left() + spare;
        let top = canvas.top() + (page.top - self.scroll_top) * self.zoom_display;
        Rect::from_min_size(
            Pos2::new(left, top),
            Vec2::new(
                page.width * self.zoom_display,
                page.height * self.zoom_display,
            ),
        )
    }

    /// In doc-space, which page band is at screen point p?
    pub fn page_at(&self, p: Pos2, canvas: Rect) -> Option<usize> {
        let (_, y) = self.screen_to_doc(p, canvas);
        self.layout.page_at_y(y).map(|lp| lp.index)
    }

    /// Draw + interact. Returns user-visible events (currently none; all
    /// handled internally).
    pub fn ui(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let canvas = ui.available_rect_before_wrap();
        // Canvas background
        ui.painter().rect_filled(canvas, 0.0, theme.canvas_bg);

        let Some(doc) = self.doc.clone() else {
            centered_hint(
                ui,
                canvas,
                "Open a PDF to begin — drag & drop or Ctrl+O",
                theme,
            );
            return;
        };

        // Smooth display zoom toward real zoom (pinch feels fluid).
        self.zoom_display += (self.zoom - self.zoom_display) * 0.35;
        if (self.zoom_display - self.zoom).abs() < 0.005 {
            self.zoom_display = self.zoom;
        }

        // Inertia + eased target scroll.
        if let Some(target) = self.scroll_target {
            self.scroll_top += (target - self.scroll_top) * 0.22;
            if (target - self.scroll_top).abs() < 0.5 {
                self.scroll_top = target;
                self.scroll_target = None;
            }
        } else if self.velocity.abs() > 0.4 {
            self.scroll_top += self.velocity;
            self.velocity *= 0.92; // friction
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

        // ---- Paint visible pages ----
        let view_h_doc = canvas.height() / self.zoom_display;
        let (vy0, vy1) = (self.scroll_top - 40.0, self.scroll_top + view_h_doc + 40.0);

        let mut to_schedule: Vec<Job> = Vec::new();
        for page in &self.layout.pages {
            if page.top > vy1 || page.top + page.height < vy0 {
                continue;
            }
            let rect = self.page_screen_rect(page, canvas);
            // Paper + shadow
            ui.painter()
                .rect_filled(rect.expand(1.0), 2.0, theme.page_shadow);
            ui.painter().rect_filled(rect, 2.0, theme.paper);

            // Tiles for this page at the current zoom.
            let pi = &doc.pages[page.index];
            let grid = tile::PageTileGrid::new(
                page.index as u32,
                pi.width_pt,
                pi.height_pt,
                self.zoom_display,
            );
            for key in grid.all_tiles() {
                let (ox, oy) = key.origin();
                let t_rect = Rect::from_min_size(
                    Pos2::new(
                        rect.left() + ox * self.zoom_display / grid.scale,
                        rect.top() + oy * self.zoom_display / grid.scale,
                    ),
                    Vec2::new(
                        tile::TILE as f32 * self.zoom_display / grid.scale,
                        tile::TILE as f32 * self.zoom_display / grid.scale,
                    ),
                );
                if !t_rect.intersects(canvas) {
                    continue;
                }
                match self.cache.get(&key) {
                    Some(t) => paint_tile(ui, &t, t_rect),
                    None => {
                        // Fallback: coarser cached step upscaled.
                        let mut fallback = None;
                        for step in (0..key.scale_step).rev() {
                            let fk = TileKey {
                                scale_step: step,
                                ..key
                            };
                            if let Some(ft) = self.cache.get(&fk) {
                                fallback = Some(ft);
                                break;
                            }
                        }
                        if let Some(ft) = fallback {
                            paint_tile(ui, &ft, t_rect);
                        }
                        if !self.inflight.contains(&key) {
                            self.inflight.insert(key);
                            to_schedule.push(Job::Render {
                                key,
                                page_w: grid.w,
                                page_h: grid.h,
                            });
                        }
                    }
                }
            }

            // Search hit highlight (boxes are PDF points, y-up).
            if !self.hit_boxes.is_empty() {
                let pt_per_doc = 1.0; // layout base_scale = 1 => doc px == pt
                for &(x0, y0, x1, y1) in &self.hit_boxes {
                    // page-space (pt) -> doc space: y flipped.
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
                    let r = Rect::from_two_pos(a, b);
                    ui.painter().rect_filled(r, 1.5, theme.find_highlight);
                }
            }
        }

        // Submit after painting so first frame shows placeholders immediately.
        if let Some(pool) = &self.pool {
            for job in to_schedule {
                pool.submit(job);
            }
        }

        // ---- Ink layer ----
        if self.show_ink {
            for stroke in &self.ink {
                if stroke.points.is_empty() {
                    continue;
                }
                let pts: Vec<Pos2> = stroke.points.iter().map(|(p, _)| *p).collect();
                let widths: Vec<f32> = stroke
                    .points
                    .iter()
                    .map(|(_, pr)| stroke.width * (0.6 + *pr))
                    .collect();
                let color = stroke.color;
                for i in 0..pts.len().saturating_sub(1) {
                    ui.painter().line_segment(
                        [pts[i], pts[i + 1]],
                        egui::Stroke::new(widths[i].max(1.0), color),
                    );
                }
            }
            if let Some(active) = self.gestures.active_stroke() {
                let pts: Vec<Pos2> = active.points.iter().map(|(p, _)| *p).collect();
                for i in 0..pts.len().saturating_sub(1) {
                    ui.painter().line_segment(
                        [pts[i], pts[i + 1]],
                        egui::Stroke::new(active.width, active.color),
                    );
                }
            }
        }

        // ---- Interaction ----
        let response = ui.allocate_rect(canvas, Sense::click_and_drag());
        let time = ui.input(|i| i.time);
        let pointer = ui.input(|i| i.pointer.hover_pos());

        // Touch events -> gesture engine
        let events: Vec<egui::Event> = ui.input(|i| i.events.clone());
        for ev in &events {
            for g in self.gestures.on_event(ev, time) {
                self.apply_gesture(g, &response, canvas);
            }
        }
        for g in self.gestures.on_frame(pointer, time) {
            self.apply_gesture(g, &response, canvas);
        }

        // Wheel zoom (Ctrl+wheel) and plain-wheel scroll.
        let scroll = ui.input(|i| i.smooth_scroll_delta);
        if scroll.y.abs() > 0.5 {
            if ui.input(|i| i.modifiers.ctrl) {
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
        let _ = &doc;
    }

    fn apply_gesture(&mut self, g: Gesture, response: &Response, canvas: Rect) {
        match g {
            Gesture::Pan(d) => {
                self.scroll_by(d);
            }
            Gesture::Pinch { factor, center } => {
                self.zoom_about(factor, center, canvas);
            }
            Gesture::PenDown { .. } | Gesture::PenMove { .. } => {
                // Ink points are captured inside the gesture engine; we only
                // need to ensure ink drawing is visible.
                self.show_ink = true;
            }
            Gesture::PenUp { .. } => {
                // Commit the stroke.
                if let Some(stroke) = self.gestures.take_stroke() {
                    if stroke.points.len() >= 2 {
                        self.ink.push(stroke);
                    }
                }
                let _ = response;
            }
            Gesture::Tap { pos, double } => {
                let _ = (pos, double);
            }
            Gesture::LongPress { pos } => {
                let _ = pos;
            }
        }
    }

    pub fn clear_ink(&mut self) {
        self.ink.clear();
    }

    pub fn set_hit(&mut self, hit: Option<SearchHit>, boxes: Vec<(f32, f32, f32, f32)>) {
        self.active_hit = hit;
        self.hit_boxes = boxes;
    }
}

fn paint_tile(ui: &mut egui::Ui, t: &RenderedTile, screen_rect: Rect) {
    let ctx = ui.ctx().clone();
    // Identity: a name unique per tile; egui caches by name, and we replace
    // the image whenever the underlying Arc changes (cache re-render).
    let name = format!(
        "pdfium-tile-p{}-x{}-y{}-s{}",
        t.key.page, t.key.tx, t.key.ty, t.key.scale_step
    );
    let stashed: Option<Arc<Vec<u8>>> =
        ctx.data(|d| d.get_temp::<Arc<Vec<u8>>>(egui::Id::unique(("tile-arc", t.key))));
    let stale = stashed
        .as_ref()
        .map(|prev| !Arc::ptr_eq(prev, &t.rgba))
        .unwrap_or(true);
    if stale {
        let pixels: Vec<egui::Color32> = t
            .rgba
            .chunks_exact(4)
            .map(|px| egui::Color32::from_rgba_unmultiplied(px[0], px[1], px[2], px[3]))
            .collect();
        let img = egui::ColorImage::new([t.width as usize, t.height as usize], pixels);
        let handle = ctx.load_texture(&name, img, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::unique(("tile-tex", t.key)), handle.id());
            d.insert_temp(egui::Id::unique(("tile-arc", t.key)), Arc::clone(&t.rgba));
        });
    }
    let tex_id: Option<egui::TextureId> =
        ctx.data(|d| d.get_temp::<egui::TextureId>(egui::Id::unique(("tile-tex", t.key))));
    if let Some(id) = tex_id {
        ui.painter().image(
            id,
            screen_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}

fn centered_hint(ui: &mut egui::Ui, rect: Rect, text: &str, theme: &Theme) {
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        egui::FontId::proportional(15.0),
        theme.bar_text_muted,
    );
    let pos = Pos2::new(
        rect.center().x - galley.size().x / 2.0,
        rect.center().y - galley.size().y / 2.0,
    );
    ui.painter().galley(pos, galley, Color32::WHITE);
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
    fn scroll_clamps_top() {
        let mut v = Viewer::new(64 << 20);
        v.scroll_by(Vec2::new(0.0, 300.0)); // drag down = negative scroll
        v.scroll_by(Vec2::new(0.0, -300.0));
        assert!(v.scroll_top >= -0.001, "{}", v.scroll_top);
    }
}
