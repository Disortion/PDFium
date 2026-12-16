//! The settings page: theme cards and rendering switches, in one modal
//! window over whatever screen is showing (document, board or empty).
//!
//! Everything here is painted, like the rest of the chrome — the theme
//! cards preview each palette with its real tokens (strip, canvas,
//! paper, accent), and the switches are drawn tracks with a knob, so the
//! page reads identically on every platform and stays finger-sized. The
//! changes apply immediately: a theme click repaints the whole app, a
//! switch flips its render path the same frame (nothing to restart).
//! Persistence is the caller's business — `app.rs` writes the settings
//! file the moment something here changes.

use egui::{Align, Align2, Color32, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};

use crate::ui::icons::{self, Icon};
use crate::ui::theme::{Mode, Theme};
use crate::ui::viewer::RenderOpts;

/// The settings window. Returns the theme the user picked, if any —
/// applying it (rebuilding tokens, repainting, saving) is the app's
/// job, exactly like the old strip button was.
pub fn show(
    ctx: &egui::Context,
    theme: &Theme,
    current: Mode,
    render: &mut RenderOpts,
    open: &mut bool,
) -> Option<Mode> {
    let mut picked = None;
    // Fit phones: never wider or taller than the screen, scroll the rest.
    let screen = ctx.input(|i| i.content_rect());
    let width = (screen.width() - 24.0).clamp(240.0, 520.0);
    let height = (screen.height() - 24.0).max(200.0);
    egui::Window::new("settings-page")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .min_width(width.min(300.0))
        .default_width(width)
        .max_width(width)
        .max_height(height)
        .vscroll(true)
        .show(ctx, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::same(18))
                .show(ui, |ui| {
                    header(ui, theme, open);
                    ui.add_space(6.0);
                    section_label(ui, theme, "Appearance");
                    picked = theme_cards(ui, current, theme);
                    ui.add_space(10.0);
                    section_label(ui, theme, "Optimization");
                    toggle(
                        ui,
                        theme,
                        "Blurred preview while pages render",
                        "A low-detail page shows until the crisp one is ready. Turn off to keep \
                         pages blank until they are fully sharp — no blur, ever.",
                        &mut render.placeholders,
                    );
                    toggle(
                        ui,
                        theme,
                        "Crisp scrolling",
                        "Render missing tiles in-frame while scrolling, so text never blurs. \
                         Turn off on very slow devices to scroll with previews only.",
                        &mut render.crisp_scrolling,
                    );
                    toggle(
                        ui,
                        theme,
                        "Page prefetch",
                        "Render the next and previous pages in the background, so page turns \
                         land on pixels that are already there.",
                        &mut render.prefetch,
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Tile memory adapts to the machine automatically (memory governor).",
                        )
                        .size(12.5)
                        .color(theme.bar_text_muted),
                    );
                });
        });
    picked
}

/// Title row with a Lucide close button (the window itself is
/// chrome-less; see `title_bar(false)` above).
fn header(ui: &mut Ui, theme: &Theme, open: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Settings")
                .size(19.0)
                .strong()
                .color(theme.bar_text),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if icons::button(
                ui,
                Icon::Close,
                theme.bar_text,
                Color32::TRANSPARENT,
                36.0,
                true,
            )
            .on_hover_text("Close settings (Esc)")
            .clicked()
            {
                *open = false;
            }
        });
    });
}

fn section_label(ui: &mut Ui, theme: &Theme, text: &str) {
    ui.label(
        RichText::new(text)
            .size(13.0)
            .strong()
            .color(theme.bar_text_muted),
    );
}

/// One card per mode, drawn with that mode's own tokens: a strip of
/// chrome over a canvas with a page on it and the accent showing on the
/// strip. The chosen mode gets an accent ring.
fn theme_cards(ui: &mut Ui, current: Mode, theme: &Theme) -> Option<Mode> {
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(10.0);
        for mode in [Mode::Light, Mode::Dark, Mode::Sepia, Mode::Midnight] {
            if theme_card(ui, mode, mode == current, theme) {
                picked = Some(mode);
            }
        }
    });
    picked
}

fn theme_card(ui: &mut Ui, mode: Mode, selected: bool, chrome: &Theme) -> bool {
    let preview = Theme::new(mode);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(92.0, 78.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let card = egui::Rect::from_min_size(
            rect.min + Vec2::new(0.0, 4.0),
            Vec2::new(rect.width(), 60.0),
        );
        p.rect_filled(card, 10, preview.canvas_bg);
        // Chrome strip over the canvas, page on the canvas, accent chip.
        let strip = egui::Rect::from_min_size(card.min, Vec2::new(card.width(), 13.0));
        p.rect_filled(strip, 10, preview.bar_bg);
        p.rect_filled(
            egui::Rect::from_min_size(
                card.min + Vec2::new(8.0, 20.0),
                Vec2::new(card.width() * 0.45, 32.0),
            ),
            3,
            preview.paper,
        );
        p.rect_filled(
            egui::Rect::from_min_size(card.min + Vec2::new(8.0, 6.0), Vec2::new(14.0, 4.0)),
            2,
            preview.accent,
        );
        if selected {
            p.rect_stroke(
                card,
                10,
                Stroke::new(2.5, chrome.accent),
                StrokeKind::Inside,
            );
        } else if resp.hovered() {
            p.rect_stroke(
                card,
                10,
                Stroke::new(1.5, chrome.hairline),
                StrokeKind::Inside,
            );
        }
        p.text(
            egui::pos2(rect.center().x, card.bottom() + 10.0),
            Align2::CENTER_CENTER,
            mode.name(),
            egui::FontId::proportional(13.0),
            if selected {
                chrome.bar_text
            } else {
                chrome.bar_text_muted
            },
        );
    }
    resp.on_hover_text(format!("Theme: {}", mode.name()))
        .clicked()
}

/// One switch row: a painted track + knob on the left, label over hint
/// on the right, the whole row one touch target. Flips `on`.
fn toggle(ui: &mut Ui, theme: &Theme, label: &str, hint: &str, on: &mut bool) {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        // Track.
        let track = egui::Rect::from_min_size(
            rect.left_center() - Vec2::new(0.0, 13.0),
            Vec2::new(46.0, 26.0),
        );
        let knob_x = if *on {
            track.right() - 24.0
        } else {
            track.left() + 3.0
        };
        p.rect_filled(track, 13, if *on { theme.accent } else { theme.key_bg });
        if !*on {
            p.rect_stroke(
                track,
                13,
                Stroke::new(1.5, theme.hairline),
                StrokeKind::Inside,
            );
        }
        p.circle_filled(
            egui::pos2(knob_x + 10.0, track.center().y),
            10.0,
            if *on {
                theme.on_accent
            } else {
                theme.bar_text_muted
            },
        );
        // Label + hint.
        let text_x = track.right() + 14.0;
        p.text(
            egui::pos2(text_x, rect.top() + 12.0),
            Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(15.0),
            theme.bar_text,
        );
        p.text(
            egui::pos2(text_x, rect.top() + 34.0),
            Align2::LEFT_CENTER,
            hint,
            egui::FontId::proportional(12.5),
            theme.bar_text_muted,
        );
    }
    if resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        *on = !*on;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_opts_default_to_the_fast_paths() {
        let o = RenderOpts::default();
        assert!(o.placeholders && o.crisp_scrolling && o.prefetch);
    }

    #[test]
    fn render_opts_survive_a_json_round_trip() {
        let opts = RenderOpts {
            placeholders: false,
            crisp_scrolling: false,
            prefetch: true,
        };
        let json = serde_json::to_string(&opts).unwrap();
        let back: RenderOpts = serde_json::from_str(&json).unwrap();
        assert_eq!(back, opts);
    }
}
