//! Document tabs, Edge-style: one tab per open PDF — the classic strip,
//! re-drawn as a glass bar. The strip appears as soon as a second PDF is
//! open; each tab carries the file icon, a truncated name and a close
//! chip, plus a `+` to open another. The active tab rides a sliding
//! thumb.

use std::rc::Rc;

use rust_glass::geometry::Rect;
use rust_glass::prelude::*;
use rust_glass::text::TextLayout;

use crate::ui::icons::Icon;
use crate::ui::tabs::{TabAction, TabInfo};
use crate::ui::theme::{Theme, TAB_BAR_HEIGHT};

use super::icons::paint as icon;
use super::theme::gc;
use super::theme::rect_between;

/// Draw the tab strip into `rect`. Returns the user's click, if any.
pub fn show(
    ctx: &mut Context,
    rect: Rect,
    theme: &Theme,
    tabs: &[TabInfo],
    active: usize,
) -> Option<TabAction> {
    let mut action = None;
    let pad = 6.0;
    let plus_w = 44.0;
    let n = tabs.len().max(1) as f32;
    let avail = (rect.width() - pad * 2.0 - plus_w).max(72.0);
    let tab_w = (avail / n).clamp(72.0, 240.0);
    Panel::new("glass-tab-strip", rect)
        .order(Order::Bar)
        .padding(0.0)
        .show(ctx, |ui| {
            let mut p = ui.painter();
            p.fill(
                rect_between(vec2(rect.min.x, rect.max.y - 1.0), rect.max),
                0.0,
                gc(theme.hairline),
            );
            let gap = 2.0;
            let mut first: Option<Rect> = None;
            let mut last: Option<Rect> = None;
            let mut x = rect.min.x + pad;
            for (i, tab) in tabs.iter().enumerate() {
                let chip = Rect::from_min_size(
                    vec2(x, rect.min.y + 5.0),
                    vec2(tab_w, TAB_BAR_HEIGHT - 10.0),
                );
                if let Some(a) = tab_chip(ui, theme, tab, i, i == active, chip) {
                    action = Some(a);
                }
                first = first.or(Some(chip));
                last = Some(chip);
                x += tab_w + gap;
            }
            if let (Some(f), Some(l)) = (first, last) {
                let step = tab_w + gap;
                let t = ui
                    .ctx
                    .animate(Id::new("doc-tabs-glide"), active as f32, Tuning::SMOOTH);
                let track = rect_between(f.min, l.max).shrink(4.0);
                let thumb =
                    Rect::from_min_size(vec2(f.min.x + t * step, f.min.y), vec2(tab_w, f.height()))
                        .shrink(3.0);
                ui.painter().fill(track, 8.0, gc(theme.dial_bg));
                ui.painter().fill(thumb, 10.0, gc(theme.bar_bg));
                ui.painter().stroke(thumb, 10.0, 1.0, gc(theme.hairline));
            }
            // The + chip, pinned after the row.
            let plus = Rect::from_min_size(
                vec2(rect.min.x + pad + avail, rect.min.y + 5.0),
                vec2(40.0, TAB_BAR_HEIGHT - 10.0),
            );
            if new_tab_button(ui, theme, plus) {
                action = Some(TabAction::NewTab);
            }
        });
    action
}

/// One tab: icon, name, dirty dot, close chip.
fn tab_chip(
    ui: &mut Ui,
    theme: &Theme,
    tab: &TabInfo,
    index: usize,
    is_active: bool,
    rect: Rect,
) -> Option<TabAction> {
    let resp = ui.interact(Id::new(("doc-tab", index)), rect, Sense::Click);
    let close_rect = Rect::from_center_size(
        vec2(rect.max.x - 17.0, rect.center().y),
        vec2(28.0, rect.height()),
    );
    let close = ui.interact(Id::new(("doc-tab-close", index)), close_rect, Sense::Click);
    let mut p = ui.painter();
    if !is_active && (resp.hovered || close.hovered) {
        p.fill(
            rect.shrink(3.0),
            rect.height() / 2.0,
            gc(theme.bar_text.gamma_multiply(0.06)),
        );
    }
    let icon_col = if is_active {
        theme.bar_text
    } else {
        theme.bar_text_muted
    }
    .gamma_multiply(if tab.loading { 0.5 } else { 1.0 });
    icon(
        &mut p,
        Icon::File,
        vec2(rect.min.x + 18.0, rect.center().y),
        8.5,
        icon_col,
    );
    drop(p);
    let label = if tab.loading {
        format!("{}\u{2026}", tab.label)
    } else {
        tab.label.clone()
    };
    let style = TextStyle::new(13.5).weight(if is_active {
        Weight::Semibold
    } else {
        Weight::Regular
    });
    let text_x0 = rect.min.x + 36.0;
    let max_w = (close_rect.min.x - text_x0 - if tab.dirty { 14.0 } else { 6.0 }).max(16.0);
    let shown = ellipsize(ui, &label, &style, max_w);
    let col = if is_active {
        theme.bar_text
    } else {
        theme.bar_text_muted
    };
    let mut p = ui.painter();
    p.text(
        vec2(text_x0, rect.center().y - shown.size.y / 2.0),
        &shown,
        gc(col),
    );
    if tab.dirty {
        super::theme::circle(
            &mut p,
            vec2(close_rect.min.x - 7.0, rect.center().y),
            2.5,
            gc(theme.accent),
        );
    }
    let x_col = if close.hovered || close.held {
        theme.bar_text
    } else {
        theme.bar_text_muted
    };
    icon(&mut p, Icon::Close, close_rect.center(), 6.5, x_col);
    if close.clicked() {
        Some(TabAction::Close(index))
    } else if resp.clicked() {
        Some(TabAction::Activate(index))
    } else {
        None
    }
}

/// The `+` chip: open another PDF in its own tab.
fn new_tab_button(ui: &mut Ui, theme: &Theme, rect: Rect) -> bool {
    let resp = ui.interact(Id::new("doc-tab-plus"), rect, Sense::Click);
    let mut p = ui.painter();
    let hot = resp.hovered || resp.held;
    if hot {
        p.fill(
            rect,
            Corner::Radius(8.0),
            gc(theme.bar_text.gamma_multiply(0.08)),
        );
    }
    icon(
        &mut p,
        Icon::Plus,
        rect.center(),
        9.0,
        if hot {
            theme.bar_text
        } else {
            theme.bar_text_muted
        },
    );
    resp.clicked()
}

/// Trim `text` with a trailing ellipsis so it paints inside `max_w`.
fn ellipsize(ui: &mut Ui, text: &str, style: &TextStyle, max_w: f32) -> Rc<TextLayout> {
    let mut s = text.to_owned();
    loop {
        let candidate = if s.chars().count() < text.chars().count() {
            format!("{s}\u{2026}")
        } else {
            s.clone()
        };
        let layout = ui.layout_text(&candidate, style);
        if layout.size.x <= max_w || s.is_empty() {
            return layout;
        }
        s.pop();
    }
}
