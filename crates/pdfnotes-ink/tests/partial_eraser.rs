//! Behavioural tests for the partial-stroke eraser mode (splits strokes).

use pdfnotes_core::PageSize;
use pdfnotes_ink::{
    ERASER_RADIUS_PT, EraserMode, InkCanvas, InkPoint, Stroke, StrokeId, StrokeStyle, Tool,
};

fn p(x: f32, y: f32) -> InkPoint {
    InkPoint::new(x, y)
}

fn page() -> PageSize {
    PageSize::new(400.0, 600.0).unwrap()
}

/// A horizontal straight stroke from x = 50 to x = 350 at y = 100.
fn straight_stroke(canvas: &mut InkCanvas) {
    canvas.set_tool(Tool::Pen);
    canvas.set_stabilizer_strength(0.0);
    canvas.pointer_down(p(50.0, 100.0), page());
    for step in 1..=30 {
        canvas.pointer_move(p(50.0 + step as f32 * 10.0, 100.0), page());
    }
    canvas.pointer_up();
}

fn x_bounds(stroke: &Stroke) -> (f32, f32) {
    let min = stroke
        .points
        .iter()
        .map(|point| point.x)
        .fold(f32::INFINITY, f32::min);
    let max = stroke
        .points
        .iter()
        .map(|point| point.x)
        .fold(f32::NEG_INFINITY, f32::max);
    (min, max)
}

#[test]
fn default_eraser_mode_is_partial() {
    // Excalidraw's eraser erases only the touched part by default.
    let canvas = InkCanvas::new(0);
    assert_eq!(canvas.eraser_mode(), EraserMode::Partial);
}

#[test]
fn partial_eraser_splits_a_stroke_into_two_pieces() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_eraser_mode(EraserMode::Partial);
    straight_stroke(&mut canvas);
    assert_eq!(canvas.strokes().len(), 1);
    let original_id = canvas.strokes()[0].id;

    canvas.set_tool(Tool::Eraser);
    canvas.pointer_down(p(200.0, 100.0), page());
    canvas.pointer_up();

    assert_eq!(canvas.strokes().len(), 2, "the stroke must be split in two");
    let (left_min, left_max) = x_bounds(&canvas.strokes()[0]);
    let (right_min, right_max) = x_bounds(&canvas.strokes()[1]);
    assert!(left_min <= 52.0, "left piece keeps the start: {left_min}");
    assert!(
        left_max <= 200.0 - ERASER_RADIUS_PT + 1.0,
        "left piece must stop before the eraser: {left_max}"
    );
    assert!(
        right_min >= 200.0 + ERASER_RADIUS_PT - 1.0,
        "right piece must start after the eraser: {right_min}"
    );
    assert!(right_max >= 348.0, "right piece keeps the end: {right_max}");
    // The left piece keeps the original id, the right one gets a fresh id.
    assert_eq!(canvas.strokes()[0].id, original_id);
    assert_ne!(canvas.strokes()[1].id, original_id);
    // The pieces did not move vertically.
    for stroke in canvas.strokes() {
        assert!(
            stroke
                .points
                .iter()
                .all(|point| (point.y - 100.0).abs() < 2.0)
        );
    }
}

#[test]
fn partial_eraser_is_one_undo_step() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_eraser_mode(EraserMode::Partial);
    straight_stroke(&mut canvas);
    let original = canvas.strokes()[0].clone();

    canvas.set_tool(Tool::Eraser);
    canvas.pointer_down(p(200.0, 100.0), page());
    canvas.pointer_move(p(210.0, 100.0), page());
    canvas.pointer_up();
    assert!(canvas.strokes().len() != 1 || canvas.strokes()[0].points != original.points);

    assert!(canvas.undo());
    assert_eq!(canvas.strokes().len(), 1);
    assert_eq!(canvas.strokes()[0], original);
}

#[test]
fn partial_eraser_removes_a_short_stroke_completely_when_fully_hit() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_eraser_mode(EraserMode::Partial);
    canvas.set_stabilizer_strength(0.0);
    canvas.pointer_down(p(100.0, 100.0), page());
    canvas.pointer_move(p(104.0, 100.0), page());
    canvas.pointer_up();

    canvas.set_tool(Tool::Eraser);
    canvas.pointer_down(p(102.0, 100.0), page());
    canvas.pointer_up();
    assert!(canvas.strokes().is_empty());
}

#[test]
fn partial_eraser_leaves_untouched_strokes_alone() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_eraser_mode(EraserMode::Partial);
    straight_stroke(&mut canvas);
    canvas.set_stabilizer_strength(0.0);
    canvas.set_tool(Tool::Pen);
    canvas.pointer_down(p(50.0, 300.0), page());
    canvas.pointer_move(p(350.0, 300.0), page());
    canvas.pointer_up();

    canvas.set_tool(Tool::Eraser);
    canvas.pointer_down(p(200.0, 100.0), page());
    canvas.pointer_up();

    assert_eq!(canvas.strokes().len(), 3, "one split + one untouched");
    let untouched = canvas
        .strokes()
        .iter()
        .find(|stroke| (stroke.points[0].y - 300.0).abs() < 1.0)
        .expect("untouched stroke");
    assert_eq!(x_bounds(untouched), (50.0, 350.0));
}

#[test]
fn partial_eraser_on_a_single_gap_midpoint_keeps_pressures_aligned() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_eraser_mode(EraserMode::Partial);
    straight_stroke(&mut canvas);
    canvas.set_tool(Tool::Eraser);
    canvas.pointer_down(p(200.0, 100.0), page());
    canvas.pointer_up();

    for stroke in canvas.strokes() {
        assert_eq!(
            stroke.pressures.len(),
            stroke.points.len(),
            "pressures must stay aligned with points"
        );
        assert!(stroke.points.len() >= 2);
    }
}

#[test]
fn object_eraser_mode_still_removes_whole_strokes() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_eraser_mode(EraserMode::Object);
    straight_stroke(&mut canvas);
    canvas.set_tool(Tool::Eraser);
    canvas.pointer_down(p(200.0, 100.0), page());
    canvas.pointer_up();
    assert!(canvas.strokes().is_empty());
}

#[test]
fn eraser_mode_round_trips_and_does_not_change_strokes() {
    let mut canvas = InkCanvas::new(0);
    straight_stroke(&mut canvas);
    let before = canvas.strokes().to_vec();
    let revision = canvas.revision();
    canvas.set_eraser_mode(EraserMode::Partial);
    assert_eq!(canvas.eraser_mode(), EraserMode::Partial);
    assert_eq!(canvas.strokes(), before.as_slice());
    assert_eq!(canvas.revision(), revision);
    let _ = StrokeId::new(1);
    let _ = StrokeStyle::PEN;
}
