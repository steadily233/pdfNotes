//! Behavioural tests for real stylus/pointer pressure input.

use pdfnotes_core::PageSize;
use pdfnotes_ink::{InkCanvas, InkPoint, StrokeSize, Tool};

fn p(x: f32, y: f32) -> InkPoint {
    InkPoint::new(x, y)
}

fn page() -> PageSize {
    PageSize::new(400.0, 600.0).unwrap()
}

#[test]
fn real_pressures_are_stored_in_the_committed_stroke() {
    let mut canvas = InkCanvas::new(0);
    canvas.pointer_down_with_pressure(p(10.0, 10.0), Some(0.2), page());
    canvas.pointer_move_with_pressure(p(60.0, 10.0), Some(0.9), page());
    canvas.pointer_move_with_pressure(p(120.0, 20.0), Some(0.4), page());
    canvas.pointer_up();

    let stroke = &canvas.strokes()[0];
    assert_eq!(
        stroke.pressures.len(),
        stroke.points.len(),
        "one pressure per point (after smoothing)"
    );
    assert!(
        stroke
            .pressures
            .iter()
            .all(|value| (0.0..=1.0).contains(value)),
        "pressures stay normalised: {:?}",
        stroke.pressures
    );
    // The stroke starts thinner than it ends in the middle (where the
    // pressure peaked).
    let first = stroke.pressures[0];
    let middle = stroke.pressures[stroke.pressures.len() / 2];
    assert!(
        middle > first,
        "pressure peak should be in the middle: {first} vs {middle}"
    );
}

#[test]
fn pressure_is_clamped_and_nan_is_ignored() {
    let mut canvas = InkCanvas::new(0);
    canvas.pointer_down_with_pressure(p(10.0, 10.0), Some(5.0), page());
    canvas.pointer_move_with_pressure(p(40.0, 10.0), Some(-3.0), page());
    canvas.pointer_move_with_pressure(p(80.0, 10.0), None, page());
    canvas.pointer_move_with_pressure(p(120.0, 10.0), Some(0.7), page());
    canvas.pointer_up();

    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.pressures.len(), stroke.points.len());
    assert!(stroke.pressures.iter().all(|value| value.is_finite()));
    assert!(
        stroke
            .pressures
            .iter()
            .all(|value| (0.0..=1.0).contains(value))
    );
}

#[test]
fn without_pressure_input_the_stroke_simulates_pressure_at_render_time() {
    let mut canvas = InkCanvas::new(0);
    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move(p(60.0, 10.0), page());
    canvas.pointer_move(p(120.0, 20.0), page());
    canvas.pointer_up();

    let stroke = &canvas.strokes()[0];
    // No stored pressures: the Excalidraw-style pressure simulation happens in
    // `stroke_outline` from the drawing speed.
    assert!(stroke.pressures.is_empty());
    let outline = pdfnotes_ink::stroke_outline(stroke);
    assert!(
        !outline.triangles.is_empty(),
        "simulated pressure still renders"
    );
}

#[test]
fn mixed_input_keeps_real_pressure_when_the_first_sample_carries_one() {
    let mut canvas = InkCanvas::new(0);
    canvas.pointer_down_with_pressure(p(10.0, 10.0), Some(0.3), page());
    canvas.pointer_move(p(60.0, 10.0), page());
    canvas.pointer_move(p(120.0, 10.0), page());
    canvas.pointer_up();

    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.pressures.len(), stroke.points.len());
    assert!(
        stroke.pressures[0] < 0.5,
        "real pressure is kept: {:?}",
        stroke.pressures
    );
}

#[test]
fn real_pressure_is_discarded_when_the_first_sample_has_none() {
    // A gesture whose first sample carries no pressure cannot align a full
    // per-point pressure list, so it falls back to speed simulation.
    let mut canvas = InkCanvas::new(0);
    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move_with_pressure(p(60.0, 10.0), Some(0.3), page());
    canvas.pointer_move(p(120.0, 10.0), page());
    canvas.pointer_up();

    let stroke = &canvas.strokes()[0];
    assert!(stroke.pressures.is_empty());
}

#[test]
fn highlighter_tool_also_accepts_pressure_input() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Highlighter);
    canvas.set_size(StrokeSize::Large);
    canvas.pointer_down_with_pressure(p(10.0, 10.0), Some(0.8), page());
    canvas.pointer_move_with_pressure(p(80.0, 10.0), Some(0.8), page());
    canvas.pointer_up();

    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.pressures.len(), stroke.points.len());
    assert!(
        stroke
            .pressures
            .iter()
            .all(|value| (0.0..=1.0).contains(value))
    );
}

#[test]
fn cancelling_a_pressure_gesture_leaves_no_stroke() {
    let mut canvas = InkCanvas::new(0);
    canvas.pointer_down_with_pressure(p(10.0, 10.0), Some(0.5), page());
    canvas.pointer_move_with_pressure(p(50.0, 10.0), Some(0.5), page());
    canvas.cancel();
    assert!(canvas.strokes().is_empty());
}

#[test]
fn pressure_changes_the_rendered_outline_width() {
    use pdfnotes_ink::{Stroke, StrokeId, StrokeStyle, stroke_outline};

    let thin = Stroke {
        id: StrokeId::new(1),
        page: 0,
        style: StrokeStyle::PEN,
        points: vec![p(10.0, 10.0), p(110.0, 10.0)],
        pressures: vec![0.0, 0.0],
        sharp: false,
    };
    let thick = Stroke {
        pressures: vec![1.0, 1.0],
        ..thin.clone()
    };
    let thin_span = outline_height(&stroke_outline(&thin));
    let thick_span = outline_height(&stroke_outline(&thick));
    assert!(
        thick_span > thin_span * 1.5,
        "full pressure must be visibly thicker: {thick_span} vs {thin_span}"
    );
}

fn outline_height(outline: &pdfnotes_ink::Outline) -> f32 {
    let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
    for vertex in &outline.vertices {
        min_y = min_y.min(vertex.y);
        max_y = max_y.max(vertex.y);
    }
    max_y - min_y
}

#[test]
fn new_pressure_gesture_resets_pressure_state() {
    let mut canvas = InkCanvas::new(0);
    canvas.pointer_down_with_pressure(p(10.0, 10.0), Some(0.1), page());
    canvas.pointer_move_with_pressure(p(60.0, 10.0), Some(0.1), page());
    canvas.pointer_up();

    // A second stroke without pressure must not inherit the first gesture's
    // real pressure (it falls back to speed simulation at render time).
    canvas.pointer_down(p(10.0, 100.0), page());
    canvas.pointer_move(p(60.0, 100.0), page());
    canvas.pointer_move(p(120.0, 120.0), page());
    canvas.pointer_up();
    let second = &canvas.strokes()[1];
    assert!(second.pressures.is_empty(), "{:?}", second.pressures);
}
