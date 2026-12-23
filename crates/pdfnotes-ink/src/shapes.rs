//! Geometric shape generation (rectangle, ellipse, line, arrow).
//!
//! A shape is drawn by dragging from a start point to an end point; the drag
//! rectangle (bounded by the two points) defines the shape, and the result is
//! stored as an ordinary list of [`InkPoint`]s, so shapes behave like every
//! other stroke (erasable, movable, scalable, saved into the PDF).

use crate::geometry::InkPoint;

/// The geometric shapes offered by the shape tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShapeKind {
    /// Axis-aligned rectangle spanning the drag box.
    #[default]
    Rectangle,
    /// Ellipse inscribed in the drag box.
    Ellipse,
    /// Straight line from the drag start to the drag end.
    Line,
    /// Straight line with an open arrow head at the end point.
    Arrow,
}

impl ShapeKind {
    /// All shapes in the order they are shown in the shape picker.
    pub const ALL: [Self; 4] = [Self::Rectangle, Self::Ellipse, Self::Line, Self::Arrow];

    /// Human-readable name of the shape.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rectangle => "Rectangle",
            Self::Ellipse => "Ellipse",
            Self::Line => "Line",
            Self::Arrow => "Arrow",
        }
    }
}

/// Number of points used to approximate a full ellipse.
const ELLIPSE_SEGMENTS: usize = 48;
/// Relative length of the two arrow head barbs (fraction of the shaft length).
const ARROW_HEAD_RATIO: f32 = 0.22;
/// Arrow head half-angle in radians (~20 degrees).
const ARROW_HEAD_ANGLE: f32 = 0.35;
/// Minimum shaft length for which an arrow head is drawn.
const MIN_ARROW_LENGTH_PT: f32 = 4.0;
/// Minimum drag size below which a shape is considered accidental and dropped.
pub const MIN_SHAPE_SIZE_PT: f32 = 2.5;

/// Builds the point list of `kind` drawn by dragging from `start` to `end`.
///
/// The corners/endpoints are kept exactly at the drag points. Returns an empty
/// list when the drag is smaller than [`MIN_SHAPE_SIZE_PT`] in both axes.
pub fn shape_points(kind: ShapeKind, start: InkPoint, end: InkPoint) -> Vec<InkPoint> {
    let width = (end.x - start.x).abs();
    let height = (end.y - start.y).abs();
    if width < MIN_SHAPE_SIZE_PT && height < MIN_SHAPE_SIZE_PT {
        return Vec::new();
    }
    match kind {
        ShapeKind::Rectangle => rectangle(start, end),
        ShapeKind::Ellipse => ellipse(start, end),
        ShapeKind::Line => vec![start, end],
        ShapeKind::Arrow => arrow(start, end),
    }
}

/// Closed rectangle through the two opposite drag corners.
fn rectangle(start: InkPoint, end: InkPoint) -> Vec<InkPoint> {
    let (x0, x1) = (start.x.min(end.x), start.x.max(end.x));
    let (y0, y1) = (start.y.min(end.y), start.y.max(end.y));
    vec![
        InkPoint::new(x0, y0),
        InkPoint::new(x1, y0),
        InkPoint::new(x1, y1),
        InkPoint::new(x0, y1),
        InkPoint::new(x0, y0),
    ]
}

/// Ellipse inscribed in the drag box, as a closed polyline starting at the
/// left-middle point.
fn ellipse(start: InkPoint, end: InkPoint) -> Vec<InkPoint> {
    let center_x = (start.x + end.x) / 2.0;
    let center_y = (start.y + end.y) / 2.0;
    let radius_x = (end.x - start.x).abs() / 2.0;
    let radius_y = (end.y - start.y).abs() / 2.0;
    let first = InkPoint::new(center_x + radius_x, center_y);
    let mut points = Vec::with_capacity(ELLIPSE_SEGMENTS + 1);
    points.push(first);
    for index in 1..ELLIPSE_SEGMENTS {
        let angle = std::f32::consts::TAU * index as f32 / ELLIPSE_SEGMENTS as f32;
        points.push(InkPoint::new(
            center_x + radius_x * angle.cos(),
            center_y + radius_y * angle.sin(),
        ));
    }
    // Close the loop with the exact start point (no float drift).
    points.push(first);
    points
}

/// Straight line with an open arrow head at `end`.
fn arrow(start: InkPoint, end: InkPoint) -> Vec<InkPoint> {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let length = dx.hypot(dy);
    if length < MIN_ARROW_LENGTH_PT {
        return vec![start, end];
    }
    let head_length = (length * ARROW_HEAD_RATIO).clamp(4.0, 18.0);
    let base_angle = dy.atan2(dx);
    let left = InkPoint::new(
        end.x - head_length * (base_angle - ARROW_HEAD_ANGLE).cos(),
        end.y - head_length * (base_angle - ARROW_HEAD_ANGLE).sin(),
    );
    let right = InkPoint::new(
        end.x - head_length * (base_angle + ARROW_HEAD_ANGLE).cos(),
        end.y - head_length * (base_angle + ARROW_HEAD_ANGLE).sin(),
    );
    vec![start, end, left, end, right]
}
