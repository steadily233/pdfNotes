//! Render policy: which resolution a page needs on screen and when the
//! currently cached raster is good enough.

use pdfnotes_core::{MAX_DPI, MIN_DPI, RenderSpec};

/// Resolution granularity in dpi. Quantizing avoids re-rendering on every
/// frame during a smooth zoom gesture.
pub const DPI_STEP: f32 = 4.0;

/// Relative dpi deviation that is still considered "sharp enough".
const DPI_TOLERANCE: f32 = 0.05;

/// Identifies one rasterized state of the viewer: page + resolution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderKey {
    /// Zero-based page index.
    pub page: usize,
    /// Resolution the page was (or should be) rendered at.
    pub spec: RenderSpec,
}

/// Computes the dpi needed to show a page at `zoom` logical pixels per point
/// on a display with `pixels_per_point` physical pixels per logical pixel.
///
/// The result is clamped to the supported range, raised to the next multiple
/// of [`DPI_STEP`] and is always a valid [`RenderSpec`] resolution.
pub fn dpi_for_zoom(zoom: f32, pixels_per_point: f32) -> f32 {
    let raw =
        if zoom.is_finite() && zoom > 0.0 && pixels_per_point.is_finite() && pixels_per_point > 0.0
        {
            zoom * pixels_per_point * 72.0
        } else {
            RenderSpec::DEFAULT_DPI
        };
    let clamped = raw.clamp(MIN_DPI, MAX_DPI);
    ((clamped / DPI_STEP).ceil() * DPI_STEP).clamp(MIN_DPI, MAX_DPI)
}

/// Convenience wrapper around [`dpi_for_zoom`] returning a [`RenderSpec`].
pub fn render_spec_for(zoom: f32, pixels_per_point: f32) -> RenderSpec {
    RenderSpec::new(dpi_for_zoom(zoom, pixels_per_point)).unwrap_or_default()
}

/// Decides whether a new rasterization is needed given the currently cached
/// key (`current`) and the desired one (`wanted`).
///
/// Re-renders on page changes and when the cached resolution deviates by more
/// than 5 % (but not for sub-step differences caused by zooming smoothly).
pub fn needs_rerender(current: Option<RenderKey>, wanted: RenderKey) -> bool {
    match current {
        None => true,
        Some(current) if current.page != wanted.page => true,
        Some(current) => {
            let ratio = current.spec.dpi() / wanted.spec.dpi();
            !(1.0 - DPI_TOLERANCE..=1.0 + DPI_TOLERANCE).contains(&ratio)
        }
    }
}
