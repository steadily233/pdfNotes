//! Behavioural tests for scaling the lasso selection.

use pdfnotes_core::PageSize;
use pdfnotes_ink::{InkCanvas, InkPoint, Tool};

fn p(x: f32, y: f32) -> InkPoint {
    InkPoint::new(x, y)
}

fn page() -> PageSize {
    PageSize::new(400.0, 600.0).unwrap()
}

fn draw_line(canvas: &mut InkCanvas, from: InkPoint, to: InkPoint) {
    canvas.set_tool(Tool::Pen);
    canvas.set_stabilizer_strength(0.0);
    canvas.pointer_down(from, page());
    canvas.pointer_move(to, page());
    canvas.pointer_up();
}

fn select_all(canvas: &mut InkCanvas) {
    canvas.set_tool(Tool::Lasso);
    canvas.pointer_down(p(0.0, 0.0), page());
    canvas.pointer_move(p(400.0, 0.0), page());
    canvas.pointer_move(p(400.0, 600.0), page());
    canvas.pointer_move(p(0.0, 600.0), page());
    canvas.pointer_up();
}

fn bounds(canvas: &InkCanvas) -> (f32, f32, f32, f32) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for stroke in canvas.strokes() {
        if let Some((a, b, c, d)) = stroke.bounds() {
            min_x = min_x.min(a);
            min_y = min_y.min(b);
            max_x = max_x.max(c);
            max_y = max_y.max(d);
        }
    }
    (min_x, min_y, max_x, max_y)
}

fn selection_bounds(canvas: &InkCanvas) -> Option<(f32, f32, f32, f32)> {
    let selection = canvas.selection();
    let mut result: Option<(f32, f32, f32, f32)> = None;
    for stroke in canvas.strokes() {
        if !selection.contains(&stroke.id) {
            continue;
        }
        if let Some((a, b, c, d)) = stroke.bounds() {
            result = Some(match result {
                None => (a, b, c, d),
                Some((min_x, min_y, max_x, max_y)) => {
                    (min_x.min(a), min_y.min(b), max_x.max(c), max_y.max(d))
                }
            });
        }
    }
    result
}

#[test]
fn scaling_the_selection_grows_it_around_its_center() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 150.0));
    select_all(&mut canvas);
    assert_eq!(canvas.selection().len(), 1);

    assert!(canvas.scale_selection(2.0, page()));

    let (min_x, min_y, max_x, max_y) = bounds(&canvas);
    // Original box 100..200 x 100..150, center (150, 125), size 100 x 50.
    // Doubled: 50..250 x 75..175 around the same center.
    assert!((min_x - 50.0).abs() < 1.0, "min_x {min_x}");
    assert!((max_x - 250.0).abs() < 1.0, "max_x {max_x}");
    assert!((min_y - 75.0).abs() < 1.0, "min_y {min_y}");
    assert!((max_y - 175.0).abs() < 1.0, "max_y {max_y}");
}

#[test]
fn scaling_is_clamped_to_the_page() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(10.0, 10.0), p(100.0, 100.0));
    select_all(&mut canvas);

    assert!(canvas.scale_selection(10.0, page()));

    let (min_x, min_y, max_x, max_y) = bounds(&canvas);
    assert!(min_x >= 0.0 && min_y >= 0.0);
    assert!(max_x <= 400.0 && max_y <= 600.0);
}

#[test]
fn scaling_down_shrinks_the_selection() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(300.0, 200.0));
    select_all(&mut canvas);

    assert!(canvas.scale_selection(0.5, page()));

    let (min_x, min_y, max_x, max_y) = bounds(&canvas);
    assert!(
        (max_x - min_x - 100.0).abs() < 2.0,
        "width {}",
        max_x - min_x
    );
    assert!(
        (max_y - min_y - 50.0).abs() < 2.0,
        "height {}",
        max_y - min_y
    );
}

#[test]
fn scaling_only_affects_selected_strokes() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 150.0));
    draw_line(&mut canvas, p(300.0, 400.0), p(350.0, 450.0));
    select_all(&mut canvas);
    // Select only the first stroke by drawing a lasso around it.
    canvas.set_tool(Tool::Lasso);
    canvas.pointer_down(p(50.0, 50.0), page());
    canvas.pointer_move(p(250.0, 50.0), page());
    canvas.pointer_move(p(250.0, 200.0), page());
    canvas.pointer_move(p(50.0, 200.0), page());
    canvas.pointer_up();
    assert_eq!(canvas.selection().len(), 1);
    let second_before = canvas.strokes()[1].clone();

    assert!(canvas.scale_selection(1.5, page()));
    assert_eq!(
        canvas.strokes()[1],
        second_before,
        "unselected stroke must not move"
    );
}

#[test]
fn scaling_the_selection_is_one_undo_step() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 150.0));
    select_all(&mut canvas);
    let before = canvas.strokes().to_vec();

    assert!(canvas.scale_selection(2.0, page()));
    assert_ne!(canvas.strokes()[0], before[0]);
    assert!(canvas.undo());
    assert_eq!(canvas.strokes(), before.as_slice());
}

#[test]
fn scaling_without_a_selection_does_nothing() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 150.0));
    let before = canvas.strokes().to_vec();
    let revision = canvas.revision();
    assert!(!canvas.scale_selection(2.0, page()));
    assert_eq!(canvas.strokes(), before.as_slice());
    assert_eq!(canvas.revision(), revision);
}

#[test]
fn invalid_scale_factors_are_ignored() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 150.0));
    select_all(&mut canvas);
    let before = canvas.strokes().to_vec();
    assert!(!canvas.scale_selection(f32::NAN, page()));
    assert!(!canvas.scale_selection(0.0, page()));
    assert!(!canvas.scale_selection(-1.0, page()));
    assert_eq!(canvas.strokes(), before.as_slice());
}

#[test]
fn selection_bounds_reports_the_bounding_box_of_the_selection() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 150.0));
    draw_line(&mut canvas, p(300.0, 400.0), p(350.0, 450.0));
    assert_eq!(canvas.selection_bounds(), None);
    select_all(&mut canvas);
    let (min_x, min_y, max_x, max_y) = canvas.selection_bounds().expect("bounds");
    assert!((min_x - 100.0).abs() < 1.0);
    assert!((min_y - 100.0).abs() < 1.0);
    assert!((max_x - 350.0).abs() < 1.0);
    assert!((max_y - 450.0).abs() < 1.0);
    let _ = selection_bounds(&canvas);
}

#[test]
fn an_interactive_scale_gesture_applies_live_and_is_one_undo_step() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 150.0));
    select_all(&mut canvas);
    let before = canvas.strokes().to_vec();

    canvas.begin_scale();
    canvas.scale_gesture(1.5, page());
    let mid = bounds(&canvas);
    assert!((mid.2 - mid.0 - 150.0).abs() < 2.0, "live 1.5x width");
    canvas.scale_gesture(2.0, page());
    let after = bounds(&canvas);
    assert!(
        (after.2 - after.0 - 200.0).abs() < 2.0,
        "gesture sets absolute factor"
    );
    canvas.end_scale();
    // One undo step for the whole gesture: the first undo returns to the
    // pre-gesture strokes, the second one removes the drawn stroke.
    assert!(canvas.undo());
    assert_eq!(canvas.strokes(), before.as_slice());
    assert!(canvas.undo());
    assert!(canvas.strokes().is_empty());
}

#[test]
fn cancelling_a_scale_gesture_restores_the_strokes() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 150.0));
    select_all(&mut canvas);
    let before = canvas.strokes().to_vec();

    canvas.begin_scale();
    canvas.scale_gesture(3.0, page());
    canvas.cancel_scale();
    assert_eq!(canvas.strokes(), before.as_slice());
}

#[test]
fn scale_gesture_without_begin_is_a_no_op() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 150.0));
    select_all(&mut canvas);
    let before = canvas.strokes().to_vec();
    canvas.scale_gesture(2.0, page());
    assert_eq!(canvas.strokes(), before.as_slice());
}
