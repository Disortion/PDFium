//! Top chrome: Edge-style toolbar — page box, prev/next, zoom, fit,
//! rotate, search toggle, theme cycle, print, open.

use egui::{RichText, Vec2};

use crate::ui::icons::{self, Icon};
use crate::ui::theme::{Mode, Theme, BAR_HEIGHT, TOUCH_TARGET};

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
    pub page_input: String,
    pub focus_page_box: bool,
}

/// Draw the toolbar; returns nothing (state mutated via ctx).
#[allow(clippy::too_many_arguments)] // egui immediate-mode pass-through of viewer state
pub fn show(
    ui: &mut egui::Ui,
    theme: &Theme,
    st: &mut ToolbarState,
    page: usize,
    pages: usize,
    zoom: f32,
    search_open: bool,
    mode: Mode,
    ink_on: bool,
    has_doc: bool,
    mut ctx: ToolbarCtx<'_>,
) {
    // The bar is wider than a phone screen: let it pan sideways (touch-drag
    // or wheel) with the scroll bar hidden, instead of clipping the buttons.
    egui::ScrollArea::horizontal()
        .id_salt("toolbar-scroll")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.set_min_height(BAR_HEIGHT);
            toolbar_row(
                ui,
                theme,
                st,
                page,
                pages,
                zoom,
                search_open,
                mode,
                ink_on,
                has_doc,
                &mut ctx,
            );
        });
}

#[allow(clippy::too_many_arguments)]
fn toolbar_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    st: &mut ToolbarState,
    page: usize,
    pages: usize,
    zoom: f32,
    search_open: bool,
    mode: Mode,
    ink_on: bool,
    has_doc: bool,
    ctx: &mut ToolbarCtx<'_>,
) {
    ui.horizontal_centered(|ui| {
        ui.add_space(4.0);

        icon_button(
            ui,
            theme,
            Icon::Open,
            "Open (Ctrl+O)",
            ctx,
            ToolbarAction::Open,
        );
        ui.separator();
        icon_button_opt(
            ui,
            theme,
            Icon::Prev,
            "Previous page (PgUp)",
            has_doc,
            ctx,
            ToolbarAction::PrevPage,
        );
        icon_button_opt(
            ui,
            theme,
            Icon::Next,
            "Next page (PgDn)",
            has_doc,
            ctx,
            ToolbarAction::NextPage,
        );

        // Page box: "12 / 240"
        ui.add_space(6.0);
        let input_w = 52.0;
        let page_box_id = ui.make_persistent_id(egui::IdSalt::new("page-box"));
        if st.focus_page_box {
            st.focus_page_box = false;
            ui.memory_mut(|m| m.request_focus(page_box_id));
            st.page_input = (page + 1).to_string();
        }
        let field = egui::TextEdit::singleline(&mut st.page_input)
            .id(page_box_id)
            .desired_width(input_w)
            .hint_text("1")
            .font(egui::FontId::proportional(14.0));
        let resp = ui.add(field);
        ui.label(
            RichText::new(format!("/ {pages}"))
                .color(theme.bar_text_muted)
                .size(14.0),
        );
        // Commit on Enter. egui's single-line TextEdit surrenders focus when
        // Enter is pressed, so `has_focus()` is already false on that frame;
        // `lost_focus()` is the signal that fires.
        let commit = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if resp.changed() {
            st.page_input.retain(|c| c.is_ascii_digit());
        }
        if commit {
            if let Some(page_index) = page_index_from_input(&st.page_input, pages) {
                (ctx.on_action)(ToolbarAction::PageEnter(page_index));
            }
            st.page_input = (page + 1).to_string();
        } else if !resp.has_focus() {
            st.page_input = if pages == 0 {
                String::new()
            } else {
                (page + 1).to_string()
            };
        }

        ui.separator();
        icon_button_opt(
            ui,
            theme,
            Icon::Plus,
            "Zoom in (Ctrl+Plus)",
            has_doc,
            ctx,
            ToolbarAction::ZoomIn,
        );
        // Live zoom %; click resets to 100%.
        let pct = format!("{:.0}%", zoom * 100.0);
        if ui
            .add(
                egui::Button::new(RichText::new(pct).color(theme.bar_text).size(13.0))
                    .min_size(Vec2::new(52.0, TOUCH_TARGET * 0.72)),
            )
            .on_hover_text("Zoom level — click to reset 100%")
            .clicked()
        {
            (ctx.on_action)(ToolbarAction::FitPage);
        }
        icon_button_opt(
            ui,
            theme,
            Icon::Minus,
            "Zoom out (Ctrl+Minus)",
            has_doc,
            ctx,
            ToolbarAction::ZoomOut,
        );
        icon_button_opt(
            ui,
            theme,
            Icon::FitWidth,
            "Fit width",
            has_doc,
            ctx,
            ToolbarAction::FitWidth,
        );
        icon_button_opt(
            ui,
            theme,
            Icon::FitPage,
            "Fit page",
            has_doc,
            ctx,
            ToolbarAction::FitPage,
        );

        ui.separator();
        // Toggle buttons
        let ink_fill = if ink_on {
            theme.accent
        } else {
            egui::Color32::TRANSPARENT
        };
        if icons::button(
            ui,
            Icon::Pen,
            theme.bar_text,
            ink_fill,
            TOUCH_TARGET * 0.72,
            has_doc,
        )
        .on_hover_text("Draw / annotate")
        .clicked()
        {
            (ctx.on_action)(ToolbarAction::InkToggle);
        }
        let search_icon = if search_open {
            Icon::Close
        } else {
            Icon::Search
        };
        let tip = if search_open {
            "Close find bar (Esc)"
        } else {
            "Find in document (Ctrl+F)"
        };
        let fill = if search_open {
            theme.accent
        } else {
            egui::Color32::TRANSPARENT
        };
        if icons::button(
            ui,
            search_icon,
            theme.bar_text,
            fill,
            TOUCH_TARGET * 0.72,
            true,
        )
        .on_hover_text(tip)
        .clicked()
        {
            (ctx.on_action)(ToolbarAction::SearchToggle(!search_open));
        }
        if icons::button(
            ui,
            Icon::Theme,
            theme.bar_text,
            egui::Color32::TRANSPARENT,
            TOUCH_TARGET * 0.72,
            true,
        )
        .on_hover_text(format!("Theme: {} — click to change", mode.name()))
        .clicked()
        {
            (ctx.on_action)(ToolbarAction::ThemeNext);
        }
        icon_button_opt(
            ui,
            theme,
            Icon::Print,
            "Print (Ctrl+P)",
            has_doc,
            ctx,
            ToolbarAction::Print,
        );
        icon_button_opt(
            ui,
            theme,
            Icon::Clear,
            "Clear all ink",
            has_doc,
            ctx,
            ToolbarAction::InkClear,
        );

        // Plain label: a right-to-left layout has no "right edge" inside a
        // horizontally scrolling (unbounded-width) area.
        ui.add_space(12.0);
        ui.label(
            RichText::new("PDFium")
                .color(theme.bar_text_muted)
                .size(14.0)
                .strong(),
        );
    });
}

fn page_index_from_input(input: &str, pages: usize) -> Option<usize> {
    let page = input.parse::<usize>().ok()?;
    (page > 0 && page <= pages).then_some(page - 1)
}

fn icon_button(
    ui: &mut egui::Ui,
    theme: &Theme,
    icon: Icon,
    tooltip: &str,
    ctx: &mut ToolbarCtx<'_>,
    action: ToolbarAction,
) -> egui::Response {
    let r = icons::button(
        ui,
        icon,
        theme.bar_text,
        egui::Color32::TRANSPARENT,
        TOUCH_TARGET * 0.72,
        true,
    );
    if r.clicked() {
        (ctx.on_action)(action);
    }
    r.on_hover_text(tooltip)
}

/// Same as [`icon_button`] but greyed out and non-clickable when not `enabled`.
fn icon_button_opt(
    ui: &mut egui::Ui,
    theme: &Theme,
    icon: Icon,
    tooltip: &str,
    enabled: bool,
    ctx: &mut ToolbarCtx<'_>,
    action: ToolbarAction,
) {
    if enabled {
        icon_button(ui, theme, icon, tooltip, ctx, action);
    } else {
        icons::button(
            ui,
            icon,
            theme.bar_text,
            egui::Color32::TRANSPARENT,
            TOUCH_TARGET * 0.72,
            false,
        )
        .on_hover_text(tooltip);
    }
}

#[cfg(test)]
mod tests {
    use super::page_index_from_input;

    #[test]
    fn page_input_accepts_only_existing_pages() {
        assert_eq!(page_index_from_input("1", 10), Some(0));
        assert_eq!(page_index_from_input("10", 10), Some(9));
        assert_eq!(page_index_from_input("0", 10), None);
        assert_eq!(page_index_from_input("11", 10), None);
        assert_eq!(page_index_from_input("", 10), None);
    }
}
