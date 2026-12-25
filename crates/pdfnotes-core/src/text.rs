/// A horizontal run of text on a page, used for highlighter snapping.
///
/// Coordinates are page points in the pdfnotes convention: origin top-left,
/// y growing downwards. The box encloses the inked extent of the glyphs of
/// one text line (or one visually separated run of a line, e.g. a table
/// column).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextLine {
    /// Left edge in page points.
    pub x0: f32,
    /// Top edge in page points.
    pub y0: f32,
    /// Right edge in page points.
    pub x1: f32,
    /// Bottom edge in page points.
    pub y1: f32,
}

impl TextLine {
    /// Creates a text line box from its four edges.
    pub const fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    /// Horizontal extent (right minus left).
    pub fn width(self) -> f32 {
        self.x1 - self.x0
    }

    /// Vertical extent (bottom minus top).
    pub fn height(self) -> f32 {
        self.y1 - self.y0
    }

    /// Horizontal centre of the line.
    pub fn center_x(self) -> f32 {
        (self.x0 + self.x1) * 0.5
    }

    /// Vertical centre of the line (the y the highlighter snaps to).
    pub fn center_y(self) -> f32 {
        (self.y0 + self.y1) * 0.5
    }

    /// Returns the line box grown by `margin` points on every side.
    pub fn expanded(self, margin: f32) -> Self {
        Self {
            x0: self.x0 - margin,
            y0: self.y0 - margin,
            x1: self.x1 + margin,
            y1: self.y1 + margin,
        }
    }
}
