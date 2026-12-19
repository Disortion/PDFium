//! The on-screen keyboard on glass: Arabic ships first, Latin one tap
//! away, plus digits, a wide space key, backspace, and a key that runs
//! the search immediately. The system keyboard never delivers Arabic to
//! a pure-native app, so the find field carries its own keys.

use rust_glass::geometry::{Rect, Vec2};
use rust_glass::paint::Painter;
use rust_glass::prelude::*;

use crate::ui::icons::Icon;
use crate::ui::osk::{OskEvent, OskState};
use crate::ui::theme::{Theme, TOUCH_TARGET};

use super::icons::{paint as icon, pill_button};
use super::theme::gc;

/// Standard Arabic keyboard rows. "لا" is the lam-alef pair, one key.
const AR_ROWS: [&[&str]; 3] = [
    &["ض", "ص", "ث", "ق", "ف", "غ", "ع", "ه", "خ", "ح", "ج", "د"],
    &["ش", "س", "ي", "ب", "ل", "ا", "ت", "ن", "م", "ك", "ط"],
    &["ئ", "ء", "ؤ", "ر", "لا", "ى", "ة", "و", "ز", "ظ", "ذ"],
];

/// Lower-case Latin rows.
const EN_ROWS: [&[&str]; 3] = [
    &["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"],
    &["a", "s", "d", "f", "g", "h", "j", "k", "l"],
    &["z", "x", "c", "v", "b", "n", "m"],
];

const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// Draw the keyboard above the bottom ledges, editing `query` in place.
/// `left` is the x the keyboard must keep clear of (the open find
/// panel). Returns this frame's action and the keyboard's rect.
pub fn show(
    ctx: &mut Context,
    theme: &Theme,
    st: &mut OskState,
    query: &mut String,
    left: f32,
) -> (Option<OskEvent>, Rect) {
    let mut event = None;
    let screen = ctx.screen;
    let gap = if screen.width() < 600.0 { 4.0 } else { 6.0 };
    let avail = (screen.width() - 24.0).max(120.0);
    let key = ((avail - 11.0 * gap) / 12.0).clamp(18.0, TOUCH_TARGET);
    let row_w = 12.0 * key + 11.0 * gap;
    let est_w = row_w + 24.0;
    let x = (left + 8.0)
        .min(screen.max.x - est_w)
        .max(screen.min.x + 8.0);
    // Phones (the panel fills the width): no ledges below, so sit low.
    let bottom_gap = if left > screen.width() * 0.5 {
        12.0
    } else {
        88.0
    };
    // 3 letter rows + digits + the action row + padding.
    let h = 4.0 * key + 4.0 * gap + key.max(40.0) + 2.0 * 12.0;
    let rect = Rect::from_min_size(vec2(x, screen.max.y - bottom_gap - h), vec2(est_w, h));
    let t = ctx.animate(Id::new("osk"), 1.0, Tuning::SMOOTH);
    let slide = (1.0 - t) * 40.0;
    let rect = Rect::from_min_size(vec2(rect.min.x, rect.min.y + slide), vec2(est_w, h));

    Panel::new("glass-osk", rect)
        .order(Order::Window)
        .adaptive()
        .padding(12.0)
        .show(ctx, |ui| {
            ui.spacing = gap;
            let rows: [&[&str]; 3] = if st.arabic { AR_ROWS } else { EN_ROWS };
            // Capture the labels this frame opened with, so tapping the
            // alphabet toggle flips every key on the SAME frame.
            let lang = if st.arabic { "ABC" } else { "عربي" };
            let space_label = if st.arabic { "مسافة" } else { "Space" };
            let go_label = if st.arabic { "ابحث" } else { "Find" };
            for row in rows {
                ui.horizontal(|ui| {
                    ui.spacing = gap;
                    for label in row {
                        if key_button(ui, theme, label, Vec2::splat(key)).clicked() {
                            query.push_str(label);
                            event = Some(OskEvent::Changed);
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.spacing = gap;
                for d in DIGITS {
                    if key_button(ui, theme, d, Vec2::splat(key * 0.85)).clicked() {
                        query.push_str(d);
                        event = Some(OskEvent::Changed);
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.spacing = gap;
                if icon_key(ui, theme, Icon::Close, 40.0, key).clicked() {
                    event = Some(OskEvent::Close);
                }
                if word_key(ui, theme, lang, 88.0, key).clicked() {
                    st.arabic = !st.arabic;
                }
                let space_w = (row_w - (40.0 + 88.0 + 48.0 + 64.0) - 4.0 * gap).max(64.0);
                if word_key(ui, theme, space_label, space_w, key).clicked() {
                    query.push(' ');
                    event = Some(OskEvent::Changed);
                }
                if icon_key(ui, theme, Icon::Backspace, 48.0, key).clicked() {
                    query.pop();
                    event = Some(OskEvent::Changed);
                }
                if word_key_accent(ui, theme, go_label, 64.0, key).clicked() {
                    event = Some(OskEvent::Search);
                }
            });
        });
    (event, rect)
}

/// One painted key with a text label.
fn key_button(ui: &mut Ui, theme: &Theme, label: &str, size: Vec2) -> Response {
    let resp = ui.allocate_response(size, Sense::Click);
    let pt = if label.chars().count() > 2 {
        15.0
    } else {
        20.0
    };
    let text = ui.layout_text(label, &TextStyle::new(pt));
    let mut p = ui.painter();
    paint_key(&mut p, theme, resp.rect, resp.hovered || resp.held, false);
    p.text(
        vec2(
            resp.rect.center().x - text.size.x / 2.0,
            resp.rect.center().y - text.size.y / 2.0,
        ),
        &text,
        gc(theme.bar_text),
    );
    resp
}

/// A wide key with a word on it.
fn word_key(ui: &mut Ui, theme: &Theme, label: &str, w: f32, h: f32) -> Response {
    let resp = ui.allocate_response(vec2(w, h), Sense::Click);
    let text = ui.layout_text(label, &TextStyle::new(15.0));
    let mut p = ui.painter();
    paint_key(&mut p, theme, resp.rect, resp.hovered || resp.held, false);
    p.text(
        vec2(
            resp.rect.center().x - text.size.x / 2.0,
            resp.rect.center().y - text.size.y / 2.0,
        ),
        &text,
        gc(theme.bar_text),
    );
    resp
}

/// The search action key: accent-filled.
fn word_key_accent(ui: &mut Ui, theme: &Theme, label: &str, w: f32, h: f32) -> Response {
    let resp = ui.allocate_response(vec2(w, h), Sense::Click);
    let text = ui.layout_text(label, &TextStyle::new(15.0));
    let mut p = ui.painter();
    paint_key(&mut p, theme, resp.rect, resp.hovered || resp.held, true);
    p.text(
        vec2(
            resp.rect.center().x - text.size.x / 2.0,
            resp.rect.center().y - text.size.y / 2.0,
        ),
        &text,
        gc(theme.on_accent),
    );
    resp
}

/// A key with a painted vector icon on it.
fn icon_key(ui: &mut Ui, theme: &Theme, glyph: Icon, w: f32, h: f32) -> Response {
    let resp = ui.allocate_response(vec2(w, h), Sense::Click);
    let mut p = ui.painter();
    paint_key(&mut p, theme, resp.rect, resp.hovered || resp.held, false);
    icon(
        &mut p,
        glyph,
        resp.rect.center(),
        w.min(h) * 0.28,
        theme.bar_text,
    );
    resp
}

/// The key surface: a quiet tile that tints on hover/press, accent when
/// the key is the search action.
fn paint_key(p: &mut Painter, theme: &Theme, rect: Rect, hot: bool, accent: bool) {
    let bg = if accent {
        theme.accent
    } else if hot {
        theme.hairline
    } else {
        theme.key_bg
    };
    p.fill(rect, Corner::Radius(8.0), gc(bg));
}

/// The pill button look, for callers that want it.
#[allow(dead_code)]
fn _pill(ui: &mut Ui, theme: &Theme, icon: Icon) -> Response {
    pill_button(
        ui,
        theme,
        icon,
        theme.bar_text,
        egui::Color32::TRANSPARENT,
        44.0,
        true,
    )
}
