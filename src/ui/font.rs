//! Font setup: default egui fonts for Latin, plus Noto Sans Arabic so
//! *UI strings* (snippets, tooltips, About) with Arabic render with proper
//! joined forms. Page content itself is rasterized by pdfium, which does
//! its own font handling, so this only affects chrome text.
//!
//! egui's built-in shaper already applies Arabic joining when the font has
//! the glyph variants (Noto Sans Arabic does); this module just makes the
//! face available and first in the fallback chain after the default.

use std::sync::Arc;

pub const ARABIC_REGULAR: &[u8] = include_bytes!("../../assets/fonts/NotoSansArabic-Regular.ttf");
pub const ARABIC_BOLD: &[u8] = include_bytes!("../../assets/fonts/NotoSansArabic-Bold.ttf");

/// Install the Arabic faces into the given egui font definitions.
/// Call once at startup before the first frame.
pub fn install(fonts: &mut egui::FontDefinitions) {
    for (name, bytes) in [
        ("Noto Sans Arabic", ARABIC_REGULAR),
        ("Noto Sans Arabic Bold", ARABIC_BOLD),
    ] {
        fonts.font_data.insert(
            name.to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(bytes)),
        );
    }
    // Prepend to every family so Arabic glyph fallback resolves immediately.
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        if let Some(list) = fonts.families.get_mut(&family) {
            // Bold variant right after the regular one keeps weight matching
            // simple: egui picks the last face containing the glyph, so put
            // Bold first for Proportional to bias toward it? No — regular
            // first; egui bolding is synthetic and acceptable.
            list.insert(1, "Noto Sans Arabic".to_owned());
            list.push("Noto Sans Arabic Bold".to_owned());
        }
    }
}

/// Face size probe used by tests — real assertion happens through egui, so
/// here we just sanity check the TTF parses with ttf-parser.
pub fn faces_parse() -> bool {
    for bytes in [ARABIC_REGULAR, ARABIC_BOLD] {
        if ttf_parser::Face::parse(bytes, 0).is_err() {
            return false;
        }
    }
    true
}

/// Shared font bytes for the ink-canvas HUD when we draw text via
/// epaint outside egui's layout (kept for future use).
#[allow(dead_code)]
pub fn arabic_regular_arc() -> Arc<&'static [u8]> {
    Arc::new(ARABIC_REGULAR)
}

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_fonts_parse() {
        assert!(super::faces_parse());
    }

    #[test]
    fn faces_are_ttf_magic() {
        assert_eq!(&super::ARABIC_REGULAR[..4], b"\x00\x01\x00\x00");
        assert_eq!(&super::ARABIC_BOLD[..4], b"\x00\x01\x00\x00");
    }
}
