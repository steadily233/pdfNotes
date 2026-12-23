//! Headless view-model for the pdfnotes viewer.
//!
//! Contains the GUI-independent logic of viewing a PDF page: navigation, zoom
//! and pan ([`ViewerState`]) plus the decision which resolution to rasterize
//! and when to re-render (`policy`). The desktop shell (`pdfnotes-desktop`)
//! and future mobile shells only translate input events into calls on these
//! types and draw the result.

pub mod policy;
pub mod state;

pub use policy::{DPI_STEP, RenderKey, dpi_for_zoom, needs_rerender, render_spec_for};
pub use state::{MAX_ZOOM, MIN_ZOOM, ViewerState};
