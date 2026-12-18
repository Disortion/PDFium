//! End-to-end Arabic pipeline test against the real MuPDF engine:
//! render → extract → BiDi search → hit boxes.
//!
//! The engine is compiled into the test binary (mupdf crate); nothing is
//! loaded at runtime, so this needs no setup beyond the fixture PDF.

use butterpdf::search::{extract_page_text, find_in_page, hit_boxes};

fn fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/arabic.pdf")
}

#[test]
fn arabic_extraction_and_search() {
    let doc = butterpdf::core::document::engine_open(&fixture()).expect("fixture opens");
    let page = doc.load_page(0).expect("page 0");
    let pt = extract_page_text(&page, 0);

    assert!(
        pt.text.contains("ButterPDF"),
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
    let doc = butterpdf::core::document::engine_open(&fixture()).expect("fixture opens");
    let page = doc.load_page(0).expect("page 0");
    let bounds = page.bounds().expect("bounds");

    // Render page 0 at 400 px wide, mirroring core::render::render_tile:
    // a white-cleared RGB pixmap + a draw device + a scale matrix.
    let scale = 400.0 / bounds.width().max(1.0);
    let height = (bounds.height() * scale).ceil().max(1.0) as i32;
    let cs = mupdf::Colorspace::device_rgb();
    let mut pix = mupdf::Pixmap::new_with_w_h(&cs, 400, height, false).expect("pixmap");
    pix.clear_with(0xff).expect("white background");
    let ctm = mupdf::Matrix::new_scale(scale, scale);
    let dev = mupdf::Device::from_pixmap(&pix).expect("device");
    page.run(&dev, &ctm).expect("render");
    drop(dev); // closes the device, flushing every queued draw

    let samples = pix.samples();
    assert_eq!(samples.len(), 400 * height as usize * 3);
    // Not all white: the ink must have landed.
    #[allow(clippy::chunks_exact_to_as_chunks)]
    let dark = samples
        .chunks_exact(3)
        .filter(|px| px[0] < 200 || px[1] < 200 || px[2] < 200)
        .count();
    assert!(
        dark > 500,
        "page rendered with visible content ({dark} dark px)"
    );
}
