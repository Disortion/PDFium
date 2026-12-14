//! Chrome: a slim top strip (open, title, find, theme, print) and a floating
//! ledge at the bottom of the board (previous/next, the page dial, zoom, fit,
//! pen).
//!
//! The controls a presenter reaches for while standing at a board live at the
//! bottom, within arm's reach, and are sized for fingers and pen tips (48 px).
//! The **page dial** is the one loud element: a large number you can read
//! from the back of the room. Tap it and a keypad opens above it, so jumping
//! to page 128 needs neither a physical keyboard nor Windows' touch keyboard
//! (which egui text fields never summon). A real keyboard works too: click the
//! dial (or press Ctrl+G), type digits, press Enter.

use egui::{
    Align, Align2, Color32, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
};

use crate::ui::font as uifont;
use crate::ui::icons::{self, Icon};
use crate::ui::theme::{Mode, Theme, DIAL_SIZE, TOP_STRIP_HEIGHT, TOUCH_TARGET};

/// Hit-target size of the ledge buttons (finger / pen friendly).
const LEDGE_BUTTON: f32 = 48.0;
/// Below this canvas width the ledge drops zoom and fit controls.
const COMPACT_WIDTH: f32 = 720.0;

/// Everything the toolbar can ask the app to do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ToolbarAction {
    Open,
    Print,
    SearchToggle(bool),
    ThemeNext,
    PageEnter(usize),
    PrevPage,
    NextPage,
    ZoomIn,
    ZoomOut,
    /// Back to 100 %.
    ActualSize,
    FitWidth,
    FitPage,
    InkClear,
    InkToggle,
}

/// Single dispatcher callback (avoids overlapping `&mut self` borrows).
pub struct ToolbarCtx<'a> {
    pub on_action: &'a mut dyn FnMut(ToolbarAction),
}

#[derive(Default)]
pub struct ToolbarState {
    /// The keypad above the dial is showing.
    pub keypad_open: bool,
    /// Digits typed so far (empty = nothing typed yet).
    pub keypad_value: String,
}

impl ToolbarState {
    pub fn open_keypad(&mut self) {
        self.keypad_open = true;
        self.keypad_value.clear();
    }

    pub fn close_keypad(&mut self) {
        self.keypad_open = false;
        self.keypad_value.clear();
    }

    /// Append a digit, respecting the page count's width and leading zeros.
    pub fn push_digit(&mut self, digit: char, pages: usize) {
        if !digit.is_ascii_digit() {
            return;
        }
        let max_len = pages.max(1).to_string().len();
        if self.keypad_value.len() >= max_len || (self.keypad_value.is_empty() && digit == '0') {
            return;
        }
        self.keypad_value.push(digit);
    }

    pub fn backspace(&mut self) {
        self.keypad_value.pop();
    }

    /// The zero-based page the typed digits name, if they name one.
    pub fn target(&self, pages: usize) -> Option<usize> {
        page_index_from_input(&self.keypad_value, pages)
    }
}

/// What the ledge needs to know about the document.
#[derive(Clone, Copy)]
pub struct LedgeView {
    pub page: usize,
    pub pages: usize,
    pub zoom: f32,
    pub ink_on: bool,
}

// ---------------------------------------------------------------------------
// Top strip
// ---------------------------------------------------------------------------

/// Slim strip across the top: open, document title, find, theme, print.
pub fn show_top(
    ui: &mut egui::Ui,
    theme: &Theme,
    title: &str,
    search_open: bool,
    mode: Mode,
    has_doc: bool,
    mut ctx: ToolbarCtx<'_>,
) {
    ui.set_min_height(TOP_STRIP_HEIGHT);
    ui.horizontal_centered(|ui| {
        ui.add_space(6.0);
        icon_button(
            ui,
            theme,
            Icon::Open,
            "Open a PDF (Ctrl+O)",
            true,
            &mut ctx,
            ToolbarAction::Open,
        );
        ui.add_space(6.0);

        // Right-hand group first, so the title can take whatever is left.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(6.0);
            icon_button(
                ui,
                theme,
                Icon::Print,
                "Print (Ctrl+P)",
                has_doc,
                &mut ctx,
                ToolbarAction::Print,
            );
            icon_button(
                ui,
                theme,
                Icon::Theme,
                &format!("Change theme (now {})", mode.name()),
                true,
                &mut ctx,
                ToolbarAction::ThemeNext,
            );
            let (icon, tip) = if search_open {
                (Icon::Close, "Close find (Esc)")
            } else {
                (Icon::Search, "Find in document (Ctrl+F)")
            };
            let fill = if search_open {
                theme.accent.gamma_multiply(0.35)
            } else {
                Color32::TRANSPARENT
            };
            if icons::button(ui, icon, theme.bar_text, fill, LEDGE_BUTTON, has_doc)
                .on_hover_text(tip)
                .clicked()
            {
                (ctx.on_action)(ToolbarAction::SearchToggle(!search_open));
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let color = if has_doc {
                    theme.bar_text
                } else {
                    theme.bar_text_muted
                };
                ui.add(egui::Label::new(RichText::new(title).color(color).size(16.0)).truncate());
            });
        });
    });
}

// ---------------------------------------------------------------------------
// Ledge
// ---------------------------------------------------------------------------

fn panel_shadow() -> egui::epaint::Shadow {
    egui::epaint::Shadow {
        offset: [0, 6],
        blur: 20,
        spread: 0,
        color: Color32::from_black_alpha(90),
    }
}

/// Floating ledge at the bottom of `canvas`, plus the keypad when open.
pub fn show_ledge(
    ctx: &egui::Context,
    canvas: Rect,
    theme: &Theme,
    st: &mut ToolbarState,
    view: LedgeView,
    mut hctx: ToolbarCtx<'_>,
) {
    let compact = canvas.width() < COMPACT_WIDTH;
    let anchor = Pos2::new(canvas.center().x, canvas.bottom() - 16.0);
    let mut dial_rect = Rect::NOTHING;

    let ledge = egui::Area::new(egui::Id::unique("pdfium-ledge"))
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(anchor)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(theme.bar_bg)
                .stroke(Stroke::new(1.0, theme.hairline))
                .corner_radius(20)
                .inner_margin(Margin::symmetric(10, 8))
                .shadow(panel_shadow())
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        icon_button(
                            ui,
                            theme,
                            Icon::Prev,
                            "Previous page (PgUp)",
                            view.page > 0,
                            &mut hctx,
                            ToolbarAction::PrevPage,
                        );
                        dial_rect = page_dial(ui, theme, st, &view, &mut hctx);
                        icon_button(
                            ui,
                            theme,
                            Icon::Next,
                            "Next page (PgDn)",
                            view.page + 1 < view.pages,
                            &mut hctx,
                            ToolbarAction::NextPage,
                        );

                        if !compact {
                            ui.add_space(6.0);
                            ui.separator();
                            ui.add_space(6.0);
                            icon_button(
                                ui,
                                theme,
                                Icon::Minus,
                                "Zoom out (Ctrl+Minus)",
                                true,
                                &mut hctx,
                                ToolbarAction::ZoomOut,
                            );
                            let pct = format!("{:.0}%", view.zoom * 100.0);
                            let pct_button = egui::Button::new(
                                RichText::new(pct).size(15.0).color(theme.bar_text),
                            )
                            .fill(Color32::TRANSPARENT)
                            .corner_radius(10);
                            if ui
                                .add_sized([64.0, LEDGE_BUTTON * 0.8], pct_button)
                                .on_hover_text("Actual size (100%)")
                                .clicked()
                            {
                                (hctx.on_action)(ToolbarAction::ActualSize);
                            }
                            icon_button(
                                ui,
                                theme,
                                Icon::Plus,
                                "Zoom in (Ctrl+Plus)",
                                true,
                                &mut hctx,
                                ToolbarAction::ZoomIn,
                            );
                            icon_button(
                                ui,
                                theme,
                                Icon::FitWidth,
                                "Fit width",
                                true,
                                &mut hctx,
                                ToolbarAction::FitWidth,
                            );
                            icon_button(
                                ui,
                                theme,
                                Icon::FitPage,
                                "Fit page",
                                true,
                                &mut hctx,
                                ToolbarAction::FitPage,
                            );
                        }

                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(6.0);
                        let (pen_fill, pen_color) = if view.ink_on {
                            (theme.accent, theme.on_accent)
                        } else {
                            (Color32::TRANSPARENT, theme.bar_text)
                        };
                        if icons::button(ui, Icon::Pen, pen_color, pen_fill, LEDGE_BUTTON, true)
                            .on_hover_text("Pen: draw on the page")
                            .clicked()
                        {
                            (hctx.on_action)(ToolbarAction::InkToggle);
                        }
                    });
                });
        });

    if st.keypad_open {
        let ledge_top = ledge.response.rect.top();
        keypad(ctx, theme, st, &view, dial_rect, ledge_top, &mut hctx);
    }
}

/// The big page number. Returns its rectangle (the keypad hangs above it).
fn page_dial(
    ui: &mut egui::Ui,
    theme: &Theme,
    st: &mut ToolbarState,
    view: &LedgeView,
    hctx: &mut ToolbarCtx<'_>,
) -> Rect {
    let (rect, resp) = ui.allocate_exact_size(DIAL_SIZE, Sense::click());
    if resp.clicked() {
        if st.keypad_open {
            st.close_keypad();
        } else {
            st.open_keypad();
        }
    }
    let hovered = resp.hovered();
    let _ = resp.on_hover_text("Go to page (Ctrl+G)");

    let typing = st.keypad_open && !st.keypad_value.is_empty();
    let invalid = typing && st.target(view.pages).is_none();
    let painter = ui.painter();
    painter.rect_filled(rect, 16, theme.dial_bg);
    if st.keypad_open {
        painter.rect_stroke(rect, 16, Stroke::new(2.0, theme.accent), StrokeKind::Inside);
    } else if hovered {
        painter.rect_stroke(
            rect,
            16,
            Stroke::new(1.0, theme.hairline),
            StrokeKind::Inside,
        );
    }

    let number = if typing {
        st.keypad_value.clone()
    } else {
        (view.page + 1).to_string()
    };
    let number_color = if invalid {
        theme.danger
    } else if st.keypad_open {
        theme.accent
    } else {
        theme.bar_text
    };
    let mid = rect.center().y;
    painter.text(
        Pos2::new(rect.left() + 104.0, mid),
        Align2::RIGHT_CENTER,
        number,
        egui::FontId::new(32.0, uifont::semibold()),
        number_color,
    );
    painter.text(
        Pos2::new(rect.left() + 114.0, mid + 2.0),
        Align2::LEFT_CENTER,
        format!("of {}", view.pages),
        egui::FontId::new(16.0, egui::FontFamily::Proportional),
        theme.bar_text_muted,
    );

    // Keyboard: digits, Backspace, Enter, Esc.
    if st.keypad_open {
        handle_keys(ui.ctx(), st, view.pages, hctx);
    }
    rect
}

fn handle_keys(
    ctx: &egui::Context,
    st: &mut ToolbarState,
    pages: usize,
    hctx: &mut ToolbarCtx<'_>,
) {
    let events = ctx.input(|i| i.events.clone());
    for ev in events {
        match ev {
            egui::Event::Text(text) => {
                for c in text.chars() {
                    st.push_digit(c, pages);
                }
            }
            egui::Event::Key {
                key, pressed: true, ..
            } => match key {
                egui::Key::Backspace => st.backspace(),
                egui::Key::Enter => commit(st, pages, hctx),
                egui::Key::Escape => st.close_keypad(),
                _ => {}
            },
            _ => {}
        }
    }
}

fn commit(st: &mut ToolbarState, pages: usize, hctx: &mut ToolbarCtx<'_>) {
    if let Some(index) = st.target(pages) {
        (hctx.on_action)(ToolbarAction::PageEnter(index));
        st.close_keypad();
    }
}

/// Number pad that floats above the dial.
fn keypad(
    ctx: &egui::Context,
    theme: &Theme,
    st: &mut ToolbarState,
    view: &LedgeView,
    dial: Rect,
    ledge_top: f32,
    hctx: &mut ToolbarCtx<'_>,
) {
    const KEY: egui::Vec2 = egui::vec2(76.0, 56.0);
    let valid = st.target(view.pages).is_some();

    let area = egui::Area::new(egui::Id::unique("pdfium-keypad"))
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(Pos2::new(dial.center().x, ledge_top - 10.0))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(theme.bar_bg)
                .stroke(Stroke::new(1.0, theme.hairline))
                .corner_radius(20)
                .inner_margin(Margin::same(12))
                .shadow(panel_shadow())
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                    ui.label(
                        RichText::new(format!("Pages 1 to {}", view.pages))
                            .size(13.0)
                            .color(theme.bar_text_muted),
                    );
                    for row in [["1", "2", "3"], ["4", "5", "6"], ["7", "8", "9"]] {
                        ui.horizontal(|ui| {
                            for label in row {
                                if key_button(ui, theme, label, KEY, true).clicked() {
                                    st.push_digit(label.chars().next().unwrap_or('0'), view.pages);
                                }
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        let can_delete = !st.keypad_value.is_empty();
                        if key_button(ui, theme, "Delete", KEY, can_delete).clicked() {
                            st.backspace();
                        }
                        if key_button(ui, theme, "0", KEY, true).clicked() {
                            st.push_digit('0', view.pages);
                        }
                        let go_color = if valid {
                            theme.on_accent
                        } else {
                            theme.bar_text_muted
                        };
                        let go = egui::Button::new(RichText::new("Go").size(20.0).color(go_color))
                            .fill(if valid { theme.accent } else { theme.key_bg })
                            .corner_radius(12)
                            .min_size(KEY);
                        if ui.add_enabled(valid, go).clicked() {
                            commit(st, view.pages, hctx);
                        }
                    });
                });
        });

    // A press anywhere else dismisses the keypad.
    let keypad_rect = area.response.rect;
    let pressed_outside = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !keypad_rect.contains(p) && !dial.contains(p))
    });
    if pressed_outside {
        st.close_keypad();
    }
}

fn key_button(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    size: egui::Vec2,
    enabled: bool,
) -> egui::Response {
    let text = RichText::new(label)
        .size(if label.len() == 1 { 24.0 } else { 15.0 })
        .color(theme.bar_text);
    ui.add_enabled(
        enabled,
        egui::Button::new(text)
            .fill(theme.key_bg)
            .corner_radius(12)
            .min_size(size),
    )
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Parse the dial's digits into a zero-based page index.
pub fn page_index_from_input(input: &str, pages: usize) -> Option<usize> {
    let page = input.parse::<usize>().ok()?;
    if page == 0 || page > pages {
        None
    } else {
        Some(page - 1)
    }
}

/// Icon button at ledge size; greyed out and inert when not `enabled`.
fn icon_button(
    ui: &mut egui::Ui,
    theme: &Theme,
    icon: Icon,
    tooltip: &str,
    enabled: bool,
    ctx: &mut ToolbarCtx<'_>,
    action: ToolbarAction,
) {
    let r = icons::button(
        ui,
        icon,
        theme.bar_text,
        Color32::TRANSPARENT,
        LEDGE_BUTTON.max(TOUCH_TARGET),
        enabled,
    )
    .on_hover_text(tooltip);
    if enabled && r.clicked() {
        (ctx.on_action)(action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_input_accepts_only_existing_pages() {
        assert_eq!(page_index_from_input("1", 10), Some(0));
        assert_eq!(page_index_from_input("10", 10), Some(9));
        assert_eq!(page_index_from_input("0", 10), None);
        assert_eq!(page_index_from_input("11", 10), None);
        assert_eq!(page_index_from_input("", 10), None);
    }

    #[test]
    fn keypad_limits_digits_to_the_page_count_width() {
        let mut st = ToolbarState::default();
        st.open_keypad();
        for c in "0128999".chars() {
            st.push_digit(c, 240);
        }
        assert_eq!(st.keypad_value, "128", "no leading zero, at most 3 digits");
        assert_eq!(st.target(240), Some(127));
        st.backspace();
        assert_eq!(st.keypad_value, "12");
    }

    #[test]
    fn keypad_rejects_pages_that_do_not_exist() {
        let mut st = ToolbarState::default();
        st.open_keypad();
        for c in "999".chars() {
            st.push_digit(c, 240);
        }
        assert_eq!(st.target(240), None, "999 is past the last page");
        st.close_keypad();
        assert!(st.keypad_value.is_empty() && !st.keypad_open);
    }

    #[test]
    fn non_digits_are_ignored() {
        let mut st = ToolbarState::default();
        st.open_keypad();
        st.push_digit('x', 50);
        st.push_digit('-', 50);
        assert!(st.keypad_value.is_empty());
    }
}
