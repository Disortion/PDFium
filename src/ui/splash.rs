//! The opening animation: a pat of butter springs in, the name rises
//! under it, then the whole cover melts away to reveal the app.

use egui::{vec2, Align2, Color32, Context, FontId, Id, LayerId, Order, Pos2, Rect, Shape, Stroke};

use crate::ui::font as uifont;
use crate::ui::motion;
use crate::ui::theme::Theme;

/// Seconds the cover stays solid before it starts to fade.
const HOLD: f64 = 1.2;
/// Seconds the fade takes.
const FADE: f64 = 0.5;

/// Paint the cover for the first moments of the app's life.
pub fn paint(ctx: &Context, theme: &Theme) {
    let abs = ctx.input(|i| i.time);
    let key = Id::unique("splash-t0");
    let t0 = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(key, || abs));
    let now = abs - t0;
    if now >= HOLD + FADE {
        return;
    }
    ctx.request_repaint();

    let screen = ctx.input(|i| i.content_rect());
    let out = ((now - HOLD) / FADE).clamp(0.0, 1.0) as f32;
    let out = out * out * (3.0 - 2.0 * out);
    let alpha = 1.0 - out;

    // The logo bounces in on a loose spring; the title follows a beat later.
    let pop = motion::spring(ctx, Id::unique("splash-pop"), 0.0, 1.0, 190.0, 13.0);
    let rise = motion::spring(ctx, Id::unique("splash-rise"), -0.5, 1.0, 170.0, 20.0);

    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("splash")));
    painter.rect_filled(screen, 0.0, theme.canvas_bg.gamma_multiply(alpha));

    let size = 104.0 * (0.5 + 0.5 * pop.max(0.0)) * (1.0 + 0.14 * out);
    let c = screen.center() - vec2(0.0, 22.0);
    let glow = size * 1.1;
    painter.circle_filled(c, glow, theme.accent.gamma_multiply(0.10 * alpha));

    // A pat of butter with a page folded into it.
    let body = Rect::from_center_size(c, vec2(size, size));
    let butter = Color32::from_rgb(255, 207, 90);
    let light = Color32::from_rgb(255, 232, 163);
    let deep = Color32::from_rgb(224, 160, 40);
    painter.rect_filled(body, size * 0.26, butter.gamma_multiply(alpha));
    let sheen = Rect::from_min_size(
        body.min + vec2(size * 0.1, size * 0.08),
        vec2(size * 0.8, size * 0.22),
    );
    painter.rect_filled(sheen, size * 0.11, light.gamma_multiply(0.7 * alpha));
    let bars = [(0.40, 0.46), (0.54, 0.36), (0.68, 0.26)];
    for (y, w) in bars {
        let bar = Rect::from_min_size(
            body.min + vec2(size * 0.22, size * y),
            vec2(size * w * 1.4, size * 0.07),
        );
        painter.rect_filled(bar, size * 0.035, deep.gamma_multiply(alpha));
    }
    let fold = vec![
        Pos2::new(body.right() - size * 0.3, body.top()),
        Pos2::new(body.right(), body.top() + size * 0.3),
        Pos2::new(body.right() - size * 0.3, body.top() + size * 0.3),
    ];
    painter.add(Shape::convex_polygon(
        fold,
        deep.gamma_multiply(0.55 * alpha),
        Stroke::NONE,
    ));

    let title_alpha = rise.clamp(0.0, 1.0) * alpha;
    let title_pos = Pos2::new(c.x, c.y + size * 0.5 + 40.0 + (1.0 - rise) * 18.0);
    painter.text(
        title_pos,
        Align2::CENTER_CENTER,
        "ButterPDF",
        FontId::new(30.0, uifont::semibold()),
        theme.bar_text.gamma_multiply(title_alpha),
    );
}
