//! Ink rendering front-end: triangle meshes for the live stroke and fill
//! polygons for the rasterized ink layer.
//!
//! The geometry comes from [`crate::ribbon`] (GoodNotes-style smooth ribbons).
//! Two consumers:
//!
//! * [`stroke_outline`] triangulates a ribbon into a mesh (painted with
//!   `egui::Mesh` while a stroke is being drawn, cheap enough per frame),
//! * [`stroke_fill_path`] returns the closed outline polygon for nonzero
//!   winding rasterization (the committed ink layer is rendered into a texture
//!   with `vello_cpu`; nonzero fill renders self-crossing strokes correctly).

use crate::geometry::InkPoint;
use crate::ribbon::{RibbonShape, build_ribbon};
use crate::stroke::Stroke;

/// Triangulated ink geometry of a stroke in page coordinates.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outline {
    /// Mesh vertices in page coordinates.
    pub vertices: Vec<InkPoint>,
    /// Triangles as indices into `vertices`.
    pub triangles: Vec<[u32; 3]>,
}

/// Builds the triangulated mesh of a stroke (used for the live preview).
pub fn stroke_outline(stroke: &Stroke) -> Outline {
    triangulate(build_ribbon(stroke))
}

/// Builds the closed fill polygon of a stroke in page coordinates (no repeated
/// closing point).
///
/// Intended for nonzero-winding fill: crossings and loops of the stroke are
/// filled correctly without holes.
pub fn stroke_fill_path(stroke: &Stroke) -> Vec<InkPoint> {
    match build_ribbon(stroke) {
        RibbonShape::Dot { ring, .. } => ring,
        RibbonShape::Ribbon {
            left,
            right,
            start_cap,
            end_cap,
        } => {
            let mut polygon =
                Vec::with_capacity(left.len() + right.len() + start_cap.len() + end_cap.len());
            polygon.extend(left);
            polygon.extend(end_cap);
            polygon.extend(right.into_iter().rev());
            polygon.extend(start_cap);
            polygon
        }
    }
}

/// Triangulates a ribbon as a simple strip plus cap fans.
fn triangulate(shape: RibbonShape) -> Outline {
    match shape {
        RibbonShape::Dot { center, ring } => {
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
            for index in 0..ring_indices.len() {
                let a = ring_indices[index];
                let b = ring_indices[(index + 1) % ring_indices.len()];
                triangles.push([center_index, a, b]);
            }
            Outline {
                vertices,
                triangles,
            }
        }
        RibbonShape::Ribbon {
            left,
            right,
            start_cap,
            end_cap,
        } => {
            let count = left.len();
            if count < 2 || right.len() != count {
                return Outline::default();
            }
            let mut vertices = Vec::with_capacity(count * 2 + start_cap.len() + end_cap.len());
            let mut triangles = Vec::with_capacity(count * 2 + start_cap.len() + end_cap.len());

            let mut left_index = Vec::with_capacity(count);
            let mut right_index = Vec::with_capacity(count);
            for index in 0..count {
                left_index.push(push(&mut vertices, left[index]));
                right_index.push(push(&mut vertices, right[index]));
            }
            for index in 0..count - 1 {
                triangles.push([
                    left_index[index],
                    right_index[index],
                    right_index[index + 1],
                ]);
                triangles.push([
                    left_index[index],
                    right_index[index + 1],
                    left_index[index + 1],
                ]);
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

fn fan_cap(
    vertices: &mut Vec<InkPoint>,
    triangles: &mut Vec<[u32; 3]>,
    root: u32,
    end: u32,
    cap_points: &[InkPoint],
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

fn push(vertices: &mut Vec<InkPoint>, point: InkPoint) -> u32 {
    let index = vertices.len() as u32;
    vertices.push(point);
    index
}
