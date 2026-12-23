//! Ink rendering: variable-width stroke outlines (Excalidraw look).
//!
//! The outline polygon is produced by [`freehand::stroke_polygon`] — a faithful
//! port of `perfect-freehand` (the algorithm behind Excalidraw's freehand
//! strokes) — and triangulated into a fillable mesh. Strokes are drawn as a
//! smooth ribbon with rounded caps, speed- (or stylus-) modulated width and
//! rounded sharp corners, exactly like Excalidraw.

use crate::freehand::{self, THINNING};
use crate::geometry::InkPoint;
use crate::stroke::{Stroke, StrokeKind};

/// Triangulated ink geometry of a stroke in page coordinates.
///
/// Vertices are in page points; triangles index into `vertices`. Painted as a
/// filled triangle mesh (concave-safe).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outline {
    /// Mesh vertices in page coordinates.
    pub vertices: Vec<InkPoint>,
    /// Triangles as indices into `vertices` (no degenerate triangles).
    pub triangles: Vec<[u32; 3]>,
}

/// Builds the triangulated ink outline of a stroke.
///
/// Uses the stroke's stored pressures when they match its points, otherwise
/// simulates pressure from the drawing speed (Excalidraw behaviour). The
/// highlighter thins less than the pen (it stays wide and marker-like).
pub fn stroke_outline(stroke: &Stroke) -> Outline {
    let thinning = match stroke.style.kind {
        StrokeKind::Pen => THINNING,
        StrokeKind::Highlighter => 0.15,
    };
    let pressures =
        (stroke.pressures.len() == stroke.points.len()).then_some(stroke.pressures.as_slice());
    let polygon =
        freehand::stroke_polygon(&stroke.points, pressures, stroke.style.width_pt, thinning);

    let vertices: Vec<InkPoint> = polygon.iter().map(|(x, y)| InkPoint::new(*x, *y)).collect();
    let vertices = simplify_polygon(&vertices);
    let triangles = triangulate(&vertices);
    Outline {
        vertices,
        triangles,
    }
}

/// Removes duplicate and collinear vertices from a closed polygon.
///
/// The `perfect-freehand` outline closes with a nearly-coincident first/last
/// point, and straight sides are made of collinear points — both of which make
/// ear clipping produce degenerate triangles. Dropping them is lossless for
/// rendering.
fn simplify_polygon(polygon: &[InkPoint]) -> Vec<InkPoint> {
    if polygon.len() < 3 {
        return polygon.to_vec();
    }
    // Drop consecutive near-duplicates, then merge the closing point with the
    // first point.
    let mut deduped: Vec<InkPoint> = Vec::with_capacity(polygon.len());
    for point in polygon {
        if deduped
            .last()
            .is_some_and(|last| last.distance_to(*point) < 1e-4)
        {
            continue;
        }
        deduped.push(*point);
    }
    if deduped.len() >= 2 && deduped[0].distance_to(*deduped.last().unwrap()) < 1e-4 {
        deduped.pop();
    }

    // Drop vertices that are collinear with (and between) their neighbours.
    let count = deduped.len();
    let mut result = Vec::with_capacity(count);
    for index in 0..count {
        let a = deduped[(index + count - 1) % count];
        let b = deduped[index];
        let c = deduped[(index + 1) % count];
        let cross = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        let dot = (b.x - a.x) * (c.x - b.x) + (b.y - a.y) * (c.y - b.y);
        if cross.abs() < 1e-4 && dot >= 0.0 {
            continue;
        }
        result.push(b);
    }
    result
}

/// Triangulates a simple polygon by ear clipping.
///
/// The winding of the resulting triangles is whatever the input order gives;
/// egui's 2D rasterizer does not cull backfaces, so orientation is irrelevant.
/// Degenerate input (fewer than three vertices, zero area) yields no triangles.
fn triangulate(polygon: &[InkPoint]) -> Vec<[u32; 3]> {
    let n = polygon.len();
    if n < 3 {
        return Vec::new();
    }
    let area = signed_area(polygon);
    if area.abs() < 1e-6 {
        return Vec::new();
    }

    let mut indices: Vec<u32> = (0..n as u32).collect();
    let mut triangles = Vec::new();
    let mut guard = 0;

    while indices.len() > 3 && guard < n * n {
        guard += 1;
        let mut ear_found = false;
        for i in 0..indices.len() {
            let prev = indices[(i + indices.len() - 1) % indices.len()];
            let current = indices[i];
            let next = indices[(i + 1) % indices.len()];
            let a = polygon[prev as usize];
            let b = polygon[current as usize];
            let c = polygon[next as usize];

            if !is_ear(a, b, c, polygon, &indices, area) {
                continue;
            }
            triangles.push([prev, current, next]);
            indices.remove(i);
            ear_found = true;
            break;
        }
        if !ear_found {
            break;
        }
    }

    if indices.len() == 3 {
        let (a, b, c) = (
            polygon[indices[0] as usize],
            polygon[indices[1] as usize],
            polygon[indices[2] as usize],
        );
        let triangle_area = ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs();
        if triangle_area > 1e-9 {
            triangles.push([indices[0], indices[1], indices[2]]);
        }
    } else if indices.len() > 3 {
        // Extremely unlikely after simplification; fall back to a fan around
        // the centroid of the remaining vertices so the region is still filled.
        fan_from_centroid(polygon, &indices, &mut triangles);
    }
    triangles
}

/// Last-resort triangulation: fan from the first remaining vertex.
///
/// Only used if ear clipping stalls (essentially impossible after
/// [`simplify_polygon`]); a fan around the first vertex fills any simple
/// remaining region well enough as a safety net.
fn fan_from_centroid(_polygon: &[InkPoint], indices: &[u32], triangles: &mut Vec<[u32; 3]>) {
    if indices.len() < 3 {
        return;
    }
    let root = indices[0];
    for i in 1..indices.len() - 1 {
        triangles.push([root, indices[i], indices[i + 1]]);
    }
}

/// Twice the signed area (positive for CCW, negative for CW).
fn signed_area(polygon: &[InkPoint]) -> f32 {
    let mut area = 0.0;
    for i in 0..polygon.len() {
        let a = polygon[i];
        let b = polygon[(i + 1) % polygon.len()];
        area += a.x * b.y - b.x * a.y;
    }
    area
}

/// A point `b` forms an "ear" (a convex vertex whose triangle contains no
/// other polygon vertex) if `area` (the polygon orientation) is CCW; mirrored
/// logic for CW polygons.
fn is_ear(
    a: InkPoint,
    b: InkPoint,
    c: InkPoint,
    polygon: &[InkPoint],
    indices: &[u32],
    area: f32,
) -> bool {
    let cross = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let convex = if area > 0.0 {
        cross > 1e-6
    } else {
        cross < -1e-6
    };
    if !convex {
        return false;
    }
    // No other polygon vertex may lie inside the triangle (a, b, c).
    for &index in indices {
        let p = polygon[index as usize];
        if p == a || p == b || p == c {
            continue;
        }
        if point_in_triangle(p, a, b, c) {
            return false;
        }
    }
    true
}

fn point_in_triangle(p: InkPoint, a: InkPoint, b: InkPoint, c: InkPoint) -> bool {
    let sign = |p1: InkPoint, p2: InkPoint, p3: InkPoint| -> f32 {
        (p1.x - p3.x) * (p2.y - p3.y) - (p2.x - p3.x) * (p1.y - p3.y)
    };
    let d1 = sign(p, a, b);
    let d2 = sign(p, b, c);
    let d3 = sign(p, c, a);
    let has_neg = d1 < -1e-6 || d2 < -1e-6 || d3 < -1e-6;
    let has_pos = d1 > 1e-6 || d2 > 1e-6 || d3 > 1e-6;
    !(has_neg && has_pos)
}
