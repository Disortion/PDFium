//! The opening animation on glass: a pat of butter springs in, the name
//! rises under it, then the whole cover melts away to reveal the app.

use rust_glass::geometry::{Rect, Vec2};
use rust_glass::prelude::*;

use crate::ui::theme::Theme;

use super::theme::{circle, gc};

/// Seconds the cover stays solid before it starts to fade.
const HOLD: f64 = 1.2;
/// Seconds the fade takes.
const FADE: f64 = 0.5;

/// Paint the cover for the first moments of the app's life.
pub fn paint(ctx: &mut Context, theme: &Theme) {
    let now = ctx.time;
    #[derive(Clone, Copy, Default)]
    struct T0(f64);
    let mut t0 = ctx.get::<T0>(Id::new("splash-t0"));
    if t0.0 == 0.0 {
        t0.0 = now;
        ctx.set(Id::new("splash-t0"), t0);
    }
    let elapsed = now - t0.0;
    if elapsed >= HOLD + FADE {
        return;
    }
    ctx.request_repaint();

    let screen = ctx.screen;
    let out = ((elapsed - HOLD) / FADE).clamp(0.0, 1.0) as f32;
    let out = out * out * (3.0 - 2.0 * out);
    let alpha = 1.0 - out;

    // The logo bounces in on a loose spring; the title follows a beat
    // later.
    let pop = ctx.animate(Id::new("splash-pop"), 1.0, Tuning::BOUNCY);
    let rise = ctx.animate(Id::new("splash-rise"), 1.0, Tuning::SMOOTH);
    let title = ctx
        .text
        .layout("ButterPDF", &TextStyle::new(30.0).weight(Weight::Semibold));

    let layer = ctx.layer(Id::new("splash"), Order::Toast);
    let mut p = ctx.painter(layer, screen);
    p.fill(screen, 0.0, gc(theme.canvas_bg.gamma_multiply(alpha)));

    let size = 104.0 * (0.5 + 0.5 * pop.max(0.0)) * (1.0 + 0.14 * out);
    let c = screen.center() - vec2(0.0, 22.0);
    let glow = size * 1.1;
    circle(
        &mut p,
        c,
        glow,
        gc(theme.accent.gamma_multiply(0.10 * alpha)),
    );

    // A pat of butter with a page folded into it.
    let body = Rect::from_center_size(c, Vec2::splat(size));
    let butter = egui::Color32::from_rgb(255, 207, 90);
    let light = egui::Color32::from_rgb(255, 232, 163);
    let deep = egui::Color32::from_rgb(224, 160, 40);
    p.fill(
        body,
        Corner::Radius(size * 0.26),
        gc(butter.gamma_multiply(alpha)),
    );
    let sheen = Rect::from_min_size(
        body.min + vec2(size * 0.1, size * 0.08),
        vec2(size * 0.8, size * 0.22),
    );
    p.fill(
        sheen,
        Corner::Radius(size * 0.11),
        gc(light.gamma_multiply(0.7 * alpha)),
    );
    let bars = [(0.40, 0.46), (0.54, 0.36), (0.68, 0.26)];
    for (y, w) in bars {
        let bar = Rect::from_min_size(
            body.min + vec2(size * 0.22, size * y),
            vec2(size * w * 1.4, size * 0.07),
        );
        p.fill(
            bar,
            Corner::Radius(size * 0.035),
            gc(deep.gamma_multiply(alpha)),
        );
    }
    // The folded page corner: a rounded chip on the top-right of the
    // pat (glass has no polygon primitive, and a chip reads the same at
    // this size).
    let fold = Rect::from_min_size(
        vec2(body.max.x - size * 0.3, body.min.y),
        Vec2::splat(size * 0.3),
    );
    p.fill(
        fold,
        Corner::Radius(size * 0.06),
        gc(deep.gamma_multiply(0.55 * alpha)),
    );

    let title_alpha = rise.clamp(0.0, 1.0) * alpha;
    let title_pos = vec2(
        c.x - title.size.x / 2.0,
        c.y + size * 0.5 + 40.0 - title.size.y / 2.0 + (1.0 - rise) * 18.0,
    );
    p.text(
        title_pos,
        &title,
        gc(theme.bar_text.gamma_multiply(title_alpha)),
    );
}
