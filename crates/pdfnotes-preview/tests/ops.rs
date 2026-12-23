//! Tests for the file-level preview operations (1-based page numbers).

use std::path::{Path, PathBuf};

use pdfnotes_core::{Error, RenderSpec};
use pdfnotes_preview::ops::{
    default_all_output_dir, default_page_output, document_info, format_info, format_summary,
    render_all_pages, render_page,
};
use pdfnotes_testkit::{PageSpec, PdfBuilder};

fn dpi(value: f32) -> RenderSpec {
    RenderSpec::new(value).unwrap()
}

/// Two pages: page 1 has a red square at the bottom-left, page 2 is blank.
fn sample_pdf() -> Vec<u8> {
    PdfBuilder::new()
        .page(PageSpec::with_content(
            200.0,
            400.0,
            "1 0 0 rg 0 0 100 100 re f",
        ))
        .page(PageSpec::blank(300.0, 500.0))
        .build()
}

fn write_sample(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, sample_pdf()).unwrap();
    path
}

// --- document_info ----------------------------------------------------------

#[test]
fn document_info_reports_one_based_pages_with_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");

    let info = document_info(&input).unwrap();

    assert_eq!(info.path, input);
    assert_eq!(info.page_count, 2);
    assert_eq!(info.pages.len(), 2);
    assert_eq!(info.pages[0].number, 1);
    assert_eq!(info.pages[0].size.width_pt(), 200.0);
    assert_eq!(info.pages[0].size.height_pt(), 400.0);
    assert_eq!(info.pages[1].number, 2);
    assert_eq!(info.pages[1].size.width_pt(), 300.0);
    assert_eq!(info.pages[1].size.height_pt(), 500.0);
}

#[test]
fn document_info_reports_missing_files_as_io_errors() {
    let dir = tempfile::tempdir().unwrap();
    let err = document_info(&dir.path().join("does-not-exist.pdf")).unwrap_err();

    assert!(matches!(err, Error::Io(_)), "{err}");
}

#[test]
fn document_info_rejects_non_pdf_content() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("fake.pdf");
    std::fs::write(&input, b"hello world").unwrap();

    let err = document_info(&input).unwrap_err();

    assert!(matches!(err, Error::InvalidPdf(_)), "{err}");
}

#[test]
fn format_info_lists_page_count_and_dimensions() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");
    let info = document_info(&input).unwrap();

    let text = format_info(&info);

    assert!(text.contains("Pages: 2"), "{text}");
    assert!(text.contains("1: 200.0 x 400.0 pt"), "{text}");
    assert!(text.contains("2: 300.0 x 500.0 pt"), "{text}");
    assert!(text.contains("notes.pdf"), "{text}");
}

// --- render_page ------------------------------------------------------------

#[test]
fn render_page_writes_a_png_with_the_expected_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");
    let out = dir.path().join("out.png");

    let summary = render_page(&input, 1, dpi(72.0), &out).unwrap();

    assert_eq!(summary.page_number, 1);
    assert_eq!(summary.dpi, 72.0);
    assert_eq!(summary.size.width(), 200);
    assert_eq!(summary.size.height(), 400);
    assert_eq!(summary.output, out);

    let page = pdfnotes_preview::png_encode::decode_png(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(page.width(), 200);
    assert_eq!(page.height(), 400);
    assert_eq!(page.pixel(50, 350), Some([255, 0, 0, 255]));
    assert_eq!(page.pixel(50, 50), Some([255, 255, 255, 255]));
}

#[test]
fn render_page_creates_missing_output_directories() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");
    let out = dir.path().join("a/b/c.png");

    render_page(&input, 2, dpi(36.0), &out).unwrap();

    assert!(out.is_file());
}

#[test]
fn render_page_rejects_page_zero_and_pages_past_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");
    let out = dir.path().join("out.png");

    let err = render_page(&input, 0, dpi(72.0), &out).unwrap_err();
    assert!(
        matches!(
            err,
            Error::PageOutOfRange {
                requested: 0,
                count: 2
            }
        ),
        "{err}"
    );

    let err = render_page(&input, 3, dpi(72.0), &out).unwrap_err();
    assert!(
        matches!(
            err,
            Error::PageOutOfRange {
                requested: 3,
                count: 2
            }
        ),
        "{err}"
    );
    assert!(!out.exists());
}

// --- render_all_pages -------------------------------------------------------

#[test]
fn render_all_pages_writes_one_file_per_page() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");
    let out_dir = dir.path().join("pages");

    let summaries = render_all_pages(&input, dpi(72.0), &out_dir).unwrap();

    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].page_number, 1);
    assert_eq!(summaries[0].output, out_dir.join("notes-page1.png"));
    assert_eq!(summaries[1].page_number, 2);
    assert_eq!(summaries[1].output, out_dir.join("notes-page2.png"));
    for summary in &summaries {
        assert!(summary.output.is_file(), "{:?} missing", summary.output);
    }
}

// --- default paths ----------------------------------------------------------

#[test]
fn default_output_paths_are_next_to_the_input() {
    let input = Path::new("/tmp/somewhere/lecture.pdf");

    assert_eq!(
        default_page_output(input, 3),
        PathBuf::from("/tmp/somewhere/lecture-page3.png")
    );
    assert_eq!(
        default_all_output_dir(input),
        PathBuf::from("/tmp/somewhere/lecture-pages")
    );
}

// --- formatting -------------------------------------------------------------

#[test]
fn format_summary_mentions_output_size_and_dpi() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");
    let out = dir.path().join("out.png");
    let summary = render_page(&input, 1, dpi(144.0), &out).unwrap();

    let text = format_summary(&summary);

    assert!(text.contains("out.png"), "{text}");
    assert!(text.contains("400 x 800 px"), "{text}");
    assert!(text.contains("144 dpi"), "{text}");
}

// --- export_pages -----------------------------------------------------------

#[test]
fn export_pages_as_png_writes_one_file_per_selected_page_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");
    let out_dir = dir.path().join("export");

    let summaries =
        pdfnotes_preview::ops::export_pages_as_png(&input, &[2, 1], dpi(72.0), &out_dir).unwrap();

    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].page_number, 2);
    assert_eq!(summaries[0].output, out_dir.join("notes-page2.png"));
    assert_eq!(summaries[1].page_number, 1);
    assert!(summaries[0].output.is_file() && summaries[1].output.is_file());
    // Page 2 is 300x500 pt, page 1 is 200x400 pt at 72 dpi.
    assert_eq!(summaries[0].size.width(), 300);
    assert_eq!(summaries[1].size.width(), 200);
}

#[test]
fn export_pages_rejects_empty_and_invalid_selections() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");
    let out_dir = dir.path().join("export");

    let err =
        pdfnotes_preview::ops::export_pages_as_png(&input, &[], dpi(72.0), &out_dir).unwrap_err();
    assert!(matches!(err, Error::InvalidSpec(_)), "{err}");

    let err = pdfnotes_preview::ops::export_pages_as_png(&input, &[1, 5], dpi(72.0), &out_dir)
        .unwrap_err();
    assert!(
        matches!(
            err,
            Error::PageOutOfRange {
                requested: 5,
                count: 2
            }
        ),
        "{err}"
    );
}
