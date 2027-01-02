//! Behavioural tests for snapping highlighter strokes to text lines.

use pdfnotes_core::{PageSize, TextLine};
use pdfnotes_ink::{InkCanvas, InkPoint, StrokeKind, StrokeSize, StrokeStyle, Tool};

fn p(x: f32, y: f32) -> InkPoint {
    InkPoint::new(x, y)
}

fn page() -> PageSize {
    PageSize::new(600.0, 800.0).unwrap()
}

/// A page with three text lines (like 12 pt text: ~10 pt tall).
fn lines() -> Vec<TextLine> {
    vec![
        TextLine::new(72.0, 100.0, 300.0, 110.0),
        TextLine::new(72.0, 120.0, 260.0, 130.0),
        TextLine::new(72.0, 300.0, 420.0, 312.0),
    ]
}

fn highlighter_canvas() -> InkCanvas {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Highlighter);
    canvas.set_text_lines(lines());
    canvas
}

fn drag(canvas: &mut InkCanvas, points: &[(f32, f32)]) {
    let (first, rest) = points.split_first().expect("at least one point");
    canvas.pointer_down(p(first.0, first.1), page());
    for (x, y) in rest {
        canvas.pointer_move(p(*x, *y), page());
    }
    canvas.pointer_up();
}

fn assert_close(actual: f32, expected: f32, what: &str) {
    assert!(
        (actual - expected).abs() < 0.5,
        "{what}: expected {expected}, got {actual}"
    );
}

#[test]
fn a_highlighter_stroke_over_a_text_line_snaps_to_it() {
    let mut canvas = highlighter_canvas();
    // Drawn loosely across the first line (slightly above its centre).
    drag(
        &mut canvas,
        &[(100.0, 104.0), (180.0, 106.0), (250.0, 103.0)],
    );

    assert_eq!(canvas.strokes().len(), 1);
    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.style.kind, StrokeKind::Highlighter);
    // All points lie on the line's vertical centre (105.0)...
    for point in &stroke.points {
        assert_close(point.y, 105.0, "snapped y");
    }
    // ...and the stroke spans the full text extent plus a small margin.
    let xs: Vec<f32> = stroke.points.iter().map(|point| point.x).collect();
    let min_x = xs.iter().copied().fold(f32::INFINITY, f32::min);
    let max_x = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert_close(min_x, 72.0 - 2.0, "left end");
    assert_close(max_x, 300.0 + 2.0, "right end");
    assert!(stroke.sharp, "snapped highlight uses butt caps (sharp)");
    assert!(
        stroke.pressures.is_empty(),
        "snapped highlight has no pressures"
    );
}

#[test]
fn a_highlighter_stroke_far_from_text_stays_free() {
    let mut canvas = highlighter_canvas();
    drag(
        &mut canvas,
        &[(100.0, 500.0), (200.0, 505.0), (300.0, 500.0)],
    );

    assert_eq!(canvas.strokes().len(), 1);
    let stroke = &canvas.strokes()[0];
    // Unchanged: the drawn points are kept (and no snapping to a line).
    assert!(stroke.points.len() >= 3, "{:?}", stroke.points);
    assert!(stroke.points.iter().all(|point| point.y > 450.0));
    assert!(!stroke.sharp);
}

#[test]
fn pen_strokes_are_never_snapped() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Pen);
    canvas.set_text_lines(lines());
    drag(&mut canvas, &[(100.0, 104.0), (200.0, 106.0)]);

    assert_eq!(canvas.strokes().len(), 1);
    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.style.kind, StrokeKind::Pen);
    // The pen stroke is free: its y values are not all at the line centre.
    assert!(
        stroke
            .points
            .iter()
            .any(|point| (point.y - 105.0).abs() > 0.5)
    );
}

#[test]
fn a_stroke_crossing_two_lines_creates_one_highlight_per_line() {
    let mut canvas = highlighter_canvas();
    // Starts on the first line and drags diagonally onto the second line.
    drag(
        &mut canvas,
        &[(100.0, 105.0), (200.0, 112.0), (280.0, 125.0)],
    );

    assert_eq!(canvas.strokes().len(), 2, "{:?}", canvas.strokes());
    let first = &canvas.strokes()[0];
    let second = &canvas.strokes()[1];
    assert!(
        first
            .points
            .iter()
            .all(|point| (point.y - 105.0).abs() < 0.5)
    );
    assert!(
        second
            .points
            .iter()
            .all(|point| (point.y - 125.0).abs() < 0.5)
    );
    // Top line first.
    assert_close(
        first.points[0].x.min(first.points[1].x),
        70.0,
        "line 1 left",
    );
    assert_close(
        first.points[0].x.max(first.points[1].x),
        302.0,
        "line 1 right",
    );
    assert_close(
        second.points[0].x.min(second.points[1].x),
        70.0,
        "line 2 left",
    );
    assert_close(
        second.points[0].x.max(second.points[1].x),
        262.0,
        "line 2 right",
    );
    // Distinct ids.
    assert_ne!(first.id, second.id);
    // One gesture = one undo step.
    assert!(canvas.undo());
    assert!(canvas.strokes().is_empty());
    assert!(canvas.redo());
    assert_eq!(canvas.strokes().len(), 2);
}

#[test]
fn snapping_works_when_the_highlighter_starts_just_outside_the_line() {
    let mut canvas = highlighter_canvas();
    // Starts 6 pt left of the line and 4 pt above its top edge.
    drag(&mut canvas, &[(64.0, 97.0), (150.0, 103.0)]);

    assert_eq!(canvas.strokes().len(), 1);
    let stroke = &canvas.strokes()[0];
    for point in &stroke.points {
        assert_close(point.y, 105.0, "snapped y");
    }
}

#[test]
fn text_lines_belong_to_the_current_page() {
    let mut canvas = highlighter_canvas();
    canvas.set_page(1);
    // A line of page 0 must not snap a stroke on page 1.
    drag(&mut canvas, &[(100.0, 104.0), (200.0, 106.0)]);
    assert_eq!(canvas.strokes().len(), 1);
    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.page, 1);
    assert!(
        stroke
            .points
            .iter()
            .any(|point| (point.y - 105.0).abs() > 0.5)
    );
}

#[test]
fn snapping_uses_the_highlighter_width_tolerance() {
    // A line 12 pt tall; the stroke passes just below its bottom edge.
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Highlighter);
    canvas.set_text_lines(vec![TextLine::new(50.0, 200.0, 250.0, 212.0)]);
    // 5 pt below the line: still within (half highlighter width = 6 pt).
    drag(&mut canvas, &[(100.0, 217.0), (200.0, 217.0)]);
    assert_eq!(canvas.strokes().len(), 1);
    let stroke = &canvas.strokes()[0];
    assert!(
        stroke
            .points
            .iter()
            .all(|point| (point.y - 206.0).abs() < 0.5),
        "{:?}",
        stroke.points
    );
    // 20 pt below the line: far away -> free stroke.
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Highlighter);
    canvas.set_text_lines(vec![TextLine::new(50.0, 200.0, 250.0, 212.0)]);
    drag(&mut canvas, &[(100.0, 232.0), (200.0, 232.0)]);
    let stroke = &canvas.strokes()[0];
    assert!(
        stroke
            .points
            .iter()
            .any(|point| (point.y - 206.0).abs() > 1.0),
        "{:?}",
        stroke.points
    );
}

#[test]
fn tightly_spaced_lines_highlight_only_the_line_the_stroke_follows() {
    // 10 pt tall lines only 2 pt apart (12 pt pitch), like dense prose: the
    // stroke runs along the first line and must not also highlight the next.
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Highlighter);
    canvas.set_text_lines(vec![
        TextLine::new(72.0, 100.0, 300.0, 110.0),
        TextLine::new(72.0, 112.0, 300.0, 122.0),
        TextLine::new(72.0, 124.0, 300.0, 134.0),
    ]);
    drag(
        &mut canvas,
        &[(100.0, 105.0), (180.0, 104.0), (250.0, 106.0)],
    );

    assert_eq!(canvas.strokes().len(), 1, "{:?}", canvas.strokes());
    assert_close(canvas.strokes()[0].points[0].y, 105.0, "first line");
}

#[test]
fn a_slightly_wobbly_stroke_stays_on_its_own_line() {
    // A stroke that drifts into the gap between two tightly spaced lines still
    // only snaps to the line it is nearest to; a stray sample near the other
    // line must not create a second highlight.
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Highlighter);
    canvas.set_text_lines(vec![
        TextLine::new(72.0, 100.0, 300.0, 110.0),
        TextLine::new(72.0, 112.0, 300.0, 122.0),
    ]);
    drag(
        &mut canvas,
        &[
            (100.0, 106.0),
            (160.0, 108.0),
            (220.0, 110.5),
            (280.0, 107.0),
        ],
    );

    assert_eq!(canvas.strokes().len(), 1, "{:?}", canvas.strokes());
    assert_close(canvas.strokes()[0].points[0].y, 105.0, "first line");
}

#[test]
fn set_page_clears_the_text_lines() {
    let mut canvas = highlighter_canvas();
    canvas.set_page(1);
    assert!(canvas.text_lines().is_empty());
}

#[test]
fn snapping_preserves_the_style_and_colour() {
    let mut canvas = highlighter_canvas();
    let color = pdfnotes_ink::Rgba8::new(255, 122, 178, 120);
    canvas.set_color(color);
    drag(&mut canvas, &[(100.0, 104.0), (200.0, 106.0)]);

    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.style.kind, StrokeKind::Highlighter);
    assert_eq!(stroke.style.color, color);
    assert_eq!(
        stroke.style.width_pt,
        StrokeStyle::highlighter(StrokeSize::Medium).width_pt
    );
}

#[test]
fn the_active_highlighter_preview_is_already_snapped_to_a_touched_line() {
    let mut canvas = highlighter_canvas();
    // Dragging loosely across the first line: while the pointer is still
    // down, the preview already shows the snapped highlight.
    canvas.pointer_down(p(100.0, 104.0), page());
    canvas.pointer_move(p(180.0, 106.0), page());
    canvas.pointer_move(p(250.0, 103.0), page());

    let preview = canvas.active_preview();
    assert_eq!(preview.len(), 1, "one touched line -> one highlight");
    let highlight = &preview[0];
    assert_eq!(highlight.style.kind, StrokeKind::Highlighter);
    assert!(highlight.sharp, "snapped preview uses butt caps");
    for point in &highlight.points {
        assert_close(point.y, 105.0, "preview snapped y");
    }
    let min_x = highlight
        .points
        .iter()
        .map(|point| point.x)
        .fold(f32::INFINITY, f32::min);
    let max_x = highlight
        .points
        .iter()
        .map(|point| point.x)
        .fold(f32::NEG_INFINITY, f32::max);
    assert_close(min_x, 72.0 - 2.0, "preview left end");
    assert_close(max_x, 300.0 + 2.0, "preview right end");

    canvas.pointer_up();
    assert_eq!(canvas.strokes().len(), 1);
    assert_eq!(canvas.strokes()[0].points, highlight.points);
    assert!(canvas.active_preview().is_empty());
}

#[test]
fn the_highlighter_preview_touching_two_lines_shows_both() {
    let mut canvas = highlighter_canvas();
    canvas.pointer_down(p(100.0, 104.0), page());
    canvas.pointer_move(p(180.0, 125.0), page());

    let preview = canvas.active_preview();
    assert_eq!(preview.len(), 2, "two touched lines -> two highlights");
    assert_close(preview[0].points[0].y, 105.0, "first line");
    assert_close(preview[1].points[0].y, 125.0, "second line");
    canvas.cancel();
}

#[test]
fn the_highlighter_preview_far_from_text_stays_free() {
    let mut canvas = highlighter_canvas();
    canvas.pointer_down(p(100.0, 500.0), page());
    canvas.pointer_move(p(200.0, 505.0), page());

    let preview = canvas.active_preview();
    assert_eq!(preview.len(), 1);
    assert!(!preview[0].sharp);
    assert!(preview[0].points.iter().any(|point| point.y > 450.0));

    // Dragging the free stroke up to the text line (the stabilised stroke
    // must actually reach it; start a fresh gesture at the line so the whole
    // stroke is near it) snaps the preview to that line.
    canvas.cancel();
    canvas.pointer_down(p(100.0, 104.0), page());
    canvas.pointer_move(p(180.0, 106.0), page());
    let snapped = canvas.active_preview();
    assert_eq!(snapped.len(), 1);
    for point in &snapped[0].points {
        assert_close(point.y, 105.0, "snapped mid-drag y");
    }
    canvas.cancel();
    assert!(canvas.strokes().is_empty());
    assert!(canvas.active_preview().is_empty());
}

#[test]
fn pen_preview_is_never_snapped() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Pen);
    canvas.set_text_lines(lines());
    canvas.pointer_down(p(100.0, 104.0), page());
    canvas.pointer_move(p(200.0, 106.0), page());
    let preview = canvas.active_preview();
    assert_eq!(preview.len(), 1);
    assert_eq!(preview[0].style.kind, StrokeKind::Pen);
    assert!(!preview[0].sharp);
    assert!(preview[0].points.iter().any(|point| point.y != 105.0));
}
