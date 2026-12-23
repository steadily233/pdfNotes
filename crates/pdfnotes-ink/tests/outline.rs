//! Tests for the Excalidraw-style variable-width stroke outline (perfect-freehand).

use pdfnotes_ink::outline::{Outline, stroke_outline};
use pdfnotes_ink::{InkPoint, Stroke, StrokeId, StrokeKind, StrokeStyle};

fn p(x: f32, y: f32) -> InkPoint {
    InkPoint::new(x, y)
}

fn stroke(kind: StrokeKind, points: Vec<InkPoint>, pressures: Vec<f32>, width_pt: f32) -> Stroke {
    Stroke {
        id: StrokeId::new(1),
        page: 0,
        style: StrokeStyle {
            kind,
            width_pt,
            ..StrokeStyle::PEN
        },
        points,
        pressures,
    }
}

fn line_points(length: f32, step: f32) -> Vec<InkPoint> {
    let mut points = Vec::new();
    let mut x = 0.0;
    while x <= length + 1e-4 {
        points.push(p(x, 0.0));
        x += step;
    }
    points
}

fn bounds(vertices: &[InkPoint]) -> (f32, f32, f32, f32) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for vertex in vertices {
        min_x = min_x.min(vertex.x);
        min_y = min_y.min(vertex.y);
        max_x = max_x.max(vertex.x);
        max_y = max_y.max(vertex.y);
    }
    (min_x, min_y, max_x, max_y)
}

fn assert_valid_mesh(mesh: &Outline) {
    assert!(!mesh.triangles.is_empty(), "mesh has no triangles");
    for triangle in &mesh.triangles {
        assert!(
            triangle.iter().all(|&i| (i as usize) < mesh.vertices.len()),
            "index out of bounds: {triangle:?}"
        );
        let a = mesh.vertices[triangle[0] as usize];
        let b = mesh.vertices[triangle[1] as usize];
        let c = mesh.vertices[triangle[2] as usize];
        assert!(
            a.x.is_finite()
                && a.y.is_finite()
                && b.x.is_finite()
                && b.y.is_finite()
                && c.x.is_finite()
                && c.y.is_finite(),
            "non-finite vertex in triangle {triangle:?}"
        );
        // A triangle may be a thin sliver (smooth outlines produce many), but
        // it must never be exactly degenerate (zero area).
        let area = ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs();
        assert!(area > 1e-9, "zero-area triangle {triangle:?}");
    }
}

#[test]
fn empty_stroke_produces_an_empty_outline() {
    let mesh = stroke_outline(&stroke(StrokeKind::Pen, Vec::new(), Vec::new(), 2.2));

    assert!(mesh.vertices.is_empty());
    assert!(mesh.triangles.is_empty());
}

#[test]
fn a_single_point_becomes_a_small_filled_dot() {
    let mesh = stroke_outline(&stroke(
        StrokeKind::Pen,
        vec![p(10.0, 20.0)],
        vec![1.0],
        4.0,
    ));

    assert!(!mesh.triangles.is_empty());
    assert_valid_mesh(&mesh);
    // A click produces a short stroke with two round caps, i.e. a dot: every
    // vertex stays close to the click point (well under one full width away).
    for vertex in &mesh.vertices {
        assert!(
            vertex.distance_to(p(10.0, 20.0)) < 6.0,
            "dot vertex too far away: {vertex:?}"
        );
    }
}

#[test]
fn a_straight_line_gets_a_round_capped_ribbon_of_the_nominal_width() {
    // width_pt 4: half-width ~2, round caps extend ~2 past each endpoint.
    let mesh = stroke_outline(&stroke(
        StrokeKind::Pen,
        vec![p(0.0, 0.0), p(50.0, 0.0)],
        vec![0.5, 0.5],
        4.0,
    ));
    let (min_x, min_y, max_x, max_y) = bounds(&mesh.vertices);

    assert!(mesh.vertices.len() >= 8, "ribbon needs many vertices");
    assert!(!mesh.triangles.is_empty());
    assert_valid_mesh(&mesh);

    assert!(min_x < 0.0, "start cap extends before the line: {min_x}");
    assert!(max_x > 50.0, "end cap extends past the line: {max_x}");
    assert!(min_y < 0.0 && max_y > 0.0, "ribbon spans the centreline");
    let height = max_y - min_y;
    assert!(
        (3.0..=6.0).contains(&height),
        "nominal width 4 should render ~4pt tall, got {height}"
    );
}

#[test]
fn higher_pressure_produces_a_wider_ribbon() {
    let points = line_points(40.0, 2.0);
    let thin = stroke_outline(&stroke(
        StrokeKind::Pen,
        points.clone(),
        vec![0.0; points.len()],
        4.0,
    ));
    let thick = stroke_outline(&stroke(
        StrokeKind::Pen,
        points.clone(),
        vec![1.0; points.len()],
        4.0,
    ));

    let thin_width = bounds(&thin.vertices).3 - bounds(&thin.vertices).1;
    let thick_width = bounds(&thick.vertices).3 - bounds(&thick.vertices).1;
    assert!(
        thick_width > thin_width * 1.5,
        "full pressure must be visibly thicker: {thick_width} vs {thin_width}"
    );
}

#[test]
fn empty_pressures_simulate_pressure_from_speed() {
    let points = line_points(40.0, 1.5);
    let mesh = stroke_outline(&stroke(StrokeKind::Pen, points, Vec::new(), 2.2));

    assert!(!mesh.triangles.is_empty());
    assert_valid_mesh(&mesh);
    assert!(
        mesh.vertices
            .iter()
            .all(|v| v.x.is_finite() && v.y.is_finite())
    );
}

#[test]
fn highlighter_stays_wide_and_thins_less_than_the_pen() {
    let points = line_points(30.0, 1.5);
    let pen = stroke_outline(&stroke(
        StrokeKind::Pen,
        points.clone(),
        vec![0.1; points.len()],
        12.0,
    ));
    let marker = stroke_outline(&stroke(
        StrokeKind::Highlighter,
        points.clone(),
        vec![0.1; points.len()],
        12.0,
    ));

    let pen_width = bounds(&pen.vertices).3 - bounds(&pen.vertices).1;
    let marker_width = bounds(&marker.vertices).3 - bounds(&marker.vertices).1;
    assert!(
        marker_width > pen_width,
        "highlighter should thin less at low pressure: {marker_width} vs {pen_width}"
    );
}

#[test]
fn curved_and_duplicate_points_stay_finite_and_valid() {
    let curve = stroke_outline(&stroke(
        StrokeKind::Pen,
        vec![p(0.0, 0.0), p(10.0, 5.0), p(20.0, 0.0), p(30.0, 5.0)],
        vec![0.6, 0.9, 0.9, 0.6],
        2.2,
    ));
    let duplicate = stroke_outline(&stroke(
        StrokeKind::Pen,
        vec![p(5.0, 5.0), p(5.0, 5.0)],
        vec![0.8, 0.8],
        2.2,
    ));
    let vertical = stroke_outline(&stroke(
        StrokeKind::Pen,
        vec![p(5.0, 0.0), p(5.0, 30.0)],
        vec![0.8, 0.8],
        2.2,
    ));

    for mesh in [curve, duplicate, vertical] {
        assert!(!mesh.triangles.is_empty());
        assert_valid_mesh(&mesh);
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v.x.is_finite() && v.y.is_finite())
        );
    }
}

#[test]
fn sharp_corners_are_rounded_not_spiky() {
    // A right-angle corner must not produce a huge spike: the outline stays
    // within roughly one stroke width of the centreline.
    let mesh = stroke_outline(&stroke(
        StrokeKind::Pen,
        vec![p(0.0, 0.0), p(60.0, 0.0), p(60.0, 60.0)],
        vec![0.6, 0.6, 0.6],
        4.0,
    ));
    assert_valid_mesh(&mesh);
    for vertex in &mesh.vertices {
        // The corner region is around (60, 0); a spiky outline would extend
        // far from the two segments. Every vertex must stay within the
        // bounding box of the centerline plus a couple of stroke widths.
        assert!(
            vertex.x >= -6.0 && vertex.x <= 66.0 && vertex.y >= -6.0 && vertex.y <= 66.0,
            "outline escaped the stroke bounds: {vertex:?}"
        );
    }
}

#[test]
fn outline_is_deterministic() {
    let points = line_points(30.0, 1.5);
    let pressures = vec![0.8; points.len()];
    let a = stroke_outline(&stroke(
        StrokeKind::Pen,
        points.clone(),
        pressures.clone(),
        2.2,
    ));
    let b = stroke_outline(&stroke(StrokeKind::Pen, points, pressures, 2.2));

    assert_eq!(a, b);
}

#[test]
fn a_self_crossing_stroke_stays_a_valid_simple_ribbon() {
    // A loop that crosses itself (like an "8" or a circle drawn twice). With a
    // strip triangulation the outline is always a valid ribbon: no degenerate
    // triangles and no index out of bounds, even where the centerline crosses.
    let loop_points: Vec<InkPoint> = (0..=48)
        .map(|i| {
            let angle = std::f32::consts::TAU * i as f32 / 48.0;
            // Two turns -> the stroke overlaps/crosses itself.
            p(
                60.0 + 40.0 * (angle * 2.0).cos(),
                60.0 + 40.0 * (angle * 2.0).sin(),
            )
        })
        .collect();
    let mesh = stroke_outline(&stroke(
        StrokeKind::Pen,
        loop_points.clone(),
        vec![0.7; loop_points.len()],
        3.0,
    ));

    assert_valid_mesh(&mesh);
    // Every vertex stays within a couple of stroke widths of the loop bounds
    // (a broken triangulation would spike far outside).
    let (min_x, min_y, max_x, max_y) = bounds(&mesh.vertices);
    assert!(
        min_x > 10.0 && min_y > 10.0 && max_x < 110.0 && max_y < 110.0,
        "{min_x},{min_y},{max_x},{max_y}"
    );
}

#[test]
fn a_very_short_stroke_stays_small_and_bounded() {
    // Regression: a stroke that has just started (two nearly coincident
    // points, or a tap) must not blow up into a giant disc at the pen tip.
    let two_close = stroke_outline(&stroke(
        StrokeKind::Pen,
        vec![p(100.0, 200.0), p(100.4, 200.0)],
        Vec::new(),
        2.2,
    ));
    let single = stroke_outline(&stroke(
        StrokeKind::Pen,
        vec![p(100.0, 200.0)],
        Vec::new(),
        2.2,
    ));

    for mesh in [&two_close, &single] {
        assert_valid_mesh(mesh);
        for vertex in &mesh.vertices {
            assert!(
                vertex.distance_to(p(100.0, 200.0)) < 4.0,
                "short stroke must stay near the pen tip: {vertex:?}"
            );
        }
    }
}
