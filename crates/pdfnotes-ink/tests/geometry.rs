//! Tests for the pure geometry helpers used by hit testing and the lasso tool.

use pdfnotes_core::PageSize;
use pdfnotes_ink::InkPoint;
use pdfnotes_ink::geometry::{
    distance_to_segment, point_in_polygon, polyline_hits_capsule, segments_intersect,
};

fn p(x: f32, y: f32) -> InkPoint {
    InkPoint::new(x, y)
}

#[test]
fn point_distance_is_euclidean() {
    assert!((p(0.0, 0.0).distance_to(p(3.0, 4.0)) - 5.0).abs() < 1e-5);
    assert_eq!(p(2.0, 2.0).distance_to(p(2.0, 2.0)), 0.0);
}

#[test]
fn points_can_be_clamped_to_a_page() {
    let page = PageSize::new(200.0, 400.0).unwrap();

    assert_eq!(p(-5.0, 500.0).clamped(page), p(0.0, 400.0));
    assert_eq!(p(50.0, 60.0).clamped(page), p(50.0, 60.0));
    assert_eq!(p(250.0, -1.0).clamped(page), p(200.0, 0.0));
}

#[test]
fn distance_to_segment_handles_endpoints_and_projection() {
    let a = p(0.0, 0.0);
    let b = p(10.0, 0.0);

    assert!((distance_to_segment(p(5.0, 3.0), a, b) - 3.0).abs() < 1e-5);
    assert!((distance_to_segment(p(-4.0, 3.0), a, b) - 5.0).abs() < 1e-5);
    assert!((distance_to_segment(p(13.0, 4.0), a, b) - 5.0).abs() < 1e-5);
    assert!((distance_to_segment(p(5.0, 0.0), a, b)).abs() < 1e-5);
    // Degenerate segment (a == b).
    assert!((distance_to_segment(p(3.0, 4.0), a, a) - 5.0).abs() < 1e-5);
}

#[test]
fn point_in_polygon_for_convex_and_concave_shapes() {
    let square = [p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)];

    assert!(point_in_polygon(p(5.0, 5.0), &square));
    assert!(!point_in_polygon(p(15.0, 5.0), &square));
    assert!(!point_in_polygon(p(-1.0, -1.0), &square));

    // U-shape: (0,0)-(10,0)-(10,10)-(7,10)-(7,3)-(3,3)-(3,10)-(0,10)
    let u_shape = [
        p(0.0, 0.0),
        p(10.0, 0.0),
        p(10.0, 10.0),
        p(7.0, 10.0),
        p(7.0, 3.0),
        p(3.0, 3.0),
        p(3.0, 10.0),
        p(0.0, 10.0),
    ];
    assert!(point_in_polygon(p(5.0, 1.0), &u_shape));
    assert!(!point_in_polygon(p(5.0, 7.0), &u_shape));
    assert!(point_in_polygon(p(1.5, 7.0), &u_shape));

    assert!(!point_in_polygon(p(5.0, 5.0), &[]));
    assert!(!point_in_polygon(p(5.0, 5.0), &square[..2]));
}

#[test]
fn segments_intersect_detects_crossings_and_touching() {
    assert!(segments_intersect(
        p(0.0, 0.0),
        p(10.0, 10.0),
        p(0.0, 10.0),
        p(10.0, 0.0)
    ));
    assert!(segments_intersect(
        p(0.0, 0.0),
        p(10.0, 0.0),
        p(10.0, 0.0),
        p(10.0, 10.0)
    ));
    assert!(!segments_intersect(
        p(0.0, 0.0),
        p(10.0, 0.0),
        p(0.0, 1.0),
        p(10.0, 1.0)
    ));
    assert!(!segments_intersect(
        p(0.0, 0.0),
        p(10.0, 0.0),
        p(11.0, 0.0),
        p(11.0, 10.0)
    ));
}

#[test]
fn capsule_hit_test_matches_points_and_segments() {
    let polyline = [p(0.0, 0.0), p(100.0, 0.0)];

    // Point eraser directly on the line.
    assert!(polyline_hits_capsule(
        &polyline,
        p(50.0, 5.0),
        p(50.0, 5.0),
        8.0
    ));
    // Point eraser far away.
    assert!(!polyline_hits_capsule(
        &polyline,
        p(50.0, 20.0),
        p(50.0, 20.0),
        8.0
    ));
    // A fast drag that jumps completely over the line still hits it: the
    // capsule covers the whole swept segment.
    assert!(polyline_hits_capsule(
        &polyline,
        p(50.0, -50.0),
        p(50.0, 50.0),
        8.0
    ));
    // A drag parallel but far away misses.
    assert!(!polyline_hits_capsule(
        &polyline,
        p(0.0, -50.0),
        p(100.0, -50.0),
        8.0
    ));
    // Touching the radius boundary counts as a hit.
    assert!(polyline_hits_capsule(
        &polyline,
        p(50.0, 7.9),
        p(50.0, 7.9),
        8.0
    ));
    // Single-point polyline (a dot).
    assert!(polyline_hits_capsule(
        &[p(10.0, 10.0)],
        p(10.0, 30.0),
        p(10.0, 10.0),
        8.0
    ));
    assert!(!polyline_hits_capsule(
        &[p(10.0, 10.0)],
        p(30.0, 30.0),
        p(30.0, 40.0),
        8.0
    ));
    // Empty polyline never hits.
    assert!(!polyline_hits_capsule(&[], p(0.0, 0.0), p(10.0, 10.0), 8.0));
}
