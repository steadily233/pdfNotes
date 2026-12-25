//! A rectangular region of a page, used to rasterize viewport tiles at very
//! high zoom levels without allocating a full-page raster at that resolution.

use pdfnotes_core::{PageSize, RenderSpec};

/// A rectangular part of a page in page points (pdfnotes convention: origin
/// top-left, y growing downwards).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageRegion {
    /// Left edge in page points.
    pub x_pt: f32,
    /// Top edge in page points.
    pub y_pt: f32,
    /// Width in page points.
    pub width_pt: f32,
    /// Height in page points.
    pub height_pt: f32,
}

impl PageRegion {
    /// Creates a region from its top-left corner and size in page points.
    pub const fn new(x_pt: f32, y_pt: f32, width_pt: f32, height_pt: f32) -> Self {
        Self {
            x_pt,
            y_pt,
            width_pt,
            height_pt,
        }
    }

    /// The whole page as a region.
    pub fn full(page_size: PageSize) -> Self {
        Self {
            x_pt: 0.0,
            y_pt: 0.0,
            width_pt: page_size.width_pt(),
            height_pt: page_size.height_pt(),
        }
    }

    /// Right edge in page points.
    pub fn x1(&self) -> f32 {
        self.x_pt + self.width_pt
    }

    /// Bottom edge in page points.
    pub fn y1(&self) -> f32 {
        self.y_pt + self.height_pt
    }

    /// Clamps the region to `[0, page_size]` in page points. Returns `None`
    /// when the region has no area inside the page (or is non-finite).
    pub fn clamped(&self, page_size: PageSize) -> Option<Self> {
        if !self.x_pt.is_finite()
            || !self.y_pt.is_finite()
            || !self.width_pt.is_finite()
            || !self.height_pt.is_finite()
        {
            return None;
        }
        let x0 = self.x_pt.max(0.0);
        let y0 = self.y_pt.max(0.0);
        let x1 = self.x1().min(page_size.width_pt());
        let y1 = self.y1().min(page_size.height_pt());
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(Self::new(x0, y0, x1 - x0, y1 - y0))
    }

    /// Pixel bounds `(x0, y0, x1, y1)` of the region in the pixel grid of a
    /// **full-page** raster of `page_size` at `spec`, snapped outwards to whole
    /// pixels and clamped to the page raster. Returns `None` when the region
    /// is empty, non-finite or outside the page.
    ///
    /// The rasterizer uses exactly these bounds, so a region tile can be
    /// blitted at `(x0 / spec.scale(), y0 / spec.scale())` in page points
    /// without any sub-pixel offset relative to the full-page raster.
    pub fn pixel_bounds(
        &self,
        page_size: PageSize,
        spec: RenderSpec,
    ) -> Option<(u32, u32, u32, u32)> {
        let clamped = self.clamped(page_size)?;
        let scale = f64::from(spec.scale());
        let page_w = (page_size.width_pt() * spec.scale()) as u32;
        let page_h = (page_size.height_pt() * spec.scale()) as u32;
        let x0 = ((f64::from(clamped.x_pt) * scale).floor().max(0.0) as u32).min(page_w);
        let y0 = ((f64::from(clamped.y_pt) * scale).floor().max(0.0) as u32).min(page_h);
        let x1 = ((f64::from(clamped.x1()) * scale).ceil().max(0.0) as u32).min(page_w);
        let y1 = ((f64::from(clamped.y1()) * scale).ceil().max(0.0) as u32).min(page_h);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some((x0, y0, x1, y1))
    }
}
