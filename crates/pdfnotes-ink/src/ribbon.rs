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
                StrokeKind::Pen | StrokeKind::Highlighter => 1.0,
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
                StrokeKind::Highlighter => 1.0,
            };
            let radius = (base_radius * pressure_factor * taper).max(MIN_RADIUS_PT);
            RailSample { point, radius }
        })
        .collect();

    let count = samples.len();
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
            (1.0, 0.0)
        };
        let (nx, ny) = (-ty, tx);
        let sample = &samples[index];
        left.push(InkPoint::new(
            sample.point.x + nx * sample.radius,
            sample.point.y + ny * sample.radius,
        ));
        right.push(InkPoint::new(
            sample.point.x - nx * sample.radius,
            sample.point.y - ny * sample.radius,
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
