//! Pure-Rust PDF rasterization backend for pdfnotes.
//!
//! Wraps [`hayro`](https://crates.io/crates/hayro), a portable pure-Rust PDF
//! rasterizer, behind the small value types of [`pdfnotes_core`]. There is no
//! native dependency and no `unsafe` code, so the same code path runs on macOS,
//! Linux, Windows, Android and iOS.

mod document;

pub use document::PdfDocument;
