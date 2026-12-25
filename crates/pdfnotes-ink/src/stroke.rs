//! Value types describing a single handwritten stroke.

use crate::geometry::InkPoint;

/// Stable identifier of a stroke within an [`crate::InkCanvas`].
///
/// Ids stay valid across undo/redo and moves; they are never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StrokeId(u64);

impl StrokeId {
    /// Creates an id from a raw value (the canvas allocates increasing ids).
    pub const fn new(value: u64) -> Self {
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
    /// Opaque pen stroke with a natural ballpoint profile (gentle taper,
    /// pressure-modulated width).
    Pen,
    /// Wide, translucent marker stroke.
    Highlighter,
    /// Constant-width fineliner ("Focused" mode): circular cross-section,
    /// fixed width from start to end, round caps — clean and uniform,
    /// suited to tidy notes. No taper and no pressure modulation.
    FixedPen,
}

/// One of the three stroke widths offered by the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokeSize {
    /// Fine strokes (60 % of the medium width).
    Small,
    /// Default strokes (100 %).
    #[default]
    Medium,
    /// Bold strokes (180 % of the medium width).
    Large,
}

impl StrokeSize {
    /// All sizes in ascending order, for building the size picker.
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    /// Width multiplier relative to the medium size.
    pub const fn scale(self) -> f32 {
        match self {
            Self::Small => 0.6,
            Self::Medium => 1.0,
            Self::Large => 1.8,
        }
    }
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
    /// Base (medium) pen width in PDF points.
    pub const PEN_WIDTH_PT: f32 = 2.2;
    /// Base (medium) highlighter width in PDF points.
    pub const HIGHLIGHTER_WIDTH_PT: f32 = 12.0;

    /// Medium pen: near-black, 2.2 pt.
    pub const PEN: Self = Self {
        kind: StrokeKind::Pen,
        color: Rgba8::new(26, 26, 26, 255),
        width_pt: Self::PEN_WIDTH_PT,
    };

    /// Medium highlighter: translucent yellow, 12 pt.
    pub const HIGHLIGHTER: Self = Self {
        kind: StrokeKind::Highlighter,
        color: Rgba8::new(255, 224, 77, 120),
        width_pt: Self::HIGHLIGHTER_WIDTH_PT,
    };

    /// Pen style for the given size preset.
    pub fn pen(size: StrokeSize) -> Self {
        Self {
            width_pt: Self::PEN_WIDTH_PT * size.scale(),
            ..Self::PEN
        }
    }

    /// Highlighter style for the given size preset.
    pub fn highlighter(size: StrokeSize) -> Self {
        Self {
            width_pt: Self::HIGHLIGHTER_WIDTH_PT * size.scale(),
            ..Self::HIGHLIGHTER
        }
    }

    /// Base width of the constant-width fineliner in PDF points.
    pub const FIXED_PEN_WIDTH_PT: f32 = 1.9;

    /// Constant-width fineliner style for the given size preset.
    pub fn fixed_pen(size: StrokeSize) -> Self {
        Self {
            kind: StrokeKind::FixedPen,
            color: Self::PEN.color,
            width_pt: Self::FIXED_PEN_WIDTH_PT * size.scale(),
        }
    }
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
    /// Per-point pressure (0 = thin, 1 = full width), driving the variable
    /// stroke width. Either empty (pressures are simulated on the fly, e.g. for
    /// the live preview) or the same length as `points`.
    pub pressures: Vec<f32>,
    /// Polylines with hard corners (geometric shapes): the polyline is drawn
    /// as straight segments with full width to the corners and miter joins,
    /// instead of a smoothed, tapered handwriting ribbon.
    pub sharp: bool,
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
