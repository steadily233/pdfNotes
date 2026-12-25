//! GoodNotes-style ink ribbon geometry.
//!
//! Turns the sampled centerline of a [`Stroke`] into a smooth, variable-width
//! ribbon optimized for handwriting:
//!
//! * the centerline is smoothed with a Catmull-Rom spline and sampled densely
//!   (no polygonal corners),
//! * a pen stroke keeps an almost constant ballpoint width, with a gentle
//!   touch-down ramp at the start and a pen-lift taper at the end; real stylus
//!   pressure modulates the width when available,
//! * a highlighter has a constant width,
//! * both ends are rounded.
//!
//! The result is exposed as a structured [`RibbonShape`]; [`crate::outline`]
//! turns it into a triangle mesh (for the live stroke preview) and into a
//! closed fill polygon (for nonzero-winding rasterization of the committed ink
//! layer).

use crate::geometry::InkPoint;
use crate::stroke::{Stroke, StrokeKind};

/// Spacing between sampled points along the smoothed centerline (pt).
const SAMPLE_SPACING_PT: f32 = 1.25;
/// Length of the touch-down ramp at the stroke start (pt).
const TAPER_START_PT: f32 = 1.5;
/// Length of the pen-lift ramp at the stroke end (pt).
const TAPER_END_PT: f32 = 6.0;
/// Width factor at the very start of a pen stroke.
const TAPER_START_MIN: f32 = 0.65;
/// Width factor at the very end of a pen stroke (pen lifting off).
const TAPER_END_MIN: f32 = 0.3;
/// Semicircle segments for each round cap.
const CAP_SEGMENTS: usize = 8;
/// Segments of the disc drawn for a single tap.
const DOT_SEGMENTS: usize = 20;
/// Width factor at pressure 0 for a pen with real pressure input.
const PRESSURE_MIN_FACTOR: f32 = 0.65;
/// Smallest radius a stroke can shrink to (keeps geometry valid).
const MIN_RADIUS_PT: f32 = 0.08;

/// Structured outline of one stroke in page coordinates.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RibbonShape {
    /// A single tap: filled disc (closed ring around `center`).
    Dot {
        /// Circle centre.
        center: InkPoint,
        /// Ring points (one full turn, no duplicate closing point).
        ring: Vec<InkPoint>,
    },
    /// A ribbon: paired left/right rails (same length) plus cap interiors.
    Ribbon {
        /// Left rail, start to end.
        left: Vec<InkPoint>,
        /// Right rail, start to end.
        right: Vec<InkPoint>,
        /// Interior points of the round start cap (from right rail to left).
        start_cap: Vec<InkPoint>,
        /// Interior points of the round end cap (from left rail to right).
        end_cap: Vec<InkPoint>,
    },
}

/// One smoothed centerline sample with its local width radius.
struct RailSample {
    point: InkPoint,
    radius: f32,
}

/// Builds the ribbon geometry of `stroke`.
pub(crate) fn build_ribbon(stroke: &Stroke) -> RibbonShape {
    let points = &stroke.points;
    if points.is_empty() {
        return RibbonShape::Ribbon {
            left: Vec::new(),
            right: Vec::new(),
            start_cap: Vec::new(),
            end_cap: Vec::new(),
        };
    }

    let has_pressures = !stroke.pressures.is_empty() && stroke.pressures.len() == points.len();
    let pressure_at = |index: usize| -> f32 {
        if has_pressures {
            stroke.pressures[index].clamp(0.0, 1.0)
        } else {
            1.0
        }
    };

    // Hard-cornered polylines (shapes): straight segments, full width to the
    // corners, miter joins, no smoothing and no taper.
    if stroke.sharp {
        return build_sharp_ribbon(points, stroke.style.width_pt * 0.5);
    }

    let centerline = sample_centerline(points, &pressure_at);
    if centerline.len() < 2 {
        // Degenerate input (single point or all points identical): a dot.
        let center = points[0];
        let radius = (stroke.style.width_pt * 0.5).max(MIN_RADIUS_PT);
        return dot(center, radius);
    }

    let total_arc = centerline[centerline.len() - 1].2;
    let base_radius = stroke.style.width_pt * 0.5;
    let samples: Vec<RailSample> = centerline
        .iter()
        .map(|&(point, pressure, arc)| {
            let pressure_factor = match stroke.style.kind {
                StrokeKind::Pen if has_pressures => {
                    PRESSURE_MIN_FACTOR + (1.0 - PRESSURE_MIN_FACTOR) * pressure
                }
                StrokeKind::Pen | StrokeKind::Highlighter | StrokeKind::FixedPen => 1.0,
            };
            let taper = match stroke.style.kind {
                StrokeKind::Pen => {
                    let start = if arc < TAPER_START_PT {
                        smoothstep(arc / TAPER_START_PT)
                    } else {
                        1.0
                    };
                    let remaining = (total_arc - arc).max(0.0);
                    let end = if remaining < TAPER_END_PT {
                        smoothstep(remaining / TAPER_END_PT)
                    } else {
                        1.0
                    };
                    let start_factor = TAPER_START_MIN + (1.0 - TAPER_START_MIN) * start;
                    let end_factor = TAPER_END_MIN + (1.0 - TAPER_END_MIN) * end;
                    start_factor.min(end_factor)
                }
                StrokeKind::Highlighter | StrokeKind::FixedPen => 1.0,
            };
            let radius = (base_radius * pressure_factor * taper).max(MIN_RADIUS_PT);
            RailSample { point, radius }
        })
        .collect();

    let count = samples.len();
    // Curvature limit: the inner rail of a turn has radius `rho - r`, so when
    // the local turn is tighter than the stroke radius the rail would fold
    // over itself (visible kinks when the pen reverses direction). The
    // effective radius is clamped to just below the local curvature radius.
    //
    // The curvature radius is measured over a window of samples (3 pt to each
    // side, the circumscribed circle of the three points): a single-sample
    // corner angle misses a smooth but very tight U-turn whose turning is
    // spread over several samples. The minimum over the neighbourhood is
    // propagated outwards so the radius shrinks smoothly into the turn.
    let curvature_radius_at = |index: usize| -> f32 {
        const CURVATURE_WINDOW_PT: f32 = 1.5;
        let current = samples[index].point;
        // Nearest sample at least the window length before/after.
        let mut before = index;
        while before > 0
            && samples[index].point.distance_to(samples[before - 1].point) < CURVATURE_WINDOW_PT
        {
            before -= 1;
        }
        let mut after = index;
        while after + 1 < count
            && samples[index].point.distance_to(samples[after + 1].point) < CURVATURE_WINDOW_PT
        {
            after += 1;
        }
        if before == index || after == index {
            return f32::INFINITY;
        }
        let a = samples[before].point;
        let b = samples[after].point;
        let ab = a.distance_to(b);
        let bc = b.distance_to(current);
        let ca = current.distance_to(a);
        let cross = (b.x - a.x) * (current.y - a.y) - (b.y - a.y) * (current.x - a.x);
        if cross.abs() <= 1e-6 {
            return f32::INFINITY;
        }
        // Circumradius of the triangle a, current, b.
        (ab * bc * ca) / (2.0 * cross.abs())
    };
    let raw_curvature: Vec<f32> = (0..count).map(curvature_radius_at).collect();
    // Propagate the tightest turn over a small neighbourhood so the width
    // narrows smoothly into the bend.
    let curvature_limit: Vec<f32> = (0..count)
        .map(|index| {
            let from = index.saturating_sub(3);
            let to = (index + 3).min(count - 1);
            raw_curvature[from..=to]
                .iter()
                .copied()
                .fold(f32::INFINITY, f32::min)
        })
        .collect();

    let mut left = Vec::with_capacity(count);
    let mut right = Vec::with_capacity(count);
    let mut tangents = Vec::with_capacity(count);
    let mut normals = Vec::with_capacity(count);

    for index in 0..count {
        let previous = samples[index.saturating_sub(1)].point;
        let next = samples[(index + 1).min(count - 1)].point;
        let dx = next.x - previous.x;
        let dy = next.y - previous.y;
        let length = dx.hypot(dy);
        let (tx, ty) = if length > 1e-6 {
            (dx / length, dy / length)
        } else {
            // Degenerate tangent (the pen reversed exactly on the spot): use
            // the direction towards the next sample so the normal stays
            // consistent with the travel direction.
            let (ex, ey) = (
                samples[(index + 1).min(count - 1)].point.x - samples[index].point.x,
                samples[(index + 1).min(count - 1)].point.y - samples[index].point.y,
            );
            let e = ex.hypot(ey);
            if e > 1e-6 {
                (ex / e, ey / e)
            } else {
                (1.0, 0.0)
            }
        };
        let (nx, ny) = (-ty, tx);
        let sample = &samples[index];
        let radius = sample.radius.min(curvature_limit[index] * 0.85);
        left.push(InkPoint::new(
            sample.point.x + nx * radius,
            sample.point.y + ny * radius,
        ));
        right.push(InkPoint::new(
            sample.point.x - nx * radius,
            sample.point.y - ny * radius,
        ));
        tangents.push((tx, ty));
        normals.push((nx, ny));
    }

    // Start cap: from the right rail (-n) around the back (-t) to the left rail.
    let r0 = samples[0].radius;
    let (n0x, n0y) = normals[0];
    let (t0x, t0y) = tangents[0];
    let start_center = samples[0].point;
    let mut start_cap = Vec::with_capacity(CAP_SEGMENTS - 1);
    for step in 1..CAP_SEGMENTS {
        let angle = std::f32::consts::PI * step as f32 / CAP_SEGMENTS as f32;
        let (sin, cos) = angle.sin_cos();
        start_cap.push(InkPoint::new(
            start_center.x + (-n0x * cos - t0x * sin) * r0,
            start_center.y + (-n0y * cos - t0y * sin) * r0,
        ));
    }

    // End cap: from the left rail (+n) around the front (+t) to the right rail.
    let last = count - 1;
    let r1 = samples[last].radius;
    let (n1x, n1y) = normals[last];
    let (t1x, t1y) = tangents[last];
    let end_center = samples[last].point;
    let mut end_cap = Vec::with_capacity(CAP_SEGMENTS - 1);
    for step in 1..CAP_SEGMENTS {
        let angle = std::f32::consts::PI * step as f32 / CAP_SEGMENTS as f32;
        let (sin, cos) = angle.sin_cos();
        end_cap.push(InkPoint::new(
            end_center.x + (n1x * cos + t1x * sin) * r1,
            end_center.y + (n1y * cos + t1y * sin) * r1,
        ));
    }

    RibbonShape::Ribbon {
        left,
        right,
        start_cap,
        end_cap,
    }
}

/// Builds a sharp-cornered ribbon for a polyline: every segment is straight,
/// the width is constant up to the corners, corners use miter joins (the
/// corner point is the intersection of the offset lines, clamped so very
/// sharp angles do not grow without bound) and the ends are capped.
///
/// The outline is still a simple strip (paired left/right rails), so crossings
/// and loops rasterize correctly.
fn build_sharp_ribbon(points: &[InkPoint], radius: f32) -> RibbonShape {
    let radius = radius.max(MIN_RADIUS_PT);
    if points.len() < 2 {
        return dot(points[0], radius);
    }

    // Merge consecutive duplicate points.
    let mut cleaned: Vec<InkPoint> = Vec::with_capacity(points.len());
    for point in points {
        if cleaned
            .last()
            .is_none_or(|last: &InkPoint| last.distance_to(*point) > 1e-4)
        {
            cleaned.push(*point);
        }
    }
    if cleaned.len() < 2 {
        return dot(cleaned[0], radius);
    }

    let count = cleaned.len();
    let mut left = Vec::with_capacity(count);
    let mut right = Vec::with_capacity(count);

    for index in 0..count {
        let point = cleaned[index];
        let (nx, ny) = if index == 0 {
            let dir = unit_dir(cleaned[0], cleaned[1]);
            (-dir.1, dir.0)
        } else if index == count - 1 {
            let dir = unit_dir(cleaned[count - 2], cleaned[count - 1]);
            (-dir.1, dir.0)
        } else {
            let dir_in = unit_dir(cleaned[index - 1], cleaned[index]);
            let dir_out = unit_dir(cleaned[index], cleaned[index + 1]);
            let n_in = (-dir_in.1, dir_in.0);
            let n_out = (-dir_out.1, dir_out.0);
            let (mut mx, mut my) = (n_in.0 + n_out.0, n_in.1 + n_out.1);
            let length = mx.hypot(my);
            if length < 1e-4 {
                // 180-degree reversal: fall back to the incoming normal.
                n_in
            } else {
                mx /= length;
                my /= length;
                // Miter length: 1 / cos(half angle).
                let cos_half = mx * n_in.0 + my * n_in.1;
                let miter = (1.0 / cos_half.max(0.35)).min(2.5);
                (mx * miter, my * miter)
            }
        };
        left.push(InkPoint::new(point.x + nx * radius, point.y + ny * radius));
        right.push(InkPoint::new(point.x - nx * radius, point.y - ny * radius));
    }

    // Butt caps: the rails end at the first/last point (no round caps for
    // geometric shapes; the corner points already carry the full width).
    RibbonShape::Ribbon {
        left,
        right,
        start_cap: Vec::new(),
        end_cap: Vec::new(),
    }
}

/// Unit direction from `a` to `b` (fallback `(1, 0)` for zero-length).
fn unit_dir(a: InkPoint, b: InkPoint) -> (f32, f32) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let length = dx.hypot(dy);
    if length <= 1e-6 {
        (1.0, 0.0)
    } else {
        (dx / length, dy / length)
    }
}

/// Smooths and resamples the centerline with a Catmull-Rom spline.
///
/// Returns `(point, pressure, arc_length)` triples. Original sample points are
/// kept exactly at the segment boundaries; interior points are interpolated at
/// roughly [`SAMPLE_SPACING_PT`] spacing.
fn sample_centerline(
    points: &[InkPoint],
    pressure_at: &impl Fn(usize) -> f32,
) -> Vec<(InkPoint, f32, f32)> {
    let count = points.len();
    let mut out = Vec::with_capacity(count * 2);
    let mut arc = 0.0f32;
    let mut last_point = points[0];
    out.push((points[0], pressure_at(0), 0.0));

    for index in 0..count - 1 {
        let p0 = if index == 0 {
            points[0]
        } else {
            points[index - 1]
        };
        let p1 = points[index];
        let p2 = points[index + 1];
        let p3 = if index + 2 < count {
            points[index + 2]
        } else {
            points[count - 1]
        };
        let distance = p1.distance_to(p2);
        let steps = ((distance / SAMPLE_SPACING_PT).ceil() as usize).max(1);
        let pressure1 = pressure_at(index);
        let pressure2 = pressure_at(index + 1);
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let point = if step == steps {
                p2
            } else {
                catmull_rom(p0, p1, p2, p3, t)
            };
            let delta = last_point.distance_to(point);
            if delta < 1e-4 {
                continue;
            }
            arc += delta;
            last_point = point;
            out.push((point, pressure1 + (pressure2 - pressure1) * t, arc));
        }
    }
    out
}

/// Catmull-Rom spline point between `p1` and `p2` at parameter `t` in `0..=1`.
fn catmull_rom(p0: InkPoint, p1: InkPoint, p2: InkPoint, p3: InkPoint, t: f32) -> InkPoint {
    let t2 = t * t;
    let t3 = t2 * t;
    let x = 0.5
        * (2.0 * p1.x
            + (-p0.x + p2.x) * t
            + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
            + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
    let y = 0.5
        * (2.0 * p1.y
            + (-p0.y + p2.y) * t
            + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
            + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
    InkPoint::new(x, y)
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn dot(center: InkPoint, radius: f32) -> RibbonShape {
    let ring = (0..DOT_SEGMENTS)
        .map(|index| {
            let angle = std::f32::consts::TAU * index as f32 / DOT_SEGMENTS as f32;
            InkPoint::new(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            )
        })
        .collect();
    RibbonShape::Dot { center, ring }
}
