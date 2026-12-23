//! Tests for stroke stabilization (input smoothing) and curve smoothing.

use pdfnotes_ink::smoothing::{
    CATCH_UP_DISTANCE_PT, DEFAULT_STABILIZER_STRENGTH, MAX_STABILIZER_STRENGTH, Stabilizer,
    smooth_stroke,
};
use pdfnotes_ink::{InkPoint, StrokeSize, StrokeStyle};

fn p(x: f32, y: f32) -> InkPoint {
    InkPoint::new(x, y)
}

// --- stabilizer -------------------------------------------------------------

#[test]
fn stabilizer_passes_the_first_point_through() {
    let mut stabilizer = Stabilizer::new(0.5);

    assert_eq!(stabilizer.push(p(10.0, 20.0)), p(10.0, 20.0));
    assert_eq!(stabilizer.strength(), 0.5);
}

#[test]
fn zero_strength_passes_all_points_through() {
    let mut stabilizer = Stabilizer::new(0.0);

    for point in [p(0.0, 0.0), p(10.0, 5.0), p(-3.0, 8.0)] {
        assert_eq!(stabilizer.push(point), point);
    }
}

#[test]
fn stabilizer_reduces_high_frequency_jitter() {
    let mut stabilizer = Stabilizer::new(0.5);
    let raw: [f32; 6] = [100.0, 104.0, 96.0, 104.0, 96.0, 104.0];
    let mut raw_deviation: f32 = 0.0;
    let mut stabilized_deviation: f32 = 0.0;

    for x in raw {
        raw_deviation = raw_deviation.max((x - 100.0).abs());
        let out = stabilizer.push(p(x, 0.0));
        stabilized_deviation = stabilized_deviation.max((out.x - 100.0).abs());
    }

    assert!(
        stabilized_deviation < raw_deviation * 0.75,
        "{stabilized_deviation} vs {raw_deviation}"
    );
    assert!(
        stabilized_deviation > 0.0,
        "stabilizer should still follow the input"
    );
}

#[test]
fn stabilizer_follows_steady_motion_with_bounded_lag() {
    let mut stabilizer = Stabilizer::new(0.5);
    let mut previous = f32::NEG_INFINITY;
    let mut last_raw = 0.0;

    for step in 0..12 {
        let raw = step as f32 * 10.0;
        let out = stabilizer.push(p(raw, 0.0));
        assert!(out.x >= previous, "output must not move backwards: {out:?}");
        assert!(
            out.x <= raw + 1e-4,
            "output must not overshoot the input: {out:?}"
        );
        previous = out.x;
        last_raw = raw;
    }

    let lag = last_raw - previous;
    assert!(lag > 0.0, "stabilizer lags slightly behind the pen: {lag}");
    assert!(
        lag <= 10.0,
        "lag must stay bounded by one sample step: {lag}"
    );
}

#[test]
fn stabilizer_strength_is_clamped_to_the_supported_range() {
    assert_eq!(Stabilizer::new(5.0).strength(), MAX_STABILIZER_STRENGTH);
    assert_eq!(Stabilizer::new(-1.0).strength(), 0.0);
    assert_eq!(
        Stabilizer::new(f32::NAN).strength(),
        DEFAULT_STABILIZER_STRENGTH
    );
}

#[test]
fn reset_makes_the_next_push_pass_through_again() {
    let mut stabilizer = Stabilizer::new(0.5);
    stabilizer.push(p(0.0, 0.0));
    stabilizer.push(p(100.0, 0.0));

    stabilizer.reset();

    assert_eq!(stabilizer.push(p(7.0, 8.0)), p(7.0, 8.0));
}

// --- smooth_stroke ----------------------------------------------------------

#[test]
fn short_strokes_are_left_untouched() {
    assert_eq!(smooth_stroke(&[]), Vec::new());
    assert_eq!(smooth_stroke(&[p(1.0, 2.0)]), vec![p(1.0, 2.0)]);
    let two = [p(0.0, 0.0), p(10.0, 5.0)];
    assert_eq!(smooth_stroke(&two), two.to_vec());
}

#[test]
fn smoothing_keeps_endpoints_and_stays_inside_the_bounds() {
    let input = [p(0.0, 0.0), p(50.0, 0.0), p(50.0, 50.0)];
    let smoothed = smooth_stroke(&input);

    assert_eq!(smoothed.first(), input.first());
    assert_eq!(smoothed.last(), input.last());
    assert!(
        smoothed.len() > input.len(),
        "smoothing should refine the polyline"
    );
    for point in &smoothed {
        assert!((0.0..=50.0).contains(&point.x), "{point:?}");
        assert!((0.0..=50.0).contains(&point.y), "{point:?}");
    }
}

#[test]
fn smoothing_keeps_a_straight_line_straight() {
    let input = [p(0.0, 0.0), p(50.0, 0.0), p(100.0, 0.0)];
    let smoothed = smooth_stroke(&input);

    for point in &smoothed {
        assert!(point.y.abs() < 1e-4, "{point:?}");
        assert!((0.0..=100.0).contains(&point.x), "{point:?}");
    }
}

fn max_turn_degrees(points: &[InkPoint]) -> f32 {
    let mut max_turn: f32 = 0.0;
    for triple in points.windows(3) {
        let (a, b, c) = (triple[0], triple[1], triple[2]);
        let v1 = (b.x - a.x, b.y - a.y);
        let v2 = (c.x - b.x, c.y - b.y);
        let len1 = (v1.0 * v1.0 + v1.1 * v1.1).sqrt();
        let len2 = (v2.0 * v2.0 + v2.1 * v2.1).sqrt();
        if len1 < 1e-6 || len2 < 1e-6 {
            continue;
        }
        let cos = ((v1.0 * v2.0 + v1.1 * v2.1) / (len1 * len2)).clamp(-1.0, 1.0);
        let turn = cos.acos().to_degrees();
        max_turn = max_turn.max(turn);
    }
    max_turn
}

#[test]
fn smoothing_rounds_sharp_corners() {
    // 90 degree corner.
    let input = [p(0.0, 0.0), p(100.0, 0.0), p(100.0, 100.0)];
    assert!((max_turn_degrees(&input) - 90.0).abs() < 1e-3);

    let smoothed = smooth_stroke(&input);

    let turn = max_turn_degrees(&smoothed);
    assert!(turn < 30.0, "corner still too sharp: {turn} degrees");
}

// --- stroke sizes -----------------------------------------------------------

#[test]
fn three_sizes_are_ordered_for_pen_and_highlighter() {
    for style in [StrokeStyle::pen, StrokeStyle::highlighter] {
        let small = style(StrokeSize::Small).width_pt;
        let medium = style(StrokeSize::Medium).width_pt;
        let large = style(StrokeSize::Large).width_pt;
        assert!(small < medium && medium < large, "{small} {medium} {large}");
    }
    assert_eq!(StrokeStyle::pen(StrokeSize::Medium), StrokeStyle::PEN);
    assert_eq!(
        StrokeStyle::highlighter(StrokeSize::Medium),
        StrokeStyle::HIGHLIGHTER
    );
    assert_eq!(StrokeSize::Small.scale(), 0.6);
    assert_eq!(StrokeSize::Medium.scale(), 1.0);
    assert_eq!(StrokeSize::Large.scale(), 1.8);
}

#[test]
fn default_strength_is_a_gentle_filter() {
    assert_eq!(DEFAULT_STABILIZER_STRENGTH, 0.35);
}

#[test]
fn large_jumps_catch_up_immediately() {
    let mut stabilizer = Stabilizer::new(0.9);
    stabilizer.push(p(0.0, 0.0));
    // Small step -> lagging smoothed position.
    let small = stabilizer.push(p(6.0, 0.0));
    assert!(small.x < 6.0);
    // Jump beyond the catch-up threshold -> snaps to the raw pointer.
    let jump = p(CATCH_UP_DISTANCE_PT + 30.0, 0.0);
    assert_eq!(stabilizer.push(jump), jump);
}
