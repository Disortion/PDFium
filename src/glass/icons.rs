//! Lucide icons on the glass painter, plus the icon buttons the classic
//! chrome builds them into (square, pill, and icon+label).
//!
//! The geometry comes from [`crate::ui::lucide`] — the same tables the
//! classic interface strokes — so both interfaces draw the very same
//! glyphs. Glass has no polyline primitive, so each subpath becomes a
//! `line` per segment with round caps.

use rust_glass::geometry::Vec2;
use rust_glass::paint::Painter;
use rust_glass::prelude::*;

use crate::ui::icons::Icon;
use crate::ui::lucide::paths;
use crate::ui::theme::Theme;

use super::theme::gc;

/// Lucide's viewBox is 24×24; drawn icons sit inside `size` with padding.
const PAD: f32 = 0.18;

/// Paint `icon` centred on `c`; `s` is the half-extent in points.
pub fn paint(p: &mut Painter, glyph: Icon, c: Vec2, s: f32, col: egui::Color32) {
    // Lucide strokes with 2 px in a 24 px box; keep that ratio so small
    // icons stay legible, with floors against hairline collapse.
    let width = (s * 2.0 * 2.0 / 24.0).clamp(1.5, 8.0);
    let inner = s * (1.0 - PAD);
    let scale = inner / 12.0;
    let col = gc(col);
    for sub in paths(glyph) {
        if sub.len() < 2 {
            continue;
        }
        let pts: Vec<Vec2> = sub
            .iter()
            .map(|(x, y)| vec2(c.x + (x - 12.0) * scale, c.y + (y - 12.0) * scale))
            .collect();
        super::theme::polyline(p, &pts, width, col);
    }
}

/// A square icon button. `fill` is the resting background (transparent
/// for none); disabled buttons are greyed and never click.
#[allow(clippy::too_many_arguments)]
pub fn button(
    ui: &mut Ui,
    theme: &Theme,
    icon: Icon,
    color: egui::Color32,
    fill: egui::Color32,
    size: f32,
    enabled: bool,
    radius: f32,
) -> Response {
    let sense = if enabled { Sense::Click } else { Sense::Hover };
    let resp = ui.allocate_response(Vec2::splat(size), sense);
    let mut p = ui.painter();
    let bg = if !enabled {
        fill
    } else if resp.held {
        theme.bar_text.gamma_multiply(0.10)
    } else if resp.hovered {
        theme.bar_text.gamma_multiply(0.06)
    } else {
        fill
    };
    if bg.a() > 0 {
        p.fill(resp.rect, Corner::Radius(radius), gc(bg));
    }
    let c = if enabled {
        color
    } else {
        color.gamma_multiply(0.35)
    };
    paint(&mut p, icon, resp.rect.center(), size * 0.5, c);
    resp
}

/// The rounded variant of [`button`] the floating ledges use.
pub fn pill_button(
    ui: &mut Ui,
    theme: &Theme,
    icon: Icon,
    color: egui::Color32,
    fill: egui::Color32,
    size: f32,
    enabled: bool,
) -> Response {
    button(ui, theme, icon, color, fill, size, enabled, size * 0.3)
}

/// A pill button with an icon before its label, touch-height, like the
/// classic `text_button`. `primary` fills with the accent.
pub fn text_button(ui: &mut Ui, icon: Icon, label: &str, theme: &Theme, primary: bool) -> Response {
    let style = TextStyle::new(15.5);
    let text = ui.layout_text(label, &style);
    let size = vec2(text.size.x + 62.0, 44.0);
    let resp = ui.allocate_response(size, Sense::Click);
    let mut p = ui.painter();
    let hot = resp.hovered || resp.held;
    let (bg, col) = if primary {
        (
            if hot {
                theme.accent_hover
            } else {
                theme.accent
            },
            theme.on_accent,
        )
    } else if hot {
        (theme.hairline, theme.bar_text)
    } else {
        (theme.panel_bg, theme.bar_text)
    };
    p.fill(resp.rect, Corner::Radius(10.0), gc(bg));
    if !primary {
        p.stroke(resp.rect, Corner::Radius(10.0), 1.0, gc(theme.hairline));
    }
    let icon_center = vec2(resp.rect.left() + 22.0, resp.rect.center().y);
    paint(&mut p, icon, icon_center, 9.5, col);
    let pos = vec2(
        resp.rect.left() + 40.0,
        resp.rect.center().y - text.size.y / 2.0,
    );
    p.text(pos, &text, gc(col));
    resp
}
