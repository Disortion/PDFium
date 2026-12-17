//! Left panel: the find field and its results — nothing else.
//!
//! Quiet and paper-like: one input, then the matches as plain snippets
//! (ellipsised by hand, since the painter has no truncation); the selected
//! row gets a soft accent wash and a small accent bar.

use egui::{pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense};

use crate::search::SearchHit;
use crate::ui::icons::{self, Icon};
use crate::ui::theme::Theme;

#[derive(Default)]
pub struct SidebarState {
    pub query: String,
    /// The find field has been focused at least once since the panel opened.
    pub was_focused: bool,
    pub last_query: String,
    pub hits: Vec<SearchHit>,
    pub searching: bool,
    pub selected: Option<usize>,
}

/// Events the sidebar produces.
pub enum SidebarEvent {
    QueryChanged(String),
    HitSelected(usize),
    /// The close button at the top of the find panel was tapped.
    Close,
}

/// Draw the sidebar inside the given panel body.
pub fn show(ui: &mut egui::Ui, theme: &Theme, st: &mut SidebarState) -> Option<SidebarEvent> {
    let mut event = None;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // -- The find field: input, clear, keyboard, close --
            let hint = if st.query.is_empty() {
                if crate::text::has_rtl(&st.last_query) {
                    "ابحث…"
                } else {
                    "Search…"
                }
            } else {
                ""
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                // Room for the close button, and for "clear" once there is
                // something to clear.
                let clear = !st.query.is_empty();
                let reserve = if clear { 96.0 } else { 46.0 };
                let field_w = (ui.available_width() - reserve).max(80.0);
                let mut edit = egui::TextEdit::singleline(&mut st.query)
                    .hint_text(hint)
                    .font(FontId::proportional(15.0));
                // Focus the field the frame after the panel opens, so
                // typing (Arabic included) starts without a click.
                if !st.was_focused {
                    let id = ui.auto_id_with("find-field");
                    edit = edit.id(id);
                    if !ui.memory(|m| m.has_focus(id)) {
                        ui.memory_mut(|m| m.request_focus(id));
                    }
                    st.was_focused = true;
                }
                let resp = ui.add_sized([field_w, 44.0], edit);
                if resp.changed() {
                    event = Some(SidebarEvent::QueryChanged(st.query.clone()));
                }
                if clear {
                    let cleared = icons::button(
                        ui,
                        Icon::Close,
                        theme.bar_text_muted,
                        Color32::TRANSPARENT,
                        44.0,
                        true,
                    )
                    .on_hover_text("Clear")
                    .clicked();
                    if cleared {
                        st.query.clear();
                        event = Some(SidebarEvent::QueryChanged(String::new()));
                    }
                }
                if icons::button(
                    ui,
                    Icon::Close,
                    theme.bar_text_muted,
                    Color32::TRANSPARENT,
                    36.0,
                    true,
                )
                .on_hover_text("Close find")
                .clicked()
                {
                    event = Some(SidebarEvent::Close);
                }
            });

            // -- Results --
            if !st.hits.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("{} results", st.hits.len()))
                        .size(12.0)
                        .color(theme.bar_text_muted),
                );
                ui.add_space(4.0);
                for (i, hit) in st.hits.iter().enumerate() {
                    if result_row(ui, theme, Some(i) == st.selected, hit) {
                        st.selected = Some(i);
                        event = Some(SidebarEvent::HitSelected(i));
                    }
                }
            } else if st.searching {
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Searching…")
                        .size(13.0)
                        .color(theme.bar_text_muted),
                );
            } else if !st.last_query.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("No matches for “{}”", st.last_query))
                        .size(13.0)
                        .color(theme.bar_text_muted),
                );
            }
        });

    event
}

impl SidebarState {
    pub fn selected_index(&self) -> Option<usize> {
        self.selected
    }
}

/// One search result: page column, snippet, soft wash when selected.
fn result_row(ui: &mut egui::Ui, theme: &Theme, selected: bool, hit: &SearchHit) -> bool {
    let h = 52.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        if selected {
            p.rect_filled(rect, 10.0, theme.accent.gamma_multiply(0.10));
            // small accent bar on the left edge, clear of the rounded corners
            let bar = Rect::from_min_max(
                pos2(rect.left(), rect.top() + 10.0),
                pos2(rect.left() + 3.0, rect.bottom() - 10.0),
            );
            p.rect_filled(bar, 1.0, theme.accent);
        } else if resp.hovered() {
            p.rect_filled(rect, 10.0, theme.key_bg);
        }
        let snippet_font = FontId::proportional(13.0);
        let max_w = (rect.width() - 28.0).max(20.0);
        let snippet = fit_text(&p, &hit.snippet, &snippet_font, theme.bar_text, max_w);
        p.text(
            rect.left_top() + vec2(14.0, rect.height() * 0.5),
            Align2::LEFT_CENTER,
            snippet,
            snippet_font,
            theme.bar_text,
        );
    }
    resp.clicked()
}

/// Trim `text` with a trailing ellipsis so it paints inside `max_w`.
fn fit_text(p: &egui::Painter, text: &str, font: &FontId, color: Color32, max_w: f32) -> String {
    let mut s = text.to_owned();
    loop {
        let candidate = if s.len() < text.len() {
            format!("{s}…")
        } else {
            s.clone()
        };
        let g = p.layout_no_wrap(candidate.clone(), font.clone(), color);
        if g.size().x <= max_w {
            return candidate;
        }
        if s.is_empty() {
            return String::new();
        }
        s.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_defaults() {
        let st = SidebarState::default();
        assert!(st.hits.is_empty());
        assert!(!st.searching);
    }
}
