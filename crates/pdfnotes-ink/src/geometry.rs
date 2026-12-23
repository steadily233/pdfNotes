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
