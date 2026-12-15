//! Document tabs, Edge-style: one tab per open PDF.
//!
//! The strip appears as soon as a second PDF is open; with a single
//! document the chrome stays exactly as it was before tabs existed.
//! Each tab carries the Lucide file icon, a truncated file name and a
//! close chip (plus a `+` at the end to open another PDF). Background
//! tabs are parked — see `Viewer::pause` — so every extra open PDF
//! costs a few MiB of cache, not a live render pipeline.
//!
//! All drawing is painted (like the rest of the chrome): the tabs are
//! not egui widgets but sized rects with hover feedback, so the strip
//! renders identically on every platform and stays touch-friendly.

use egui::{vec2, Align2, Color32, Rect, Sense};

use crate::ui::icons::{self, Icon};
use crate::ui::theme::{Theme, TAB_BAR_HEIGHT};

/// What a tab needs the bar to know about it.
pub struct TabInfo {
    /// File name without extension, as shown in the title.
    pub label: String,
    /// The loader is still working on this tab.
    pub loading: bool,
    /// There are unsaved annotations on this tab.
    pub dirty: bool,
}

/// What the tab bar asked the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabAction {
    /// Bring tab `i` to the front.
    Activate(usize),
    /// Close tab `i` (after the save confirmation when ink is unsaved).
    Close(usize),
    /// The `+` chip: open another PDF in a new tab.
    NewTab,
}

/// Draw the tab strip. Returns the action, if any, that the user's clicks
/// (or middle-clicks) asked for. The app's panel frame provides the
/// background; everything here is painted, not egui widgets.
pub fn show(
    ui: &mut egui::Ui,
    theme: &Theme,
    tabs: &[TabInfo],
    active: usize,
) -> Option<TabAction> {
    let mut action = None;
    let plus_w = 44.0;
    ui.set_min_height(TAB_BAR_HEIGHT);
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
        // Tabs share the width and shrink as more open (Edge
        // behaviour); past the 72 px floor the row scrolls
        // instead of crowding.
        let n = tabs.len().max(1) as f32;
        let avail = (ui.available_width() - plus_w).max(72.0);
        let tab_w = (avail / n).clamp(72.0, 240.0);
        egui::ScrollArea::horizontal()
            .id_salt("doc-tabs")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, false])
            .max_width(avail)
            .show(ui, |ui| {
                for (i, tab) in tabs.iter().enumerate() {
                    if let Some(a) = tab_chip(ui, theme, tab, i, i == active, tab_w) {
                        action = Some(a);
                    }
                }
            });
        // The + chip sits after the scroll area, pinned to the
        // bar, so it is reachable even mid-scroll.
        if new_tab_button(ui, theme) {
            action = Some(TabAction::NewTab);
        }
    });
    // A hairline under the strip separates it from the canvas.
    let clip = ui.painter().clip_rect();
    let hairline = Rect::from_min_max(
        egui::pos2(clip.left(), clip.bottom() - 1.0),
        egui::pos2(clip.right(), clip.bottom()),
    );
    ui.painter().rect_filled(hairline, 0.0, theme.hairline);
    action
}

/// One tab: icon, name, dirty dot, close chip.
fn tab_chip(
    ui: &mut egui::Ui,
    theme: &Theme,
    tab: &TabInfo,
    index: usize,
    is_active: bool,
    w: f32,
) -> Option<TabAction> {
    let h = TAB_BAR_HEIGHT - 10.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let close_rect = Rect::from_center_size(
        egui::pos2(rect.right() - 17.0, rect.center().y),
        vec2(28.0, h),
    );
    let close = ui.interact(
        close_rect,
        ui.auto_id_with(("tab-close", index)),
        Sense::click(),
    );
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if is_active {
            // Paper fill, top corners rounded: the active tab reads as
            // part of the page below it, like a physical tab.
            p.rect_filled(rect, 9.0, theme.paper);
            p.rect_filled(
                Rect::from_min_max(
                    egui::pos2(rect.left(), rect.bottom() - 2.0),
                    egui::pos2(rect.right(), rect.bottom()),
                ),
                2.0,
                theme.paper,
            );
        } else if resp.hovered() || close.hovered() {
            p.rect_filled(rect, 8.0, theme.bar_text.gamma_multiply(0.06));
        }

        // File icon (muted while the tab is still loading).
        let icon_c = egui::pos2(rect.left() + 18.0, rect.center().y);
        let icon_col = if is_active {
            theme.bar_text
        } else {
            theme.bar_text_muted
        }
        .gamma_multiply(if tab.loading { 0.5 } else { 1.0 });
        icons::paint(ui, Icon::File, icon_c, 8.5, icon_col);

        // Name, ellipsised to whatever the close chip leaves.
        let label = if tab.loading {
            format!("{}\u{2026}", tab.label)
        } else {
            tab.label.clone()
        };
        let text_x0 = rect.left() + 36.0;
        let max_w = (close_rect.left() - text_x0 - (if tab.dirty { 14.0 } else { 6.0 })).max(16.0);
        let font = egui::FontId::proportional(13.5);
        let shown = ellipsize(ui.painter(), &label, &font, max_w);
        ui.painter().text(
            egui::pos2(text_x0, rect.center().y),
            Align2::LEFT_CENTER,
            shown,
            font,
            if is_active {
                theme.bar_text
            } else {
                theme.bar_text_muted
            },
        );

        // Unsaved-ink dot, Edge-style.
        if tab.dirty {
            p.circle_filled(
                egui::pos2(close_rect.left() - 7.0, rect.center().y),
                2.5,
                theme.accent,
            );
        }

        // Close chip: an X that tints on hover.
        let x_col = if close.hovered() || close.is_pointer_button_down_on() {
            theme.bar_text
        } else {
            theme.bar_text_muted
        };
        icons::paint(ui, Icon::Close, close_rect.center(), 6.5, x_col);
    }

    if close.clicked() || resp.middle_clicked() {
        return Some(TabAction::Close(index));
    }
    if resp.clicked() {
        return Some(TabAction::Activate(index));
    }
    None
}

/// The `+` chip: open another PDF in its own tab.
fn new_tab_button(ui: &mut egui::Ui, theme: &Theme) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, TAB_BAR_HEIGHT - 10.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let hot = resp.hovered() || resp.is_pointer_button_down_on();
        if hot {
            p.rect_filled(rect, 8.0, theme.bar_text.gamma_multiply(0.08));
        }
        icons::paint(
            ui,
            Icon::Plus,
            rect.center(),
            9.0,
            if hot {
                theme.bar_text
            } else {
                theme.bar_text_muted
            },
        );
    }
    resp.on_hover_text("Open another PDF in a new tab (Ctrl+T)")
        .clicked()
}

/// Trim `text` with a trailing ellipsis so it paints inside `max_w`.
fn ellipsize(p: &egui::Painter, text: &str, font: &egui::FontId, max_w: f32) -> String {
    let mut s = text.to_owned();
    loop {
        let candidate = if s.chars().count() < text.chars().count() {
            format!("{s}\u{2026}")
        } else {
            s.clone()
        };
        let g = p.layout_no_wrap(candidate.clone(), font.clone(), Color32::WHITE);
        if g.size().x <= max_w || s.is_empty() {
            return candidate;
        }
        s.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipsize_shrinks_only_long_labels() {
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput::default());
        let painter =
            egui::Painter::new(ctx.clone(), egui::LayerId::background(), Rect::EVERYTHING);
        let font = egui::FontId::proportional(13.5);
        let short = "Physics 12";
        assert_eq!(
            ellipsize(&painter, short, &font, 500.0),
            short,
            "short labels pass through untouched"
        );
        let long = "A very long PDF name that will not fit";
        let trimmed = ellipsize(&painter, long, &font, 30.0);
        assert_ne!(trimmed, long);
        assert!(trimmed.chars().count() < long.chars().count());
        assert!(trimmed.ends_with('\u{2026}'));
        // The pass laid out text, which allocated font-atlas texture
        // deltas; this headless test has no renderer to apply them.
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
    }
}
