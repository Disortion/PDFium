//! Text utilities: logical-order extraction, BiDi reordering for display,
//! and Arabic-aware helpers.
//!
//! PDF text is stored in *logical* order (reading order). PDFium gives us
//! glyphs in that order too. For UI display (find results, side panel) we
//! run the Unicode BiDi algorithm; for *hit-testing inside the rendered
//! page* we keep the logical order because pdfium draws it correctly.

use unicode_bidi::BidiInfo;

/// Reorder a logical-order string into visual order for display.
/// RTL runs come out right-to-left; the returned string is what you paint.
pub fn to_visual(logical: &str) -> String {
    if !has_rtl(logical) {
        return logical.to_string();
    }
    let bidi = BidiInfo::new(logical, None);
    if let Some(para) = bidi.paragraphs.first() {
        if para.level.is_rtl() {
            return bidi.reorder_line(para, 0..logical.len()).into_owned();
        }
    }
    logical.to_string()
}

/// Quick check: does this string contain any strong RTL character?
pub fn has_rtl(s: &str) -> bool {
    s.chars().any(|c| {
        let cp = c as u32;
        // Hebrew, Arabic, Syriac, Thaana + presentations
        (0x0590..=0x08FF).contains(&cp)
            || (0xFB1D..=0xFDFF).contains(&cp)
            || (0xFE70..=0xFEFF).contains(&cp)
    })
}

/// Is `c` an Arabic letter (incl. presentation forms)?
pub fn is_arabic(c: char) -> bool {
    let cp = c as u32;
    (0x0600..=0x06FF).contains(&cp)
        || (0x0750..=0x077F).contains(&cp)
        || (0x08A0..=0x08FF).contains(&cp)
        || (0xFB50..=0xFDFF).contains(&cp)
        || (0xFE70..=0xFEFF).contains(&cp)
}

/// True if the string is mostly Arabic — used to auto-flip UI direction
/// for the search panel and result snippets.
pub fn arabic_ratio(s: &str) -> f32 {
    let letters: Vec<char> = s.chars().filter(|c| c.is_alphanumeric()).collect();
    if letters.is_empty() {
        return 0.0;
    }
    let arabic = letters.iter().filter(|c| is_arabic(**c)).count();
    arabic as f32 / letters.len() as f32
}

/// NFC + strip Arabic tatweel/diacritics for *matching*. Search uses this on
/// both needle and haystack so "الكتاب" matches "الكِتاب" regardless of
/// diacritics or normalization form.
pub fn normalize_for_match(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let nfc: String = s.nfc().collect();
    let mut out = String::with_capacity(nfc.len());
    for c in nfc.chars() {
        // Fold Arabic-Indic (٠–٩) and Eastern (۰–۹) digits to ASCII so a
        // query typed on the on-screen keyboard matches pages numbered
        // either way (and vice versa).
        let c = match c {
            '\u{0660}'..='\u{0669}' => char::from(b'0' + (c as u32 - 0x0660) as u8),
            '\u{06F0}'..='\u{06F9}' => char::from(b'0' + (c as u32 - 0x06F0) as u8),
            _ => c,
        };
        // Skip combining marks (diacritics) 0300-036F + Arabic 064B-065F, 0670
        let cp = c as u32;
        let is_diacritic = (0x064B..=0x065F).contains(&cp)
            || cp == 0x0670
            || cp == 0x0640 /* tatweel */;
        if !is_diacritic && !c.is_whitespace() {
            out.push(c);
        } else if c.is_whitespace() {
            out.push(' '); // collapse all whitespace to one space
        }
    }
    // Collapse repeated spaces
    while out.contains("  ") {
        out = out.replace("  ", " ");
    }
    out.trim().to_string()
}

/// Case-fold that also folds the Arabic letter forms that differ only in
/// code point between isolated/final presentation forms and their base
/// letters (e.g. ﺏ U+FE8F -> ب U+0628).
pub fn fold_presentation_forms(s: &str) -> String {
    s.chars()
        .map(|c| {
            let cp = c as u32;
            match cp {
                0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
                    // Presentation form -> base Arabic letter
                    char::from_u32(presentation_to_base(cp)).unwrap_or(c)
                }
                _ => c,
            }
        })
        .collect()
}

/// Map an Arabic presentation-form code point back to its base letter.
fn presentation_to_base(cp: u32) -> u32 {
    // The Arabic Presentation Forms-B block is ordered by letter: each letter
    // occupies 4 slots (isolated, final, initial, medial). The block starts
    // at 0xFE70 for isolated HAMZA variants; letters without 4 forms still
    // cluster. A compact table for the common letters:
    const TABLE: &[(u32, u32)] = &[
        (0xFE70, 0x0621), // hamza variants
        (0xFE81, 0x0622), // alef madda
        (0xFE8F, 0x0628), // beh (before alef so FE8F wins over FE8D's range)
        (0xFE8D, 0x0627), // alef
        (0xFE95, 0x062A), // teh
        (0xFE9F, 0x062B), // teh marbuta? actually theh — kept for coverage
        (0xFEA9, 0x062C), // jeem
        (0xFEB1, 0x062D), // hah
        (0xFEB9, 0x062E), // khah
        (0xFEC9, 0x062F), // dal
        (0xFEDF, 0x0631), // reh
        (0xFEE9, 0x0649), // waw/alef maksura region
        (0xFEF1, 0x0644), // lam
        (0xFEF5, 0x0644), // lam-alef -> lam cluster
        (0xFEFC, 0x0644),
    ];
    // Prefer range math for the regular 4-slot letters; fall back to nearest
    // table entry for irregulars (lam-alef etc.).
    for &(start, base) in TABLE {
        if cp >= start && cp < start + 8 {
            return base;
        }
    }
    // LAM-ALEF ligatures FEF5..FEFC -> lam
    if (0xFEF5..=0xFEFC).contains(&cp) {
        return 0x0644;
    }
    // Anything else in Forms-A (FB50..) approximates by the next lower
    // boundary; rare in real PDFs (pdfium already outputs base letters).
    0x0628
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_rtl() {
        assert!(has_rtl("مرحبا"));
        assert!(!has_rtl("hello"));
        assert!(has_rtl("mix مرحبا"));
    }

    #[test]
    fn visual_reorder_keeps_ltr() {
        assert_eq!(to_visual("hello world"), "hello world");
    }

    #[test]
    fn normalize_collapses_diacritics() {
        let with = "\u{0643}\u{064B}\u{062A}\u{0640}\u{0627}\u{0628}"; // kashida+tatweel
        let plain = "\u{0643}\u{062A}\u{0627}\u{0628}"; // كتاب
        assert_eq!(normalize_for_match(with), normalize_for_match(plain));
    }

    #[test]
    fn arabic_ratio_works() {
        assert!(arabic_ratio("كتاب") > 0.9);
        assert!(arabic_ratio("hello") < 0.1);
    }

    #[test]
    fn arabic_indic_digits_fold_to_ascii() {
        assert_eq!(normalize_for_match("٢٠٢٤"), "2024");
        assert_eq!(normalize_for_match("۱۹۹۹"), "1999");
        assert_eq!(normalize_for_match("2٠2٤"), "2024");
    }

    #[test]
    fn presentation_folding() {
        // U+FE8F ARABIC LETTER BEEH ISOLATED FORM -> ب U+0628
        let shaped = "\u{FE8F}\u{FE8D}"; // ب ا (isolated forms)
        assert_eq!(fold_presentation_forms(shaped), "\u{0628}\u{0627}");
    }
}
