use crate::error::{Error, Result};

/// Physical page dimensions in PDF points (1 pt = 1/72 inch), already rotated
/// as the viewer will display the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    width_pt: f32,
    height_pt: f32,
}

impl PageSize {
    /// Creates a page size, rejecting non-positive or non-finite values.
    pub fn new(width_pt: f32, height_pt: f32) -> Result<Self> {
        if !width_pt.is_finite() || !height_pt.is_finite() || width_pt <= 0.0 || height_pt <= 0.0 {
            return Err(Error::InvalidSpec(format!(
                "page size must be positive and finite, got {width_pt} x {height_pt} pt"
            )));
        }
        Ok(Self {
            width_pt,
            height_pt,
        })
    }

    /// Width in PDF points.
    pub const fn width_pt(self) -> f32 {
        self.width_pt
    }

    /// Height in PDF points.
    pub const fn height_pt(self) -> f32 {
        self.height_pt
    }

    /// Width divided by height.
    pub fn aspect_ratio(self) -> f32 {
        self.width_pt / self.height_pt
    }
}
