//! Ink palette rendered INSIDE the left ledge while it is expanded:
//! tool icons, colour swatches, sizes, clear / done. Undo and redo live
//! in the top strip. All Lucide
//! icons and painted swatches — no icon fonts (see `icons.rs`).
//!
//! The chips scroll sideways within the width the ledge gives them (see
//! `toolbar::show_ledge`), so a small board never pushes the palette over
//! the page dial on the other side of the screen.

use egui::{vec2, Color32, Sense, Stroke, Ui};

use crate::ui::icons::{self, Icon};
use crate::ui::ink::{InkStyle, Tool, PALETTE};
use crate::ui::theme::{luminance, Theme, LEDGE_BUTTON, TOUCH_TARGET};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InkBarAction {
    Clear,
    Done,
}

/// Which surface the palette edits — it decides which tools appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Document,
    Board,
}

/// The pen button that leads the left ledge, on documents and boards
/// alike: it wears the current ink's colour, flips its glyph for
/// contrast when that ink is dark, and the tooltip explains what the
/// next press does.
pub fn pen_button(
    ui: &mut Ui,
    theme: &Theme,
    ink_on: bool,
    palette_open: bool,
    ink_color: Color32,
) -> bool {
    let (fill, color, tip) = if ink_on {
        let glyph = if luminance(ink_color) < 0.55 {
            Color32::WHITE
        } else {
            Color32::BLACK
        };
        (
            ink_color,
            glyph,
            if palette_open {
                "Pen: hide the ink palette"
            } else {
                "Pen: show the ink palette"
            },
        )
    } else {
        (
            Color32::TRANSPARENT,
            theme.bar_text,
            "Pen: choose a tool, colour and size",
        )
    };
    icons::pill_button(ui, Icon::Pen, color, fill, LEDGE_BUTTON, true)
        .on_hover_text(tip)
        .clicked()
}

/// The icon each drawing tool shows on its chip.
fn tool_icon(t: Tool) -> Icon {
    match t {
        Tool::Hand => Icon::Pen, // unreachable: the palette lists draw tools only
        Tool::Pen => Icon::Pen,
        Tool::Marker => Icon::Marker,
        Tool::Highlighter => Icon::Highlighter,
        Tool::SnapHighlighter => Icon::TextSelect,
        Tool::Line => Icon::Line,
        Tool::Arrow => Icon::Arrow,
        Tool::Rectangle => Icon::Rectangle,
        Tool::Circle => Icon::Circle,
        Tool::Triangle => Icon::Triangle,
        Tool::Diamond => Icon::Diamond,
        Tool::Star => Icon::Star,
        Tool::Heart => Icon::Heart,
        Tool::Cloud => Icon::Cloud,
        Tool::Eraser => Icon::Eraser,
    }
}

/// Draw the ink palette chips, scrolling horizontally inside `max_w`.
/// Tool/colour/size picks apply to `style` immediately; clear / done are
/// reported back for the app to act on. `surface` picks the tool list:
/// a whiteboard has no text layer, so its palette leaves out the snap
/// highlighter (which only marks text rows).
pub fn chips(
    ui: &mut Ui,
    theme: &Theme,
    style: &mut InkStyle,
    max_w: f32,
    surface: Surface,
) -> Option<InkBarAction> {
    let mut action = None;
    // Pan sideways instead of clipping, same trick as the old full-width bar.
    egui::ScrollArea::horizontal()
        .id_salt("ink-chips")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, true])
        .max_width(max_w)
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(4.0);
                chip_body(ui, theme, style, surface, &mut action);
                ui.add_space(4.0);
            });
        });
    action
}

/// The same palette stacked top to bottom, scrolling vertically inside
/// `max_h` — the phone layout, where a tall thin bar beats a wide one.
pub fn chips_column(
    ui: &mut Ui,
    theme: &Theme,
    style: &mut InkStyle,
    max_h: f32,
    surface: Surface,
) -> Option<InkBarAction> {
    let mut action = None;
    egui::ScrollArea::vertical()
        .id_salt("ink-chips-column")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .max_height(max_h)
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(4.0);
                chip_body(ui, theme, style, surface, &mut action);
                ui.add_space(4.0);
            });
        });
    action
}

/// Every chip, in order, in whatever layout `ui` is (row or column).
fn chip_body(
    ui: &mut Ui,
    theme: &Theme,
    style: &mut InkStyle,
    surface: Surface,
    action: &mut Option<InkBarAction>,
) {
    let tools = match surface {
        Surface::Document => vec![
            Tool::Pen,
            Tool::Marker,
            Tool::Highlighter,
            Tool::SnapHighlighter,
        ],
        Surface::Board => vec![Tool::Pen, Tool::Marker, Tool::Highlighter],
    };
    let mut list = tools;
    list.extend([
        Tool::Line,
        Tool::Arrow,
        Tool::Rectangle,
        Tool::Circle,
        Tool::Triangle,
        Tool::Diamond,
        Tool::Star,
        Tool::Heart,
        Tool::Cloud,
        Tool::Eraser,
    ]);
    for t in list {
        if icon_chip(ui, theme, tool_icon(t), t.label(), style.tool == t) {
            style.select(t);
        }
    }
    ui.separator();
    // Connect: shapes snap onto each other's anchor dots.
    if icon_chip(
        ui,
        theme,
        Icon::Snap,
        "Connect: snap shapes and lines together at their dots",
        style.snap,
    ) {
        style.snap = !style.snap;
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
    if icon_chip(ui, theme, Icon::Clear, "Clear", false) {
        *action = Some(InkBarAction::Clear);
    }
}

/// The "Done" button that closes the palette and starts drawing.
/// Kept outside `chips` so the ledge can pin it at the end of the row,
/// always visible even when the chips are scrolled sideways.
pub fn done_button(ui: &mut Ui, theme: &Theme) -> bool {
    let size = TOUCH_TARGET * 0.9;
    let r = icons::pill_button(ui, Icon::Done, theme.on_accent, theme.accent, size, true);
    r.on_hover_text("Done — close the palette and draw")
        .clicked()
}

fn icon_chip(ui: &mut Ui, theme: &Theme, icon: Icon, tooltip: &str, selected: bool) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(vec2(TOUCH_TARGET * 0.8, TOUCH_TARGET * 0.8), Sense::click());
    let p = ui.painter();
    let bg = if selected {
        theme.accent.gamma_multiply(0.25)
    } else if resp.hovered() || resp.is_pointer_button_down_on() {
        theme.hairline
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, 8.0, bg);
    if selected {
        p.rect_stroke(
            rect,
            8.0,
            Stroke::new(2.0, theme.accent),
            egui::StrokeKind::Inside,
        );
    }
    icons::paint(
        ui,
        icon,
        rect.center(),
        TOUCH_TARGET * 0.8 * 0.30,
        theme.bar_text,
    );
    resp.on_hover_text(tooltip).clicked()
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
