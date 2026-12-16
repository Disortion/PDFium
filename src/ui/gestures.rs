//! Touch, pen and multi-finger handling for Windows interactive
//! whiteboards (StarBoard FX/DX series and similar).
//!
//! Real-world IWB quirks this module compensates for:
//!
//! * **Jittery coordinates** — cheap controllers emit ±1–2 px noise at
//!   report rate; a one-euro filter (double-exponential smoothing) removes
//!   it without the lag of a plain moving average.
//! * **Spurious duplicates** — the same report sometimes arrives twice;
//!   identical positions are dropped.
//! * **Palm rejection** — a contact wider than a pen barrel that lands
//!   *after* the pen is treated as a palm and ignored.
//! * **Two-finger pan in every tool** — a finger that lands while a drawing
//!   tool (pen, highlighter, eraser, shapes) is active does not draw at once.
//!   For a few hundredths of a second its points are held back; if a second
//!   finger arrives, the pair pans and pinches the page and nothing is drawn
//!   or erased. Otherwise the held points are replayed, so the stroke keeps
//!   its full shape and only starts ~40 ms late.
//! * **Pinch zoom** — two contacts: classic distance ratio, clamped and
//!   zoomed about the midpoint, then handed to the viewer as one discrete
//!   zoom event per frame (not per report) to keep UI math on-frame.
//!
//! egui reports pointer events; on Windows it also sets
//! `egui::Event::Touch` for real touch input, and pen devices typically
//! appear as a high-rate mouse. We feed whichever stream is live.

use egui::{Event, Pos2, Rect, Vec2};

/// State of one active contact.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    pub id: egui::TouchId,
    pub pos: Pos2,
    pub radius: f32,
    /// True if this contact started before any other (the "pen").
    pub is_primary: bool,
}

/// Events the viewer understands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
    /// Pan by delta logical px (already filtered).
    Pan(Vec2),
    /// Zoom: factor to multiply zoom by, about the given screen point.
    Pinch { factor: f32, center: Pos2 },
    /// Pen down at pos (start of ink stroke).
    PenDown { pos: Pos2, pressure: f32 },
    /// Pen move.
    PenMove { pos: Pos2, pressure: f32 },
    /// Pen up.
    PenUp { pos: Pos2 },
    /// A second finger landed mid-stroke: throw the stroke away.
    PenCancel,
    /// Tap (click) — short, no movement. `double` set on the second tap.
    Tap { pos: Pos2, double: bool },
    /// Long-press (used as right-click on IWBs without a pen button).
    LongPress { pos: Pos2 },
}

/// Tunable filter parameters; defaults sized for 60 Hz IWB report rates.
#[derive(Debug, Clone, Copy)]
pub struct GestureConfig {
    /// One-euro min cutoff (lower = smoother, laggier).
    pub min_cutoff: f32,
    pub beta: f32,
    /// Contacts larger than this radius at pen-down time are palms (mm-ish
    /// in px at typical 96 DPI screens: ~28 px ≈ 7 mm).
    pub palm_radius: f32,
    /// Movement below this (px) within TAP_WINDOW counts as a tap.
    pub tap_slack: f32,
    pub tap_window: f32,
    /// Press-and-hold this long (s) with no movement = long-press.
    pub long_press: f32,
    pub zoom_min: f32,
    pub zoom_max: f32,
    /// How long (s) a drawing contact is held back so a second finger can
    /// turn it into a two-finger pan. 0 disables the delay.
    pub pan_grace: f32,
    /// Two fingers must travel this far (px) before the page starts to
    /// follow them, so resting or jittery fingers never nudge the page.
    pub two_finger_slop: f32,
    /// Fraction of the two-finger drag the page follows (1.0 = 1:1).
    pub two_finger_pan_gain: f32,
    /// The finger spread must change by this fraction before a pinch
    /// starts; until then distance jitter is ignored and the drag only pans.
    pub pinch_slop: f32,
    /// Once a two-finger touch has clearly started as a drag, the spread
    /// must change by this fraction before it may turn into a pinch, so a
    /// drag with uneven fingers never zooms.
    pub drag_pinch_slop: f32,
}

impl Default for GestureConfig {
    fn default() -> Self {
        Self {
            min_cutoff: 1.2,
            beta: 0.02,
            palm_radius: 24.0,
            tap_slack: 6.0,
            tap_window: 0.28,
            long_press: 0.55,
            zoom_min: 0.10,
            zoom_max: 6.0,
            pan_grace: 0.04,
            two_finger_slop: 14.0,
            two_finger_pan_gain: 0.65,
            pinch_slop: 0.06,
            drag_pinch_slop: 0.22,
        }
    }
}

/// Double-exponential ("one euro") low-pass filter for a 2D point.
#[derive(Debug, Clone, Copy)]
struct EuroFilter {
    last: Option<Pos2>,
    last_der: Vec2,
    last_time: Option<f64>,
    cfg_min: f32,
    cfg_beta: f32,
}

impl EuroFilter {
    fn new(cfg: &GestureConfig) -> Self {
        Self {
            last: None,
            last_der: Vec2::ZERO,
            last_time: None,
            cfg_min: cfg.min_cutoff,
            cfg_beta: cfg.beta,
        }
    }

    fn alpha(&self, cutoff: f32, dt: f32) -> f32 {
        let tau = 1.0 / (2.0 * std::f32::consts::PI * cutoff);
        1.0 / (1.0 + tau / dt)
    }

    fn apply(&mut self, pos: Pos2, t: f64) -> Pos2 {
        let Some(last) = self.last else {
            self.last = Some(pos);
            self.last_time = Some(t);
            return pos;
        };
        let Some(t0) = self.last_time else {
            return pos;
        };
        let dt = (t - t0).max(1e-4) as f32;
        let mut der = (pos - last) / dt;
        // low-pass the derivative too
        let a_d = self.alpha(self.cfg_min, dt);
        der = self.last_der * (1.0 - a_d) + der * a_d;

        let cutoff = self.cfg_min + self.cfg_beta * der.length();
        let a = self.alpha(cutoff, dt);
        let smoothed = last + (pos - last) * a;
        self.last = Some(smoothed);
        self.last_der = der;
        self.last_time = Some(t);
        smoothed
    }
}

/// Accumulates raw pointer/touch events into gestures.
pub struct GestureEngine {
    cfg: GestureConfig,
    /// Active touches by id (unfiltered positions; filter applied on read).
    contacts: Vec<Contact>,
    /// A drawing tool is selected: one finger / the mouse draws.
    drawing: bool,
    /// The active contact began on a PDF page, rather than the canvas margin.
    draw_allowed: bool,
    /// A stroke is in progress (points live in the viewer).
    pen_active: bool,
    last_pen: Option<Pos2>,
    /// Pending filtered pan delta for this frame.
    pan: Vec2,
    pinch_anchor: Option<(Pos2, f32)>, // (midpoint, start distance)
    /// Two-finger state: previous midpoint / spread, what has crossed the
    /// slop so far. Pan and zoom go out once per frame (`emit_two`), not
    /// once per touch event.
    two_prev: (Pos2, f32),
    two_pan_on: bool,
    two_pinch_on: bool,
    /// The touch started as a drag (not a pinch): zoom needs a bigger change.
    two_drag_only: bool,
    two_mid: Pos2,
    last_tap: Option<(Pos2, f64)>,
    /// One-euro per contact.
    filters: Vec<(egui::TouchId, EuroFilter)>,
    down_pos: Option<Pos2>,
    down_time: Option<f64>,
    moved_since_down: bool,
    long_press_fired: bool,
    last_pointer: Option<Pos2>,
    /// A drawing contact that has not started inking yet (see `pan_grace`).
    pending: Option<PendingStroke>,
}

/// Points of a contact held back during the two-finger grace window.
#[derive(Debug, Clone)]
struct PendingStroke {
    since: f64,
    points: Vec<(Pos2, f32)>,
}

/// One finished (or in-progress) stroke. Points are in **document space**,
/// so strokes stay attached to the page when it scrolls or zooms.
#[derive(Debug, Clone)]
pub struct InkStroke {
    pub points: Vec<(Pos2, f32)>, // doc pos, pressure
    pub color: egui::Color32,
    pub width: f32,
    /// Connection points of a shape (document space): its corners, edge
    /// middles and so on. Empty for freehand ink. Other shapes snap to
    /// these while the connect toggle is on.
    pub anchors: Vec<Pos2>,
    /// Snap-highlighter bars (document space). Non-empty on strokes the
    /// *text layer* produced: instead of the freehand drag path, the page's
    /// own text rows decide what gets painted. `points` stays empty for
    /// these strokes — nothing freehand is ever drawn.
    pub rects: Vec<Rect>,
}

impl GestureEngine {
    pub fn new(cfg: GestureConfig) -> Self {
        Self {
            cfg,
            contacts: Vec::new(),
            drawing: false,
            draw_allowed: true,
            pen_active: false,
            last_pen: None,
            pan: Vec2::ZERO,
            pinch_anchor: None,
            two_prev: (Pos2::ZERO, 1.0),
            two_pan_on: false,
            two_pinch_on: false,
            two_drag_only: false,
            two_mid: Pos2::ZERO,
            last_tap: None,
            filters: Vec::new(),
            down_pos: None,
            down_time: None,
            moved_since_down: false,
            long_press_fired: false,
            last_pointer: None,
            pending: None,
        }
    }

    /// True while a stroke is being held back; the caller should keep
    /// repainting so `on_frame` can release it when the grace window ends.
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Start inking with everything held back so far.
    fn flush_pending(&mut self, out: &mut Vec<Gesture>) {
        let Some(held) = self.pending.take() else {
            return;
        };
        let mut points = held.points.into_iter();
        if let Some((pos, pressure)) = points.next() {
            self.pen_active = true;
            self.last_pen = Some(pos);
            out.push(Gesture::PenDown { pos, pressure });
            for (pos, pressure) in points {
                self.last_pen = Some(pos);
                out.push(Gesture::PenMove { pos, pressure });
            }
        }
    }

    pub fn cfg(&self) -> &GestureConfig {
        &self.cfg
    }

    /// Choose what a single finger / the mouse does: draw (`true`) or
    /// pan (`false`). Switching off mid-stroke drops the stroke.
    pub fn set_drawing(&mut self, on: bool) {
        self.drawing = on;
        if !on {
            self.pen_active = false;
            self.last_pen = None;
            self.pending = None;
        }
    }

    /// Select whether the next contact is allowed to draw.
    pub fn set_draw_allowed(&mut self, allowed: bool) {
        self.draw_allowed = allowed;
    }

    /// Feed an egui event; returns gestures to act on this frame.
    pub fn on_event(&mut self, event: &Event, time: f64) -> Vec<Gesture> {
        let mut out = Vec::new();
        match event {
            Event::Touch {
                device_id: _,
                id,
                phase,
                pos,
                force,
            } => {
                let radius = force.map(|f| 12.0 * (0.5 + f)).unwrap_or(10.0);
                match phase {
                    egui::TouchPhase::Start => {
                        let is_palm = radius > self.cfg.palm_radius
                            && self.contacts.iter().any(|c| c.is_primary);
                        if !is_palm {
                            let contact = Contact {
                                id: *id,
                                pos: *pos,
                                radius,
                                is_primary: self.contacts.is_empty(),
                            };
                            self.contacts.push(contact);
                            self.filters.push((*id, EuroFilter::new(&self.cfg)));
                            if self.contacts.len() == 2 {
                                // Two fingers: this is a pan/pinch, not ink.
                                self.pending = None;
                                if self.pen_active {
                                    self.pen_active = false;
                                    self.last_pen = None;
                                    out.push(Gesture::PenCancel);
                                }
                                // Pinch starts: freeze the anchor.
                                let a = self.contacts[0];
                                let b = self.contacts[1];
                                let mid0 = ((a.pos.to_vec2() + b.pos.to_vec2()) / 2.0).to_pos2();
                                let dist0 = a.pos.distance(b.pos).max(1.0);
                                self.pinch_anchor = Some((mid0, dist0));
                                self.two_reset();
                                self.two_prev = (mid0, dist0);
                                self.two_mid = mid0;
                            } else if self.contacts.len() == 1 {
                                self.down_pos = Some(*pos);
                                self.down_time = Some(time);
                                self.moved_since_down = false;
                                self.long_press_fired = false;
                                if self.drawing && self.draw_allowed {
                                    let pressure = force.unwrap_or(0.5);
                                    if self.cfg.pan_grace > 0.0 {
                                        self.pending = Some(PendingStroke {
                                            since: time,
                                            points: vec![(*pos, pressure)],
                                        });
                                    } else {
                                        self.pen_active = true;
                                        self.last_pen = Some(*pos);
                                        out.push(Gesture::PenDown {
                                            pos: *pos,
                                            pressure,
                                        });
                                    }
                                }
                            }
                        }
                    }
                    egui::TouchPhase::Move => {
                        if let Some(contact) = self.contacts.iter_mut().find(|c| c.id == *id) {
                            // Filter only the *pan* stream; ink follows raw
                            // input for zero-latency drawing.
                            contact.pos = *pos;
                            let filtered = self.filter_for(*id, *pos, time);
                            match self.contacts.len() {
                                1 => {
                                    // Single contact: pan/ink handled in on_frame.
                                    let _ = filtered;
                                }
                                2 => {
                                    // Judged once per frame from where both
                                    // fingers ended up (see `emit_two`): the
                                    // events of one frame arrive one finger
                                    // at a time, and each alone looks like a
                                    // pinch.
                                }
                                _ => {}
                            }
                            if self.contacts.len() == 1 {
                                let mut due = false;
                                if let Some(held) = self.pending.as_mut() {
                                    held.points.push((*pos, force.unwrap_or(0.5)));
                                    due = time - held.since >= self.cfg.pan_grace as f64;
                                }
                                if due {
                                    self.flush_pending(&mut out);
                                } else if self.pending.is_none()
                                    && self.pen_active
                                    && self.last_pen.is_none_or(|l| l.distance(*pos) > 0.75)
                                {
                                    self.last_pen = Some(*pos);
                                    out.push(Gesture::PenMove {
                                        pos: *pos,
                                        pressure: force.unwrap_or(0.5),
                                    });
                                }
                                if self
                                    .down_pos
                                    .is_some_and(|d| d.distance(*pos) > self.cfg.tap_slack)
                                {
                                    self.moved_since_down = true;
                                }
                                let _ = filtered;
                            }
                        }
                    }
                    egui::TouchPhase::End | egui::TouchPhase::Cancel => {
                        self.filters.retain(|(fid, _)| fid != id);
                        if self.contacts.len() == 2 {
                            // A finger lifts: hand over what was batched.
                            self.emit_two(&mut out);
                            self.two_reset();
                        }
                        if let Some(idx) = self.contacts.iter().position(|c| c.id == *id) {
                            self.contacts.remove(idx);
                        }
                        if self.contacts.is_empty() {
                            self.pinch_anchor = None;
                            if matches!(phase, egui::TouchPhase::Cancel) {
                                self.pending = None;
                            } else {
                                // A quick tap or short flick still inks.
                                self.flush_pending(&mut out);
                            }
                            if self.pen_active {
                                self.pen_active = false;
                                self.last_pen = None;
                                out.push(Gesture::PenUp { pos: *pos });
                            }
                            // Tap vs drag vs long-press
                            if let (Some(pos0), Some(t0)) = (self.down_pos, self.down_time) {
                                let dur = time - t0;
                                if !self.moved_since_down
                                    && !self.long_press_fired
                                    && dur <= self.cfg.tap_window as f64
                                {
                                    let double = self
                                        .last_tap
                                        .map(|(lp, lt)| {
                                            (lp - pos0).length() < 30.0 && time - lt < 0.35
                                        })
                                        .unwrap_or(false);
                                    out.push(Gesture::Tap { pos: pos0, double });
                                    self.last_tap = Some((pos0, time));
                                }
                            }
                            self.down_pos = None;
                            self.down_time = None;
                        }
                    }
                }
            }
            Event::PointerMoved(pos) if self.contacts.is_empty() => {
                // Mouse/pen-as-mouse on IWB. Track for tap classification.
                if self.pen_active && self.last_pen.is_none_or(|l| l.distance(*pos) > 0.75) {
                    self.last_pen = Some(*pos);
                    out.push(Gesture::PenMove {
                        pos: *pos,
                        pressure: 0.6,
                    });
                }
            }
            Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                ..
            } if self.contacts.is_empty() => {
                self.down_pos = Some(*pos);
                self.down_time = Some(time);
                self.moved_since_down = false;
                self.long_press_fired = false;
                if self.drawing && self.draw_allowed {
                    self.pen_active = true;
                    self.last_pen = Some(*pos);
                    out.push(Gesture::PenDown {
                        pos: *pos,
                        pressure: 0.6,
                    });
                }
            }
            Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                ..
            } if self.contacts.is_empty() => {
                if self.pen_active {
                    self.pen_active = false;
                    self.last_pen = None;
                    out.push(Gesture::PenUp { pos: *pos });
                }
                if let (Some(pos0), Some(t0)) = (self.down_pos, self.down_time) {
                    let dur = time - t0;
                    if !self.moved_since_down
                        && !self.long_press_fired
                        && dur <= self.cfg.tap_window as f64
                    {
                        let double = self
                            .last_tap
                            .map(|(lp, lt)| (lp - pos0).length() < 30.0 && time - lt < 0.35)
                            .unwrap_or(false);
                        out.push(Gesture::Tap { pos: pos0, double });
                        self.last_tap = Some((pos0, time));
                    }
                }
                self.down_pos = None;
                self.down_time = None;
            }
            _ => {}
        }
        out
    }

    /// Called once per frame; produces Pan from pointer deltas.
    /// `pointer`: live pointer position while dragging (touch or mouse).
    pub fn on_frame(&mut self, pointer: Option<Pos2>, time: f64) -> Vec<Gesture> {
        let mut out = Vec::new();

        // Grace window over: nobody joined, so the held contact inks.
        let grace = self.cfg.pan_grace as f64;
        if self.contacts.len() == 1
            && self
                .pending
                .as_ref()
                .is_some_and(|p| time - p.since >= grace)
        {
            self.flush_pending(&mut out);
        }

        // Long-press detection (untouched press).
        if let (Some(_), Some(t0)) = (self.down_pos, self.down_time) {
            if !self.moved_since_down
                && !self.long_press_fired
                && time - t0 > self.cfg.long_press as f64
            {
                self.long_press_fired = true;
                if let Some(pos) = self.down_pos {
                    out.push(Gesture::LongPress { pos });
                }
            }
        }

        // Pan: diff pointer position between frames while a single contact
        // (or a mouse drag without an ink stroke) is active.
        let dragging_touch = self.contacts.len() == 1 && !self.pen_active && self.pending.is_none();
        let dragging_mouse =
            self.contacts.is_empty() && self.down_pos.is_some() && !self.pen_active;
        if dragging_touch || dragging_mouse {
            if let Some(p) = pointer {
                let delta = self.last_pointer.map(|prev| p - prev);
                if let Some(d) = delta {
                    if d.length() > 0.5 {
                        self.pan += d;
                    }
                }
                self.last_pointer = Some(p);
            } else {
                self.last_pointer = None;
            }
        } else {
            self.last_pointer = None;
        }

        if self.contacts.len() == 2 {
            self.emit_two(&mut out);
        }
        if self.pan != Vec2::ZERO {
            out.push(Gesture::Pan(self.pan));
            self.pan = Vec2::ZERO;
        }
        out
    }

    fn two_reset(&mut self) {
        self.two_pan_on = false;
        self.two_pinch_on = false;
        self.two_drag_only = false;
    }

    /// Judge the two-finger motion from where both fingers are now and
    /// send it as at most one pan and one pinch.
    fn emit_two(&mut self, out: &mut Vec<Gesture>) {
        if self.contacts.len() != 2 {
            return;
        }
        let Some((start_mid, start_dist)) = self.pinch_anchor else {
            return;
        };
        let a = self.contacts[0].pos;
        let b = self.contacts[1].pos;
        let mid = ((a.to_vec2() + b.to_vec2()) / 2.0).to_pos2();
        let dist = a.distance(b).max(1.0);
        self.two_mid = mid;
        let (prev_mid, prev_dist) = self.two_prev;
        let gain = self.cfg.two_finger_pan_gain;
        let mut pan = Vec2::ZERO;
        let mut zoom = 1.0_f32;
        // Pan: a dead zone first, then follow from the edge of it (no jump).
        if self.two_pan_on {
            pan = (mid - prev_mid) * gain;
            self.two_prev.0 = mid;
        } else {
            let off = mid - start_mid;
            let slop = self.cfg.two_finger_slop;
            if off.length() > slop {
                self.two_pan_on = true;
                // A drag unless the fingers are clearly spreading too
                // (a pinch also drifts the midpoint a little).
                self.two_drag_only =
                    !self.two_pinch_on && (dist - start_dist).abs() <= off.length() * 0.5;
                pan = (off - off.normalized() * slop) * gain;
                self.two_prev.0 = mid;
            }
        }
        // Pinch: ignore spread jitter until it clearly changes.
        let slop = if self.two_drag_only {
            self.cfg.drag_pinch_slop
        } else {
            self.cfg.pinch_slop
        };
        if self.two_pinch_on {
            zoom = dist / prev_dist.max(1.0);
            self.two_prev.1 = dist;
        } else {
            let ratio = dist / start_dist.max(1.0);
            if (ratio - 1.0).abs() > slop {
                self.two_pinch_on = true;
                let edge = if ratio > 1.0 { 1.0 + slop } else { 1.0 - slop };
                zoom = ratio / edge;
                self.two_prev.1 = dist;
            }
        }
        if pan.length() > 0.3 {
            out.push(Gesture::Pan(pan));
        } else if pan != Vec2::ZERO {
            // Too small to bother the page with yet: keep it for later.
            self.two_prev.0 = prev_mid;
        }
        if (zoom - 1.0).abs() > 0.002 {
            out.push(Gesture::Pinch {
                factor: zoom,
                center: mid,
            });
        } else if zoom != 1.0 {
            self.two_prev.1 = prev_dist;
        }
    }

    fn filter_for(&mut self, id: egui::TouchId, pos: Pos2, t: f64) -> Pos2 {
        for (fid, f) in self.filters.iter_mut() {
            if *fid == id {
                return f.apply(pos, t);
            }
        }
        pos
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::TouchId;

    fn engine() -> GestureEngine {
        GestureEngine::new(GestureConfig::default())
    }

    fn touch(id: i64, phase: egui::TouchPhase, pos: (f32, f32)) -> Event {
        Event::Touch {
            device_id: egui::TouchDeviceId(0),
            id: TouchId(id as u64),
            phase,
            pos: Pos2::new(pos.0, pos.1),
            force: Some(0.5),
        }
    }

    #[test]
    fn single_tap_emits_tap() {
        let mut g = engine();
        g.set_drawing(true);
        let evs = g.on_event(&touch(1, egui::TouchPhase::Start, (100.0, 100.0)), 0.0);
        assert!(evs.is_empty(), "ink is held back during the grace window");
        let evs = g.on_event(&touch(1, egui::TouchPhase::End, (101.0, 100.0)), 0.10);
        assert!(evs.iter().any(|e| matches!(e, Gesture::PenDown { .. })));
        assert!(evs.iter().any(|e| matches!(e, Gesture::PenUp { .. })));
        assert!(evs
            .iter()
            .any(|e| matches!(e, Gesture::Tap { double: false, .. })));
    }

    #[test]
    fn drawing_mode_pans_when_contact_starts_outside_page() {
        let mut g = engine();
        g.set_drawing(true);
        g.set_draw_allowed(false);
        let start = Pos2::new(20.0, 100.0);
        let evs = g.on_event(&touch(1, egui::TouchPhase::Start, (start.x, start.y)), 0.0);
        assert!(!evs.iter().any(|e| matches!(e, Gesture::PenDown { .. })));

        g.on_frame(Some(start), 0.0);
        g.on_event(&touch(1, egui::TouchPhase::Move, (30.0, 120.0)), 0.05);
        let evs = g.on_frame(Some(Pos2::new(30.0, 120.0)), 0.05);
        assert!(evs.iter().any(|e| matches!(e, Gesture::Pan(_))));
    }

    #[test]
    fn hand_mode_never_draws() {
        let mut g = engine();
        let evs = g.on_event(&touch(1, egui::TouchPhase::Start, (100.0, 100.0)), 0.0);
        assert!(!evs.iter().any(|e| matches!(e, Gesture::PenDown { .. })));
        let evs = g.on_event(&touch(1, egui::TouchPhase::Move, (140.0, 160.0)), 0.05);
        assert!(!evs.iter().any(|e| matches!(e, Gesture::PenMove { .. })));
    }

    #[test]
    fn second_finger_cancels_the_stroke() {
        let mut g = engine();
        g.set_drawing(true);
        g.on_event(&touch(1, egui::TouchPhase::Start, (100.0, 100.0)), 0.0);
        // Grace window passes: the first finger is now inking.
        let evs = g.on_frame(Some(Pos2::new(100.0, 100.0)), 0.06);
        assert!(evs.iter().any(|e| matches!(e, Gesture::PenDown { .. })));
        let evs = g.on_event(&touch(2, egui::TouchPhase::Start, (200.0, 100.0)), 0.07);
        assert!(evs.iter().any(|e| matches!(e, Gesture::PenCancel)));
    }

    #[test]
    fn two_fingers_pan_without_drawing_in_a_drawing_tool() {
        let mut g = engine();
        g.set_drawing(true);
        let mut all = Vec::new();
        all.extend(g.on_event(&touch(1, egui::TouchPhase::Start, (100.0, 100.0)), 0.0));
        all.extend(g.on_event(&touch(2, egui::TouchPhase::Start, (200.0, 100.0)), 0.02));
        all.extend(g.on_event(&touch(1, egui::TouchPhase::Move, (100.0, 140.0)), 0.05));
        all.extend(g.on_event(&touch(2, egui::TouchPhase::Move, (200.0, 140.0)), 0.05));
        all.extend(g.on_frame(Some(Pos2::new(100.0, 140.0)), 0.10));
        assert!(all.iter().any(|e| matches!(e, Gesture::Pan(_))), "{all:?}");
        assert!(
            !all.iter().any(|e| matches!(
                e,
                Gesture::PenDown { .. } | Gesture::PenMove { .. } | Gesture::PenCancel
            )),
            "no ink (or erasing) before or during the pan: {all:?}"
        );
        assert!(!g.has_pending());
    }

    #[test]
    fn held_back_points_are_replayed_when_nobody_joins() {
        let mut g = engine();
        g.set_drawing(true);
        g.on_event(&touch(1, egui::TouchPhase::Start, (100.0, 100.0)), 0.0);
        g.on_event(&touch(1, egui::TouchPhase::Move, (110.0, 100.0)), 0.01);
        let evs = g.on_event(&touch(1, egui::TouchPhase::Move, (120.0, 100.0)), 0.05);
        assert!(matches!(evs[0], Gesture::PenDown { pos, .. } if pos.x == 100.0));
        let moves = evs
            .iter()
            .filter(|e| matches!(e, Gesture::PenMove { .. }))
            .count();
        assert_eq!(moves, 2, "the whole stroke is kept: {evs:?}");
        assert!(!g.has_pending());
    }

    #[test]
    fn a_held_finger_does_not_pan_the_page_while_waiting() {
        let mut g = engine();
        g.set_drawing(true);
        g.on_event(&touch(1, egui::TouchPhase::Start, (100.0, 100.0)), 0.0);
        g.on_frame(Some(Pos2::new(100.0, 100.0)), 0.01);
        let evs = g.on_frame(Some(Pos2::new(112.0, 100.0)), 0.02);
        assert!(!evs.iter().any(|e| matches!(e, Gesture::Pan(_))));
    }

    #[test]
    fn two_finger_jitter_does_not_pan() {
        let mut g = engine();
        g.on_event(&touch(1, egui::TouchPhase::Start, (100.0, 100.0)), 0.0);
        g.on_event(&touch(2, egui::TouchPhase::Start, (200.0, 100.0)), 0.01);
        let mut all = Vec::new();
        for i in 1..=6 {
            let y = 100.0 + 0.4 * i as f32;
            all.extend(g.on_event(&touch(1, egui::TouchPhase::Move, (100.0, y)), 0.1));
            all.extend(g.on_event(&touch(2, egui::TouchPhase::Move, (200.0, y)), 0.1));
            all.extend(g.on_frame(None, 0.1 + 0.016 * i as f64));
        }
        assert!(
            !all.iter()
                .any(|e| matches!(e, Gesture::Pan(_) | Gesture::Pinch { .. })),
            "small wobble must not move the page: {all:?}"
        );
    }

    #[test]
    fn uneven_two_finger_drag_never_zooms() {
        let mut g = engine();
        g.on_event(&touch(1, egui::TouchPhase::Start, (100.0, 100.0)), 0.0);
        g.on_event(&touch(2, egui::TouchPhase::Start, (200.0, 100.0)), 0.01);
        let mut all = Vec::new();
        for i in 1..=10 {
            let t = i as f32;
            // Both fingers travel 8 px/step, the second drifting sideways
            // so the spread grows by 12% over the drag.
            all.extend(g.on_event(
                &touch(1, egui::TouchPhase::Move, (100.0, 100.0 + 8.0 * t)),
                0.1,
            ));
            all.extend(g.on_event(
                &touch(
                    2,
                    egui::TouchPhase::Move,
                    (200.0 + 1.2 * t, 100.0 + 8.0 * t),
                ),
                0.1,
            ));
            all.extend(g.on_frame(None, 0.1 + 0.016 * t as f64));
        }
        assert!(all.iter().any(|e| matches!(e, Gesture::Pan(_))), "{all:?}");
        assert!(
            !all.iter().any(|e| matches!(e, Gesture::Pinch { .. })),
            "a drag must not zoom: {all:?}"
        );
    }

    #[test]
    fn slow_two_finger_movement_still_pans() {
        let mut g = engine();
        g.on_event(&touch(1, egui::TouchPhase::Start, (100.0, 100.0)), 0.0);
        g.on_event(&touch(2, egui::TouchPhase::Start, (200.0, 100.0)), 0.01);
        let mut all = Vec::new();
        for i in 1..=60 {
            let y = 100.0 + 0.4 * i as f32;
            all.extend(g.on_event(&touch(1, egui::TouchPhase::Move, (100.0, y)), 0.1));
            all.extend(g.on_event(&touch(2, egui::TouchPhase::Move, (200.0, y)), 0.1));
            all.extend(g.on_frame(None, 0.1 + 0.016 * i as f64));
        }
        assert!(
            all.iter().any(|e| matches!(e, Gesture::Pan(_))),
            "sustained slow steps accumulate into a pan: {all:?}"
        );
    }

    #[test]
    fn palm_rejection_drops_second_wide_contact() {
        let mut g = engine();
        // First contact (pen)
        g.on_event(
            &Event::Touch {
                device_id: egui::TouchDeviceId(0),
                id: TouchId(1),
                phase: egui::TouchPhase::Start,
                pos: Pos2::new(50.0, 50.0),
                force: Some(0.9), // small radius -> pen
            },
            0.0,
        );
        // Second wide contact (palm): force near 1 => radius > palm_radius
        let before = g.contacts.len();
        g.on_event(
            &Event::Touch {
                device_id: egui::TouchDeviceId(0),
                id: TouchId(2),
                phase: egui::TouchPhase::Start,
                pos: Pos2::new(70.0, 90.0),
                force: Some(4.0), // radius = 12*(0.5+4)=54 > 24
            },
            0.05,
        );
        assert_eq!(g.contacts.len(), before, "palm ignored");
    }

    #[test]
    fn pinch_emits_zoom() {
        let mut g = engine();
        g.on_event(&touch(1, egui::TouchPhase::Start, (100.0, 100.0)), 0.0);
        g.on_event(&touch(2, egui::TouchPhase::Start, (300.0, 100.0)), 0.01);
        // Spread fingers
        let _ = g.on_event(&touch(1, egui::TouchPhase::Move, (80.0, 100.0)), 0.10);
        let mut evs2 = g.on_event(&touch(1, egui::TouchPhase::Move, (40.0, 100.0)), 0.20);
        evs2.extend(g.on_frame(None, 0.21));
        assert!(
            evs2.iter()
                .any(|e| matches!(e, Gesture::Pinch { factor, .. } if *factor > 1.05)),
            "expected pinch-out, got {evs2:?}"
        );
    }
}
