//! Tests for the geometric shape tool (rectangle, ellipse, line, arrow).

use pdfnotes_core::PageSize;
use pdfnotes_ink::shapes::{MIN_SHAPE_SIZE_PT, ShapeKind, shape_points};
use pdfnotes_ink::{InkCanvas, InkPoint, StrokeKind, Tool};

fn p(x: f32, y: f32) -> InkPoint {
    InkPoint::new(x, y)
}

fn page() -> PageSize {
    PageSize::new(400.0, 600.0).unwrap()
}

fn bounds(points: &[InkPoint]) -> (f32, f32, f32, f32) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for point in points {
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
        max_x = max_x.max(point.x);
        max_y = max_y.max(point.y);
    }
    (min_x, min_y, max_x, max_y)
}

fn draw_shape(canvas: &mut InkCanvas, kind: ShapeKind, from: (f32, f32), to: (f32, f32)) {
    canvas.set_tool(Tool::Shape);
    canvas.set_shape_kind(kind);
    canvas.pointer_down(p(from.0, from.1), page());
    canvas.pointer_move(p(to.0, to.1), page());
    canvas.pointer_up();
}

// --- geometry ---------------------------------------------------------------

#[test]
fn rectangle_is_a_closed_polygon_spanning_the_drag_box() {
    let points = shape_points(ShapeKind::Rectangle, p(300.0, 200.0), p(100.0, 50.0));

    assert_eq!(points.first(), Some(&p(100.0, 50.0)));
    assert_eq!(points.last(), Some(&p(100.0, 50.0)), "polygon is closed");
    assert_eq!(bounds(&points), (100.0, 50.0, 300.0, 200.0));
    // Drag direction does not matter.
    assert_eq!(
        points,
        shape_points(ShapeKind::Rectangle, p(100.0, 50.0), p(300.0, 200.0))
    );
}

#[test]
fn ellipse_is_a_closed_polyline_inscribed_in_the_drag_box() {
    let points = shape_points(ShapeKind::Ellipse, p(100.0, 50.0), p(300.0, 250.0));

    assert!(points.len() >= 24, "ellipse needs enough segments");
    assert_eq!(points.first(), points.last(), "ellipse is closed");
    let (min_x, min_y, max_x, max_y) = bounds(&points);
    assert!((min_x - 100.0).abs() < 0.1, "{min_x}");
    assert!((max_x - 300.0).abs() < 0.1, "{max_x}");
    assert!((min_y - 50.0).abs() < 0.1, "{min_y}");
    assert!((max_y - 250.0).abs() < 0.1, "{max_y}");
    // Centre: all points lie on the ellipse, none inside far.
    let center = p(200.0, 150.0);
    for point in &points {
        let nx = (point.x - center.x) / 100.0;
        let ny = (point.y - center.y) / 100.0;
        assert!((nx * nx + ny * ny - 1.0).abs() < 0.02, "{point:?}");
    }
}

#[test]
fn line_connects_start_and_end() {
    let points = shape_points(ShapeKind::Line, p(10.0, 20.0), p(110.0, 80.0));

    assert_eq!(points, vec![p(10.0, 20.0), p(110.0, 80.0)]);
}

#[test]
fn arrow_is_a_shaft_with_an_open_head_at_the_end() {
    let points = shape_points(ShapeKind::Arrow, p(0.0, 0.0), p(100.0, 0.0));

    assert!(points.len() >= 4, "shaft + two head barbs");
    assert_eq!(points[0], p(0.0, 0.0));
    assert!(
        points.iter().any(|point| *point == p(100.0, 0.0)),
        "arrow tip at the drag end"
    );
    let (min_x, min_y, max_x, max_y) = bounds(&points);
    assert!(min_x >= 0.0, "head stays behind the start");
    // Barbs sit before the tip, one on each side of the shaft (y = 0).
    let barbs: Vec<_> = points
        .iter()
        .copied()
        .filter(|point| point != &p(0.0, 0.0) && point != &p(100.0, 0.0))
        .collect();
    assert!(barbs.len() >= 2, "two barbs expected: {barbs:?}");
    assert!(barbs.iter().any(|point| point.y < 0.0), "{barbs:?}");
    assert!(barbs.iter().any(|point| point.y > 0.0), "{barbs:?}");
    assert!(barbs.iter().all(|point| point.x > 60.0 && point.x < 99.0));
    assert!(max_x <= 100.0 && max_y > 0.0 && min_y < 0.0);
}

#[test]
fn tiny_drags_produce_no_shape() {
    for kind in ShapeKind::ALL {
        assert!(
            shape_points(kind, p(10.0, 10.0), p(11.0, 10.5)).is_empty(),
            "{kind:?}"
        );
        assert!(
            shape_points(kind, p(10.0, 10.0), p(10.0 + MIN_SHAPE_SIZE_PT * 0.5, 10.0)).is_empty()
        );
    }
}

// --- canvas integration -----------------------------------------------------

#[test]
fn shape_tool_commits_a_stroke_with_the_pen_style_and_undo() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_size(pdfnotes_ink::StrokeSize::Large);

    draw_shape(
        &mut canvas,
        ShapeKind::Rectangle,
        (50.0, 50.0),
        (150.0, 120.0),
    );

    assert_eq!(canvas.strokes().len(), 1);
    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.page, 0);
    assert_eq!(stroke.style.kind, StrokeKind::Pen);
    assert_eq!(
        stroke.style.width_pt,
        pdfnotes_ink::StrokeStyle::pen(pdfnotes_ink::StrokeSize::Large).width_pt
    );
    assert!(stroke.pressures.is_empty());
    assert_eq!(bounds(&stroke.points), (50.0, 50.0, 150.0, 120.0));
    assert!(canvas.undo());
    assert!(canvas.strokes().is_empty());
}

#[test]
fn shape_uses_the_pen_colour() {
    let mut canvas = InkCanvas::new(0);
    let red = pdfnotes_ink::palettes::PEN[2];
    canvas.set_color(red);

    draw_shape(&mut canvas, ShapeKind::Line, (10.0, 10.0), (100.0, 100.0));

    assert_eq!(canvas.strokes()[0].style.color, red);
}

#[test]
fn active_shape_is_visible_while_dragging_and_gone_afterwards() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Shape);
    canvas.set_shape_kind(ShapeKind::Ellipse);

    canvas.pointer_down(p(50.0, 50.0), page());
    canvas.pointer_move(p(150.0, 100.0), page());
    let (kind, points) = canvas.active_shape().expect("live shape preview");
    assert_eq!(kind, ShapeKind::Ellipse);
    assert_eq!(bounds(&points), (50.0, 50.0, 150.0, 100.0));
    assert!(canvas.strokes().is_empty());

    canvas.pointer_up();
    assert!(canvas.active_shape().is_none());
    assert_eq!(canvas.strokes().len(), 1);
}

#[test]
fn cancel_aborts_a_shape_drag_without_committing() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Shape);
    canvas.pointer_down(p(50.0, 50.0), page());
    canvas.pointer_move(p(150.0, 100.0), page());
    canvas.cancel();
    canvas.pointer_up();

    assert!(canvas.strokes().is_empty());
    assert!(!canvas.can_undo());
}

#[test]
fn switching_away_from_the_shape_tool_cancels_a_drag() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Shape);
    canvas.pointer_down(p(50.0, 50.0), page());
    canvas.pointer_move(p(150.0, 100.0), page());
    canvas.set_tool(Tool::Pen);
    canvas.pointer_up();

    assert!(canvas.strokes().is_empty());
}

#[test]
fn shape_color_palette_and_active_color_defaults() {
    assert!(!pdfnotes_ink::palettes::for_tool(Tool::Shape).is_empty());
    let canvas = InkCanvas::new(0);
    assert_eq!(canvas.shape_kind(), ShapeKind::Rectangle);
}

// --- sharp rendering --------------------------------------------------------

fn outline_of(stroke: &pdfnotes_ink::Stroke) -> pdfnotes_ink::Outline {
    pdfnotes_ink::stroke_outline(stroke)
}

fn bounds_of_outline(outline: &pdfnotes_ink::Outline) -> (f32, f32, f32, f32) {
    bounds(&outline.vertices)
}

#[test]
fn shapes_are_rendered_with_sharp_corners_and_full_width() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_size(pdfnotes_ink::StrokeSize::Medium);
    draw_shape(
        &mut canvas,
        ShapeKind::Rectangle,
        (50.0, 50.0),
        (250.0, 150.0),
    );
    let stroke = &canvas.strokes()[0];
    assert!(stroke.sharp, "shape strokes are sharp");

    let outline = outline_of(stroke);
    let (min_x, min_y, max_x, max_y) = bounds_of_outline(&outline);
    let half = stroke.style.width_pt / 2.0;
    // The rectangle's outline reaches the full width at the corners: the
    // bounding box is the drag box expanded by the half stroke width.
    assert!((min_x - (50.0 - half)).abs() < 0.6, "min_x {min_x}");
    assert!((max_x - (250.0 + half)).abs() < 0.6, "max_x {max_x}");
    assert!((min_y - (50.0 - half)).abs() < 0.6, "min_y {min_y}");
    assert!((max_y - (150.0 + half)).abs() < 0.6, "max_y {max_y}");

    // Every corner of the drag box is covered: no rounding cutting it off.
    for corner in [
        p(50.0, 50.0),
        p(250.0, 50.0),
        p(250.0, 150.0),
        p(50.0, 150.0),
    ] {
        let nearest = outline
            .vertices
            .iter()
            .map(|v| v.distance_to(corner))
            .fold(f32::INFINITY, f32::min);
        assert!(
            nearest <= half + 0.6,
            "corner {corner:?} missing: {nearest}"
        );
    }
}

#[test]
fn lines_and_arrows_are_sharp_without_taper() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_size(pdfnotes_ink::StrokeSize::Large);
    draw_shape(&mut canvas, ShapeKind::Line, (10.0, 10.0), (200.0, 10.0));
    let stroke = &canvas.strokes()[0];
    let outline = outline_of(stroke);
    let (min_x, _, max_x, min_y, max_y) = {
        let (a, b, c, d) = bounds_of_outline(&outline);
        (a, b, c, b, d)
    };
    let half = stroke.style.width_pt / 2.0;
    // A sharp line spans start..end (butt caps) with the full width.
    assert!((min_x - 10.0).abs() < 0.2, "{min_x}");
    assert!((max_x - 200.0).abs() < 0.2, "{max_x}");
    assert!((max_y - (10.0 + half)).abs() < 0.2, "{max_y}");
    assert!((min_y - (10.0 - half)).abs() < 0.2, "{min_y}");

    draw_shape(&mut canvas, ShapeKind::Arrow, (0.0, 0.0), (100.0, 0.0));
    let arrow = &canvas.strokes()[1];
    assert!(arrow.sharp);
    let outline = outline_of(arrow);
    let (_, min_y, _, max_y) = bounds_of_outline(&outline);
    assert!(max_y > half, "barbs should stick out above: {max_y}");
    assert!(min_y < -half, "barbs should stick out below: {min_y}");
}
