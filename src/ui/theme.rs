//! Edge-derived visual tokens and selectable color palettes.
//!
//! Palette tracks Edge's PDF chrome: cool gray chrome bar, white canvas,
//! accent #2563eb (slightly bluer than Edge's #0078d4 for better contrast on
//! projector/IWB panels, which crush dark blues).

use egui::{Color32, CornerRadius};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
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

impl Default for Mode {
    fn default() -> Self {
        Self::Dark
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
        assert!(Mode::default().is_dark());
    }
}
