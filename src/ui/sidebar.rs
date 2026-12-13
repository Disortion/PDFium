//! Left panel: page thumbnails + search results (Edge's "hub" strip).

use egui::{Pos2, Vec2};

use crate::search::SearchHit;
use crate::ui::theme::Theme;

#[derive(Default)]
pub struct SidebarState {
    pub query: String,
    pub last_query: String,
    pub hits: Vec<SearchHit>,
    pub searching: bool,
    pub selected: Option<usize>,
}

/// Events the sidebar produces.
pub enum SidebarEvent {
    QueryChanged(String),
    HitSelected(usize),
    PageSelected(usize),
}

/// Draw the sidebar inside the given panel body.
pub fn show(
    ui: &mut egui::Ui,
    theme: &Theme,
    st: &mut SidebarState,
    current_page: usize,
    page_count: usize,
    doc_meta: Option<&crate::core::document::DocMeta>,
) -> Option<SidebarEvent> {
    let mut event = None;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // -- Document card --
            if let Some(meta) = doc_meta {
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(theme.panel_bg)
                    .stroke(egui::Stroke::new(1.0, theme.hairline))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.strong(
                            egui::RichText::new("Document")
                                .color(theme.bar_text)
                                .size(13.0),
                        );
                        ui.add_space(4.0);
                        label_row(ui, theme, "Title", meta.title.as_deref().unwrap_or("—"));
                        label_row(ui, theme, "Author", meta.author.as_deref().unwrap_or("—"));
                        label_row(ui, theme, "Pages", &page_count.to_string());
                    });
            }

            ui.add_space(8.0);

            // -- Search box --
            let search_label = if st.query.is_empty() {
                if crate::text::has_rtl(&st.last_query) {
                    "ابحث…"
                } else {
                    "Search…"
                }
            } else {
                ""
            };
            let resp = ui.add(
                egui::TextEdit::singleline(&mut st.query)
                    .hint_text(search_label)
                    .font(egui::FontId::proportional(14.0))
                    .desired_width(f32::INFINITY),
            );
            if resp.changed() {
                event = Some(SidebarEvent::QueryChanged(st.query.clone()));
            }
            let _ = search_label;

            // -- Results --
            if !st.hits.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!("{} results", st.hits.len()))
                        .color(theme.bar_text_muted)
                        .size(12.0),
                );
                ui.add_space(4.0);
                for (i, hit) in st.hits.iter().enumerate() {
                    let selected = Some(i) == st.selected;
                    let fill = if selected {
                        theme.accent
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    let text_color = if selected {
                        egui::Color32::WHITE
                    } else {
                        theme.bar_text
                    };
                    let r = ui.add(
                        egui::Button::new(
                            egui::RichText::new(format!("p{} · {}", hit.page + 1, hit.snippet))
                                .color(text_color)
                                .size(13.0),
                        )
                        .fill(fill)
                        .min_size(Vec2::new(ui.available_width(), 44.0)),
                    );
                    if r.clicked() {
                        st.selected = Some(i);
                        event = Some(SidebarEvent::HitSelected(i));
                    }
                }
            } else if !st.last_query.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("No matches")
                        .color(theme.bar_text_muted)
                        .size(13.0),
                );
            }

            ui.add_space(10.0);

            // -- Page thumbnails strip (numbers as placeholders; tiles feed
            //    real thumbnails later) --
            ui.label(
                egui::RichText::new("Pages")
                    .color(theme.bar_text)
                    .size(13.0)
                    .strong(),
            );
            ui.add_space(4.0);
            for p in 0..page_count {
                let active = p == current_page;
                let label = format!("{}", p + 1);
                let fill = if active {
                    theme.accent
                } else {
                    egui::Color32::from_gray(200)
                };
                let txt = if active {
                    egui::Color32::WHITE
                } else {
                    theme.bar_text
                };
                let r = ui.add(
                    egui::Button::new(egui::RichText::new(label).size(14.0).color(txt))
                        .fill(fill)
                        .min_size(Vec2::new(44.0, 44.0)),
                );
                if r.clicked() {
                    event = Some(SidebarEvent::PageSelected(p));
                }
            }
        });

    let _ = Pos2::ZERO;
    event
}

impl SidebarState {
    pub fn selected_index(&self) -> Option<usize> {
        self.selected
    }
}

fn label_row(ui: &mut egui::Ui, theme: &Theme, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!("{key}:"))
                .color(theme.bar_text_muted)
                .size(12.0),
        );
        ui.label(egui::RichText::new(value).color(theme.bar_text).size(12.0));
    });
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
