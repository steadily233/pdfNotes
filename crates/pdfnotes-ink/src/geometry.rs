//! Pure geometry helpers used for hit testing, erasing and the lasso tool.

use pdfnotes_core::PageSize;

/// A point in page coordinates: PDF points, origin at the top-left of the
/// page, x growing to the right, y growing downward.
///
/// (The PDF file format itself uses a bottom-left origin; flipping happens in
/// the PDF serialization layer, not here.)
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct InkPoint {
    /// Horizontal position in points from the left page edge.
    pub x: f32,
    /// Vertical position in points from the top page edge.
    pub y: f32,
}

impl InkPoint {
    /// Creates a point.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Euclidean distance to another point.
    pub fn distance_to(self, other: Self) -> f32 {
        (self.x - other.x).hypot(self.y - other.y)
    }

    /// Restricts the point to the page area `[0, width] x [0, height]`.
    pub fn clamped(self, page: PageSize) -> Self {
        Self {
            x: self.x.clamp(0.0, page.width_pt()),
            y: self.y.clamp(0.0, page.height_pt()),
        }
    }
}

/// Shortest distance from `point` to the line segment `a`–`b`.
pub fn distance_to_segment(point: InkPoint, a: InkPoint, b: InkPoint) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let length_sq = dx * dx + dy * dy;
    if length_sq <= f32::EPSILON {
        return point.distance_to(a);
    }
    let t = (((point.x - a.x) * dx + (point.y - a.y) * dy) / length_sq).clamp(0.0, 1.0);
    point.distance_to(InkPoint::new(a.x + t * dx, a.y + t * dy))
}

/// Shortest distance from `point` to a polyline (a single point is allowed).
pub fn distance_to_polyline(point: InkPoint, points: &[InkPoint]) -> f32 {
    match points {
        [] => f32::INFINITY,
        [only] => point.distance_to(*only),
        _ => points
            .windows(2)
            .map(|pair| distance_to_segment(point, pair[0], pair[1]))
            .fold(f32::INFINITY, f32::min),
    }
}

/// Even-odd point-in-polygon test. Returns `false` for degenerate polygons
/// with fewer than three vertices.
pub fn point_in_polygon(point: InkPoint, polygon: &[InkPoint]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = false;
    let count = polygon.len();
    for index in 0..count {
        let a = polygon[index];
        let b = polygon[(index + 1) % count];
        let straddles = (a.y > point.y) != (b.y > point.y);
        if straddles {
            let crossing_x = (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x;
            if point.x < crossing_x {
                inside = !inside;
            }
        }
    }
    inside
}

/// Whether the closed segments `a`–`b` and `c`–`d` intersect or touch.
pub fn segments_intersect(a: InkPoint, b: InkPoint, c: InkPoint, d: InkPoint) -> bool {
    const EPS: f32 = 1e-4;

    fn orient(p: InkPoint, q: InkPoint, r: InkPoint) -> f32 {
        (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x)
    }
    fn on_segment(p: InkPoint, q: InkPoint, r: InkPoint) -> bool {
        q.x >= p.x.min(r.x) - EPS
            && q.x <= p.x.max(r.x) + EPS
            && q.y >= p.y.min(r.y) - EPS
            && q.y <= p.y.max(r.y) + EPS
    }

    let o1 = orient(a, b, c);
    let o2 = orient(a, b, d);
    let o3 = orient(c, d, a);
    let o4 = orient(c, d, b);

    let opposite = |x: f32, y: f32| (x > EPS && y < -EPS) || (x < -EPS && y > EPS);
    if opposite(o1, o2) && opposite(o3, o4) {
        return true;
    }
    (o1.abs() <= EPS && on_segment(a, c, b))
        || (o2.abs() <= EPS && on_segment(a, d, b))
        || (o3.abs() <= EPS && on_segment(c, a, d))
        || (o4.abs() <= EPS && on_segment(c, b, d))
}

/// Shortest distance between two closed segments `a`–`b` and `c`–`d`.
///
/// Returns `0` when the segments intersect, otherwise the minimum of the four
/// endpoint-to-segment distances.
pub fn distance_between_segments(a: InkPoint, b: InkPoint, c: InkPoint, d: InkPoint) -> f32 {
    if segments_intersect(a, b, c, d) {
        return 0.0;
    }
    distance_to_segment(a, c, d)
        .min(distance_to_segment(b, c, d))
        .min(distance_to_segment(c, a, b))
        .min(distance_to_segment(d, a, b))
}

/// Squared distance from `point` to the segment `a`–`b` (no square root).
fn distance_to_segment_sq(point: InkPoint, a: InkPoint, b: InkPoint) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let length_sq = dx * dx + dy * dy;
    if length_sq <= f32::EPSILON {
        let ex = point.x - a.x;
        let ey = point.y - a.y;
        return ex * ex + ey * ey;
    }
    let t = (((point.x - a.x) * dx + (point.y - a.y) * dy) / length_sq).clamp(0.0, 1.0);
    let px = point.x - (a.x + t * dx);
    let py = point.y - (a.y + t * dy);
    px * px + py * py
}

/// Whether the polyline comes within `radius` of the segment `from`–`to`
/// (i.e. touches the "capsule" swept by a circular eraser dragged from
/// `from` to `to`).
///
/// Used by the eraser: one call decides for a whole drag step instead of
/// testing many interpolated circles separately. Works on squared distances
/// (no `sqrt`) and rejects segments by their bounding box first.
pub fn polyline_hits_capsule(
    points: &[InkPoint],
    from: InkPoint,
    to: InkPoint,
    radius: f32,
) -> bool {
    if radius <= 0.0 {
        return false;
    }
    let radius_sq = radius * radius;
    let capsule_min_x = from.x.min(to.x) - radius;
    let capsule_max_x = from.x.max(to.x) + radius;
    let capsule_min_y = from.y.min(to.y) - radius;
    let capsule_max_y = from.y.max(to.y) + radius;

    match points {
        [] => false,
        [only] => {
            only.x >= capsule_min_x
                && only.x <= capsule_max_x
                && only.y >= capsule_min_y
                && only.y <= capsule_max_y
                && distance_to_segment_sq(*only, from, to) <= radius_sq
        }
        _ => points.windows(2).any(|pair| {
            let (a, b) = (pair[0], pair[1]);
            // Bounding-box rejection of the segment against the capsule box.
            let seg_max_y = a.y.max(b.y);
            let seg_min_y = a.y.min(b.y);
            if a.x.max(b.x) < capsule_min_x
                || a.x.min(b.x) > capsule_max_x
                || seg_max_y < capsule_min_y
                || seg_min_y > capsule_max_y
            {
                return false;
            }
            if segments_intersect(a, b, from, to) {
                return true;
            }
            distance_to_segment_sq(a, from, to) <= radius_sq
                || distance_to_segment_sq(b, from, to) <= radius_sq
                || distance_to_segment_sq(from, a, b) <= radius_sq
                || distance_to_segment_sq(to, a, b) <= radius_sq
        }),
    }
}

/// Axis-aligned bounding box of a set of points as `(min_x, min_y, max_x, max_y)`.
pub fn polyline_bounds(points: &[InkPoint]) -> Option<(f32, f32, f32, f32)> {
    let first = points.first()?;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (first.x, first.y, first.x, first.y);
    for point in points {
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
        max_x = max_x.max(point.x);
        max_y = max_y.max(point.y);
    }
    Some((min_x, min_y, max_x, max_y))
}
