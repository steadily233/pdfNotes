//! Behavioural tests for rotating the lasso selection.

use pdfnotes_core::PageSize;
use pdfnotes_ink::{
    ImageElement, ImageFormat, InkCanvas, InkPoint, StrokeId, StrokeSize, StrokeStyle, Tool,
};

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

fn tiny_image() -> ImageElement {
    ImageElement {
        id: StrokeId::new(0),
        page: 0,
        origin: p(100.0, 100.0),
        width_pt: 100.0,
        height_pt: 50.0,
        pixel_width: 2,
        pixel_height: 1,
        data: vec![1, 2, 3],
        format: ImageFormat::Png,
    }
}

#[test]
fn rotating_by_ninety_degrees_turns_a_horizontal_line_vertical() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 100.0));
    select_all(&mut canvas);
    assert_eq!(canvas.selection().len(), 1);

    assert!(canvas.rotate_selection(std::f32::consts::FRAC_PI_2, page()));

    // Original box 100..200 x 100..100, centre (150, 100). Rotating 90°
    // around the centre turns the horizontal segment into a vertical one
    // of the same length (100 pt, 50 pt on each side).
    assert!(selection_bounds(&canvas).is_some());
    let stroke = &canvas.strokes()[0];
    let (min_x, min_y, max_x, max_y) = stroke.bounds().unwrap();
    assert!((min_x - 150.0).abs() < 0.5, "min_x {min_x}");
    assert!((max_x - 150.0).abs() < 0.5, "max_x {max_x}");
    assert!((min_y - 50.0).abs() < 0.5, "min_y {min_y}");
    assert!((max_y - 150.0).abs() < 0.5, "max_y {max_y}");
}

#[test]
fn rotating_keeps_the_center_and_the_bbox_size() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 150.0));
    select_all(&mut canvas);

    let before = selection_bounds(&canvas).unwrap();
    assert!(canvas.rotate_selection(std::f32::consts::FRAC_PI_2, page()));
    let after = selection_bounds(&canvas).unwrap();

    // The selection is centred on the same point; a 100 x 50 box rotated by
    // 90° becomes 50 x 100.
    let cx_before = (before.0 + before.2) / 2.0;
    let cy_before = (before.1 + before.3) / 2.0;
    let cx_after = (after.0 + after.2) / 2.0;
    let cy_after = (after.1 + after.3) / 2.0;
    assert!(
        (cx_after - cx_before).abs() < 0.5,
        "cx {cx_after} vs {cx_before}"
    );
    assert!(
        (cy_after - cy_before).abs() < 0.5,
        "cy {cy_after} vs {cy_before}"
    );
    let w_before = before.2 - before.0;
    let h_before = before.3 - before.1;
    let w_after = after.2 - after.0;
    let h_after = after.3 - after.1;
    assert!(
        (w_after - h_before).abs() < 0.5,
        "w {w_after} vs {h_before}"
    );
    assert!(
        (h_after - w_before).abs() < 0.5,
        "h {h_after} vs {w_before}"
    );
}

#[test]
fn a_full_turn_brings_the_stroke_back() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 150.0));
    select_all(&mut canvas);
    let original: Vec<InkPoint> = canvas.strokes()[0].points.clone();

    assert!(canvas.rotate_selection(std::f32::consts::TAU, page()));
    let rotated = &canvas.strokes()[0].points;
    assert_eq!(rotated.len(), original.len());
    for (a, b) in original.iter().zip(rotated) {
        assert!((a.x - b.x).abs() < 0.5, "x {} vs {}", a.x, b.x);
        assert!((a.y - b.y).abs() < 0.5, "y {} vs {}", a.y, b.y);
    }
}

#[test]
fn rotation_is_one_undo_step() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 100.0));
    select_all(&mut canvas);
    let original: Vec<InkPoint> = canvas.strokes()[0].points.clone();

    assert!(canvas.rotate_selection(std::f32::consts::FRAC_PI_2, page()));
    assert_ne!(canvas.strokes()[0].points, original);
    assert!(canvas.undo());
    assert_eq!(canvas.strokes()[0].points, original);
}

#[test]
fn rotation_clamps_strokes_to_the_page() {
    let mut canvas = InkCanvas::new(0);
    // A long line near the top edge: a 90° rotation around its centre would
    // push half of it above the page; the clamped result stays inside.
    draw_line(&mut canvas, p(100.0, 2.0), p(300.0, 2.0));
    select_all(&mut canvas);

    assert!(canvas.rotate_selection(std::f32::consts::FRAC_PI_2, page()));
    for point in &canvas.strokes()[0].points {
        assert!(
            point.x >= 0.0 && point.x <= 400.0 && point.y >= 0.0 && point.y <= 600.0,
            "out of page: {point:?}"
        );
    }
}

#[test]
fn images_rotate_too() {
    let mut canvas = InkCanvas::new(0);
    canvas.add_image(tiny_image(), page());
    select_all(&mut canvas);

    assert!(canvas.rotate_selection(std::f32::consts::FRAC_PI_2, page()));
    let image = &canvas.images()[0];
    assert!((image.width_pt - 50.0).abs() < 0.5, "w {}", image.width_pt);
    assert!(
        (image.height_pt - 100.0).abs() < 0.5,
        "h {}",
        image.height_pt
    );
    // Rotated around (150, 125): 50 x 100 box stays centred there.
    let (min_x, min_y, max_x, max_y) = image.bounds();
    let cx = (min_x + max_x) / 2.0;
    let cy = (min_y + max_y) / 2.0;
    assert!((cx - 150.0).abs() < 0.5, "cx {cx}");
    assert!((cy - 125.0).abs() < 0.5, "cy {cy}");
}

#[test]
fn begin_rotate_gesture_is_live_and_undoable() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 100.0));
    select_all(&mut canvas);
    let original: Vec<InkPoint> = canvas.strokes()[0].points.clone();

    canvas.begin_rotate();
    canvas.rotate_gesture(std::f32::consts::FRAC_PI_2, page());
    // Live: the stroke already turned, but no undo step was recorded yet.
    assert_ne!(canvas.strokes()[0].points, original);
    canvas.end_rotate();
    assert!(canvas.undo());
    assert_eq!(canvas.strokes()[0].points, original);
}

#[test]
fn cancel_rotate_gesture_restores_the_stroke() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 100.0));
    select_all(&mut canvas);
    let original: Vec<InkPoint> = canvas.strokes()[0].points.clone();

    canvas.begin_rotate();
    canvas.rotate_gesture(std::f32::consts::FRAC_PI_2, page());
    assert_ne!(canvas.strokes()[0].points, original);
    canvas.cancel_rotate();
    assert_eq!(canvas.strokes()[0].points, original);
}

#[test]
fn rotating_an_empty_selection_is_a_no_op() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, p(100.0, 100.0), p(200.0, 100.0));
    assert!(!canvas.rotate_selection(std::f32::consts::FRAC_PI_2, page()));
    let revision = canvas.revision();
    canvas.begin_rotate();
    canvas.rotate_gesture(std::f32::consts::FRAC_PI_2, page());
    canvas.end_rotate();
    assert_eq!(canvas.revision(), revision);
}

#[test]
fn rotation_preserves_style_and_pressures() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Pen);
    canvas.set_size(StrokeSize::Large);
    canvas.set_stabilizer_strength(0.0);
    canvas.pointer_down_with_pressure(p(100.0, 100.0), Some(0.4), page());
    canvas.pointer_move_with_pressure(p(150.0, 100.0), Some(0.6), page());
    canvas.pointer_move_with_pressure(p(200.0, 100.0), Some(0.8), page());
    canvas.pointer_up();
    let style = canvas.strokes()[0].style;
    let original_id = canvas.strokes()[0].id;
    let pressures = canvas.strokes()[0].pressures.clone();
    assert_eq!(style, StrokeStyle::pen(StrokeSize::Large));
    assert!(!pressures.is_empty(), "pressure samples are stored");
    select_all(&mut canvas);

    assert!(canvas.rotate_selection(std::f32::consts::FRAC_PI_2, page()));
    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.style, style);
    assert_eq!(stroke.pressures, pressures);
    assert_eq!(stroke.id, original_id);
}
