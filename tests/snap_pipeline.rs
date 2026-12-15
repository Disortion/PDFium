//! Integration test: the snap highlighter against a real PDF + engine.
//!
//! Drives the exact sequence the app runs, through the public gesture
//! engine (touch events in, gestures out, applied to the viewer): open the
//! document, select the snap tool, drag across the page while the row
//! fetches land, erase, undo, and save/load round-trip. Any panic in that
//! path reproduces the on-device crash ("The snap highlight crashes the
//! app").

use std::sync::Arc;

use egui::{Event, Pos2, Rect, Vec2};
use pdfium_render::prelude::Pdfium;

use pdfium_viewer::core::document::Document;
use pdfium_viewer::core::library;
use pdfium_viewer::ui::gestures::{Gesture, GestureEngine};
use pdfium_viewer::ui::ink::Tool;
use pdfium_viewer::ui::viewer::Viewer;

fn engine() -> Arc<Pdfium> {
    library::load_bindings().expect("test pdfium library")
}

fn fixture() -> std::path::PathBuf {
    let p = std::path::Path::new("tests/fixtures/arabic.pdf").to_path_buf();
    assert!(
        p.is_file(),
        "fixture missing: run scripts/fetch_assets.py --fixture"
    );
    p
}

fn open_viewer() -> Viewer {
    let engine = engine();
    let doc = Document::open(&engine, &fixture()).expect("open fixture");
    let mut v = Viewer::new(64 << 20);
    v.open(engine, doc, 1);
    v
}

fn canvas() -> Rect {
    // Page is ~595x842pt; the canvas is 800x1000 so the page fits whole.
    Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 1000.0))
}

fn touch(id: u64, phase: egui::TouchPhase, x: f32, y: f32) -> Event {
    Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId(id),
        phase,
        pos: egui::Pos2::new(x, y),
        force: Some(0.5),
    }
}

/// Feed a touch drag through the gesture engine into the viewer, exactly
/// the way `Viewer::ui` wires `on_event`/`on_frame` to `apply_gesture`.
fn drag(v: &mut Viewer, g: &mut GestureEngine, from: (f32, f32), to: (f32, f32)) {
    let c = canvas();
    v.style.select(Tool::SnapHighlighter);
    g.set_drawing(true);
    g.set_draw_allowed(true);

    let mut t = 0.0;
    let apply = |v: &mut Viewer, g: &mut GestureEngine, evs: Vec<Gesture>, c: Rect| {
        for gest in evs {
            // apply_gesture is private; the public path is ui(), but that
            // needs an egui context. Mirror its match here instead.
            match gest {
                Gesture::PenDown { pos, pressure } => v.test_pen_down(pos, pressure, c),
                Gesture::PenMove { pos, pressure } => v.test_pen_move(pos, pressure, c),
                Gesture::PenUp { .. } => v.test_pen_up(),
                other => {
                    let _ = other;
                }
            }
        }
        let _ = g;
    };

    let evs = g.on_event(&touch(1, egui::TouchPhase::Start, from.0, from.1), t);
    apply(v, g, evs, c);
    for i in 1..=10 {
        t += 0.01;
        let f = i as f32 / 10.0;
        let (x, y) = (from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
        let evs = g.on_event(&touch(1, egui::TouchPhase::Move, x, y), t);
        apply(v, g, evs, c);
        let evs = g.on_frame(Some(Pos2::new(x, y)), t);
        apply(v, g, evs, c);
    }
    // Grace window ends -> the held stroke flushes.
    t += 0.2;
    let evs = g.on_frame(Some(Pos2::new(to.0, to.1)), t);
    apply(v, g, evs, c);
    let evs = g.on_event(&touch(1, egui::TouchPhase::End, to.0, to.1), t);
    apply(v, g, evs, c);
    let evs = g.on_frame(Some(Pos2::new(to.0, to.1)), t);
    apply(v, g, evs, c);
}

fn wait_rows(v: &mut Viewer) {
    for _ in 0..200 {
        v.poll_text_rows();
        if v.text_rows_fetched() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn snap_drag_survives_the_real_engine() {
    let mut v = open_viewer();
    let mut g = GestureEngine::new(Default::default());

    // Drag straight through the fixture's first text row (doc y ~112..143),
    // while the fetches race the drag.
    drag(&mut v, &mut g, (200.0, 100.0), (200.0, 160.0));
    wait_rows(&mut v);
    assert!(v.text_rows_fetched(), "row fetch never landed");
    assert!(
        v.text_rows_page_count() >= 1,
        "at least page 0 should have rows"
    );

    // A second drag now runs entirely on cached rows and commits bars.
    let before = v.ink_len();
    drag(&mut v, &mut g, (200.0, 100.0), (200.0, 150.0));
    assert!(v.ink_len() >= before, "second drag should not lose strokes");
    if let Some(s) = v.last_stroke() {
        assert!(!s.rects.is_empty(), "snap stroke must carry text-row rects");
        assert!(s.points.is_empty(), "snap stroke must not be freehand");
    }
}

#[test]
fn eraser_removes_snap_bars_from_the_real_pipeline() {
    let mut v = open_viewer();
    let mut g = GestureEngine::new(Default::default());
    drag(&mut v, &mut g, (200.0, 100.0), (200.0, 150.0));
    wait_rows(&mut v);
    drag(&mut v, &mut g, (200.0, 100.0), (200.0, 150.0));

    let before = v.ink_len();
    assert!(before > 0, "expected committed snap strokes");
    v.style.select(Tool::Eraser);
    let c = canvas();
    v.test_pen_down(Pos2::new(200.0, 127.0), 0.5, c);
    v.test_pen_move(Pos2::new(200.0, 130.0), 0.5, c);
    v.test_pen_up();
    assert!(v.ink_len() < before, "eraser should have taken bars");
}

#[test]
fn snap_strokes_survive_save_load_roundtrip_on_real_file() {
    let mut v = open_viewer();
    let mut g = GestureEngine::new(Default::default());
    drag(&mut v, &mut g, (200.0, 100.0), (200.0, 250.0));
    wait_rows(&mut v);
    drag(&mut v, &mut g, (200.0, 100.0), (200.0, 250.0));
    let ink = v.strokes_clone();
    assert!(!ink.is_empty() && ink.iter().all(|s| !s.rects.is_empty()));

    // Write + read back exactly what the app writes beside the PDF.
    let tmp = std::env::temp_dir().join("pdfium-snap-roundtrip.pdf");
    std::fs::copy(fixture(), &tmp).unwrap();
    pdfium_viewer::storage::save_annotations(&tmp, &ink).unwrap();
    let back = pdfium_viewer::storage::load_annotations(&tmp).unwrap();
    assert_eq!(back.len(), ink.len());
    assert!(back.iter().all(|s| !s.rects.is_empty()));
    let _ = std::fs::remove_file(tmp.with_extension("pdfium.json"));
    let _ = std::fs::remove_file(tmp);
}

#[test]
fn drag_during_open_close_and_tab_switch_never_panics() {
    // The risky sequence on device: begin a drag, then the document is
    // replaced / viewer closed while fetches are still in flight.
    let mut v = open_viewer();
    let mut g = GestureEngine::new(Default::default());
    let c = canvas();
    v.style.select(Tool::SnapHighlighter);
    g.set_drawing(true);
    g.set_draw_allowed(true);
    let t0 = 0.0;
    let evs = g.on_event(&touch(1, egui::TouchPhase::Start, 400.0, 100.0), t0);
    for gest in evs {
        match gest {
            Gesture::PenDown { pos, pressure } => v.test_pen_down(pos, pressure, c),
            Gesture::PenMove { pos, pressure } => v.test_pen_move(pos, pressure, c),
            Gesture::PenUp { .. } => v.test_pen_up(),
            other => {
                let _ = other;
            }
        }
    }
    let evs = g.on_event(&touch(1, egui::TouchPhase::Move, 400.0, 300.0), t0 + 0.05);
    for gest in evs {
        match gest {
            Gesture::PenDown { pos, pressure } => v.test_pen_down(pos, pressure, c),
            Gesture::PenMove { pos, pressure } => v.test_pen_move(pos, pressure, c),
            Gesture::PenUp { .. } => v.test_pen_up(),
            other => {
                let _ = other;
            }
        }
    }
    v.poll_text_rows();
    // Close mid-drag, fetch in flight.
    v.close();
    v.poll_text_rows();
    // Lift the finger that is still down in the engine, so the next drag
    // is not read as a second contact (a pinch).
    let evs = g.on_event(&touch(1, egui::TouchPhase::End, 400.0, 300.0), t0 + 0.1);
    for gest in evs {
        match gest {
            Gesture::PenDown { pos, pressure } => v.test_pen_down(pos, pressure, c),
            Gesture::PenMove { pos, pressure } => v.test_pen_move(pos, pressure, c),
            Gesture::PenUp { .. } => v.test_pen_up(),
            other => {
                let _ = other;
            }
        }
    }
    // Reopen and drag again on the same Viewer instance.
    let engine = engine();
    let doc = Document::open(&engine, &fixture()).unwrap();
    v.open(engine, doc, 1);
    // A throwaway drag kicks off the row fetch for the reopened document;
    // the real drag then runs with the rows cached (as it would live,
    // where the first rows land mid-drag and the next sweep picks them up).
    drag(&mut v, &mut g, (200.0, 100.0), (200.0, 150.0));
    wait_rows(&mut v);
    assert!(v.text_rows_fetched());
    drag(&mut v, &mut g, (200.0, 100.0), (200.0, 150.0));
    assert!(v.ink_len() > 0, "reopened drag should commit bars");
}
