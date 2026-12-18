//! The sliding pill switch: a rounded track with a raised thumb that glides to
//! the chosen label. One look for every "pick one of a few" in the app: the
//! file picker's All PDFs / Folders, the PDF / Whiteboard switch in the
//! toolbar, and the document tabs.

use egui::{pos2, vec2, FontId, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2};

use crate::ui::font as uifont;
use crate::ui::motion;
use crate::ui::theme::Theme;

/// A position that glides to `target` and never overshoots, so the thumb
/// arrives with the label that is taking over. Starts at `target`.
pub fn glide(ctx: &egui::Context, name: &str, target: f32) -> f32 {
    motion::spring(
        ctx,
        egui::Id::unique(("pill-glide", name)),
        target,
        target,
        460.0,
        32.0,
    )
}

/// The recessed track behind the labels.
pub fn track_shape(theme: &Theme, rect: Rect) -> Shape {
    Shape::rect_filled(rect, rect.height() / 2.0, theme.dial_bg)
}

/// The raised thumb under the chosen label.
pub fn thumb_shape(theme: &Theme, rect: Rect) -> Shape {
    let r = rect.height() / 2.0;
    Shape::Vec(vec![
        Shape::rect_filled(rect, r, theme.bar_bg),
        Shape::rect_stroke(
            rect,
            r,
            Stroke::new(1.0, theme.hairline),
            StrokeKind::Inside,
        ),
    ])
}

/// Equal-width choices on one track. Returns the index the user tapped when
/// it differs from `selected`.
pub fn segmented(
    ui: &mut Ui,
    theme: &Theme,
    name: &str,
    labels: &[&str],
    selected: usize,
    size: Vec2,
) -> Option<usize> {
    let (track, _) = ui.allocate_exact_size(size, Sense::hover());
    let inset = (size.y * 0.09).clamp(3.0, 4.0);
    let n = labels.len().max(1);
    let seg_w = (track.width() - 2.0 * inset) / n as f32;
    let t = glide(ui.ctx(), name, selected as f32).clamp(-0.05, n as f32 - 0.95);

    ui.painter().add(track_shape(theme, track));
    let thumb = Rect::from_min_size(
        pos2(track.left() + inset + t * seg_w, track.top() + inset),
        vec2(seg_w, size.y - 2.0 * inset),
    );
    ui.painter().add(thumb_shape(theme, thumb));

    let font_size = (size.y * 0.33).clamp(13.0, 15.5);
    let mut tapped = None;
    for (i, label) in labels.iter().enumerate() {
        let seg = Rect::from_min_size(
            pos2(track.left() + inset + i as f32 * seg_w, track.top()),
            vec2(seg_w, size.y),
        );
        let resp = ui.interact(seg, ui.scope_id().with((name, i)), Sense::click());
        if resp.clicked() && i != selected {
            tapped = Some(i);
        }
        let (font, color) = if i == selected {
            (FontId::new(font_size, uifont::semibold()), theme.bar_text)
        } else {
            (FontId::proportional(font_size), theme.bar_text_muted)
        };
        let galley = ui
            .painter()
            .layout_no_wrap((*label).to_owned(), font, color);
        let pos = seg.center() - galley.size() / 2.0;
        ui.painter().galley(pos, galley, color);
    }
    tapped
}
