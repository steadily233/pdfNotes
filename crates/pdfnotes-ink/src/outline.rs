//! Ink rendering: variable-width stroke outlines (Excalidraw look).
//!
//! The outline is produced by [`freehand::stroke_shape`] — a port of
//! `perfect-freehand` (the algorithm behind Excalidraw's freehand strokes) —
//! and triangulated as a simple ribbon strip. Strip triangulation is linear in
//! the point count and stays correct even when a stroke crosses itself, unlike
//! ear-clipping a self-intersecting outline polygon.

use crate::freehand::{self, StrokeShape, THINNING};
use crate::geometry::InkPoint;
use crate::stroke::{Stroke, StrokeKind};

/// Triangulated ink geometry of a stroke in page coordinates.
///
/// Vertices are in page points; triangles index into `vertices`. Painted as a
/// filled triangle mesh.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outline {
    /// Mesh vertices in page coordinates.
    pub vertices: Vec<InkPoint>,
    /// Triangles as indices into `vertices`.
    pub triangles: Vec<[u32; 3]>,
}

/// Builds the triangulated ink outline of a stroke.
///
/// Uses the stroke's stored pressures when they match its points, otherwise
/// simulates pressure from the drawing speed (Excalidraw behaviour). The
/// highlighter thins less than the pen (it stays wide and marker-like).
pub fn stroke_outline(stroke: &Stroke) -> Outline {
    // A single tap is a dot (a filled disc of the nominal stroke width).
    if let [only] = stroke.points.as_slice() {
        return disc(*only, stroke.style.width_pt / 2.0);
    }

    let thinning = match stroke.style.kind {
        StrokeKind::Pen => THINNING,
        StrokeKind::Highlighter => 0.15,
    };
    let pressures =
        (stroke.pressures.len() == stroke.points.len()).then_some(stroke.pressures.as_slice());
    let shape = freehand::stroke_shape(&stroke.points, pressures, stroke.style.width_pt, thinning);
    triangulate(shape)
}

/// Triangulates a [`StrokeShape`] into a mesh.
fn triangulate(shape: StrokeShape) -> Outline {
    match shape {
        StrokeShape::Dot { center, ring } => {
            if ring.len() < 3 {
                return Outline::default();
            }
            let mut vertices = Vec::with_capacity(ring.len() + 1);
            let mut triangles = Vec::with_capacity(ring.len());
            let center_index = push(&mut vertices, center);
            let mut ring_indices = Vec::with_capacity(ring.len());
            for point in ring {
                ring_indices.push(push(&mut vertices, point));
            }
            for i in 0..ring_indices.len() {
                let a = ring_indices[i];
                let b = ring_indices[(i + 1) % ring_indices.len()];
                triangles.push([center_index, a, b]);
            }
            Outline {
                vertices,
                triangles,
            }
        }
        StrokeShape::Ribbon {
            left,
            right,
            start_cap,
            end_cap,
        } => {
            let count = left.len();
            // A degenerate ribbon (one or no paired points) is a dot around the
            // midpoint of its only rail pair.
            if count < 2 {
                return match (left.first(), right.first()) {
                    (Some(&l), Some(&r)) => disc(
                        InkPoint::new((l.0 + r.0) / 2.0, (l.1 + r.1) / 2.0),
                        (r.0 - l.0).hypot(r.1 - l.1) / 2.0 + 1e-3,
                    ),
                    _ => Outline::default(),
                };
            }
            let mut vertices = Vec::with_capacity(count * 2 + start_cap.len() + end_cap.len());
            let mut triangles = Vec::with_capacity(count * 2 + start_cap.len() + end_cap.len());

            let mut left_index = Vec::with_capacity(count);
            let mut right_index = Vec::with_capacity(count);
            for i in 0..count {
                left_index.push(push(&mut vertices, left[i]));
                right_index.push(push(&mut vertices, right[i]));
            }

            // Body strip between the left and right rails.
            for i in 0..count - 1 {
                triangles.push([left_index[i], right_index[i], right_index[i + 1]]);
                triangles.push([left_index[i], right_index[i + 1], left_index[i + 1]]);
            }

            // Start cap fan: right[0] -> start_cap -> left[0].
            fan_cap(
                &mut vertices,
                &mut triangles,
                right_index[0],
                left_index[0],
                &start_cap,
            );

            // End cap fan: left[last] -> end_cap -> right[last].
            fan_cap(
                &mut vertices,
                &mut triangles,
                left_index[count - 1],
                right_index[count - 1],
                &end_cap,
            );

            Outline {
                vertices,
                triangles,
            }
        }
    }
}

/// Triangulates a cap as a fan from `root` through `cap_points` to `end`.
fn fan_cap(
    vertices: &mut Vec<InkPoint>,
    triangles: &mut Vec<[u32; 3]>,
    root: u32,
    end: u32,
    cap_points: &[(f32, f32)],
) {
    let mut previous: Option<u32> = None;
    for point in cap_points {
        let current = push(vertices, *point);
        if let Some(prev) = previous {
            triangles.push([root, prev, current]);
        }
        previous = Some(current);
    }
    if let Some(prev) = previous {
        triangles.push([root, prev, end]);
    }
}

/// A filled disc (single tap or degenerate ribbon).
fn disc(center: InkPoint, radius: f32) -> Outline {
    const SEGMENTS: usize = 24;
    let mut vertices = Vec::with_capacity(SEGMENTS + 1);
    let mut triangles = Vec::with_capacity(SEGMENTS);
    let center_index = push(&mut vertices, (center.x, center.y));
    let mut ring = Vec::with_capacity(SEGMENTS);
    for i in 0..SEGMENTS {
        let angle = std::f32::consts::TAU * i as f32 / SEGMENTS as f32;
        ring.push(push(
            &mut vertices,
            (
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            ),
        ));
    }
    for i in 0..SEGMENTS {
        triangles.push([center_index, ring[i], ring[(i + 1) % SEGMENTS]]);
    }
    Outline {
        vertices,
        triangles,
    }
}

fn push(vertices: &mut Vec<InkPoint>, point: (f32, f32)) -> u32 {
    let index = vertices.len() as u32;
    vertices.push(InkPoint::new(point.0, point.1));
    index
}
