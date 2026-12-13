//! Top chrome: Edge-style toolbar — page box, prev/next, zoom, fit,
//! rotate, search toggle, dark mode, print, open.

use egui::{RichText, Vec2};

use crate::ui::theme::{Theme, BAR_HEIGHT, TOUCH_TARGET};

/// Everything the toolbar can ask the app to do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ToolbarAction {
    Open,
    Print,
    SearchToggle(bool),
    ThemeToggle,
    PageEnter(usize),
    PrevPage,
    NextPage,
    ZoomIn,
    ZoomOut,
    FitWidth,
    FitPage,
    InkClear,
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
    _page: usize,
    pages: usize,
    zoom: f32,
    search_open: bool,
    dark: bool,
    has_doc: bool,
    mut ctx: ToolbarCtx<'_>,
) {
    ui.set_min_height(BAR_HEIGHT);
    ui.horizontal_centered(|ui| {
        ui.add_space(4.0);

        icon_button(ui, "📂", "Open (Ctrl+O)", &mut ctx, ToolbarAction::Open);
        ui.separator();
        icon_button_opt(
            ui,
            "◀",
            "Previous page (PgUp)",
            has_doc,
            &mut ctx,
            ToolbarAction::PrevPage,
        );
        icon_button_opt(
            ui,
            "▶",
            "Next page (PgDn)",
            has_doc,
            &mut ctx,
            ToolbarAction::NextPage,
        );

        // Page box: "12 / 240"
        ui.add_space(6.0);
        let input_w = 52.0;
        if st.focus_page_box {
            st.focus_page_box = false;
            ui.memory_mut(|m| m.request_focus(egui::Id::unique("page-box")));
        }
        let field = egui::TextEdit::singleline(&mut st.page_input)
            .id(egui::Id::unique("page-box"))
            .desired_width(input_w)
            .hint_text("1")
            .font(egui::FontId::proportional(14.0));
        let resp = ui.add(field);
        let _ = resp;
        ui.label(
            RichText::new(format!("/ {pages}"))
                .color(theme.bar_text_muted)
                .size(14.0),
        );
        // Commit on Enter (while the box is focused).
        let commit = ui.input(|i| i.key_pressed(egui::Key::Enter)) && resp.has_focus();
        if resp.changed() {
            st.page_input.retain(|c| c.is_ascii_digit());
        }
        if commit && resp.has_focus() {
            if let Ok(n) = st.page_input.parse::<usize>() {
                if n >= 1 {
                    (ctx.on_action)(ToolbarAction::PageEnter(n - 1));
                }
            }
            st.page_input.clear();
            ui.memory_mut(|m| m.surrender_focus(egui::Id::unique("page-box")));
        }

        ui.separator();
        icon_button_opt(
            ui,
            "＋",
            "Zoom in (Ctrl+Plus)",
            has_doc,
            &mut ctx,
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
            "－",
            "Zoom out (Ctrl+Minus)",
            has_doc,
            &mut ctx,
            ToolbarAction::ZoomOut,
        );
        icon_button_opt(
            ui,
            "⤢",
            "Fit width",
            has_doc,
            &mut ctx,
            ToolbarAction::FitWidth,
        );
        icon_button_opt(
            ui,
            "⤡",
            "Fit page",
            has_doc,
            &mut ctx,
            ToolbarAction::FitPage,
        );

        ui.separator();
        // Toggle buttons
        let search_label = if search_open { "✕" } else { "🔍" };
        let tip = if search_open {
            "Close find bar (Esc)"
        } else {
            "Find in document (Ctrl+F)"
        };
        if ui
            .add(
                egui::Button::new(RichText::new(search_label).size(16.0))
                    .fill(if search_open {
                        theme.accent
                    } else {
                        egui::Color32::TRANSPARENT
                    })
                    .min_size(Vec2::new(TOUCH_TARGET * 0.72, TOUCH_TARGET * 0.72)),
            )
            .on_hover_text(tip)
            .clicked()
        {
            (ctx.on_action)(ToolbarAction::SearchToggle(!search_open));
        }
        if ui
            .add(
                egui::Button::new(RichText::new("◐").size(16.0))
                    .min_size(Vec2::new(TOUCH_TARGET * 0.72, TOUCH_TARGET * 0.72)),
            )
            .on_hover_text("Light / dark theme")
            .clicked()
        {
            (ctx.on_action)(ToolbarAction::ThemeToggle);
        }
        let _ = dark;
        icon_button_opt(
            ui,
            "🖨",
            "Print (Ctrl+P)",
            has_doc,
            &mut ctx,
            ToolbarAction::Print,
        );
        icon_button_opt(
            ui,
            "🧹",
            "Clear all ink",
            has_doc,
            &mut ctx,
            ToolbarAction::InkClear,
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new("PDFium")
                    .color(theme.bar_text_muted)
                    .size(14.0)
                    .strong(),
            );
        });
    });
}

fn icon_button(
    ui: &mut egui::Ui,
    glyph: &str,
    tooltip: &str,
    ctx: &mut ToolbarCtx<'_>,
    action: ToolbarAction,
) -> egui::Response {
    let r = ui.add(
        egui::Button::new(egui::RichText::new(glyph).size(16.0))
            .min_size(Vec2::new(TOUCH_TARGET * 0.72, TOUCH_TARGET * 0.72)),
    );
    if r.clicked() {
        (ctx.on_action)(action);
    }
    r.on_hover_text(tooltip)
}

/// Same as [`icon_button`] but greyed out and non-clickable when `enabled`.
fn icon_button_opt(
    ui: &mut egui::Ui,
    glyph: &str,
    tooltip: &str,
    enabled: bool,
    ctx: &mut ToolbarCtx<'_>,
    action: ToolbarAction,
) {
    if enabled {
        icon_button(ui, glyph, tooltip, ctx, action);
    } else {
        ui.add_enabled(
            false,
            egui::Button::new(egui::RichText::new(glyph).size(16.0))
                .min_size(Vec2::new(TOUCH_TARGET * 0.72, TOUCH_TARGET * 0.72)),
        )
        .on_disabled_hover_text(tooltip);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn toolbar_compiles() {
        // Rendering tests need a full egui context; covered by the snapshot
        // test in tests/ (golden). This just pins the module.
    }
}
