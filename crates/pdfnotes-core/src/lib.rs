//! Platform-independent domain types for pdfnotes.
//!
//! This crate contains value types only: no I/O, no PDF parsing, no platform
//! code. Everything here is deterministic and cheap to unit-test, so it is the
//! shared vocabulary between the rendering backend, the CLI preview tool and
//! (later) the mobile UI shells.

/// Error type shared by all pdfnotes crates.
pub mod error;
/// Geometric value types (page dimensions in PDF points).
pub mod geometry;
/// Rasterization request and result types.
pub mod render;
/// Text line boxes (page points) for highlighter snapping.
pub mod text;

pub use error::{Error, Result};
pub use geometry::PageSize;
pub use render::{
    MAX_DPI, MAX_PIXEL_SIDE, MAX_PIXELS, MIN_DPI, PixelSize, RenderSpec, RenderedPage,
};
pub use text::TextLine;
