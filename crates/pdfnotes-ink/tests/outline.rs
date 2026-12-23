//! Tests for the variable-width stroke outline (Excalidraw-like ink rendering).

use pdfnotes_ink::outline::{Outline, pressures_for_stroke, stroke_outline};
use pdfnotes_ink::{InkPoint, Stroke, StrokeId, StrokeStyle};

fn p(x: f32, y: f32) -> InkPoint {
    InkPoint::new(x, y)
}

fn stroke(points: Vec<InkPoint>, pressures: Vec<f32>, width_pt: f32) -> Stroke {
    Stroke {
        id: StrokeId::new(1),
        page: 0,
        style: StrokeStyle {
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

// --- pressure simulation ----------------------------------------------------

#[test]
fn pressures_for_stroke_match_point_count_and_stay_in_range() {
    for count in [1, 2, 3, 10] {
        let points: Vec<InkPoint> = (0..count).map(|i| p(i as f32 * 3.0, 0.0)).collect();
        let pressures = pressures_for_stroke(&points, 2.2);
        assert_eq!(pressures.len(), count);
        for pressure in pressures {
            assert!(pressure.is_finite(), "{pressure}");
            assert!((0.2..=1.0).contains(&pressure), "{pressure}");
        }
    }
    assert!(pressures_for_stroke(&[], 2.2).is_empty());
}

#[test]
fn dense_samples_produce_higher_pressure_than_sparse_ones() {
    let dense = pressures_for_stroke(&line_points(60.0, 1.0), 2.2);
    let sparse = pressures_for_stroke(&line_points(60.0, 6.0), 2.2);

    let mean = |values: &[f32]| values.iter().sum::<f32>() / values.len() as f32;
    assert!(
        mean(&dense) > mean(&sparse),
        "dense {} vs sparse {}",
        mean(&dense),
        mean(&sparse)
    );
}

#[test]
fn pressures_taper_at_start_and_end() {
    let pressures = pressures_for_stroke(&line_points(60.0, 1.5), 2.2);
    let middle = pressures[pressures.len() / 2];

    assert!(
        pressures[0] < middle,
        "start {} vs middle {middle}",
        pressures[0]
    );
    assert!(
        pressures[pressures.len() - 1] < middle,
        "end {} vs middle {middle}",
        pressures[pressures.len() - 1]
    );
}

// --- outline geometry -------------------------------------------------------

#[test]
fn a_single_point_becomes_a_disc() {
    let mesh = stroke_outline(&stroke(vec![p(10.0, 20.0)], vec![1.0], 4.0));

    assert!(mesh.triangles.len() >= 8, "disc needs enough segments");
    assert!(mesh.triangles.len() <= 16);
    for vertex in &mesh.vertices {
        let distance = vertex.distance_to(p(10.0, 20.0));
        assert!(
            (distance - 2.0).abs() < 1e-3,
            "vertex {vertex:?} r={distance}"
        );
    }
    assert!(
        mesh.triangles
            .iter()
            .all(|tri| tri.iter().all(|&i| (i as usize) < mesh.vertices.len()))
    );
}

#[test]
fn a_straight_line_becomes_a_round_capped_ribbon() {
    let mesh = stroke_outline(&stroke(
        vec![p(0.0, 0.0), p(50.0, 0.0)],
        vec![1.0, 1.0],
        4.0,
    ));
    let (min_x, min_y, max_x, max_y) = bounds(&mesh.vertices);

    // Half width 2: extends one radius beyond both endpoints and sideways.
    assert!((min_x + 2.0).abs() < 0.05, "min_x {min_x}");
    assert!((max_x - 52.0).abs() < 0.05, "max_x {max_x}");
    assert!((min_y + 2.0).abs() < 0.05, "min_y {min_y}");
    assert!((max_y - 2.0).abs() < 0.05, "max_y {max_y}");
    assert!(!mesh.triangles.is_empty());
    assert!(mesh.vertices.len() >= 8);
}

#[test]
fn thicker_pressure_produces_a_wider_ribbon() {
    let points = line_points(40.0, 2.0);
    let heavy = stroke_outline(&stroke(points.clone(), vec![1.0; points.len()], 4.0));
    let light = stroke_outline(&stroke(points.clone(), vec![0.3; points.len()], 4.0));

    let heavy_width = bounds(&heavy.vertices).3 - bounds(&heavy.vertices).1;
    let light_width = bounds(&light.vertices).3 - bounds(&light.vertices).1;
    assert!(
        heavy_width > light_width * 1.3,
        "{heavy_width} vs {light_width}"
    );
    // Heavy pressure reaches the full base width, light one stays thinner.
    assert!((heavy_width - 4.0).abs() < 0.1, "{heavy_width}");
    assert!(light_width < 3.2, "{light_width}");
}

#[test]
fn synthetic_pressures_are_derived_when_none_are_stored() {
    let points = line_points(40.0, 1.5);
    let mesh = stroke_outline(&stroke(points, Vec::new(), 2.2));

    assert!(!mesh.triangles.is_empty());
    assert!(
        mesh.vertices
            .iter()
            .all(|v| v.x.is_finite() && v.y.is_finite())
    );
}

#[test]
fn vertical_curved_and_duplicate_points_stay_finite() {
    let vertical = stroke_outline(&stroke(
        vec![p(5.0, 0.0), p(5.0, 30.0)],
        vec![0.8, 0.8],
        2.2,
    ));
    let duplicate = stroke_outline(&stroke(vec![p(5.0, 5.0), p(5.0, 5.0)], vec![0.8, 0.8], 2.2));
    let curve = stroke_outline(&stroke(
        vec![p(0.0, 0.0), p(10.0, 5.0), p(20.0, 0.0), p(30.0, 5.0)],
        vec![0.6, 0.9, 0.9, 0.6],
        2.2,
    ));

    for mesh in [vertical, duplicate, curve] {
        assert!(
            mesh.triangles
                .iter()
                .all(|tri| tri.iter().all(|&i| (i as usize) < mesh.vertices.len()))
        );
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v.x.is_finite() && v.y.is_finite())
        );
        assert!(!mesh.triangles.is_empty());
    }
}

#[test]
fn outline_of_an_empty_stroke_is_empty() {
    let mesh: Outline = stroke_outline(&stroke(Vec::new(), Vec::new(), 2.2));

    assert!(mesh.vertices.is_empty());
    assert!(mesh.triangles.is_empty());
}

#[test]
fn outline_mesh_has_no_degenerate_triangles() {
    let points = line_points(30.0, 1.5);
    let mesh = stroke_outline(&stroke(points.clone(), vec![0.8; points.len()], 2.2));

    for triangle in &mesh.triangles {
        let a = mesh.vertices[triangle[0] as usize];
        let b = mesh.vertices[triangle[1] as usize];
        let c = mesh.vertices[triangle[2] as usize];
        let area = ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs();
        assert!(area > 1e-6, "degenerate triangle {triangle:?}");
    }
}
