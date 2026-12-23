//! Variable-width stroke outlines for natural ink rendering.
//!
//! Inspired by Excalidraw's `perfect-freehand` renderer: instead of stroking a
//! polyline with a constant width (which looks mechanical and angular because
//! of flat joins), a stroke is turned into a filled ribbon with round caps and
//! a width that follows the pen pressure. When no pressure data is stored, it
//! is simulated from the sampling speed: fast movement thins the line, slow
//! movement thickens it, and both ends taper slightly.

use crate::geometry::InkPoint;
use crate::stroke::{Stroke, StrokeKind};

/// Minimum simulated pressure (fast movement).
const MIN_PRESSURE: f32 = 0.25;
/// How strongly pressure modulates the width of a pen stroke.
const PEN_THINNING: f32 = 0.5;
/// How strongly pressure modulates the width of a highlighter stroke.
const HIGHLIGHTER_THINNING: f32 = 0.15;
/// Sample step (in multiples of the stroke width) at which pressure decays to
/// the minimum.
const PRESSURE_DISTANCE_FACTOR: f32 = 2.0;
/// Taper factor applied to the first and last sample.
const TAPER_EDGE: f32 = 0.75;
/// Taper factor applied to the second and second-to-last sample.
const TAPER_NEAR_EDGE: f32 = 0.9;
/// Number of segments used for each round cap.
const CAP_SEGMENTS: usize = 6;
/// Number of segments of the disc drawn for a single-point stroke.
const DISC_SEGMENTS: usize = 12;

/// Triangulated ink geometry of a stroke in page coordinates.
///
/// Vertices are in page points; triangles index into `vertices`. Painted as a
/// filled triangle mesh (works for concave ribbons, unlike convex polygons).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outline {
    /// Mesh vertices in page coordinates.
    pub vertices: Vec<InkPoint>,
    /// Triangles as indices into `vertices` (no degenerate triangles).
    pub triangles: Vec<[u32; 3]>,
}

/// Simulates per-point pressure (0..=1) from the spacing of consecutive
/// samples. Returns one pressure per input point (tapered at both ends,
/// smoothed along the stroke).
pub fn pressures_for_stroke(points: &[InkPoint], width_pt: f32) -> Vec<f32> {
    let count = points.len();
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![1.0];
    }

    let reference = width_pt.max(0.5) * PRESSURE_DISTANCE_FACTOR;
    let mut pressures = Vec::with_capacity(count);
    for index in 0..count {
        let step = if index + 1 < count {
            points[index].distance_to(points[index + 1])
        } else {
            points[index - 1].distance_to(points[index])
        };
        let pressure = (1.0 - step / reference).clamp(MIN_PRESSURE, 1.0);
        pressures.push(pressure);
    }

    // Light moving average to avoid single-sample spikes.
    let original = pressures.clone();
    for index in 0..count {
        let previous = original[index.saturating_sub(1)];
        let next = original[(index + 1).min(count - 1)];
        pressures[index] = (previous + 2.0 * original[index] + next) / 4.0;
    }

    // Taper both ends like a pen touching down and lifting off.
    for (index, pressure) in pressures.iter_mut().enumerate() {
        let distance_from_edge = index.min(count - 1 - index);
        let taper = match distance_from_edge {
            0 => TAPER_EDGE,
            1 => TAPER_NEAR_EDGE,
            _ => 1.0,
        };
        *pressure = (*pressure * taper).clamp(MIN_PRESSURE, 1.0);
    }
    pressures
}

/// Builds the triangulated ink outline of a stroke.
///
/// Uses the stroke's stored pressures when they match its points, otherwise
/// simulates them on the fly (e.g. for the live preview while drawing).
pub fn stroke_outline(stroke: &Stroke) -> Outline {
    let points = &stroke.points;
    let count = points.len();
    if count == 0 {
        return Outline::default();
    }

    let base_radius = stroke.style.width_pt / 2.0;
    let thinning = match stroke.style.kind {
        StrokeKind::Pen => PEN_THINNING,
        StrokeKind::Highlighter => HIGHLIGHTER_THINNING,
    };
    let simulated;
    let pressures: &[f32] = if stroke.pressures.len() == count {
        &stroke.pressures
    } else {
        simulated = pressures_for_stroke(points, stroke.style.width_pt);
        &simulated
    };
    let radius_at = |index: usize| -> f32 {
        let pressure = pressures.get(index).copied().unwrap_or(1.0).clamp(0.0, 1.0);
        base_radius * (1.0 - thinning + thinning * pressure)
    };

    if count == 1 {
        return disc(points[0], radius_at(0));
    }

    let tangent_at = |index: usize| -> (f32, f32) {
        let previous = points[index.saturating_sub(1)];
        let next = points[(index + 1).min(count - 1)];
        let dx = next.x - previous.x;
        let dy = next.y - previous.y;
        let length = dx.hypot(dy);
        if length <= f32::EPSILON {
            (1.0, 0.0)
        } else {
            (dx / length, dy / length)
        }
    };

    let mut vertices: Vec<InkPoint> = Vec::with_capacity(count * 2 + CAP_SEGMENTS * 2 + 2);
    let mut left = Vec::with_capacity(count);
    let mut right = Vec::with_capacity(count);
    for (index, point) in points.iter().enumerate() {
        let (tx, ty) = tangent_at(index);
        let (nx, ny) = (-ty, tx);
        let radius = radius_at(index);
        left.push(vertices.len() as u32);
        vertices.push(InkPoint::new(point.x + nx * radius, point.y + ny * radius));
        right.push(vertices.len() as u32);
        vertices.push(InkPoint::new(point.x - nx * radius, point.y - ny * radius));
    }

    let mut triangles: Vec<[u32; 3]> = Vec::with_capacity(count * 2 + CAP_SEGMENTS * 4);
    for index in 0..count - 1 {
        let l0 = left[index];
        let r0 = right[index];
        let l1 = left[index + 1];
        let r1 = right[index + 1];
        triangles.push([l0, r0, r1]);
        triangles.push([l0, r1, l1]);
    }

    // End cap: semicircle from the left side through the forward tangent to
    // the right side.
    let (tx, ty) = tangent_at(count - 1);
    add_cap(
        &mut vertices,
        &mut triangles,
        left[count - 1],
        right[count - 1],
        CapGeometry {
            center: points[count - 1],
            radius: radius_at(count - 1),
            normal: (-ty, tx),
            tangent: (tx, ty),
        },
    );

    // Start cap: semicircle from the right side through the backward tangent
    // to the left side.
    let (tx, ty) = tangent_at(0);
    add_cap(
        &mut vertices,
        &mut triangles,
        right[0],
        left[0],
        CapGeometry {
            center: points[0],
            radius: radius_at(0),
            normal: (ty, -tx),
            tangent: (-tx, -ty),
        },
    );

    Outline {
        vertices,
        triangles,
    }
}

/// Frame of a round cap: semicircle around `center` from `normal` to
/// `-normal`, bulging towards `tangent`.
struct CapGeometry {
    center: InkPoint,
    radius: f32,
    normal: (f32, f32),
    tangent: (f32, f32),
}

/// Appends a round cap as a triangle fan from `fan_root` to `fan_end` via
/// interior semicircle vertices.
fn add_cap(
    vertices: &mut Vec<InkPoint>,
    triangles: &mut Vec<[u32; 3]>,
    fan_root: u32,
    fan_end: u32,
    cap: CapGeometry,
) {
    let mut chain = Vec::with_capacity(CAP_SEGMENTS + 1);
    chain.push(fan_root);
    for step in 1..CAP_SEGMENTS {
        let angle = std::f32::consts::PI * step as f32 / CAP_SEGMENTS as f32;
        let cos = angle.cos();
        let sin = angle.sin();
        let ox = cap.normal.0 * cos + cap.tangent.0 * sin;
        let oy = cap.normal.1 * cos + cap.tangent.1 * sin;
        chain.push(vertices.len() as u32);
        vertices.push(InkPoint::new(
            cap.center.x + ox * cap.radius,
            cap.center.y + oy * cap.radius,
        ));
    }
    chain.push(fan_end);
    for index in 1..chain.len() - 1 {
        triangles.push([chain[0], chain[index], chain[index + 1]]);
    }
}

/// A filled disc (triangle fan around the ring) for a single-point stroke.
fn disc(center: InkPoint, radius: f32) -> Outline {
    let mut vertices = Vec::with_capacity(DISC_SEGMENTS);
    for step in 0..DISC_SEGMENTS {
        let angle = std::f32::consts::TAU * step as f32 / DISC_SEGMENTS as f32;
        vertices.push(InkPoint::new(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        ));
    }
    let mut triangles = Vec::with_capacity(DISC_SEGMENTS - 2);
    for index in 1..DISC_SEGMENTS - 1 {
        triangles.push([0, index as u32, (index + 1) as u32]);
    }
    Outline {
        vertices,
        triangles,
    }
}
