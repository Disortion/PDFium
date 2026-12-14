//! Ink palette rendered INSIDE the left ledge while a drawing tool is
//! active: tool chips, colour swatches, sizes, undo / clear / done. Text
//! chips and painted swatches only — no icon fonts (see `icons.rs`).
//!
//! The chips scroll sideways within the width the ledge gives them (see
//! `toolbar::show_ledge`), so a small board never pushes the palette over
//! the navigation ledge on the other side of the screen.

use egui::{vec2, Color32, FontId, Sense, Stroke, Ui};

use crate::ui::ink::{InkStyle, Tool, PALETTE};
use crate::ui::theme::{Theme, TOUCH_TARGET};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InkBarAction {
    Undo,
    Clear,
    Done,
}

/// Draw the ink palette chips, scrolling horizontally inside `max_w`.
/// Tool/colour/size picks apply to `style` immediately; undo / clear /
/// done are reported back for the app to act on.
pub fn chips(ui: &mut Ui, theme: &Theme, style: &mut InkStyle, max_w: f32) -> Option<InkBarAction> {
    let mut action = None;
    // Pan sideways instead of clipping, same trick as the old full-width bar.
    egui::ScrollArea::horizontal()
        .id_salt("ink-chips")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .max_width(max_w)
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(4.0);
                for t in [
                    Tool::Pen,
                    Tool::Marker,
                    Tool::Highlighter,
                    Tool::Line,
                    Tool::Rectangle,
                    Tool::Ellipse,
                    Tool::Eraser,
                ] {
                    if chip(ui, theme, t.label(), style.tool == t) {
                        style.select(t);
                    }
                }
                ui.separator();
                if style.tool != Tool::Eraser {
                    for c in PALETTE {
                        if swatch(ui, theme, c, style.color == c) {
                            style.color = c;
                        }
                    }
                    ui.separator();
                }
                for i in 0..3 {
                    if size_chip(ui, theme, style, i) {
                        style.size = i;
                    }
                }
                ui.separator();
                if chip(ui, theme, "Undo", false) {
                    action = Some(InkBarAction::Undo);
                }
                if chip(ui, theme, "Clear", false) {
                    action = Some(InkBarAction::Clear);
                }
                if chip(ui, theme, "Done", false) {
                    action = Some(InkBarAction::Done);
                }
                ui.add_space(4.0);
            });
        });
    action
}

fn chip(ui: &mut Ui, theme: &Theme, label: &str, selected: bool) -> bool {
    let col = if selected {
        Color32::WHITE
    } else {
        theme.bar_text
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(14.0), col);
    let size = vec2(galley.size().x + 24.0, TOUCH_TARGET * 0.8);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if selected {
        theme.accent
    } else if resp.hovered() || resp.is_pointer_button_down_on() {
        theme.hairline
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 8.0, bg);
    let pos = rect.center() - galley.size() / 2.0;
    ui.painter().galley(pos, galley, Color32::WHITE);
    resp.clicked()
}

fn swatch(ui: &mut Ui, theme: &Theme, color: Color32, selected: bool) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(vec2(TOUCH_TARGET * 0.8, TOUCH_TARGET * 0.8), Sense::click());
    let p = ui.painter();
    p.circle_filled(rect.center(), 11.0, color);
    p.circle_stroke(rect.center(), 11.0, Stroke::new(1.0, theme.hairline));
    if selected {
        p.circle_stroke(rect.center(), 15.0, Stroke::new(2.5, theme.accent));
    }
    resp.clicked()
}

fn size_chip(ui: &mut Ui, theme: &Theme, style: &InkStyle, i: usize) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(vec2(TOUCH_TARGET * 0.8, TOUCH_TARGET * 0.8), Sense::click());
    let selected = style.size.min(2) == i;
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, 8.0, theme.hairline);
    }
    let radius = [3.0, 5.0, 7.5][i];
    let dot = if style.tool == Tool::Eraser {
        theme.bar_text
    } else {
        style.color
    };
    p.circle_filled(rect.center(), radius, dot);
    resp.clicked()
}
