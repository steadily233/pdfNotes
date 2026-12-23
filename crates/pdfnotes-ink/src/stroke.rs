//! Value types describing a single handwritten stroke.

use crate::geometry::InkPoint;

/// Stable identifier of a stroke within an [`crate::InkCanvas`].
///
/// Ids stay valid across undo/redo and moves; they are never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StrokeId(u64);

impl StrokeId {
    pub(crate) const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Numeric value of the id (useful for debugging and logging).
    pub const fn value(self) -> u64 {
        self.0
    }
}

/// Straight (non-premultiplied) 8-bit RGBA color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba8 {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
    /// Alpha channel (255 = opaque).
    pub a: u8,
}

impl Rgba8 {
    /// Creates a color.
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

/// Which kind of tool produced a stroke; determines how it is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrokeKind {
    /// Opaque pen stroke.
    Pen,
    /// Wide, translucent marker stroke.
    Highlighter,
}

/// Visual appearance of a stroke. Widths are in PDF points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeStyle {
    /// Pen or highlighter.
    pub kind: StrokeKind,
    /// Stroke color (alpha < 255 for the highlighter).
    pub color: Rgba8,
    /// Stroke width in PDF points.
    pub width_pt: f32,
}

impl StrokeStyle {
    /// Default pen: near-black, 2.2 pt.
    pub const PEN: Self = Self {
        kind: StrokeKind::Pen,
        color: Rgba8::new(26, 26, 26, 255),
        width_pt: 2.2,
    };

    /// Default highlighter: translucent yellow, 12 pt.
    pub const HIGHLIGHTER: Self = Self {
        kind: StrokeKind::Highlighter,
        color: Rgba8::new(255, 224, 77, 120),
        width_pt: 12.0,
    };
}

/// One continuous mark on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    /// Stable id.
    pub id: StrokeId,
    /// Zero-based page index the stroke belongs to.
    pub page: usize,
    /// Pen or highlighter appearance.
    pub style: StrokeStyle,
    /// Sampled points in page coordinates (at least one).
    pub points: Vec<InkPoint>,
}

impl Stroke {
    /// Axis-aligned bounding box of all points as `(min_x, min_y, max_x, max_y)`.
    pub fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        let first = self.points.first()?;
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (first.x, first.y, first.x, first.y);
        for point in &self.points {
            min_x = min_x.min(point.x);
            min_y = min_y.min(point.y);
            max_x = max_x.max(point.x);
            max_y = max_y.max(point.y);
        }
        Some((min_x, min_y, max_x, max_y))
    }
}
