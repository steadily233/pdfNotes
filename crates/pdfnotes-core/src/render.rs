use crate::error::{Error, Result};
use crate::geometry::PageSize;

/// Lowest supported resolution in dots per inch.
pub const MIN_DPI: f32 = 18.0;
/// Highest supported resolution in dots per inch.
pub const MAX_DPI: f32 = 1200.0;
/// Hard upper bound for a single rendered pixel dimension.
pub const MAX_PIXEL_SIDE: u32 = 16_384;
/// Hard upper bound for the total pixel count of a rendered page (~128 MiB RGBA).
///
/// A full A4 page at [`MAX_DPI`] would need ~139M px, so full-page rasters are
/// capped well below that on A4; high zoom levels rasterize only the visible
/// page region at full resolution instead (see `PdfDocument::render_page_region`).
pub const MAX_PIXELS: u64 = 32_000_000;

/// Raster dimensions of a rendered page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelSize {
    width: u32,
    height: u32,
}

impl PixelSize {
    /// Creates a pixel size, rejecting zero, oversized or excessive dimensions.
    pub fn new(width: u32, height: u32) -> Result<Self> {
        if width == 0 || height == 0 {
            return Err(Error::InvalidSpec(format!(
                "pixel size must be positive, got {width} x {height}"
            )));
        }
        if width > MAX_PIXEL_SIDE || height > MAX_PIXEL_SIDE {
            return Err(Error::InvalidSpec(format!(
                "pixel size {width} x {height} exceeds the maximum side of {MAX_PIXEL_SIDE} px"
            )));
        }
        let size = Self { width, height };
        if size.pixel_count() > MAX_PIXELS {
            return Err(Error::InvalidSpec(format!(
                "pixel size {width} x {height} exceeds the maximum of {MAX_PIXELS} pixels"
            )));
        }
        Ok(size)
    }

    /// Width in pixels.
    pub const fn width(self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub const fn height(self) -> u32 {
        self.height
    }

    /// Total number of pixels.
    pub const fn pixel_count(self) -> u64 {
        self.width as u64 * self.height as u64
    }
}

/// How a page should be rasterized.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderSpec {
    dpi: f32,
}

impl RenderSpec {
    /// Resolution used when the caller does not care (2x of 72 dpi).
    pub const DEFAULT_DPI: f32 = 144.0;

    /// Creates a render spec, rejecting resolutions outside `[MIN_DPI, MAX_DPI]`.
    pub fn new(dpi: f32) -> Result<Self> {
        if !dpi.is_finite() || !(MIN_DPI..=MAX_DPI).contains(&dpi) {
            return Err(Error::InvalidSpec(format!(
                "dpi must be within {MIN_DPI}..={MAX_DPI}, got {dpi}"
            )));
        }
        Ok(Self { dpi })
    }

    /// Resolution in dots per inch.
    pub const fn dpi(self) -> f32 {
        self.dpi
    }

    /// Pixels per PDF point (1 pt = 1/72 inch).
    pub fn scale(self) -> f32 {
        self.dpi / 72.0
    }

    /// Raster dimensions for a page of the given physical size.
    ///
    /// Dimensions are truncated, matching the behaviour of the `hayro`
    /// rasterizer, and clamped to at least 1 px per side.
    pub fn pixel_size(self, page: PageSize) -> Result<PixelSize> {
        let width = (page.width_pt() * self.scale()).max(1.0);
        let height = (page.height_pt() * self.scale()).max(1.0);
        if !width.is_finite() || !height.is_finite() {
            return Err(Error::InvalidSpec(format!(
                "page size {page:?} yields a non-finite pixel size at {} dpi",
                self.dpi
            )));
        }
        PixelSize::new(width as u32, height as u32)
    }
}

impl Default for RenderSpec {
    fn default() -> Self {
        Self {
            dpi: Self::DEFAULT_DPI,
        }
    }
}

/// A rasterized page: straight (non-premultiplied) RGBA8, row-major, top-left origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPage {
    size: PixelSize,
    rgba: Vec<u8>,
}

impl RenderedPage {
    /// Wraps a pixel buffer, requiring exactly `size.pixel_count() * 4` bytes.
    pub fn new(size: PixelSize, rgba: Vec<u8>) -> Result<Self> {
        let expected = size.pixel_count() as usize * 4;
        if rgba.len() != expected {
            return Err(Error::InvalidSpec(format!(
                "expected {expected} RGBA bytes for {} x {}, got {}",
                size.width(),
                size.height(),
                rgba.len()
            )));
        }
        Ok(Self { size, rgba })
    }

    /// Raster dimensions.
    pub const fn size(&self) -> PixelSize {
        self.size
    }

    /// Width in pixels.
    pub const fn width(&self) -> u32 {
        self.size.width()
    }

    /// Height in pixels.
    pub const fn height(&self) -> u32 {
        self.size.height()
    }

    /// All pixels as RGBA8, row-major.
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// Returns the pixel at `(x, y)` (top-left origin) or `None` if out of bounds.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width() || y >= self.height() {
            return None;
        }
        let offset = ((y * self.width() + x) * 4) as usize;
        let px = &self.rgba[offset..offset + 4];
        Some([px[0], px[1], px[2], px[3]])
    }

    /// Consumes the page and returns the raw RGBA buffer.
    pub fn into_rgba(self) -> Vec<u8> {
        self.rgba
    }
}
