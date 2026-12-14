//! End-to-end Arabic pipeline test against the real PDFium engine:
//! render → extract → BiDi search → hit boxes.
//!
//! Requires the pdfium shared library; `library::load_bindings()` finds it
//! in `.vendor/` (see src/core/library.rs) or via PDFIUM_LIBRARY.

use pdfium_render::prelude::PdfPageIndex;
use pdfium_viewer::core::library;
use pdfium_viewer::search::{extract_page_text, find_in_page, hit_boxes};

fn fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/arabic.pdf")
}

/// The engine is loaded once per process: pdfium-render keeps global
/// bindings, so two tests calling `load_bindings()` at the same time race
/// that global — the loser gets `PdfiumLibraryBindingsAlreadyInitialized`.
/// Sharing one engine sidesteps the race entirely.
fn engine() -> &'static pdfium_render::prelude::Pdfium {
    static ENGINE: std::sync::OnceLock<pdfium_render::prelude::Pdfium> = std::sync::OnceLock::new();
    ENGINE.get_or_init(|| library::load_bindings().expect("pdfium library loaded"))
}

#[test]
fn arabic_extraction_and_search() {
    let engine = engine();
    let doc = engine
        .load_pdf_from_file(&fixture(), None)
        .expect("fixture opens");
    let page = doc.pages().get(0 as PdfPageIndex).expect("page 0");
    let pt = extract_page_text(&page, 0);

    assert!(
        pt.text.contains("PDFium"),
        "latin text extracted; got {:#?}",
        pt.text
    );
    assert!(
        pt.text.contains('\u{0645}') && pt.text.contains('\u{0627}'),
        "arabic codepoints extracted; got {:#?}",
        pt.text
    );

    let needle = "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}"; // مرحبا
    let hits = find_in_page(&pt, needle);
    // The fixture draws مرحبا twice — once shaped (visual order) and once
    // raw. Depending on the reportlab build either line may come back in
    // either order, but the dual-pass matcher must find every occurrence.
    assert!(
        !hits.is_empty(),
        "Arabic matches, got none; text={:?}",
        pt.text
    );
    for hit in &hits {
        assert!(hit.rtl, "match flagged RTL: {hit:?}");
    }
    // Hit spans are char ordinals, so the highlight boxes line up per letter.
    let boxes = hit_boxes(&pt, &hits[0]);
    assert_eq!(boxes.len(), 5, "one box per Arabic letter");
    for &(x0, y0, x1, y1) in &boxes {
        assert!(
            x1 >= x0 && y1 >= y0,
            "box in page space: ({x0},{y0})-({x1},{y1})"
        );
    }
}

#[test]
fn render_produces_non_blank_bitmap() {
    let engine = engine();
    let doc = engine
        .load_pdf_from_file(&fixture(), None)
        .expect("fixture opens");
    let page = doc.pages().get(0 as PdfPageIndex).expect("page 0");
    let bitmap = page
        .render_with_config(
            &pdfium_render::prelude::PdfRenderConfig::new()
                .set_target_width(400)
                .set_target_height(
                    (400.0 * page.height().value / page.width().value.max(1.0)) as i32,
                ),
        )
        .expect("render");
    let rgba = bitmap.as_rgba_bytes();
    assert_eq!(rgba.len(), 400 * bitmap.height() as usize * 4);
    // Not all white: the ink must have landed.
    let dark = rgba
        .chunks_exact(4)
        .filter(|px| px[0] < 200 || px[1] < 200 || px[2] < 200)
        .count();
    assert!(
        dark > 500,
        "page rendered with visible content ({dark} dark px)"
    );
}
