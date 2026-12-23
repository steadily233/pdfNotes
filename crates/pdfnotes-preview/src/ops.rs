//! File-level preview operations.
//!
//! This is the user-facing layer: page numbers are **1-based** here, and
//! paths are plain files on disk. The lower [`pdfnotes_render`] layer works
//! with zero-based page indices.

use std::fs;
use std::path::{Path, PathBuf};

use pdfnotes_core::{Error, PageSize, PixelSize, RenderSpec, Result};
use pdfnotes_render::PdfDocument;

use crate::png_encode::write_png;

/// Metadata of one page as reported by [`document_info`].
#[derive(Debug, Clone, PartialEq)]
pub struct PageInfo {
    /// 1-based page number.
    pub number: usize,
    /// Physical page size in PDF points.
    pub size: PageSize,
}

/// Summary of a document as reported by [`document_info`].
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentInfo {
    /// Path of the inspected PDF file.
    pub path: PathBuf,
    /// Total number of pages.
    pub page_count: usize,
    /// One entry per page, in document order.
    pub pages: Vec<PageInfo>,
}

/// Result of rendering a single page to a PNG file.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderSummary {
    /// 1-based page number that was rendered.
    pub page_number: usize,
    /// Resolution used for rasterization.
    pub dpi: f32,
    /// Raster dimensions of the written PNG.
    pub size: PixelSize,
    /// Path of the written PNG.
    pub output: PathBuf,
}

/// Reads document metadata and the size of every page.
pub fn document_info(path: &Path) -> Result<DocumentInfo> {
    let doc = open_document(path)?;
    let page_count = doc.page_count();

    let mut pages = Vec::with_capacity(page_count);
    for index in 0..page_count {
        pages.push(PageInfo {
            number: index + 1,
            size: doc.page_size(index)?,
        });
    }

    Ok(DocumentInfo {
        path: path.to_path_buf(),
        page_count,
        pages,
    })
}

/// Renders one page (1-based) to a PNG file at `out`.
pub fn render_page(
    input: &Path,
    page_number: usize,
    spec: RenderSpec,
    out: &Path,
) -> Result<RenderSummary> {
    let doc = open_document(input)?;
    let count = doc.page_count();
    let index = checked_index(page_number, count)?;

    let rendered = doc.render_page(index, spec)?;
    write_png(out, &rendered)?;

    Ok(RenderSummary {
        page_number,
        dpi: spec.dpi(),
        size: rendered.size(),
        output: out.to_path_buf(),
    })
}

/// Renders every page into `out_dir`, one PNG per page.
///
/// Files are named `<stem>-page<N>.png`, where `<stem>` is the input file
/// name without extension. The directory is created if missing.
pub fn render_all_pages(
    input: &Path,
    spec: RenderSpec,
    out_dir: &Path,
) -> Result<Vec<RenderSummary>> {
    let doc = open_document(input)?;
    let stem = file_stem(input);
    fs::create_dir_all(out_dir)?;

    let mut summaries = Vec::with_capacity(doc.page_count());
    for index in 0..doc.page_count() {
        let rendered = doc.render_page(index, spec)?;
        let page_number = index + 1;
        let output = out_dir.join(page_file_name(&stem, page_number));
        write_png(&output, &rendered)?;
        summaries.push(RenderSummary {
            page_number,
            dpi: spec.dpi(),
            size: rendered.size(),
            output,
        });
    }
    Ok(summaries)
}

/// Exports the given (1-based) pages as PNG files into `out_dir`, named
/// `<stem>-page<N>.png` (N = the source page number). Pages are written in
/// the given order. The directory is created if missing.
pub fn export_pages_as_png(
    input: &Path,
    pages: &[usize],
    spec: RenderSpec,
    out_dir: &Path,
) -> Result<Vec<RenderSummary>> {
    if pages.is_empty() {
        return Err(Error::InvalidSpec(
            "export needs at least one page".to_string(),
        ));
    }
    let doc = open_document(input)?;
    let count = doc.page_count();
    let stem = file_stem(input);
    fs::create_dir_all(out_dir)?;

    let mut summaries = Vec::with_capacity(pages.len());
    for &page_number in pages {
        let index = checked_index(page_number, count)?;
        let rendered = doc.render_page(index, spec)?;
        let output = out_dir.join(page_file_name(&stem, page_number));
        write_png(&output, &rendered)?;
        summaries.push(RenderSummary {
            page_number,
            dpi: spec.dpi(),
            size: rendered.size(),
            output,
        });
    }
    Ok(summaries)
}

/// Default output file for a single page: `<dir>/<stem>-page<N>.png`.
pub fn default_page_output(input: &Path, page_number: usize) -> PathBuf {
    let stem = file_stem(input);
    input.with_file_name(page_file_name(&stem, page_number))
}

/// Default output directory for `--all`: `<dir>/<stem>-pages`.
pub fn default_all_output_dir(input: &Path) -> PathBuf {
    let stem = file_stem(input);
    input.with_file_name(format!("{stem}-pages"))
}

/// Human-readable rendering of [`DocumentInfo`].
pub fn format_info(info: &DocumentInfo) -> String {
    let mut text = format!("{}\nPages: {}\n", info.path.display(), info.page_count);
    for page in &info.pages {
        text.push_str(&format!(
            "  {:>3}: {:.1} x {:.1} pt\n",
            page.number,
            page.size.width_pt(),
            page.size.height_pt()
        ));
    }
    text
}

/// Human-readable rendering of [`RenderSummary`].
pub fn format_summary(summary: &RenderSummary) -> String {
    format!(
        "page {} -> {} ({} x {} px at {:.0} dpi)\n",
        summary.page_number,
        summary.output.display(),
        summary.size.width(),
        summary.size.height(),
        summary.dpi
    )
}

fn open_document(path: &Path) -> Result<PdfDocument> {
    PdfDocument::open(fs::read(path)?)
}

fn checked_index(page_number: usize, page_count: usize) -> Result<usize> {
    if page_number == 0 || page_number > page_count {
        return Err(Error::PageOutOfRange {
            requested: page_number,
            count: page_count,
        });
    }
    Ok(page_number - 1)
}

fn file_stem(input: &Path) -> String {
    input.file_stem().map_or_else(
        || "document".to_string(),
        |stem| stem.to_string_lossy().into_owned(),
    )
}

fn page_file_name(stem: &str, page_number: usize) -> String {
    format!("{stem}-page{page_number}.png")
}
