//! Page text extraction + bidirectional (Arabic/RTL-aware) search.
//!
//! Search runs per page on a worker thread. The matcher works on
//! *normalized* text (diacritics/tatweel stripped, presentation forms
//! folded, case-folded) so typing ب in the find bar matches ﺏ no matter
//! which form the font baked in, and matches with or without harakat.
//!
//! Text + per-character boxes come from MuPDF's structured-text device
//! (`fz_new_stext_page_from_page`), run with the default options: ligatures
//! are split into their components and synthetic spaces are inserted at
//! glyph gaps — both helpful for substring search. MuPDF hands out char
//! quads in page space with a top-left origin (y descending); this module
//! flips them to the viewer's bottom-left, y-up convention on the way in.

use mupdf::text_page::{TextBlockType, TextPageFlags};

use crate::text::{fold_presentation_forms, has_rtl, is_arabic, normalize_for_match};

/// One hit: page index + the char-index span in that page's text, plus a
/// display snippet in logical order (egui applies BiDi when painting).
#[derive(Debug, Clone)]
pub struct SearchHit {
    pub page: usize,
    /// Char range within the page's logical-order text.
    pub start_char: usize,
    pub end_char: usize,
    /// Snippet for the results list, logical order (egui applies BiDi).
    pub snippet: String,
    /// True when the match itself reads RTL (draws the highlight right-to-left).
    pub rtl: bool,
}

/// Extract the logical-order text + per-char boxes for one page.
/// Boxes are in PDF points, y-up, origin bottom-left of the page.
pub struct PageText {
    pub page: usize,
    pub text: String,
    /// char index -> (x0, y0, x1, y1) in PDF points.
    pub char_boxes: Vec<(f32, f32, f32, f32)>,
}

pub fn extract_page_text(page: &mupdf::Page, page_index: usize) -> PageText {
    // Page height in points (bounds are post-rotation); needed to flip
    // MuPDF's y-down quads into the viewer's y-up space. Any engine error
    // degrades to an empty page: search and snapping just skip it.
    let page_height = match page.bounds() {
        Ok(b) => b.height().max(0.0),
        Err(_) => {
            return PageText {
                page: page_index,
                text: String::new(),
                char_boxes: Vec::new(),
            }
        }
    };
    let text_page = match page.to_text_page(TextPageFlags::empty()) {
        Ok(t) => t,
        Err(_) => {
            return PageText {
                page: page_index,
                text: String::new(),
                char_boxes: Vec::new(),
            }
        }
    };

    let mut text = String::new();
    let mut char_boxes = Vec::new();
    for block in text_page.blocks() {
        if block.r#type() != TextBlockType::Text {
            continue; // image / vector blocks carry no characters
        }
        for line in block.lines() {
            for ch in line.chars() {
                let c = ch.char().unwrap_or('\u{FFFD}');
                text.push(c);
                char_boxes.push(quad_to_y_up(ch.quad(), page_height));
            }
        }
    }
    PageText {
        page: page_index,
        text,
        char_boxes,
    }
}

/// A character's quad (MuPDF page space: top-left origin, y-down) to the
/// viewer's (x0, bottom, x1, top) tuple in points, y-up.
fn quad_to_y_up(q: mupdf::Quad, page_height: f32) -> (f32, f32, f32, f32) {
    let xs = [q.ul.x, q.ur.x, q.ll.x, q.lr.x];
    let ys = [q.ul.y, q.ur.y, q.ll.y, q.lr.y];
    let x0 = xs.iter().copied().fold(f32::INFINITY, f32::min);
    let x1 = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let y_top_dev = ys.iter().copied().fold(f32::INFINITY, f32::min);
    let y_bottom_dev = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    (
        x0,
        page_height - y_bottom_dev, // bottom edge, y-up
        x1,
        page_height - y_top_dev, // top edge, y-up
    )
}

/// Case/fold/normalize both sides, then substring-search. Returns char spans
/// *in the original text* by walking both strings in lockstep.
///
/// Everything runs on `Vec<char>` (never byte offsets): Arabic letters and
/// presentation forms are multi-byte in UTF-8, so mixing byte indexes with
/// char ordinals would slice mid-char and panic.
///
/// Many PDF writers shape Arabic *before* writing the content stream, so the
/// glyphs are laid out left-to-right and the engine extracts RTL words in
/// reverse (visual) order. Other writers emit logical order. Since we cannot
/// know which one a given file uses, for a purely-RTL query we search for the
/// needle in BOTH forms: whole-string reversal is the exact visual form of a
/// pure-RTL query (letters and word order both flip).
pub fn find_in_page(page_text: &PageText, needle: &str) -> Vec<SearchHit> {
    let needle_chars: Vec<char> = normalize_for_match(&fold_presentation_forms(needle))
        .to_lowercase()
        .chars()
        .collect();
    if needle_chars.is_empty() || page_text.text.is_empty() {
        return Vec::new();
    }

    // Build the normalized haystack as a char vector. `src_idx[i]` is the
    // char ordinal (into the ORIGINAL text) that normalized char `i` came
    // from. Chars dropped by normalization (diacritics, tatweel) leave no
    // entry; chars that expand push the same source ordinal again.
    let folded: String = fold_presentation_forms(&page_text.text); // 1:1 per char
    let orig_chars: Vec<char> = page_text.text.chars().collect();
    let mut norm: Vec<char> = Vec::with_capacity(orig_chars.len());
    let mut src_idx: Vec<usize> = Vec::with_capacity(orig_chars.len());
    for (i, c) in folded.chars().enumerate() {
        for k in normalize_for_match(&c.to_string()).to_lowercase().chars() {
            norm.push(k);
            src_idx.push(i);
        }
    }

    // Pass 1: the needle as typed (logical-order files).
    let mut hits = match_span(
        &norm,
        &src_idx,
        &orig_chars,
        &needle_chars,
        page_text.page,
        false,
    );

    // Pass 2 (visual-order files): only when the query is purely RTL — every
    // char is an Arabic letter or a space — and is not already a palindrome.
    // A region that already matched directly wins: writing order is
    // consistent within a file, so an overlapping reversed hit is just the
    // same letters read the other way (e.g. باب contains both با and اب).
    let reversed: Vec<char> = needle_chars.iter().rev().copied().collect();
    if reversed != needle_chars && needle_chars.iter().all(|&c| is_arabic(c) || c == ' ') {
        let extra = match_span(
            &norm,
            &src_idx,
            &orig_chars,
            &reversed,
            page_text.page,
            true,
        );
        let non_overlapping: Vec<SearchHit> = extra
            .into_iter()
            .filter(|h| {
                !hits
                    .iter()
                    .any(|g| h.start_char < g.end_char && g.start_char < h.end_char)
            })
            .collect();
        hits.extend(non_overlapping);
    }

    // Document order, and drop exact duplicates if both passes landed on the
    // same span (possible when a page mixes writing orders).
    hits.sort_by_key(|h| (h.page, h.start_char));
    hits.dedup_by_key(|h| (h.page, h.start_char, h.end_char));
    hits
}

/// Slide `needle` over the normalized haystack char-by-char, non-overlapping.
/// When `reversed`, the needle came from pass 2: the raw matched text is in
/// visual order, so un-reverse it for the logical-order snippet.
fn match_span(
    norm: &[char],
    src_idx: &[usize],
    orig_chars: &[char],
    needle: &[char],
    page: usize,
    reversed: bool,
) -> Vec<SearchHit> {
    let n = needle.len();
    let mut hits = Vec::new();
    let mut from = 0usize;
    while from + n <= norm.len() {
        if norm[from..from + n] == needle[..] {
            let first_src = src_idx[from];
            let last_src = src_idx[from + n - 1];
            let raw: String = orig_chars[first_src..=last_src].iter().collect();
            // Visual-order files stored the word reversed; flip it back to
            // logical order so the snippet reads naturally.
            let logical: String = if reversed {
                raw.chars().rev().collect()
            } else {
                raw
            };
            let visible = logical.trim();
            // egui runs the Unicode BiDi algorithm when painting, so hand it
            // *logical* order — pre-reversing here would double-flip.
            let snippet = visible.to_string();
            hits.push(SearchHit {
                page,
                // Char span within the page's logical-order text; hit_boxes
                // indexes char_boxes with these ordinals.
                start_char: first_src,
                end_char: last_src + 1,
                snippet: truncate(snippet, 80),
                rtl: has_rtl(visible),
            });
            from += n;
        } else {
            from += 1;
        }
    }
    hits
}

fn truncate(s: String, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s;
    }
    let prefix: String = s.chars().take(max_chars).collect();
    format!("{prefix}…")
}

/// Search a whole document on this thread (used by tests and the sidebar's
/// "search all" worker). The document handle is opened by the caller on
/// this same thread — MuPDF contexts are thread-local.
pub fn find_all(doc: &mupdf::Document, needle: &str) -> Vec<SearchHit> {
    let mut out = Vec::new();
    if needle.trim().is_empty() {
        return out;
    }
    let count = match doc.page_count() {
        Ok(n) if n > 0 => n,
        _ => return out,
    };
    for i in 0..count {
        let Ok(page) = doc.load_page(i) else {
            continue;
        };
        let pt = extract_page_text(&page, i as usize);
        out.extend(find_in_page(&pt, needle));
    }
    out
}

/// Convenience for the UI: highlight rectangles (PDF points, y-up) for a hit.
pub fn hit_boxes(page_text: &PageText, hit: &SearchHit) -> Vec<(f32, f32, f32, f32)> {
    let end = hit.end_char.min(page_text.char_boxes.len());
    page_text.char_boxes[hit.start_char.min(end)..end].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(text: &str, boxes: &[(f32, f32, f32, f32)]) -> PageText {
        PageText {
            page: 0,
            text: text.to_string(),
            char_boxes: boxes.to_vec(),
        }
    }

    #[test]
    fn plain_ascii_match() {
        let p = pt("The quick brown fox", &[]);
        let hits = find_in_page(&p, "quick");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("quick"));
        assert!(!hits[0].rtl);
    }

    #[test]
    fn arabic_match_ignores_diacritics() {
        // "كِتاب" with kasra vs plain "كتاب"
        let p = pt("هذا كِتابٌ جديد", &[]);
        let hits = find_in_page(&p, "كتاب");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].rtl);
    }

    #[test]
    fn arabic_match_with_tatweel() {
        let p = pt("كـــتاب كبير", &[]); // tatweel inside
        let hits = find_in_page(&p, "كتاب");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn presentation_form_match() {
        // If a font baked isolated forms into the text layer...
        let p = pt("\u{FE8F}\u{FE8D}\u{FE92}", &[]); // ب ا ﺒ presentation forms
        let hits = find_in_page(&p, "با");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn visual_order_arabic_match() {
        // Many writers shape Arabic before writing, so the engine extracts
        // the word in *visual* order: مرحبا stored as ابحرم (reversed). The
        // find bar must still hit it, report it RTL, and box all five
        // letters.
        let p = pt("ابحرم\r\nButterPDF", &[]);
        let hits = find_in_page(&p, "مرحبا");
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(hits[0].rtl);
        assert_eq!(hits[0].end_char - hits[0].start_char, 5);
    }

    #[test]
    fn no_reverse_for_latin_queries() {
        // Latin needles must never run the reversed pass: "ab" must not
        // match text that only contains "ba".
        let p = pt("ba", &[]);
        assert!(find_in_page(&p, "ab").is_empty());
    }

    #[test]
    fn no_match_on_empty_needle() {
        let p = pt("anything", &[]);
        assert!(find_in_page(&p, "").is_empty());
        assert!(find_in_page(&p, "   ").is_empty());
    }

    #[test]
    fn multi_hit_same_page() {
        let p = pt("ab ab ab", &[]);
        let hits = find_in_page(&p, "ab");
        assert_eq!(hits.len(), 3);
    }

    #[test]
    fn arabic_indic_digit_queries_match_both_ways() {
        // Page text numbered with Arabic-Indic digits, ASCII query typed.
        let p = pt("سنة ٢٠٢٤ م", &[]);
        assert_eq!(find_in_page(&p, "2024").len(), 1);
        // ASCII page text, Arabic-Indic query from the on-screen digits.
        let p2 = pt("report 2024 final", &[]);
        assert_eq!(find_in_page(&p2, "٢٠٢٤").len(), 1);
    }
}
