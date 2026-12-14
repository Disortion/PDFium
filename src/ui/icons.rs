//! Vector toolbar icons, drawn with egui's painter.
//!
//! Why not Unicode glyphs? egui's bundled fonts only cover a few symbols;
//! emoji such as 📂 🔍 🖨 and arrows such as ◀ ⤢ render as empty boxes
//! ("tofu") on Android, which ships none of them to egui. Painted shapes
//! need no font at all, so they look identical on every platform.

use egui::{pos2, Color32, Pos2, Response, Sense, Shape, Stroke, Ui, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Open,
    Prev,
    Next,
    Plus,
    Minus,
    FitWidth,
    FitPage,
    Search,
    Close,
    Theme,
    Print,
    Clear,
    Up,
    Pen,
    Folder,
    File,
    /// The on-screen keyboard toggle next to the find field.
    Keyboard,
    /// Delete-last-char on the on-screen keyboard.
    Backspace,
}

/// A square icon button. `fill` is the background (use `Color32::TRANSPARENT`
/// for none). Returns the click response; disabled buttons never click.
pub fn button(
    ui: &mut Ui,
    icon: Icon,
    color: Color32,
    fill: Color32,
    size: f32,
    enabled: bool,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), sense);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let bg = if enabled && resp.is_pointer_button_down_on() {
            ui.visuals().widgets.active.bg_fill
        } else if enabled && resp.hovered() {
            ui.visuals().widgets.hovered.bg_fill
        } else {
            fill
        };
        p.rect_filled(rect, 6.0, bg);
        let c = if enabled {
            color
        } else {
            color.gamma_multiply(0.35)
        };
        paint(ui, icon, rect.center(), size * 0.30, c);
    }
    resp
}

/// Paint `icon` centred on `c`; `s` is the half-extent in pixels.
pub fn paint(ui: &Ui, icon: Icon, c: Pos2, s: f32, col: Color32) {
    let p = ui.painter();
    let st = Stroke::new((s * 0.18).max(1.6), col);
    // unit-space → screen-space
    let q = |x: f32, y: f32| pos2(c.x + x * s, c.y + y * s);
    let line = |a: Pos2, b: Pos2| {
        p.line_segment([a, b], st);
    };
    let poly = |pts: Vec<Pos2>| {
        p.add(Shape::closed_line(pts, st));
    };
    let tri = |pts: Vec<Pos2>| {
        p.add(Shape::convex_polygon(pts, col, Stroke::NONE));
    };

    match icon {
        Icon::Open => poly(vec![
            q(-1.0, -0.6),
            q(-0.3, -0.6),
            q(0.0, -0.3),
            q(1.0, -0.3),
            q(1.0, 0.7),
            q(-1.0, 0.7),
        ]),
        Icon::Prev => tri(vec![q(0.55, -0.85), q(-0.6, 0.0), q(0.55, 0.85)]),
        Icon::Next => tri(vec![q(-0.55, -0.85), q(0.6, 0.0), q(-0.55, 0.85)]),
        Icon::Plus => {
            line(q(-0.9, 0.0), q(0.9, 0.0));
            line(q(0.0, -0.9), q(0.0, 0.9));
        }
        Icon::Minus => line(q(-0.9, 0.0), q(0.9, 0.0)),
        Icon::FitWidth => {
            line(q(-1.0, 0.0), q(1.0, 0.0));
            line(q(-1.0, 0.0), q(-0.5, -0.45));
            line(q(-1.0, 0.0), q(-0.5, 0.45));
            line(q(1.0, 0.0), q(0.5, -0.45));
            line(q(1.0, 0.0), q(0.5, 0.45));
        }
        Icon::FitPage => poly(vec![q(-0.7, -1.0), q(0.7, -1.0), q(0.7, 1.0), q(-0.7, 1.0)]),
        Icon::Search => {
            p.circle_stroke(q(-0.25, -0.25), s * 0.65, st);
            line(q(0.22, 0.22), q(0.95, 0.95));
        }
        Icon::Close => {
            line(q(-0.8, -0.8), q(0.8, 0.8));
            line(q(-0.8, 0.8), q(0.8, -0.8));
        }
        Icon::Theme => {
            p.circle_stroke(c, s * 0.9, st);
            // filled right half-disc
            let n = 16;
            let mut pts = Vec::with_capacity(n + 1);
            for i in 0..=n {
                let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * (i as f32 / n as f32);
                pts.push(pos2(c.x + a.cos() * s * 0.9, c.y + a.sin() * s * 0.9));
            }
            p.add(Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        Icon::Print => {
            poly(vec![
                q(-1.0, -0.15),
                q(1.0, -0.15),
                q(1.0, 0.65),
                q(-1.0, 0.65),
            ]);
            poly(vec![
                q(-0.6, -0.95),
                q(0.6, -0.95),
                q(0.6, -0.15),
                q(-0.6, -0.15),
            ]);
            poly(vec![q(-0.6, 0.3), q(0.6, 0.3), q(0.6, 1.0), q(-0.6, 1.0)]);
        }
        Icon::Pen => poly(vec![
            q(-0.95, 0.95),
            q(-0.8, 0.4),
            q(0.5, -0.9),
            q(0.9, -0.5),
            q(-0.4, 0.8),
        ]),
        Icon::Up => {
            line(q(0.0, 0.9), q(0.0, -0.9));
            line(q(0.0, -0.9), q(-0.6, -0.3));
            line(q(0.0, -0.9), q(0.6, -0.3));
        }
        Icon::Folder => poly(vec![
            q(-1.0, -0.6),
            q(-0.3, -0.6),
            q(0.0, -0.3),
            q(1.0, -0.3),
            q(1.0, 0.7),
            q(-1.0, 0.7),
        ]),
        Icon::File => {
            poly(vec![
                q(-0.7, -1.0),
                q(0.3, -1.0),
                q(0.7, -0.6),
                q(0.7, 1.0),
                q(-0.7, 1.0),
            ]);
            line(q(-0.35, 0.0), q(0.35, 0.0));
            line(q(-0.35, 0.4), q(0.35, 0.4));
        }
        Icon::Clear => {
            // trash can
            line(q(-0.95, -0.6), q(0.95, -0.6));
            line(q(-0.3, -0.6), q(-0.3, -0.95));
            line(q(-0.3, -0.95), q(0.3, -0.95));
            line(q(0.3, -0.95), q(0.3, -0.6));
            poly(vec![
                q(-0.7, -0.6),
                q(-0.55, 1.0),
                q(0.55, 1.0),
                q(0.7, -0.6),
            ]);
        }
        Icon::Keyboard => {
            // keyboard slab
            poly(vec![q(-1.0, -0.6), q(1.0, -0.6), q(1.0, 0.7), q(-1.0, 0.7)]);
            // two staggered rows of keys
            for i in -2..=2 {
                p.circle_filled(q(i as f32 * 0.34, -0.28), (s * 0.09).max(1.2), col);
            }
            for i in -1..=2 {
                p.circle_filled(q(i as f32 * 0.34 - 0.17, 0.02), (s * 0.09).max(1.2), col);
            }
            // space bar
            line(q(-0.45, 0.35), q(0.45, 0.35));
        }
        Icon::Backspace => {
            // wedge pointing right, with a cross inside
            poly(vec![
                q(-1.0, -0.55),
                q(0.55, -0.55),
                q(1.0, 0.0),
                q(0.55, 0.55),
                q(-1.0, 0.55),
            ]);
            line(q(-0.35, -0.3), q(0.35, 0.3));
            line(q(-0.35, 0.3), q(0.35, -0.3));
        }
    }
}
