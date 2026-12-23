use thiserror::Error;

/// Convenience alias used across all pdfnotes crates.
pub type Result<T> = std::result::Result<T, Error>;

/// All errors surfaced by the pdfnotes core and its adapters.
///
/// The variants are intentionally coarse: the UI shells map them to user
/// messages, and a stable, small error surface keeps the future FFI boundary
/// (UniFFI) simple.
#[derive(Debug, Error)]
pub enum Error {
    /// The input bytes are not a readable PDF document.
    #[error("invalid PDF: {0}")]
    InvalidPdf(String),

    /// A page outside the document was requested.
    ///
    /// `requested` is the page index exactly as passed to the API that failed
    /// (zero-based for [`crate`]-level document APIs; the preview layer
    /// validates one-based page numbers before calling into the renderer).
    #[error("page {requested} out of range (document has {count} pages)")]
    PageOutOfRange {
        /// The page that was asked for.
        requested: usize,
        /// Number of pages the document actually has.
        count: usize,
    },

    /// A value (page size, resolution, page number) violates the supported bounds.
    #[error("invalid render spec: {0}")]
    InvalidSpec(String),

    /// The rasterizer failed to produce an image for a page.
    #[error("render failed: {0}")]
    Render(String),

    /// An image could not be encoded.
    #[error("image encoding failed: {0}")]
    Encode(String),

    /// File system access failed.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
