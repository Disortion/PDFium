//! Outlines for the line and shape tools.
//!
//! A shape is dragged out as a corner-to-corner box in document space and
//! stored as a plain polyline, exactly like freehand ink: it saves, erases
//! and undoes through the same paths. The closed shapes are built once as
//! a unit outline, then stretched to fill the dragged box.

use std::f32::consts::{FRAC_PI_2, TAU};

use egui::{Pos2, Vec2};

use crate::ui::ink::Tool;

/// Segments in a circle outline.
const CIRCLE_STEPS: usize = 48;

/// Inner radius of the star's notches, as a fraction of its tips.
const STAR_INNER: f32 = 0.42;

/// Circles (x, y, radius) in a unit box whose union is the cloud.
const CLOUD_BUMPS: [(f32, f32, f32); 5] = [
    (0.20, 0.64, 0.18),
    (0.34, 0.42, 0.18),
    (0.58, 0.34, 0.24),
    (0.82, 0.58, 0.18),
    (0.52, 0.66, 0.19),
];

/// The point the cloud outline is ordered around.
const CLOUD_CENTER: (f32, f32) = (0.5, 0.58);

/// The polyline for `tool` dragged from `start` to `end`, every point
/// carrying `pressure`. Tools that are not shapes give a straight line.
pub fn shape_outline(tool: Tool, start: Pos2, end: Pos2, pressure: f32) -> Vec<(Pos2, f32)> {
    let pts = outline_points(tool, start, end);
    pts.into_iter().map(|p| (p, pressure)).collect()
}

/// The connection points of the shape `tool` dragged from `start` to
/// `end`: where another shape's line or corner can snap on. A line has
/// its two ends; a rectangle its corners, edge middles and centre; a
/// triangle its corners and edge middles; the curved shapes the four
/// outermost points of their outline and the middle. Freehand tools
/// have none.
pub fn shape_anchors(tool: Tool, start: Pos2, end: Pos2) -> Vec<Pos2> {
    match tool {
        Tool::Line | Tool::Arrow => vec![start, end],
        Tool::Rectangle => {
            let (min, max) = bounds(start, end);
            let mid = Pos2::new((min.x + max.x) * 0.5, (min.y + max.y) * 0.5);
            vec![
                min,
                Pos2::new(mid.x, min.y),
                Pos2::new(max.x, min.y),
                Pos2::new(max.x, mid.y),
                max,
                Pos2::new(mid.x, max.y),
                Pos2::new(min.x, max.y),
                Pos2::new(min.x, mid.y),
                mid,
            ]
        }
        Tool::Triangle => {
            let (min, max) = bounds(start, end);
            let mid = Pos2::new((min.x + max.x) * 0.5, (min.y + max.y) * 0.5);
            vec![
                Pos2::new(mid.x, min.y),
                Pos2::new(max.x, max.y),
                Pos2::new(mid.x, max.y),
                Pos2::new(min.x, max.y),
                Pos2::new((mid.x + min.x) * 0.5, mid.y),
                Pos2::new((mid.x + max.x) * 0.5, mid.y),
            ]
        }
        _ if tool.is_shape() => extreme_points(&outline_points(tool, start, end)),
        _ => Vec::new(),
    }
}

fn outline_points(tool: Tool, start: Pos2, end: Pos2) -> Vec<Pos2> {
    match tool {
        Tool::Arrow => arrow(start, end),
        Tool::Rectangle => {
            let (min, max) = bounds(start, end);
            vec![
                min,
                Pos2::new(max.x, min.y),
                max,
                Pos2::new(min.x, max.y),
                min,
            ]
        }
        Tool::Circle => circle(start, end),
        Tool::Triangle => fit_to_box(&corner_ring(3, None), start, end),
        Tool::Diamond => fit_to_box(&corner_ring(4, None), start, end),
        Tool::Star => fit_to_box(&corner_ring(5, Some(STAR_INNER)), start, end),
        Tool::Heart => fit_to_box(&heart(), start, end),
        Tool::Cloud => fit_to_box(&cloud(), start, end),
        _ => vec![start, end],
    }
}

/// The topmost, rightmost, bottommost and leftmost points of an
/// outline, then the middle of the box they span.
fn extreme_points(outline: &[Pos2]) -> Vec<Pos2> {
    let Some(&first) = outline.first() else {
        return Vec::new();
    };
    let (mut top, mut right, mut bottom, mut left) = (first, first, first, first);
    for &p in outline {
        if p.y < top.y {
            top = p;
        }
        if p.x > right.x {
            right = p;
        }
        if p.y > bottom.y {
            bottom = p;
        }
        if p.x < left.x {
            left = p;
        }
    }
    let center = Pos2::new((left.x + right.x) * 0.5, (top.y + bottom.y) * 0.5);
    vec![top, right, bottom, left, center]
}

/// The box with corners `a` and `b`, as (top-left, bottom-right).
fn bounds(a: Pos2, b: Pos2) -> (Pos2, Pos2) {
    (
        Pos2::new(a.x.min(b.x), a.y.min(b.y)),
        Pos2::new(a.x.max(b.x), a.y.max(b.y)),
    )
}

/// A true circle: it fits the dragged box on its longer side, anchored at
/// the corner where the drag began, so it never turns into an oval.
fn circle(start: Pos2, end: Pos2) -> Vec<Pos2> {
    let d = end - start;
    let radius = d.x.abs().max(d.y.abs()) * 0.5;
    let center = Pos2::new(
        start.x + d.x.signum() * radius,
        start.y + d.y.signum() * radius,
    );
    let mut pts = Vec::with_capacity(CIRCLE_STEPS + 1);
    for i in 0..=CIRCLE_STEPS {
        let a = TAU * i as f32 / CIRCLE_STEPS as f32;
        pts.push(center + radius * Vec2::new(a.cos(), a.sin()));
    }
    pts
}

/// A shaft from `start` to `end` with an open arrowhead at `end`.
fn arrow(start: Pos2, end: Pos2) -> Vec<Pos2> {
    let shaft = end - start;
    let len = shaft.length();
    if len < 1.0 {
        return vec![start, end];
    }
    let back = -shaft / len;
    let head = (len * 0.3).clamp(4.0, 28.0);
    let left = end + rotated(back, 0.5) * head;
    let right = end + rotated(back, -0.5) * head;
    vec![start, end, left, end, right]
}

fn rotated(v: Vec2, angle: f32) -> Vec2 {
    let (s, c) = angle.sin_cos();
    Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c)
}

/// A closed ring of `corners` points, apex up. With `inner` set, a
/// notch at that fraction of the radius sits between every two tips (a
/// star); without it the ring is a regular polygon.
fn corner_ring(corners: usize, inner: Option<f32>) -> Vec<(f32, f32)> {
    let steps = if inner.is_some() {
        corners * 2
    } else {
        corners
    };
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..steps {
        let r = if i % 2 == 1 {
            inner.unwrap_or(1.0)
        } else {
            1.0
        };
        let a = -FRAC_PI_2 + TAU * i as f32 / steps as f32;
        pts.push((r * a.cos(), r * a.sin()));
    }
    pts.push(pts[0]);
    pts
}

/// The classic heart curve, closed, with y pointing down.
fn heart() -> Vec<(f32, f32)> {
    let mut pts = Vec::with_capacity(49);
    for i in 0..=48 {
        let t = TAU * i as f32 / 48.0;
        let x = 16.0 * t.sin().powi(3);
        let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
        pts.push((x, -y));
    }
    pts
}

/// The outline of a cloud: the union of a few overlapping circles, with
/// the arc pieces that sit inside a neighbour left out, ordered around
/// the middle and closed.
fn cloud() -> Vec<(f32, f32)> {
    const SAMPLES: usize = 32;
    let mut pts: Vec<(f32, f32)> = Vec::new();
    for (i, &(cx, cy, r)) in CLOUD_BUMPS.iter().enumerate() {
        for k in 0..SAMPLES {
            let a = TAU * k as f32 / SAMPLES as f32;
            let p = (cx + r * a.cos(), cy + r * a.sin());
            if !inside_other_bump(p, i) {
                pts.push(p);
            }
        }
    }
    pts.sort_by(|a, b| cloud_angle(*a).total_cmp(&cloud_angle(*b)));
    pts.push(pts[0]);
    pts
}

fn cloud_angle(p: (f32, f32)) -> f32 {
    (p.1 - CLOUD_CENTER.1).atan2(p.0 - CLOUD_CENTER.0)
}

/// Is `p` buried inside any cloud circle other than number `skip`?
fn inside_other_bump(p: (f32, f32), skip: usize) -> bool {
    for (j, &(cx, cy, r)) in CLOUD_BUMPS.iter().enumerate() {
        if j != skip && (p.0 - cx).hypot(p.1 - cy) < r - 1e-4 {
            return true;
        }
    }
    false
}

/// Stretch `unit` (any size) so it exactly fills the box `start`..`end`.
fn fit_to_box(unit: &[(f32, f32)], start: Pos2, end: Pos2) -> Vec<Pos2> {
    let (min, max) = bounds(start, end);
    let (mut x_lo, mut x_hi) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut y_lo, mut y_hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for &(x, y) in unit {
        x_lo = x_lo.min(x);
        x_hi = x_hi.max(x);
        y_lo = y_lo.min(y);
        y_hi = y_hi.max(y);
    }
    let x_span = (x_hi - x_lo).max(f32::EPSILON);
    let y_span = (y_hi - y_lo).max(f32::EPSILON);
    let mut out = Vec::with_capacity(unit.len());
    for &(x, y) in unit {
        out.push(Pos2::new(
            min.x + (x - x_lo) / x_span * (max.x - min.x),
            min.y + (y - y_lo) / y_span * (max.y - min.y),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOSED: [Tool; 7] = [
        Tool::Rectangle,
        Tool::Circle,
        Tool::Triangle,
        Tool::Diamond,
        Tool::Star,
        Tool::Heart,
        Tool::Cloud,
    ];

    #[test]
    fn line_and_rectangle_keep_their_corners() {
        let start = Pos2::new(10.0, 20.0);
        let end = Pos2::new(40.0, 60.0);
        let line = shape_outline(Tool::Line, start, end, 0.5);
        assert_eq!(line, vec![(start, 0.5), (end, 0.5)]);

        let rect = shape_outline(Tool::Rectangle, start, end, 0.5);
        assert_eq!(rect.len(), 5);
        assert_eq!(rect.first(), rect.last());
    }

    #[test]
    fn circle_is_round_even_for_a_wide_drag() {
        let start = Pos2::new(10.0, 20.0);
        let end = Pos2::new(110.0, 60.0);
        let circle = shape_outline(Tool::Circle, start, end, 0.5);
        assert_eq!(circle.len(), CIRCLE_STEPS + 1);
        let center = Pos2::new(60.0, 70.0);
        for (p, _) in &circle {
            assert!((p.distance(center) - 50.0).abs() < 0.01, "{p:?}");
        }
    }

    #[test]
    fn closed_shapes_are_closed_and_fill_the_dragged_box() {
        let a = Pos2::new(100.0, 50.0);
        let b = Pos2::new(220.0, 170.0);
        for (start, end) in [(a, b), (b, a)] {
            for tool in CLOSED {
                let pts = shape_outline(tool, start, end, 0.5);
                let first = pts[0].0;
                let last = pts[pts.len() - 1].0;
                assert!(first.distance(last) < 0.01, "{tool:?} is not closed");

                let mut lo = Pos2::new(f32::INFINITY, f32::INFINITY);
                let mut hi = Pos2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
                for (p, _) in &pts {
                    lo = Pos2::new(lo.x.min(p.x), lo.y.min(p.y));
                    hi = Pos2::new(hi.x.max(p.x), hi.y.max(p.y));
                }
                assert!(lo.distance(a) < 0.01, "{tool:?} min corner {lo:?}");
                assert!(hi.distance(b) < 0.01, "{tool:?} max corner {hi:?}");
            }
        }
    }

    #[test]
    fn arrow_runs_from_start_to_a_headed_tip() {
        let start = Pos2::new(0.0, 0.0);
        let end = Pos2::new(100.0, 0.0);
        let arrow = shape_outline(Tool::Arrow, start, end, 0.5);
        assert_eq!(arrow.len(), 5);
        assert_eq!(arrow[0].0, start);
        assert_eq!(arrow[1].0, end);
        assert_eq!(arrow[3].0, end);
        // Both head strokes lead back towards the start, on opposite sides.
        assert!(arrow[2].0.x < end.x && arrow[4].0.x < end.x);
        assert!(arrow[2].0.y * arrow[4].0.y < 0.0);
    }

    #[test]
    fn anchors_sit_where_other_shapes_can_connect() {
        let start = Pos2::new(0.0, 0.0);
        let end = Pos2::new(100.0, 60.0);

        // A line connects at its two ends; freehand tools have none.
        assert_eq!(shape_anchors(Tool::Line, start, end), vec![start, end]);
        assert!(shape_anchors(Tool::Pen, start, end).is_empty());

        // A rectangle offers its corners, edge middles and centre.
        let rect = shape_anchors(Tool::Rectangle, start, end);
        assert_eq!(rect.len(), 9);
        for p in [start, end, Pos2::new(50.0, 0.0), Pos2::new(50.0, 30.0)] {
            assert!(rect.contains(&p), "{p:?}");
        }

        // A circle offers its four compass points and its centre.
        let square_end = Pos2::new(100.0, 100.0);
        let circle = shape_anchors(Tool::Circle, start, square_end);
        assert_eq!(circle.len(), 5);
        let near = |want: Pos2| circle.iter().any(|p| p.distance(want) < 0.01);
        assert!(near(Pos2::new(50.0, 0.0)));
        assert!(near(Pos2::new(100.0, 50.0)));
        assert!(near(Pos2::new(50.0, 100.0)));
        assert!(near(Pos2::new(0.0, 50.0)));
        assert!(near(Pos2::new(50.0, 50.0)));
    }

    #[test]
    fn cloud_has_several_bumps() {
        let pts = cloud();
        assert!(pts.len() > 40, "{}", pts.len());
    }
}
