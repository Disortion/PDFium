//! Visual tokens and selectable colour palettes.
//!
//! Light ("Paper") is the default: warm near-white chrome, one brick-red
//! marker accent, near-black ink text — deliberately not the default blue
//! every generated app ships. The dark mode ("Graphite") is the same palette
//! turned over: warm charcoal, the marker red lifted to coral. Tokens (all
//! hex, per mode):
//!
//! | token        | Paper (light) | Graphite (dark) |
//! |--------------|---------------|-----------------|
//! | bar          | #FAF9F7       | #262320       |
//! | canvas       | #EBE9E4       | #1C1A17       |
//! | text         | #21201C       | #F0EBE3       |
//! | accent       | #C13A2B brick | #E8654F coral |
//!
//! The accent is picked to read on projectors and IWB panels, which crush
//! dark blues and wash out thin greys — a red marker on paper carries.

use egui::{Color32, CornerRadius};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Light,
    Dark,
    Sepia,
    Midnight,
}

impl Mode {
    pub fn next(self) -> Self {
        match self {
            Mode::Light => Mode::Dark,
            Mode::Dark => Mode::Sepia,
            Mode::Sepia => Mode::Midnight,
            Mode::Midnight => Mode::Light,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Light => "Light",
            Mode::Dark => "Dark",
            Mode::Sepia => "Sepia",
            Mode::Midnight => "Midnight",
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, Mode::Dark | Mode::Midnight)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub mode: Mode,
    /// Chrome (toolbar) background.
    pub bar_bg: Color32,
    /// Main canvas behind pages.
    pub canvas_bg: Color32,
    /// Page surface (paper).
    pub paper: Color32,
    /// Page edge shadow.
    pub page_shadow: Color32,
    /// Text on chrome.
    pub bar_text: Color32,
    /// Muted text on chrome.
    pub bar_text_muted: Color32,
    /// Accent (buttons, highlights, selection).
    pub accent: Color32,
    /// Accent hover.
    pub accent_hover: Color32,
    /// Find highlight on paper.
    pub find_highlight: Color32,
    /// Active ink stroke (pen).
    pub ink: Color32,
    /// Hairline separators.
    pub hairline: Color32,
    /// Sidebar background.
    pub panel_bg: Color32,
    /// The page dial's surface (raised above the ledge).
    pub dial_bg: Color32,
    /// Keypad key surface.
    pub key_bg: Color32,
    /// Errors and invalid input.
    pub danger: Color32,
    /// Text drawn on top of `accent`.
    pub on_accent: Color32,
}

impl Theme {
    pub fn new(mode: Mode) -> Self {
        match mode {
            Mode::Light => Self {
                mode,
                // Warm neutral chrome with a single brick-red marker accent:
                // an editorial light theme, not a cold blue-grey default.
                bar_bg: Color32::from_rgb(250, 249, 247),
                canvas_bg: Color32::from_rgb(235, 233, 228),
                paper: Color32::WHITE,
                page_shadow: Color32::from_black_alpha(30),
                bar_text: Color32::from_rgb(33, 32, 28),
                bar_text_muted: Color32::from_rgb(138, 131, 120),
                accent: Color32::from_rgb(193, 58, 43),
                accent_hover: Color32::from_rgb(167, 47, 34),
                find_highlight: Color32::from_rgba_premultiplied(255, 220, 0, 110),
                ink: Color32::from_rgb(210, 32, 32),
                hairline: Color32::from_rgb(227, 223, 215),
                panel_bg: Color32::from_rgb(246, 244, 239),
                dial_bg: Color32::from_rgb(242, 239, 233),
                key_bg: Color32::from_rgb(239, 236, 229),
                danger: Color32::from_rgb(179, 38, 30),
                on_accent: Color32::WHITE,
            },
            Mode::Dark => Self {
                mode,
                // "Graphite": the Paper palette turned over. Warm charcoal
                // instead of a cold blue-green, surfaces that get lighter
                // as they rise (canvas < panel < bar < keys), and the same
                // marker red as the light theme, lifted to coral so it keeps
                // its punch on a dark ground.
                bar_bg: Color32::from_rgb(38, 35, 32),
                canvas_bg: Color32::from_rgb(28, 26, 23),
                paper: Color32::from_rgb(250, 249, 246), // pages stay light, like paper on a desk
                page_shadow: Color32::from_black_alpha(110),
                bar_text: Color32::from_rgb(240, 235, 227),
                bar_text_muted: Color32::from_rgb(163, 155, 142),
                accent: Color32::from_rgb(232, 101, 79),
                accent_hover: Color32::from_rgb(242, 128, 107),
                find_highlight: Color32::from_rgba_premultiplied(255, 220, 0, 130),
                ink: Color32::from_rgb(255, 107, 92),
                hairline: Color32::from_rgb(58, 54, 49),
                panel_bg: Color32::from_rgb(33, 31, 27),
                // Recessed, like the light theme's tracks and fields.
                dial_bg: Color32::from_rgb(21, 19, 17),
                key_bg: Color32::from_rgb(46, 43, 39),
                danger: Color32::from_rgb(255, 140, 124),
                on_accent: Color32::from_rgb(26, 14, 11),
            },
            Mode::Sepia => Self {
                mode,
                bar_bg: Color32::from_rgb(239, 230, 211),
                canvas_bg: Color32::from_rgb(220, 207, 183),
                paper: Color32::from_rgb(250, 241, 220),
                page_shadow: Color32::from_black_alpha(36),
                bar_text: Color32::from_rgb(57, 48, 37),
                bar_text_muted: Color32::from_rgb(117, 101, 80),
                accent: Color32::from_rgb(139, 94, 60),
                accent_hover: Color32::from_rgb(112, 73, 46),
                find_highlight: Color32::from_rgba_premultiplied(255, 202, 70, 120),
                ink: Color32::from_rgb(142, 50, 37),
                hairline: Color32::from_rgb(207, 190, 163),
                panel_bg: Color32::from_rgb(246, 238, 221),
                dial_bg: Color32::from_rgb(252, 246, 232),
                key_bg: Color32::from_rgb(229, 217, 193),
                danger: Color32::from_rgb(160, 50, 36),
                on_accent: Color32::from_rgb(253, 248, 236),
            },
            Mode::Midnight => Self {
                mode,
                bar_bg: Color32::from_rgb(24, 31, 45),
                canvas_bg: Color32::from_rgb(13, 19, 30),
                paper: Color32::from_rgb(250, 250, 250),
                page_shadow: Color32::from_black_alpha(110),
                bar_text: Color32::from_rgb(231, 237, 247),
                bar_text_muted: Color32::from_rgb(151, 165, 187),
                accent: Color32::from_rgb(129, 140, 248),
                accent_hover: Color32::from_rgb(165, 180, 252),
                find_highlight: Color32::from_rgba_premultiplied(255, 220, 0, 130),
                ink: Color32::from_rgb(255, 121, 121),
                hairline: Color32::from_rgb(55, 66, 87),
                panel_bg: Color32::from_rgb(30, 39, 56),
                dial_bg: Color32::from_rgb(40, 52, 76),
                key_bg: Color32::from_rgb(36, 47, 68),
                danger: Color32::from_rgb(255, 130, 130),
                on_accent: Color32::from_rgb(13, 19, 30),
            },
        }
    }

    /// Push this palette into egui's global style: colours, type scale and
    /// spacing. Call once at start-up and whenever the mode changes.
    pub fn apply(&self, ctx: &egui::Context) {
        let t = *self;
        ctx.all_styles_mut(move |style| {
            let v = &mut style.visuals;
            v.dark_mode = t.mode.is_dark();
            v.panel_fill = t.canvas_bg;
            v.window_fill = t.panel_bg;
            v.window_stroke = egui::Stroke::new(1.0, t.hairline);
            v.window_corner_radius = Theme::panel_rounding();
            v.extreme_bg_color = t.dial_bg;
            v.faint_bg_color = t.key_bg;
            v.override_text_color = Some(t.bar_text);
            v.selection.bg_fill = t.accent.gamma_multiply(0.35);
            v.selection.stroke = egui::Stroke::new(1.0, t.accent);
            v.widgets.noninteractive.bg_fill = t.panel_bg;
            v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, t.hairline);
            v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, t.bar_text);
            v.widgets.inactive.weak_bg_fill = t.key_bg;
            v.widgets.inactive.bg_fill = t.key_bg;
            v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, t.bar_text);
            v.widgets.hovered.weak_bg_fill = t.bar_text.gamma_multiply(0.12);
            v.widgets.hovered.bg_fill = t.bar_text.gamma_multiply(0.12);
            v.widgets.hovered.fg_stroke = egui::Stroke::new(1.5, t.bar_text);
            v.widgets.active.weak_bg_fill = t.accent.gamma_multiply(0.35);
            v.widgets.active.bg_fill = t.accent.gamma_multiply(0.35);
            v.widgets.active.fg_stroke = egui::Stroke::new(1.5, t.bar_text);
            for w in [
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
            ] {
                w.corner_radius = Theme::button_rounding();
            }

            // Type scale: one family, sized for a board read from a few
            // metres away. The dial uses its own semibold face (see font.rs).
            let prop = egui::FontFamily::Proportional;
            style.text_styles.insert(
                egui::TextStyle::Heading,
                egui::FontId::new(24.0, prop.clone()),
            );
            style
                .text_styles
                .insert(egui::TextStyle::Body, egui::FontId::new(16.0, prop.clone()));
            style.text_styles.insert(
                egui::TextStyle::Button,
                egui::FontId::new(16.0, prop.clone()),
            );
            style
                .text_styles
                .insert(egui::TextStyle::Small, egui::FontId::new(13.0, prop));
            style.spacing.item_spacing = egui::vec2(8.0, 8.0);
            style.spacing.button_padding = egui::vec2(14.0, 8.0);
            style.spacing.interact_size.y = TOUCH_TARGET;
        });
    }

    pub fn button_rounding() -> CornerRadius {
        CornerRadius::same(6)
    }

    pub fn panel_rounding() -> CornerRadius {
        CornerRadius::same(12)
    }

    /// Shadow under the floating ledges and their popups (page keypad,
    /// on-screen keyboard): a soft drop that reads on every palette.
    pub fn panel_shadow() -> egui::epaint::Shadow {
        egui::epaint::Shadow {
            offset: [0, 4],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha(50),
        }
    }
}

/// Toolbar height in logical px — tall enough for finger taps (≥44 px is the
/// Microsoft touch guidance minimum; StarBoard pens report a ~2 mm tip which
/// maps to about the same target size).
pub const BAR_HEIGHT: f32 = 52.0;
/// Height of the slim top strip (title, find, whiteboard, settings).
pub const TOP_STRIP_HEIGHT: f32 = 48.0;
/// Height of the document-tab strip. It only appears once a second PDF is
/// open — with one document the chrome stays exactly as it was.
pub const TAB_BAR_HEIGHT: f32 = 40.0;
/// Size of the page dial on the right ledge: compact — current number in
/// semibold, count in muted grey, no arrows around it (the keypad and
/// PgUp/PgDn cover both directions).
pub const DIAL_SIZE: egui::Vec2 = egui::vec2(112.0, 44.0);
/// Minimum hit target for any interactive control.
pub const TOUCH_TARGET: f32 = 44.0;
/// Hit-target size of the ledge buttons (finger / pen friendly).
pub const LEDGE_BUTTON: f32 = 48.0;
/// Sidebar width.
pub const SIDEBAR_WIDTH: f32 = 264.0;

/// Perceptual luminance of a colour (0-1), for glyph-on-fill and
/// ink-on-board contrast flips. ITU-R BT.601 weights — good enough for
/// a threshold test.
pub fn luminance(c: Color32) -> f32 {
    let r = c.r() as f32 / 255.0;
    let g = c.g() as f32 / 255.0;
    let b = c.b() as f32 / 255.0;
    0.299 * r + 0.587 * g + 0.114 * b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_works() {
        assert_eq!(Mode::Light.next(), Mode::Dark);
        assert_eq!(Mode::Dark.next(), Mode::Sepia);
        assert_eq!(Mode::Sepia.next(), Mode::Midnight);
        assert_eq!(Mode::Midnight.next(), Mode::Light);
    }

    #[test]
    fn themes_are_distinct() {
        let l = Theme::new(Mode::Light);
        let d = Theme::new(Mode::Dark);
        assert_ne!(l.bar_bg, d.bar_bg);
        assert_ne!(l.accent, d.accent);
        assert_ne!(Theme::new(Mode::Sepia).canvas_bg, l.canvas_bg);
        assert!(!Mode::default().is_dark());
    }

    /// WCAG relative luminance contrast ratio of two colours.
    fn contrast(a: Color32, b: Color32) -> f32 {
        fn lin(c: u8) -> f32 {
            let c = f32::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        fn lum(c: Color32) -> f32 {
            0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
        }
        let (hi, lo) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn dark_text_and_accent_are_readable() {
        let d = Theme::new(Mode::Dark);
        for ground in [d.bar_bg, d.canvas_bg, d.panel_bg] {
            assert!(contrast(d.bar_text, ground) >= 7.0);
            assert!(contrast(d.bar_text_muted, ground) >= 4.5);
            assert!(contrast(d.accent, ground) >= 4.5);
        }
        assert!(contrast(d.on_accent, d.accent) >= 4.5);
        // Surfaces rise: canvas < panel < bar < keys.
        assert!(luminance(d.canvas_bg) < luminance(d.panel_bg));
        assert!(luminance(d.panel_bg) < luminance(d.bar_bg));
        assert!(luminance(d.bar_bg) < luminance(d.key_bg));
    }

    #[test]
    fn luminance_flips_the_way_glyphs_expect() {
        // Dark ink -> white glyph; light ink -> black glyph (the pen
        // button and the board hint both lean on this).
        assert!(luminance(Color32::BLACK) < 0.55);
        assert!(luminance(Color32::WHITE) > 0.55);
        assert!(luminance(Color32::from_rgb(250, 204, 21)) > 0.55); // yellow
        assert!(luminance(Color32::from_rgb(37, 99, 235)) < 0.55); // blue
    }
}
