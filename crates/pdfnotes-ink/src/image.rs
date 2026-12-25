//! Image elements: raster images placed on a page (e.g. screenshots).
//!
//! An image is stored as its encoded file bytes (PNG or JPEG) plus a
//! rectangle on the page (`x`, `y`, `width`, `height` in PDF points, origin
//! top-left like [`crate::InkPoint`]). The PDF writer embeds the bytes as an
//! image XObject and positions it via the rectangle; the canvas moves and
//! scales it with the lasso tool just like strokes.

use crate::geometry::InkPoint;
use pdfnotes_core::PageSize;

/// Supported raster image formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    /// PNG (8-bit RGB/RGBA, decoded with the `png` crate when rasterized).
    Png,
    /// JPEG (kept as-is in the PDF via `/DCTDecode`).
    Jpeg,
}

impl ImageFormat {
    /// Detects the format from the leading magic bytes.
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            Some(Self::Png)
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else {
            None
        }
    }
}

/// A raster image placed on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageElement {
    /// Stable id (same id space as [`crate::StrokeId`]).
    pub id: crate::StrokeId,
    /// Zero-based page index.
    pub page: usize,
    /// Top-left corner of the image on the page (PDF points, y down).
    pub origin: InkPoint,
    /// Displayed width on the page in PDF points.
    pub width_pt: f32,
    /// Displayed height on the page in PDF points.
    pub height_pt: f32,
    /// Pixel width of the raster.
    pub pixel_width: u32,
    /// Pixel height of the raster.
    pub pixel_height: u32,
    /// Encoded image bytes (PNG or JPEG as provided).
    pub data: Vec<u8>,
    /// Format of `data`.
    pub format: ImageFormat,
}

impl ImageElement {
    /// Bounding box `(min_x, min_y, max_x, max_y)` in page points.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        (
            self.origin.x,
            self.origin.y,
            self.origin.x + self.width_pt,
            self.origin.y + self.height_pt,
        )
    }

    /// Whether the point (page coordinates) lies inside the image.
    pub fn contains(&self, point: InkPoint) -> bool {
        let (min_x, min_y, max_x, max_y) = self.bounds();
        point.x >= min_x && point.x <= max_x && point.y >= min_y && point.y <= max_y
    }
}

/// Places an image centred inside `page_size` with the given fraction of the
/// page width, keeping the pixel aspect ratio. `fraction` is clamped to
/// `0.05..=1.0`. Returns `(origin, width_pt, height_pt)`.
pub fn centered_placement(
    page_size: PageSize,
    pixel_width: u32,
    pixel_height: u32,
    fraction: f32,
) -> (InkPoint, f32, f32) {
    let fraction = fraction.clamp(0.05, 1.0);
    let width_pt = page_size.width_pt() * fraction;
    let aspect = pixel_height as f32 / pixel_width.max(1) as f32;
    let height_pt = width_pt * aspect;
    // If the image would be taller than the page, shrink to the page height.
    let (width_pt, height_pt) = if height_pt > page_size.height_pt() {
        (
            width_pt * page_size.height_pt() / height_pt,
            page_size.height_pt(),
        )
    } else {
        (width_pt, height_pt)
    };
    let origin = InkPoint::new(
        (page_size.width_pt() - width_pt) / 2.0,
        (page_size.height_pt() - height_pt) / 2.0,
    );
    (origin, width_pt, height_pt)
}

/// Scales the image rectangle uniformly by `factor` around the centre of
/// `(min_x, min_y, max_x, max_y)` and returns the new `(origin, w, h)`.
pub fn scale_rect(
    origin: InkPoint,
    width_pt: f32,
    height_pt: f32,
    centre: (f32, f32),
    factor: f32,
) -> (InkPoint, f32, f32) {
    let new_width = width_pt * factor;
    let new_height = height_pt * factor;
    let cx = (origin.x + width_pt / 2.0 - centre.0) * factor + centre.0;
    let cy = (origin.y + height_pt / 2.0 - centre.1) * factor + centre.1;
    (
        InkPoint::new(cx - new_width / 2.0, cy - new_height / 2.0),
        new_width,
        new_height,
    )
}

/// Parses a PNG header to get its pixel dimensions (without decoding pixels).
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || ImageFormat::sniff(bytes) != Some(ImageFormat::Png) {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    (width > 0 && height > 0).then_some((width, height))
}

/// Parses a JPEG SOF marker to get its pixel dimensions (without decoding).
pub fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if ImageFormat::sniff(bytes) != Some(ImageFormat::Jpeg) {
        return None;
    }
    let mut index = 2; // skip SOI
    while index + 4 <= bytes.len() {
        if bytes[index] != 0xFF {
            index += 1;
            continue;
        }
        let marker = bytes[index + 1];
        if marker == 0xFF {
            index += 1;
            continue;
        }
        // Standalone markers without length.
        if matches!(marker, 0xD8 | 0xD9 | 0x01 | 0xD0..=0xD7) {
            index += 2;
            continue;
        }
        let length = u16::from_be_bytes([bytes[index + 2], bytes[index + 3]]) as usize;
        if length < 2 || index + 2 + length > bytes.len() {
            return None;
        }
        // SOF0..SOF15 (excluding DHT/DAC/DNL).
        if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            if index + 9 > bytes.len() {
                return None;
            }
            let height = u32::from(u16::from_be_bytes([bytes[index + 5], bytes[index + 6]]));
            let width = u32::from(u16::from_be_bytes([bytes[index + 7], bytes[index + 8]]));
            return (width > 0 && height > 0).then_some((width, height));
        }
        index += 2 + length;
    }
    None
}

/// Detects the image format and pixel dimensions of encoded image bytes.
pub fn image_dimensions(bytes: &[u8]) -> Option<(ImageFormat, u32, u32)> {
    match ImageFormat::sniff(bytes)? {
        ImageFormat::Png => png_dimensions(bytes).map(|(w, h)| (ImageFormat::Png, w, h)),
        ImageFormat::Jpeg => jpeg_dimensions(bytes).map(|(w, h)| (ImageFormat::Jpeg, w, h)),
    }
}
