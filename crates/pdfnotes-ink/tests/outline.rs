//! Tests for the GoodNotes-style ribbon renderer (mesh + fill polygon).

use pdfnotes_ink::outline::{Outline, stroke_fill_path, stroke_outline};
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
        sharp: false,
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

fn bounds(points: &[InkPoint]) -> (f32, f32, f32, f32) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for vertex in points {
        min_x = min_x.min(vertex.x);
        min_y = min_y.min(vertex.y);
        max_x = max_x.max(vertex.x);
        max_y = max_y.max(vertex.y);
    }
    (min_x, min_y, max_x, max_y)
}

fn height_of(points: &[InkPoint]) -> f32 {
    let (_, min_y, _, max_y) = bounds(points);
    max_y - min_y
}

fn assert_valid_outline(mesh: &Outline) {
    assert!(!mesh.triangles.is_empty(), "outline has no triangles");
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
    }
}

#[test]
fn empty_stroke_produces_empty_geometry() {
    let s = stroke(StrokeKind::Pen, Vec::new(), Vec::new(), 2.2);

    let mesh = stroke_outline(&s);
    let path = stroke_fill_path(&s);

    assert!(mesh.vertices.is_empty());
    assert!(mesh.triangles.is_empty());
    assert!(path.is_empty());
}

#[test]
fn a_single_tap_becomes_a_disc_of_the_nominal_width() {
    let s = stroke(StrokeKind::Pen, vec![p(10.0, 20.0)], vec![1.0], 4.0);

    let mesh = stroke_outline(&s);
    let path = stroke_fill_path(&s);

    assert_valid_outline(&mesh);
    assert!(path.len() >= 8);
    for vertex in &path {
        let distance = vertex.distance_to(p(10.0, 20.0));
        assert!(
            (distance - 2.0).abs() < 0.05,
            "disc radius should be 2: {distance}"
        );
    }
}

#[test]
fn a_straight_line_is_a_round_capped_ribbon_of_the_nominal_width() {
    let s = stroke(
        StrokeKind::Pen,
        vec![p(0.0, 0.0), p(50.0, 0.0)],
        Vec::new(),
        4.0,
    );

    let path = stroke_fill_path(&s);
    let mesh = stroke_outline(&s);
    assert_valid_outline(&mesh);

    let (min_x, min_y, max_x, max_y) = bounds(&path);
    // Round caps extend beyond both endpoints; with the touch-down / lift-off
    // taper the end radii are smaller than the nominal half width (2pt).
    assert!(min_x < -0.5 && min_x > -2.1, "start cap: min_x {min_x}");
    assert!(max_x > 50.2 && max_x < 52.1, "end cap: max_x {max_x}");
    // Constant ballpoint width in the middle: ~4pt tall.
    let middle_height = height_of(
        &path
            .iter()
            .copied()
            .filter(|point| (10.0..=40.0).contains(&point.x))
            .collect::<Vec<_>>(),
    );
    assert!(
        (3.8..=4.2).contains(&middle_height),
        "middle width should be ~4pt, got {middle_height}"
    );
    assert!(min_y < 0.0 && max_y > 0.0);
}

#[test]
fn pen_strokes_taper_at_start_and_end() {
    let s = stroke(StrokeKind::Pen, line_points(80.0, 1.5), Vec::new(), 4.0);
    let path = stroke_fill_path(&s);

    let middle_height = height_of(
        &path
            .iter()
            .copied()
            .filter(|point| (30.0..=50.0).contains(&point.x))
            .collect::<Vec<_>>(),
    );
    let end_height = height_of(
        &path
            .iter()
            .copied()
            .filter(|point| point.x >= 79.5)
            .collect::<Vec<_>>(),
    );
    assert!(middle_height > 3.8, "middle: {middle_height}");
    assert!(
        end_height < middle_height * 0.8,
        "stroke should taper at the lift-off end: {end_height} vs {middle_height}"
    );
}

#[test]
fn real_pressure_modulates_the_pen_width() {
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

    let thin_width = height_of(&thin.vertices);
    let thick_width = height_of(&thick.vertices);
    assert!(
        thick_width > thin_width * 1.4,
        "full pressure must be visibly thicker: {thick_width} vs {thin_width}"
    );
    assert!((thick_width - 4.0).abs() < 0.4, "{thick_width}");
}

#[test]
fn highlighter_has_a_constant_width_without_taper() {
    let points = line_points(40.0, 2.0);
    let low_pressure = stroke_fill_path(&stroke(
        StrokeKind::Highlighter,
        points.clone(),
        vec![0.1; points.len()],
        12.0,
    ));
    let high_pressure = stroke_fill_path(&stroke(
        StrokeKind::Highlighter,
        points.clone(),
        vec![1.0; points.len()],
        12.0,
    ));

    let low = height_of(&low_pressure);
    let high = height_of(&high_pressure);
    assert!(
        (low - high).abs() < 0.3,
        "highlighter width is constant: {low} vs {high}"
    );
    // Near the start the marker is as wide as in the middle (no taper).
    let start_height = height_of(
        &low_pressure
            .iter()
            .copied()
            .filter(|point| point.x <= 1.0)
            .collect::<Vec<_>>(),
    );
    assert!(
        start_height > low * 0.8,
        "highlighter must not taper: {start_height} vs {low}"
    );
}

#[test]
fn curved_and_self_crossing_strokes_stay_finite_and_bounded() {
    let loop_points: Vec<InkPoint> = (0..=48)
        .map(|i| {
            let angle = std::f32::consts::TAU * i as f32 / 48.0;
            p(
                60.0 + 40.0 * (angle * 2.0).cos(),
                60.0 + 40.0 * (angle * 2.0).sin(),
            )
        })
        .collect();
    let loop_stroke = stroke(StrokeKind::Pen, loop_points, Vec::new(), 3.0);
    let duplicate = stroke(
        StrokeKind::Pen,
        vec![p(5.0, 5.0), p(5.0, 5.0)],
        Vec::new(),
        2.2,
    );
    let curve = stroke(
        StrokeKind::Pen,
        vec![p(0.0, 0.0), p(10.0, 5.0), p(20.0, 0.0), p(30.0, 5.0)],
        Vec::new(),
        2.2,
    );

    for s in [loop_stroke, duplicate, curve] {
        let mesh = stroke_outline(&s);
        let path = stroke_fill_path(&s);
        assert_valid_outline(&mesh);
        assert!(path.len() >= 8);
        assert!(
            path.iter()
                .all(|point| point.x.is_finite() && point.y.is_finite()),
            "non-finite fill path point"
        );
    }

    // The loop stays within a small margin of its centerline bounds (10..110).
    let mesh = stroke_outline(&stroke(
        StrokeKind::Pen,
        (0..=48)
            .map(|i| {
                let angle = std::f32::consts::TAU * i as f32 / 48.0;
                p(
                    60.0 + 40.0 * (angle * 2.0).cos(),
                    60.0 + 40.0 * (angle * 2.0).sin(),
                )
            })
            .collect(),
        Vec::new(),
        3.0,
    ));
    let (min_x, min_y, max_x, max_y) = bounds(&mesh.vertices);
    assert!(
        min_x > 5.0 && min_y > 5.0 && max_x < 115.0 && max_y < 115.0,
        "loop outline escaped its bounds: {min_x},{min_y},{max_x},{max_y}"
    );
}

#[test]
fn a_very_short_stroke_stays_small_and_bounded() {
    // Regression: a freshly started stroke must not blow up into a giant disc.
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
        assert_valid_outline(mesh);
        for vertex in &mesh.vertices {
            assert!(
                vertex.distance_to(p(100.0, 200.0)) < 4.0,
                "short stroke must stay near the pen tip: {vertex:?}"
            );
        }
    }
}

#[test]
fn outline_is_deterministic() {
    let points = line_points(30.0, 1.5);
    let a = stroke_outline(&stroke(StrokeKind::Pen, points.clone(), Vec::new(), 2.2));
    let b = stroke_outline(&stroke(StrokeKind::Pen, points, Vec::new(), 2.2));

    assert_eq!(a, b);
}

#[test]
fn fixed_pen_has_constant_width_without_taper_or_pressure() {
    let points = line_points(60.0, 1.5);
    // Even with real pressure samples, a FixedPen keeps its full width.
    let with_pressure = stroke_outline(&stroke(
        StrokeKind::FixedPen,
        points.clone(),
        vec![0.05; points.len()],
        4.0,
    ));
    let without_pressure = stroke_outline(&stroke(StrokeKind::FixedPen, points, Vec::new(), 4.0));
    assert_eq!(
        with_pressure, without_pressure,
        "pressure must not change a fineliner"
    );
    // Width along the stroke is constant: sample the ribbon height in the
    // middle and near the end.
    let path = stroke_fill_path(&stroke(
        StrokeKind::FixedPen,
        line_points(60.0, 1.5),
        Vec::new(),
        4.0,
    ));
    let height_near = |x_min: f32, x_max: f32| -> f32 {
        height_of(
            &path
                .iter()
                .copied()
                .filter(|point| point.x >= x_min && point.x <= x_max)
                .collect::<Vec<_>>(),
        )
    };
    let middle = height_near(25.0, 35.0);
    let end = height_near(56.0, 60.0);
    assert!((middle - 4.0).abs() < 0.3, "middle width: {middle}");
    assert!(
        (middle - end).abs() < 0.5,
        "fineliner must not taper: {middle} vs {end}"
    );
}

#[test]
fn fixed_pen_sizes_differ_by_width() {
    let points = line_points(30.0, 1.5);
    let widths: Vec<f32> = pdfnotes_ink::StrokeSize::ALL
        .iter()
        .map(|size| {
            height_of(
                &stroke_outline(&stroke(
                    StrokeKind::FixedPen,
                    points.clone(),
                    Vec::new(),
                    pdfnotes_ink::StrokeStyle::fixed_pen(*size).width_pt,
                ))
                .vertices,
            )
        })
        .collect();
    assert!(widths[0] < widths[1] && widths[1] < widths[2], "{widths:?}");
}

/// A pen stroke that reverses direction (hairpin): the pen draws to the right
/// and then comes back to the left over the same path. At the turn the ribbon
/// must not fold over itself (the left rail crossing the right rail), which
/// shows up as kinks/spikes in the rendered stroke.
fn hairpin_points() -> Vec<InkPoint> {
    let mut points = Vec::new();
    for i in 0..=40 {
        points.push(p(
            20.0 + i as f32 * 2.0,
            50.0 + (i as f32 * 0.4).sin() * 2.0,
        ));
    }
    for i in (0..=40).rev() {
        points.push(p(
            20.0 + i as f32 * 2.0,
            54.0 + (i as f32 * 0.4).sin() * 2.0,
        ));
    }
    points
}

#[test]
fn a_reversing_pen_stroke_does_not_fold_its_rails() {
    let s = stroke(StrokeKind::Pen, hairpin_points(), Vec::new(), 2.2);
    let mesh = stroke_outline(&s);
    assert_valid_outline(&mesh);
    // The ribbon is a strip: the first 2 * count vertices are the (left,
    // right) rail pairs; the cap fan vertices follow (7 points per cap).
    let pairs = mesh.vertices.len() / 2 - 7;
    let mut folded = 0;
    for i in 0..pairs {
        let left = mesh.vertices[2 * i];
        let right = mesh.vertices[2 * i + 1];
        // Width must stay positive and bounded by the stroke width (plus
        // the narrow pen-lift taper at the very end).
        let width = left.distance_to(right);
        assert!(
            width > 0.05 && width < 4.0,
            "pair {i}: width {width} at ({:.1},{:.1})",
            left.x,
            left.y
        );
    }
    // The left/right rails must not cross: for consecutive pairs the signed
    // area of the quad (L_i, R_i, R_{i+1}, L_{i+1}) keeps its sign along the
    // strip (it may only pass through zero at the hairpin tip, but must not
    // flip to the opposite side repeatedly).
    let mut previous_sign = 0.0f32;
    for i in 0..pairs - 1 {
        let l0 = mesh.vertices[2 * i];
        let r0 = mesh.vertices[2 * i + 1];
        let l1 = mesh.vertices[2 * (i + 1)];
        // Cross product of the quad diagonals / area sign.
        let area = (r0.x - l0.x) * (l1.y - l0.y) - (r0.y - l0.y) * (l1.x - l0.x);
        let sign = area.signum();
        if sign != 0.0 && previous_sign != 0.0 && sign != previous_sign {
            folded += 1;
        }
        if sign != 0.0 {
            previous_sign = sign;
        }
    }
    assert!(
        folded <= 2,
        "the ribbon folds {folded} times at the direction reversal"
    );
}

#[test]
fn a_reversing_pen_stroke_stays_inside_its_bounds() {
    let points = hairpin_points();
    let s = stroke(StrokeKind::Pen, points.clone(), Vec::new(), 2.2);
    let mesh = stroke_outline(&s);
    let (min_x, min_y, max_x, max_y) = bounds(&mesh.vertices);
    // The stroke lives in x 20..100, y ~48..56; the outline must not shoot
    // out to the sides because of a folded rail.
    assert!(min_x > 15.0 && max_x < 105.0, "x bounds {min_x}..{max_x}");
    assert!(min_y > 44.0 && max_y < 60.0, "y bounds {min_y}..{max_y}");
}
