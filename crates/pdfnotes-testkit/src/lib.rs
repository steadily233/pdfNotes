//! Deterministic PDF fixtures for tests.
//!
//! Instead of checking binary files into the repository, tests build exactly
//! the PDF they need from scratch. The builder writes a minimal, spec-conformant
//! PDF 1.7 with a classic cross-reference table.

mod pdf_builder;

pub use pdf_builder::{PageSpec, PdfBuilder, Rotation};
