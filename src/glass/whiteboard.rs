//! The whiteboard on glass: full writing surfaces with no PDF behind
//! them — a faithful port of the classic `ui::whiteboard`. An infinite
//! plane (pan, pinch, dot grid), boards lettered A, B, C… each with its
//! own colour, view and undo history, saved to `whiteboards.json`.

use std::path::Path;

use egui::{Color32, Pos2, Rect as ERect, Vec2 as EVec2};
use rust_glass::geometry::{Rect, Vec2};
use rust_glass::paint::Painter;
use rust_glass::prelude::*;

use crate::storage::{from_stored, to_stored, StoredStroke};
use crate::ui::gestures::{Gesture, GestureEngine, InkStroke};
use crate::ui::icons::Icon;
use crate::ui::ink::{original_index, stroke_hit, InkEdit, InkStyle, Tool, UNDO_LIMIT};
use crate::ui::inkbar::{InkBarAction, Surface};
use crate::ui::shapes::{shape_anchors, shape_outline};
use crate::ui::theme::{luminance, Theme, LEDGE_BUTTON, TOUCH_TARGET};
use crate::ui::toolbar::{LedgeView, ToolbarAction};
use crate::ui::viewer::event_in_canvas;

use super::icons::button as icon_button;
use super::ledge::ink_ledge;
use super::theme::{circle, gc, gv, ring};
use super::viewer::egui_events;

/// Board backgrounds: white, warm paper, cool grey, chalk green, navy,
/// near-black. Light boards get dark dots, dark boards light ones.
pub const BOARD_COLORS: [Color32; 6] = [
    Color32::from_rgb(255, 255, 255),
    Color32::from_rgb(247, 243, 233),
    Color32::from_rgb(228, 232, 239),
    Color32::from_rgb(32, 73, 55),
    Color32::from_rgb(26, 35, 64),
    Color32::from_rgb(24, 24, 27),
];

/// Zoom limits (match the gesture engine's own clamp).
pub const MIN_ZOOM: f32 = 0.10;
pub const MAX_ZOOM: f32 = 6.0;

/// Board-space lattice of the dot grid, in points.
const GRID: f32 = 48.0;
/// Below this on-screen spacing the grid doubles.
const MIN_GRID_SPACING: f32 = 24.0;

/// How close (screen px) a shape point must be to an anchor dot to snap.
const SNAP_RADIUS: f32 = 20.0;

/// Width the board-navigation ledge reserves for itself.
const NAV_LEDGE: f32 = 380.0;

/// One writing surface. `pan` is the screen offset of the board origin,
/// `zoom` the plane scale; every board remembers its own.
pub struct Board {
    pub name: String,
    pub color: Color32,
    pub ink: Vec<InkStroke>,
    undo_stack: Vec<InkEdit>,
    redo_stack: Vec<InkEdit>,
    pub pan: EVec2,
    pub zoom: f32,
    /// The view has not been placed yet.
    fresh: bool,
}

impl Board {
    fn new(index: usize, color: Color32) -> Self {
        Self {
            name: board_name(index),
            color,
            ink: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            pan: EVec2::ZERO,
            zoom: 1.0,
            fresh: true,
        }
    }
}

/// The whiteboard surface: the boards, the one on screen, and the ink
/// state while a stroke is being drawn on it.
pub struct Whiteboard {
    pub boards: Vec<Board>,
    pub active: usize,
    pub style: InkStyle,
    /// Stroke being drawn right now (board space).
    live: Option<InkStroke>,
    pub gestures: GestureEngine,
    erase_group: Vec<(usize, InkStroke)>,
    last_erase: Option<Pos2>,
    shape_origin: Pos2,
    snap_hint: Option<Pos2>,
    /// The board-colour swatch row is expanded.
    color_open: bool,
    /// Screen rects of this surface's floating chrome, refreshed by
    /// `show_ledge` each frame.
    pub floating_rects: Vec<ERect>,
    /// Something changed since the last save.
    pub dirty: bool,
    /// The canvas rect of the last frame.
    canvas: ERect,
}

impl Default for Whiteboard {
    fn default() -> Self {
        Self::new()
    }
}

impl Whiteboard {
    /// One white board, ready to draw on.
    pub fn new() -> Self {
        Self {
            boards: vec![Board::new(0, BOARD_COLORS[0])],
            active: 0,
            style: InkStyle::default(),
            live: None,
            gestures: GestureEngine::new(Default::default()),
            erase_group: Vec::new(),
            last_erase: None,
            shape_origin: Pos2::ZERO,
            snap_hint: None,
            color_open: false,
            floating_rects: Vec::new(),
            dirty: false,
            canvas: ERect::NOTHING,
        }
    }

    // ----- board management -----

    /// Append a fresh board and travel to it.
    pub fn add_board(&mut self) {
        self.finish_stroke();
        let b = Board::new(self.boards.len(), BOARD_COLORS[0]);
        self.boards.push(b);
        self.active = self.boards.len() - 1;
        self.color_open = false;
        self.dirty = true;
    }

    /// Travel to the previous / next board, clamped at the ends.
    pub fn prev_board(&mut self) {
        self.finish_stroke();
        self.active = self.active.saturating_sub(1);
    }

    pub fn next_board(&mut self) {
        self.finish_stroke();
        if self.active + 1 < self.boards.len() {
            self.active += 1;
        }
    }

    /// Remove the board on screen; the neighbours take over the letters.
    pub fn delete_board(&mut self) {
        if self.boards.len() < 2 {
            return;
        }
        self.live = None;
        self.erase_group.clear();
        self.boards.remove(self.active);
        self.active = self.active.min(self.boards.len() - 1);
        self.dirty = true;
    }

    pub fn board_color(&self) -> Color32 {
        self.boards[self.active].color
    }

    pub fn set_board_color(&mut self, color: Color32) {
        self.boards[self.active].color = color;
        self.dirty = true;
    }

    fn board(&self) -> &Board {
        &self.boards[self.active]
    }

    fn board_mut(&mut self) -> &mut Board {
        &mut self.boards[self.active]
    }

    /// "2 / 3" — the current whiteboard and how many there are.
    pub fn board_label(&self) -> String {
        format!("{} / {}", self.active + 1, self.boards.len())
    }

    // ----- view -----

    /// Board point -> screen (canvas) point.
    pub fn board_to_screen(&self, p: Pos2, canvas: ERect) -> Pos2 {
        let b = self.board();
        (canvas.min.to_vec2() + b.pan + p.to_vec2() * b.zoom).to_pos2()
    }

    /// Screen (canvas) point -> board point.
    pub fn screen_to_board(&self, p: Pos2, canvas: ERect) -> Pos2 {
        let b = self.board();
        ((p - canvas.min - b.pan.to_pos2().to_vec2()) / b.zoom).to_pos2()
    }

    /// Multiply the zoom by `factor`, keeping the board point under
    /// `center` fixed.
    pub fn zoom_about(&mut self, factor: f32, center: Pos2, canvas: ERect) {
        let board_pt = self.screen_to_board(center, canvas);
        let board = self.board_mut();
        board.zoom = (board.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        board.pan = center - canvas.min - board_pt.to_vec2() * board.zoom;
    }

    /// Step zoom in/out about the canvas centre.
    pub fn zoom_by(&mut self, factor: f32) {
        if self.canvas.width() <= 0.0 {
            return;
        }
        let center = self.canvas.center();
        self.zoom_about(factor, center, self.canvas);
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.board_mut().zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    }

    pub fn zoom(&self) -> f32 {
        self.board().zoom
    }

    fn pan_by(&mut self, d: EVec2) {
        self.board_mut().pan += d;
    }

    fn ensure_placed(&mut self, canvas: ERect) {
        if self.board().fresh {
            let half = canvas.size() / 2.0;
            self.board_mut().pan = half;
            self.board_mut().fresh = false;
        }
    }

    // ----- ink -----

    /// Commit any live stroke before the surface changes under it.
    fn finish_stroke(&mut self) {
        self.end_stroke();
    }

    fn begin_stroke(&mut self, pos: Pos2, pressure: f32, canvas: ERect) {
        let p = self.screen_to_board(pos, canvas);
        let tool = self.style.tool;
        if tool == Tool::Eraser {
            self.last_erase = Some(p);
            self.erase_between(p, p);
        } else {
            let (p, hit) = self.snapped(p);
            self.shape_origin = p;
            self.snap_hint = hit.then_some(p);
            self.live = Some(InkStroke {
                points: vec![(p, pressure)],
                color: self.style.stroke_color(),
                width: self.style.width_at_zoom(self.zoom()),
                anchors: Vec::new(),
                rects: Vec::new(),
            });
        }
    }

    fn extend_stroke(&mut self, pos: Pos2, pressure: f32, canvas: ERect) {
        let p = self.screen_to_board(pos, canvas);
        let tool = self.style.tool;
        let tool = if tool == Tool::SnapHighlighter {
            Tool::Highlighter
        } else {
            tool
        };
        if tool == Tool::Eraser {
            let from = self.last_erase.unwrap_or(p);
            self.erase_between(from, p);
            self.last_erase = Some(p);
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

    fn end_stroke(&mut self) {
        self.last_erase = None;
        self.snap_hint = None;
        if !self.erase_group.is_empty() {
            let group = std::mem::take(&mut self.erase_group);
            self.push_undo(InkEdit::Insert(group));
            self.dirty = true;
        }
        if let Some(s) = self.live.take() {
            if !s.points.is_empty() {
                self.board_mut().ink.push(s);
                self.dirty = true;
                self.push_undo(InkEdit::RemoveLast);
            }
        }
    }

    fn snapped(&self, p: Pos2) -> (Pos2, bool) {
        if !self.style.snap || !self.style.tool.is_shape() {
            return (p, false);
        }
        let reach = SNAP_RADIUS / self.zoom().max(0.1);
        let mut best_distance = f32::INFINITY;
        let mut best = None;
        for stroke in &self.board().ink {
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

    fn erase_between(&mut self, a: Pos2, b: Pos2) {
        let r = self.style.width_at_zoom(self.zoom());
        let steps = ((a.distance(b) / (r * 0.5)).ceil() as usize).max(1);
        for i in 0..=steps {
            let c = a + (b - a) * (i as f32 / steps as f32);
            let mut hits = Vec::new();
            for (idx, s) in self.board().ink.iter().enumerate() {
                if stroke_hit(s, c, r) {
                    hits.push(idx);
                }
            }
            for &current in hits.iter().rev() {
                let stroke = self.board_mut().ink.remove(current);
                let orig = original_index(&self.erase_group, current);
                let at = self.erase_group.partition_point(|(o, _)| *o < orig);
                self.erase_group.insert(at, (orig, stroke));
            }
            self.dirty |= !hits.is_empty();
        }
    }

    fn push_undo(&mut self, edit: InkEdit) {
        let board = self.board_mut();
        if board.undo_stack.len() >= UNDO_LIMIT {
            board.undo_stack.remove(0);
        }
        board.undo_stack.push(edit);
        board.redo_stack.clear();
    }

    /// Clear the board on screen (one undoable step).
    pub fn clear_ink(&mut self) {
        self.dirty |= !self.board().ink.is_empty() || self.live.is_some();
        self.live = None;
        let board = self.board_mut();
        if !board.ink.is_empty() {
            let strokes = std::mem::take(&mut board.ink);
            let all: Vec<(usize, InkStroke)> = strokes.into_iter().enumerate().collect();
            let edit = InkEdit::Insert(all);
            board.undo_stack.push(edit);
            board.redo_stack.clear();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.board().undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.board().redo_stack.is_empty()
    }

    pub fn undo_ink(&mut self) {
        let Some(edit) = self.board_mut().undo_stack.pop() else {
            return;
        };
        if let Some(reverse) = edit.apply(&mut self.board_mut().ink) {
            self.board_mut().redo_stack.push(reverse);
            self.dirty = true;
        }
    }

    pub fn redo_ink(&mut self) {
        let Some(edit) = self.board_mut().redo_stack.pop() else {
            return;
        };
        if let Some(reverse) = edit.apply(&mut self.board_mut().ink) {
            self.board_mut().undo_stack.push(reverse);
            self.dirty = true;
        }
    }

    /// Anything moving?
    pub fn is_animating(&self) -> bool {
        self.live.is_some() || self.gestures.has_pending()
    }

    // ----- canvas -----

    /// Draw + interact, inside `canvas`. Presses that start on the
    /// floating chrome of the previous frame belong to the buttons there.
    pub fn ui(&mut self, ui: &mut Ui, canvas_g: Rect, theme: &Theme) {
        let canvas = super::theme::eg(canvas_g);
        self.canvas = canvas;
        self.ensure_placed(canvas);
        let zoom = self.zoom();
        let blocked = self.floating_rects.clone();

        // The surface itself.
        {
            let mut p = ui.painter();
            p.fill(canvas_g, 0.0, gc(self.board_color()));
            paint_grid(&mut p, canvas_g, self.board().pan, zoom, self.board_color());
        }

        // Ink: committed strokes first, the live one on top.
        {
            let mut p = ui.painter();
            for stroke in self.board().ink.iter().chain(self.live.iter()) {
                let pts: Vec<Vec2> = stroke
                    .points
                    .iter()
                    .map(|(pt, _)| gv(self.board_to_screen(*pt, canvas)))
                    .collect();
                super::theme::polyline(&mut p, &pts, stroke.width * zoom, gc(stroke.color));
            }
            // Connect mode: anchor dots and the snap ring.
            if self.style.snap && self.style.tool.is_shape() {
                for stroke in &self.board().ink {
                    for a in &stroke.anchors {
                        let c = self.board_to_screen(*a, canvas);
                        circle(&mut p, gv(c), 5.0, gc(theme.accent));
                        ring(&mut p, gv(c), 5.0, 1.5, gc(Color32::WHITE));
                    }
                }
                if let Some(h) = self.snap_hint {
                    let c = self.board_to_screen(h, canvas);
                    ring(&mut p, gv(c), 11.0, 2.5, gc(theme.accent));
                }
            }
        }

        // A pristine board tells you where the pen is.
        if self.board().ink.is_empty() && self.live.is_none() && !self.style.drawing_enabled() {
            let hint = "Whiteboard — pick up the pen (bottom-left), then draw anywhere";
            let layout = ui.layout_text(hint, &TextStyle::new(15.0));
            let mut p = ui.painter();
            let pos = canvas_g.center() - layout.size / 2.0;
            p.text(pos, &layout, gc(board_text(self.board_color())));
        }

        // Interaction: same contract as the viewer.
        let time = ui.ctx.time;
        self.gestures.set_drawing(self.style.drawing_enabled());
        self.gestures.set_draw_allowed(true);
        let events = egui_events(&ui.ctx.input);
        for ev in &events {
            if !event_in_canvas(ev, canvas) || crate::ui::viewer::event_on_floating(ev, &blocked) {
                continue;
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

        // Wheel: plain scrolls the plane, Ctrl+wheel zooms about the
        // pointer.
        let scroll = ui.ctx.input.scroll;
        if scroll.x.abs() > 0.5 || scroll.y.abs() > 0.5 {
            if ui.ctx.input.modifiers.ctrl {
                let factor = if scroll.y > 0.0 { 1.1 } else { 1.0 / 1.1 };
                let c = pointer.unwrap_or_else(|| canvas.center());
                self.zoom_about(factor, c, canvas);
            } else {
                self.pan_by(egui::vec2(-scroll.x, -scroll.y));
            }
        }
    }

    fn apply_gesture(&mut self, g: Gesture, canvas: ERect) {
        match g {
            Gesture::Pan(d) => self.pan_by(d),
            Gesture::Pinch { factor, center } => self.zoom_about(factor, center, canvas),
            Gesture::PenDown { pos, pressure } => self.begin_stroke(pos, pressure, canvas),
            Gesture::PenMove { pos, pressure } => self.extend_stroke(pos, pressure, canvas),
            Gesture::PenUp { .. } => self.end_stroke(),
            Gesture::PenCancel => {
                self.live = None;
                self.last_erase = None;
                self.snap_hint = None;
            }
            Gesture::Tap { .. } | Gesture::LongPress { .. } => {}
        }
    }

    /// The floating chrome over the board: the ink ledge (same chips as a
    /// document, minus the snap highlighter) and board navigation. Phones
    /// (canvas under 480 px): ONE ledge, the nav stacked beside the ink.
    pub fn show_ledge(
        &mut self,
        ctx: &mut Context,
        canvas: Rect,
        theme: &Theme,
        hidden: bool,
    ) -> Vec<Rect> {
        let mobile = canvas.width() < 480.0;
        let margin = if mobile { 8.0 } else { 16.0 };
        let btn = if mobile { 44.0 } else { LEDGE_BUTTON };
        let mut floating = Vec::new();

        // The ink ledge, left; the nav ledge beside it on phones.
        let mut ink_action: Option<InkBarAction> = None;
        let left_rect = ink_ledge(
            ctx,
            theme,
            canvas,
            margin,
            &LedgeView {
                page: 0,
                pages: 0,
                ink_on: self.style.drawing_enabled(),
                palette_open: self.style.palette_open(),
                ink_color: self.style.color,
                bar_hidden: hidden,
            },
            &mut self.style,
            Surface::Board,
            mobile,
            &mut ink_action,
            &mut |_a: ToolbarAction| {},
        );
        if ink_action == Some(InkBarAction::Clear) {
            self.clear_ink();
        }
        floating.push(left_rect);

        // Board navigation, right ledge on wide screens.
        let nav = if mobile {
            Rect::from_min_size(
                vec2(left_rect.max.x + 6.0, canvas.max.y - margin),
                vec2(btn + 2.0 * 8.0, 96.0 + 2.0 * 10.0 + btn + 12.0),
            )
        } else {
            let size = vec2(NAV_LEDGE, btn + 2.0 * 8.0);
            Rect::from_min_size(canvas.max - vec2(margin, margin) - size, size)
        };
        Panel::new("glass-board-nav", nav)
            .order(Order::Window)
            .adaptive()
            .show(ctx, |ui| {
                ui.spacing = 4.0;
                self.nav_row(ui, theme, btn, if mobile { 76.0 } else { 96.0 }, true);
            });
        floating.push(nav);

        // The colour row, floating above the nav while the palette chip
        // has it open.
        if self.color_open {
            let pop = ctx.animate(Id::new("board-colors"), 1.0, Tuning::SMOOTH);
            let colors_w = BOARD_COLORS.len() as f32 * (TOUCH_TARGET * 0.8 + 4.0) + 2.0 * 10.0;
            let anchor = vec2(
                (nav.center().x - colors_w / 2.0)
                    .clamp(ctx.screen.min.x + 4.0, ctx.screen.max.x - colors_w - 4.0),
                nav.min.y - 10.0 + (1.0 - pop) * 24.0 - 48.0,
            );
            let colors_rect = Rect::from_min_size(anchor, vec2(colors_w, 64.0));
            Panel::new("glass-board-colors", colors_rect)
                .order(Order::Window)
                .adaptive()
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing = 4.0;
                        for c in BOARD_COLORS {
                            let resp =
                                ui.allocate_response(Vec2::splat(TOUCH_TARGET * 0.8), Sense::Click);
                            let mut p = ui.painter();
                            circle(&mut p, resp.rect.center(), 11.0, gc(c));
                            ring(&mut p, resp.rect.center(), 11.0, 1.0, gc(theme.hairline));
                            if self.board_color() == c {
                                ring(&mut p, resp.rect.center(), 15.0, 2.5, gc(theme.accent));
                            }
                            if resp.clicked() {
                                self.set_board_color(c);
                            }
                        }
                    });
                });
            let pressed_outside = ctx.input.pressed
                && ctx
                    .input
                    .pointer
                    .is_some_and(|p| !colors_rect.contains(p) && !nav.contains(p));
            if pressed_outside {
                self.color_open = false;
            }
            floating.push(colors_rect);
        }
        self.floating_rects = floating.iter().map(|r| super::theme::eg(*r)).collect();
        floating
    }

    /// One row of board controls: previous, the `N / total` dial, next,
    /// the colour chip, delete and `+`.
    fn nav_row(&mut self, ui: &mut Ui, theme: &Theme, btn: f32, dial_w: f32, _full: bool) {
        let at_first = self.active == 0;
        let at_last = self.active + 1 >= self.boards.len();
        if icon_button(
            ui,
            theme,
            Icon::Prev,
            theme.bar_text,
            Color32::TRANSPARENT,
            btn,
            !at_first,
            btn * 0.3,
        )
        .clicked()
        {
            self.prev_board();
        }
        // The dial: current whiteboard in semibold, "/ last" muted.
        let resp = ui.allocate_response(vec2(dial_w, btn), Sense::Click);
        let label = ui.layout_text(
            &(self.active + 1).to_string(),
            &TextStyle::new(20.0).weight(Weight::Semibold),
        );
        let of = ui.layout_text(&format!("/ {}", self.boards.len()), &TextStyle::new(13.0));
        let mut p = ui.painter();
        p.fill(resp.rect, Corner::Radius(14.0), gc(theme.dial_bg));
        let gap = 5.0;
        let total_w = label.size.x + gap + of.size.x;
        let x0 = resp.rect.center().x - total_w / 2.0;
        p.text(
            vec2(x0, resp.rect.center().y - label.size.y / 2.0),
            &label,
            gc(theme.bar_text),
        );
        p.text(
            vec2(
                x0 + label.size.x + gap,
                resp.rect.center().y + 2.0 - of.size.y / 2.0,
            ),
            &of,
            gc(theme.bar_text_muted),
        );
        if icon_button(
            ui,
            theme,
            Icon::Next,
            theme.bar_text,
            Color32::TRANSPARENT,
            btn,
            !at_last,
            btn * 0.3,
        )
        .clicked()
        {
            self.next_board();
        }
        // Board colour: the chip opens a swatch row above the ledge.
        let fill = if self.color_open {
            theme.accent.gamma_multiply(0.35)
        } else {
            Color32::TRANSPARENT
        };
        if icon_button(
            ui,
            theme,
            Icon::Palette,
            theme.bar_text,
            fill,
            btn,
            true,
            btn * 0.3,
        )
        .clicked()
        {
            self.color_open = !self.color_open;
        }
        if icon_button(
            ui,
            theme,
            Icon::Clear,
            theme.bar_text,
            Color32::TRANSPARENT,
            btn,
            self.boards.len() > 1,
            btn * 0.3,
        )
        .clicked()
        {
            self.delete_board();
        }
        if icon_button(
            ui,
            theme,
            Icon::Plus,
            theme.bar_text,
            Color32::TRANSPARENT,
            btn,
            true,
            btn * 0.3,
        )
        .clicked()
        {
            self.add_board();
        }
    }

    // ----- persistence -----

    /// Save every board to `whiteboards.json` under `dir` (atomic
    /// write; a `.bak` keeps the previous copy).
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let file = WhiteboardFile {
            version: 1,
            active: self.active,
            boards: self
                .boards
                .iter()
                .map(|b| StoredBoard {
                    name: b.name.clone(),
                    color: b.color.to_array(),
                    pan: [b.pan.x, b.pan.y],
                    zoom: b.zoom,
                    ink: b.ink.iter().map(to_stored).collect(),
                })
                .collect(),
        };
        let path = dir.join("whiteboards.json");
        let bytes = serde_json::to_vec(&file).map_err(std::io::Error::other)?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, bytes)?;
        if path.exists() {
            let backup = path.with_extension("json.bak");
            if backup.exists() {
                let _ = std::fs::remove_file(&backup);
            }
            if let Err(e) = std::fs::rename(&path, &backup) {
                let _ = std::fs::remove_file(&temporary);
                return Err(e);
            }
            if let Err(e) = std::fs::rename(&temporary, &path) {
                let _ = std::fs::remove_file(&temporary);
                return match std::fs::rename(&backup, &path) {
                    Ok(()) => Err(e),
                    Err(restore) => Err(std::io::Error::other(format!(
                        "could not save whiteboards ({e}) or restore them ({restore})"
                    ))),
                };
            }
            std::fs::remove_file(path.with_extension("json.bak"))?;
        } else if let Err(e) = std::fs::rename(&temporary, &path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(e);
        }
        Ok(())
    }

    /// Load the boards saved under `dir`; anything missing or broken
    /// comes back as one fresh white board.
    pub fn load(dir: &Path) -> Self {
        let bytes = match std::fs::read(dir.join("whiteboards.json")) {
            Ok(b) => b,
            Err(_) => return Self::new(),
        };
        let file: WhiteboardFile = match serde_json::from_slice(&bytes) {
            Ok(f) => f,
            Err(_) => return Self::new(),
        };
        if file.version != 1 || file.boards.is_empty() {
            return Self::new();
        }
        let mut boards = Vec::with_capacity(file.boards.len());
        for (i, b) in file.boards.into_iter().enumerate() {
            let mut board = Board::new(
                i,
                Color32::from_rgba_premultiplied(b.color[0], b.color[1], b.color[2], b.color[3]),
            );
            board.name = b.name;
            board.pan = EVec2::new(b.pan[0], b.pan[1]);
            board.zoom = b.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
            board.ink = b.ink.into_iter().map(from_stored).collect();
            board.fresh = !board.pan.is_finite();
            boards.push(board);
        }
        let active = file.active.min(boards.len() - 1);
        Self {
            boards,
            active,
            style: InkStyle::default(),
            ..Self::new()
        }
    }
}

/// The dot grid that makes the plane read as infinite.
fn paint_grid(p: &mut Painter, canvas: Rect, pan: EVec2, zoom: f32, color: Color32) {
    let mut spacing = GRID;
    while spacing * zoom < MIN_GRID_SPACING {
        spacing *= 2.0;
    }
    let dot = if luminance(color) > 0.5 {
        Color32::from_black_alpha(26)
    } else {
        Color32::from_white_alpha(30)
    };
    let eg_canvas = super::theme::eg(canvas);
    let first = ((eg_canvas.min.to_vec2() + pan) / zoom / spacing).floor() * spacing;
    let last = ((eg_canvas.max.to_vec2() + pan) / zoom / spacing).ceil() * spacing;
    let mut y = first.y;
    while y <= last.y {
        let mut x = first.x;
        while x <= last.x {
            let pt = eg_canvas.min.to_vec2() + pan + EVec2::new(x, y) * zoom;
            circle(p, gv(pt.to_pos2()), 1.2, gc(dot));
            x += spacing;
        }
        y += spacing;
    }
}

/// Text colour that reads on a board: dark ink on light boards, pale on
/// dark ones.
fn board_text(color: Color32) -> Color32 {
    if luminance(color) > 0.5 {
        Color32::from_black_alpha(110)
    } else {
        Color32::from_white_alpha(120)
    }
}

/// Board letters: A … Z, then AA, AB …
pub fn board_name(mut index: usize) -> String {
    let mut name = String::new();
    loop {
        name.insert(0, (b'A' + (index % 26) as u8) as char);
        index /= 26;
        if index == 0 {
            break;
        }
        index -= 1;
    }
    name
}

#[derive(serde::Serialize, serde::Deserialize)]
struct WhiteboardFile {
    version: u8,
    active: usize,
    boards: Vec<StoredBoard>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredBoard {
    name: String,
    color: [u8; 4],
    pan: [f32; 2],
    zoom: f32,
    ink: Vec<StoredStroke>,
}
