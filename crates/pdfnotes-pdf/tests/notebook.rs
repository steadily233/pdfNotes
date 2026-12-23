//! Tests for creating a brand-new notebook PDF (no existing PDF needed).

use pdfnotes_core::{Error, RenderSpec};
use pdfnotes_ink::{InkPoint, Stroke, StrokeId, StrokeStyle};
use pdfnotes_pdf::{A4_HEIGHT_PT, A4_WIDTH_PT, AnnotatedPdf, PageTemplate, new_notebook};
use pdfnotes_render::PdfDocument;

fn render_page(bytes: Vec<u8>, page: usize) -> pdfnotes_core::RenderedPage {
    let doc = PdfDocument::open(bytes).expect("notebook renders");
    doc.render_page(page, RenderSpec::new(72.0).unwrap())
        .expect("page renders")
}

fn non_white_pixels(page: &pdfnotes_core::RenderedPage) -> usize {
    page.rgba()
        .chunks_exact(4)
        .filter(|px| px[0] < 250 || px[1] < 250 || px[2] < 250)
        .count()
}

#[test]
fn new_blank_notebook_has_the_requested_pages_in_a4() {
    let bytes = new_notebook(3, PageTemplate::Blank).unwrap();

    let pdf = AnnotatedPdf::open(bytes).unwrap();
    assert_eq!(pdf.page_count(), 3);
    for page in 0..3 {
        let size = pdf.page_size(page).unwrap();
        assert!((size.width_pt() - A4_WIDTH_PT).abs() < 0.01, "{size:?}");
        assert!((size.height_pt() - A4_HEIGHT_PT).abs() < 0.01, "{size:?}");
    }
    assert!(pdf.read_annotations().unwrap().is_empty());
}

#[test]
fn blank_notebook_pages_render_pure_white() {
    let bytes = new_notebook(2, PageTemplate::Blank).unwrap();

    for page in 0..2 {
        let rendered = render_page(bytes.clone(), page);
        assert_eq!(non_white_pixels(&rendered), 0, "page {page} must be blank");
    }
}

#[test]
fn grid_notebook_pages_all_render_a_grid() {
    let bytes = new_notebook(2, PageTemplate::Grid).unwrap();

    for page in 0..2 {
        let rendered = render_page(bytes.clone(), page);
        assert!(
            non_white_pixels(&rendered) > 5_000,
            "page {page} should show the grid, got {}",
            non_white_pixels(&rendered)
        );
    }
}

#[test]
fn notebook_rejects_zero_pages() {
    let err = new_notebook(0, PageTemplate::Blank).unwrap_err();

    assert!(matches!(err, Error::InvalidSpec(_)), "{err}");
}

#[test]
fn a_created_notebook_accepts_annotations_and_roundtrips() {
    let bytes = new_notebook(2, PageTemplate::Grid).unwrap();
    let mut pdf = AnnotatedPdf::open(bytes).unwrap();
    let stroke = Stroke {
        id: StrokeId::new(1),
        page: 1,
        style: StrokeStyle::PEN,
        points: vec![InkPoint::new(40.0, 60.0), InkPoint::new(120.0, 80.0)],
        pressures: vec![0.8, 0.8],
        sharp: false,
    };

    pdf.write_annotations(std::slice::from_ref(&stroke))
        .unwrap();
    let saved = pdf.save().unwrap();

    let reopened = AnnotatedPdf::open(saved.clone()).unwrap();
    assert_eq!(reopened.page_count(), 2);
    let annotations = reopened.read_annotations().unwrap();
    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].page, 1);
    assert_eq!(annotations[0].stroke.points, stroke.points);
    assert!(non_white_pixels(&render_page(saved, 1)) > 5_000);
}

#[test]
fn custom_page_size_and_single_page_notebooks_work() {
    let bytes = pdfnotes_pdf::new_notebook_with_size(
        pdfnotes_core::PageSize::new(300.0, 400.0).unwrap(),
        1,
        PageTemplate::Blank,
    )
    .unwrap();

    let pdf = AnnotatedPdf::open(bytes).unwrap();
    assert_eq!(pdf.page_count(), 1);
    assert_eq!(pdf.page_size(0).unwrap().width_pt(), 300.0);
    assert_eq!(pdf.page_size(0).unwrap().height_pt(), 400.0);
}

#[test]
fn new_pages_can_be_inserted_into_a_created_notebook() {
    let mut pdf = AnnotatedPdf::open(new_notebook(1, PageTemplate::Blank).unwrap()).unwrap();

    let index = pdf.insert_page_after(0, PageTemplate::Grid).unwrap();

    assert_eq!(index, 1);
    assert_eq!(pdf.page_count(), 2);
    let bytes = pdf.save().unwrap();
    assert!(non_white_pixels(&render_page(bytes, 1)) > 5_000);
}
