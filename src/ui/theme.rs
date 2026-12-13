//! Edge-derived visual tokens. Light + dark; one switch flips both.
//!
//! Palette tracks Edge's PDF chrome: cool gray chrome bar, white canvas,
//! accent #2563eb (slightly bluer than Edge's #0078d4 for better contrast on
//! projector/IWB panels, which crush dark blues).

use egui::{Color32, CornerRadius};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
}

impl Mode {
    pub fn toggle(self) -> Self {
        match self {
            Mode::Light => Mode::Dark,
            Mode::Dark => Mode::Light,
        }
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
}

impl Theme {
    pub fn new(mode: Mode) -> Self {
        match mode {
            Mode::Light => Self {
                mode,
                bar_bg: Color32::from_rgb(245, 246, 248),
                canvas_bg: Color32::from_rgb(223, 226, 230),
                paper: Color32::WHITE,
                page_shadow: Color32::from_black_alpha(28),
                bar_text: Color32::from_rgb(28, 32, 38),
                bar_text_muted: Color32::from_rgb(108, 116, 126),
                accent: Color32::from_rgb(37, 99, 235),
                accent_hover: Color32::from_rgb(29, 78, 216),
                find_highlight: Color32::from_rgba_premultiplied(255, 220, 0, 110),
                ink: Color32::from_rgb(210, 32, 32),
                hairline: Color32::from_rgb(221, 224, 228),
                panel_bg: Color32::from_rgb(251, 251, 252),
            },
            Mode::Dark => Self {
                mode,
                bar_bg: Color32::from_rgb(43, 45, 48),
                canvas_bg: Color32::from_rgb(28, 30, 33),
                paper: Color32::from_rgb(250, 250, 250), // pages stay light like Edge dark mode
                page_shadow: Color32::from_black_alpha(90),
                bar_text: Color32::from_rgb(238, 240, 242),
                bar_text_muted: Color32::from_rgb(154, 160, 166),
                accent: Color32::from_rgb(96, 165, 250),
                accent_hover: Color32::from_rgb(147, 197, 253),
                find_highlight: Color32::from_rgba_premultiplied(255, 220, 0, 130),
                ink: Color32::from_rgb(255, 96, 96),
                hairline: Color32::from_rgb(60, 62, 66),
                panel_bg: Color32::from_rgb(36, 38, 41),
            },
        }
    }

    pub fn button_rounding() -> CornerRadius {
        CornerRadius::same(6)
    }

    pub fn panel_rounding() -> CornerRadius {
        CornerRadius::same(10)
    }
}

/// Toolbar height in logical px — tall enough for finger taps (≥44 px is the
/// Microsoft touch guidance minimum; StarBoard pens report a ~2 mm tip which
/// maps to about the same target size).
pub const BAR_HEIGHT: f32 = 52.0;
/// Minimum hit target for any interactive control.
pub const TOUCH_TARGET: f32 = 44.0;
/// Sidebar width.
pub const SIDEBAR_WIDTH: f32 = 264.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_works() {
        assert_eq!(Mode::Light.toggle(), Mode::Dark);
        assert_eq!(Mode::Dark.toggle(), Mode::Light);
    }

    #[test]
    fn themes_are_distinct() {
        let l = Theme::new(Mode::Light);
        let d = Theme::new(Mode::Dark);
        assert_ne!(l.bar_bg, d.bar_bg);
        assert_ne!(l.accent, d.accent);
    }
}
