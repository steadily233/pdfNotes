//! A Rust port of [`perfect-freehand`](https://github.com/steveruizok/perfect-freehand),
//! the stroke-outline algorithm behind Excalidraw's freehand drawing.
//!
//! Given a sampled centerline it produces the stroke's outline as a *ribbon*
//! (paired left/right points plus rounded caps) with variable width driven by
//! (real or speed-simulated) pressure — the signature Excalidraw "ink" look.
//! Defaults match Excalidraw's freedraw tool: `thinning = 0.6`, `streamline =
//! 0.5`, `easeOutSine` easing, pressure simulated from velocity, no tapering.
//!
//! One deliberate deviation from upstream: the edge-thinning `smoothing`
//! filter is omitted, so `left` and `right` always stay paired. That lets the
//! outline be triangulated as a simple strip (fast, and correct even when a
//! stroke crosses itself) instead of relying on a self-intersecting polygon
//! and a nonzero-winding rasterizer that egui does not provide.

use crate::geometry::InkPoint;

/// Rate of change of simulated pressure (see [`simulate_pressure`]).
const RATE_OF_PRESSURE_CHANGE: f32 = 0.275;
/// PI with a tiny offset (mirrors the upstream constant to avoid artifacts).
const FIXED_PI: f32 = std::f32::consts::PI + 0.0001;
/// Segments of a rounded start cap.
const START_CAP_SEGMENTS: usize = 13;
/// Segments of a rounded end cap.
const END_CAP_SEGMENTS: usize = 29;
/// Segments of a rounded sharp-corner cap.
const CORNER_CAP_SEGMENTS: usize = 13;
/// Distance (points) from the end of the stroke within which samples are noise.
const END_NOISE_THRESHOLD: f32 = 3.0;
/// Minimum streamline interpolation factor.
const MIN_STREAMLINE_T: f32 = 0.15;
/// Range added to the streamline interpolation factor.
const STREAMLINE_T_RANGE: f32 = 0.85;
/// Minimum stroke radius (prevents invisible strokes).
const MIN_RADIUS: f32 = 0.01;
/// Default pressure of the first point (prevents "fat starts").
const DEFAULT_FIRST_PRESSURE: f32 = 0.25;
/// Default pressure of subsequent points without real pressure.
const DEFAULT_PRESSURE: f32 = 0.5;
/// Placeholder offset used for a single-point stroke.
const UNIT_OFFSET: (f32, f32) = (1.0, 1.0);

/// Excalidraw's freedraw `thinning` (how strongly pressure thins the line).
pub const THINNING: f32 = 0.6;
/// Excalidraw's default `streamline` (centerline interpolation).
pub const STREAMLINE: f32 = 0.5;

/// Options for one stroke outline.
#[derive(Debug, Clone, Copy)]
struct StrokeOptions {
    /// Base diameter of the stroke (see [`stroke_shape`] for the mapping).
    size: f32,
    thinning: f32,
    streamline: f32,
    simulate_pressure: bool,
    /// Treat the points as a completed stroke (snap the last point to the
    /// actual input and draw an end cap).
    last: bool,
}

/// A processed centerline point (see `getStrokePoints` upstream).
#[derive(Debug, Clone, Copy)]
struct StrokePoint {
    point: (f32, f32),
    pressure: f32,
    vector: (f32, f32),
    distance: f32,
    running_length: f32,
}

/// The structured outline of a stroke, ready to be triangulated as a strip.
#[derive(Debug, Clone, PartialEq)]
pub enum StrokeShape {
    /// A very short stroke drawn as a disc.
    Dot {
        /// Disc centre.
        center: (f32, f32),
        /// Disc outline (a closed ring around `center`).
        ring: Vec<(f32, f32)>,
    },
    /// A ribbon: paired `left`/`right` points (same length) plus rounded caps.
    Ribbon {
        /// Points on the left side of the centerline, start to end.
        left: Vec<(f32, f32)>,
        /// Points on the right side of the centerline, start to end.
        right: Vec<(f32, f32)>,
        /// Rounded start cap: from `right[0]` around to `left[0]`.
        start_cap: Vec<(f32, f32)>,
        /// Rounded end cap: from `left[last]` around to `right[last]`.
        end_cap: Vec<(f32, f32)>,
    },
}

/// Computes the structured outline of a stroke.
///
/// `width_pt` is the *nominal* visual width (the diameter at medium pressure);
/// `thinning` controls how much pressure thins the line (0.6 = pen, less for a
/// marker). When `pressures` is `None`, pressure is simulated from the drawing
/// speed; otherwise the provided per-point pressures (0..=1) are used.
pub fn stroke_shape(
    points: &[InkPoint],
    pressures: Option<&[f32]>,
    width_pt: f32,
    thinning: f32,
) -> StrokeShape {
    if points.is_empty() {
        return StrokeShape::Ribbon {
            left: Vec::new(),
            right: Vec::new(),
            start_cap: Vec::new(),
            end_cap: Vec::new(),
        };
    }
    // Map the nominal width onto perfect-freehand's `size`: with easeOutSine
    // easing and default pressure 0.5, the diameter equals `size / sqrt(2) *
    // 2`, so dividing by sqrt(2) makes the medium-pressure width ~= width_pt.
    let size = width_pt / std::f32::consts::SQRT_2;
    let simulate_pressure = pressures.is_none();
    let options = StrokeOptions {
        size,
        thinning,
        streamline: STREAMLINE,
        simulate_pressure,
        last: true,
    };

    let input = to_input_points(points, pressures);
    let stroke_points = get_stroke_points(&input, &options);
    get_stroke_outline(&stroke_points, &options)
}

/// Converts page points (+ optional pressures) into `[x, y, pressure]` triples.
fn to_input_points(points: &[InkPoint], pressures: Option<&[f32]>) -> Vec<(f32, f32, f32)> {
    points
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let pressure = match pressures {
                Some(values) if values.len() == points.len() => values[index].clamp(0.0, 1.0),
                _ if index == 0 => DEFAULT_FIRST_PRESSURE,
                _ => DEFAULT_PRESSURE,
            };
            (point.x, point.y, pressure)
        })
        .collect()
}

// --- vector helpers ---------------------------------------------------------

fn add(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    (a.0 + b.0, a.1 + b.1)
}

fn sub(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    (a.0 - b.0, a.1 - b.1)
}

fn mul(a: (f32, f32), n: f32) -> (f32, f32) {
    (a.0 * n, a.1 * n)
}

fn neg(a: (f32, f32)) -> (f32, f32) {
    (-a.0, -a.1)
}

fn per(a: (f32, f32)) -> (f32, f32) {
    (a.1, -a.0)
}

fn dpr(a: (f32, f32), b: (f32, f32)) -> f32 {
    a.0 * b.0 + a.1 * b.1
}

fn len(a: (f32, f32)) -> f32 {
    a.0.hypot(a.1)
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.1 - b.1).hypot(a.0 - b.0)
}

fn uni(a: (f32, f32)) -> (f32, f32) {
    let length = len(a);
    if length <= f32::EPSILON {
        (0.0, 0.0)
    } else {
        (a.0 / length, a.1 / length)
    }
}

fn lrp(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    add(a, mul(sub(b, a), t))
}

fn prj(a: (f32, f32), b: (f32, f32), c: f32) -> (f32, f32) {
    add(a, mul(b, c))
}

fn rot_around(a: (f32, f32), center: (f32, f32), r: f32) -> (f32, f32) {
    let (s, c) = r.sin_cos();
    let px = a.0 - center.0;
    let py = a.1 - center.1;
    (px * c - py * s + center.0, px * s + py * c + center.1)
}

// --- pressure ---------------------------------------------------------------

/// Speed-based pressure simulation (upstream `simulatePressure`).
fn simulate_pressure(prev_pressure: f32, distance: f32, size: f32) -> f32 {
    let speed = (distance / size).min(1.0);
    let rate = (1.0 - speed).min(1.0);
    (prev_pressure + (rate - prev_pressure) * (speed * RATE_OF_PRESSURE_CHANGE)).min(1.0)
}

/// Radius from pressure (upstream `getStrokeRadius` with `easeOutSine`).
fn stroke_radius(size: f32, thinning: f32, pressure: f32) -> f32 {
    let t = 0.5 - thinning * (0.5 - pressure);
    size * (t * std::f32::consts::PI / 2.0).sin()
}

// --- centerline -------------------------------------------------------------

/// Upstream `getStrokePoints`: interpolate (streamline) the centerline, skip
/// start noise, and attach per-point vectors, distances and running length.
fn get_stroke_points(input: &[(f32, f32, f32)], options: &StrokeOptions) -> Vec<StrokePoint> {
    if input.is_empty() {
        return Vec::new();
    }
    let t = MIN_STREAMLINE_T + (1.0 - options.streamline) * STREAMLINE_T_RANGE;

    // Normalize to `(x, y, pressure)` triples.
    let mut pts: Vec<(f32, f32, f32)> = input.to_vec();

    // Two-point strokes get extra interpolated points to avoid "dash" lines.
    if pts.len() == 2 {
        let last = pts[1];
        pts = pts[..1].to_vec();
        for i in 1..5 {
            pts.push((
                lrp((pts[0].0, pts[0].1), (last.0, last.1), i as f32 / 4.0).0,
                lrp((pts[0].0, pts[0].1), (last.0, last.1), i as f32 / 4.0).1,
                last.2,
            ));
        }
    }

    // Single-point strokes get a synthetic neighbour at a 1pt offset.
    if pts.len() == 1 {
        let (x, y, pressure) = pts[0];
        pts.push((x + UNIT_OFFSET.0, y + UNIT_OFFSET.1, pressure));
    }

    let first_pressure = if pts[0].2 >= 0.0 {
        pts[0].2
    } else {
        DEFAULT_FIRST_PRESSURE
    };
    let mut stroke_points = vec![StrokePoint {
        point: (pts[0].0, pts[0].1),
        pressure: first_pressure,
        vector: UNIT_OFFSET,
        distance: 0.0,
        running_length: 0.0,
    }];

    let mut has_reached_minimum_length = false;
    let mut running_length = 0.0;
    let mut prev = stroke_points[0];
    let max = pts.len() - 1;

    for (i, input_point) in pts.iter().enumerate().skip(1) {
        let point = if options.last && i == max {
            (input_point.0, input_point.1)
        } else {
            lrp(prev.point, (input_point.0, input_point.1), t)
        };

        if (point.0 - prev.point.0).abs() < 1e-6 && (point.1 - prev.point.1).abs() < 1e-6 {
            continue;
        }

        let distance = dist(point, prev.point);
        running_length += distance;

        if i < max && !has_reached_minimum_length {
            if running_length < options.size {
                continue;
            }
            has_reached_minimum_length = true;
        }

        let vector = uni(sub(prev.point, point));
        prev = StrokePoint {
            point,
            pressure: if input_point.2 >= 0.0 {
                input_point.2
            } else {
                DEFAULT_PRESSURE
            },
            vector,
            distance,
            running_length,
        };
        stroke_points.push(prev);
    }

    stroke_points[0].vector = stroke_points.get(1).map_or((0.0, 0.0), |sp| sp.vector);
    stroke_points
}

// --- outline ----------------------------------------------------------------

/// Upstream `getStrokeOutlinePoints`, restructured so `left`/`right` stay paired.
fn get_stroke_outline(points: &[StrokePoint], options: &StrokeOptions) -> StrokeShape {
    if points.is_empty() || options.size <= 0.0 {
        return StrokeShape::Ribbon {
            left: Vec::new(),
            right: Vec::new(),
            start_cap: Vec::new(),
            end_cap: Vec::new(),
        };
    }

    let total_length = points[points.len() - 1].running_length;

    let mut left_points: Vec<(f32, f32)> = Vec::new();
    let mut right_points: Vec<(f32, f32)> = Vec::new();

    let mut prev_pressure = compute_initial_pressure(points, options);
    let mut radius = stroke_radius(
        options.size,
        options.thinning,
        points[points.len() - 1].pressure,
    );
    let mut first_radius: Option<f32> = None;

    let mut prev_vector = points[0].vector;
    let mut is_prev_point_sharp_corner = false;

    for (i, stroke_point) in points.iter().enumerate() {
        let is_last_point = i == points.len() - 1;
        let (point, vector, distance, running_length) = (
            stroke_point.point,
            stroke_point.vector,
            stroke_point.distance,
            stroke_point.running_length,
        );
        let mut pressure = stroke_point.pressure;

        // Drop noise at the very end of the stroke.
        if !is_last_point && total_length - running_length < END_NOISE_THRESHOLD {
            continue;
        }

        if options.thinning > 0.0 {
            if options.simulate_pressure {
                pressure = simulate_pressure(prev_pressure, distance, options.size);
            }
            radius = stroke_radius(options.size, options.thinning, pressure);
        } else {
            radius = options.size / 2.0;
        }

        if first_radius.is_none() {
            first_radius = Some(radius);
        }
        radius = radius.max(MIN_RADIUS);

        // Sharp-corner handling (direction reverses more than a right angle).
        let next_vector = if is_last_point {
            vector
        } else {
            points[i + 1].vector
        };
        let next_dpr = if is_last_point {
            1.0
        } else {
            dpr(vector, next_vector)
        };
        let prev_dpr = dpr(vector, prev_vector);

        let is_point_sharp_corner = prev_dpr < 0.0 && !is_prev_point_sharp_corner;
        let is_next_point_sharp_corner = next_dpr < 0.0;

        if is_point_sharp_corner || is_next_point_sharp_corner {
            let offset = mul(per(prev_vector), radius);
            let step = 1.0 / CORNER_CAP_SEGMENTS as f32;
            let mut t = 0.0;
            while t <= 1.0 {
                left_points.push(rot_around(sub(point, offset), point, FIXED_PI * t));
                right_points.push(rot_around(add(point, offset), point, FIXED_PI * -t));
                t += step;
            }
            if is_next_point_sharp_corner {
                is_prev_point_sharp_corner = true;
            }
            prev_pressure = pressure;
            prev_vector = vector;
            continue;
        }
        is_prev_point_sharp_corner = false;

        if is_last_point {
            let offset = mul(per(vector), radius);
            left_points.push(sub(point, offset));
            right_points.push(add(point, offset));
            prev_pressure = pressure;
            continue;
        }

        // Regular point: offset by the perpendicular of the lerped vector.
        let offset = mul(per(lrp(next_vector, vector, next_dpr)), radius);
        left_points.push(sub(point, offset));
        right_points.push(add(point, offset));

        prev_pressure = pressure;
        prev_vector = vector;
    }

    // Caps.
    let first_point = points[0].point;
    let last_point = if points.len() > 1 {
        points[points.len() - 1].point
    } else {
        add(points[0].point, UNIT_OFFSET)
    };
    if points.len() == 1 {
        return StrokeShape::Dot {
            center: first_point,
            ring: draw_dot(first_point, first_radius.unwrap_or(radius)),
        };
    }

    // Start cap (round): from right[0] around to left[0].
    let start_cap = right_points
        .first()
        .map(|right_start| draw_round_start_cap(first_point, *right_start, START_CAP_SEGMENTS))
        .unwrap_or_default();

    // End cap (round): from left[last] around to right[last].
    let direction = per(neg(points[points.len() - 1].vector));
    let end_cap = draw_round_end_cap(last_point, direction, radius, END_CAP_SEGMENTS);

    StrokeShape::Ribbon {
        left: left_points,
        right: right_points,
        start_cap,
        end_cap,
    }
}

/// Average of the first few points' pressure (prevents "fat starts").
fn compute_initial_pressure(points: &[StrokePoint], options: &StrokeOptions) -> f32 {
    let mut acc = points[0].pressure;
    for point in points.iter().take(10).skip(1) {
        let pressure = if options.simulate_pressure {
            simulate_pressure(acc, point.distance, options.size)
        } else {
            point.pressure
        };
        acc = (acc + pressure) / 2.0;
    }
    acc
}

/// A filled dot for very short strokes (returns a closed ring around `center`).
fn draw_dot(center: (f32, f32), radius: f32) -> Vec<(f32, f32)> {
    let offset_point = add(center, UNIT_OFFSET);
    let start = prj(center, uni(per(sub(center, offset_point))), -radius);
    let mut dot = Vec::new();
    let step = 1.0 / START_CAP_SEGMENTS as f32;
    let mut t = step;
    while t <= 1.0 {
        dot.push(rot_around(start, center, FIXED_PI * 2.0 * t));
        t += step;
    }
    dot
}

fn draw_round_start_cap(
    center: (f32, f32),
    right_point: (f32, f32),
    segments: usize,
) -> Vec<(f32, f32)> {
    let mut cap = Vec::new();
    let step = 1.0 / segments as f32;
    let mut t = step;
    while t <= 1.0 {
        cap.push(rot_around(right_point, center, FIXED_PI * t));
        t += step;
    }
    cap
}

fn draw_round_end_cap(
    center: (f32, f32),
    direction: (f32, f32),
    radius: f32,
    segments: usize,
) -> Vec<(f32, f32)> {
    let mut cap = Vec::new();
    let start = prj(center, direction, radius);
    let step = 1.0 / segments as f32;
    let mut t = step;
    while t < 1.0 {
        cap.push(rot_around(start, center, FIXED_PI * 3.0 * t));
        t += step;
    }
    cap
}
