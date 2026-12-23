//! Behavioural tests for inserting new pages (blank or squared grid) into a PDF.

use pdfnotes_core::{Error, RenderSpec};
use pdfnotes_ink::{InkPoint, Stroke, StrokeId, StrokeStyle};
use pdfnotes_pdf::{AnnotatedPdf, GRID_STEP_PT, PageTemplate};
use pdfnotes_render::PdfDocument;
use pdfnotes_testkit::{PageSpec, PdfBuilder};

fn two_pages() -> Vec<u8> {
    PdfBuilder::new()
        .page(PageSpec::blank(200.0, 300.0))
        .page(PageSpec::blank(400.0, 500.0))
        .build()
}

fn stroke_on(page: usize, id: u64) -> Stroke {
    Stroke {
        id: StrokeId::new(id),
        page,
        style: StrokeStyle::PEN,
        points: vec![InkPoint::new(10.0, 10.0), InkPoint::new(50.0, 40.0)],
        pressures: vec![0.8, 0.8],
    }
}

fn page_sizes(pdf: &AnnotatedPdf) -> Vec<(f32, f32)> {
    (0..pdf.page_count())
        .map(|page| {
            let size = pdf.page_size(page).expect("page size");
            (size.width_pt(), size.height_pt())
        })
        .collect()
}

fn render_page(bytes: Vec<u8>, page: usize) -> pdfnotes_core::RenderedPage {
    let doc = PdfDocument::open(bytes).expect("renders");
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
fn blank_page_is_inserted_after_the_reference_page_with_the_same_size() {
    let mut pdf = AnnotatedPdf::open(two_pages()).unwrap();

    let index = pdf.insert_page_after(0, PageTemplate::Blank).unwrap();

    assert_eq!(index, 1);
    assert_eq!(pdf.page_count(), 3);
    assert_eq!(
        page_sizes(&pdf),
        vec![(200.0, 300.0), (200.0, 300.0), (400.0, 500.0)]
    );
}

#[test]
fn inserting_in_the_middle_keeps_the_page_order() {
    let bytes = PdfBuilder::new()
        .page(PageSpec::blank(100.0, 100.0))
        .page(PageSpec::blank(200.0, 200.0))
        .page(PageSpec::blank(300.0, 300.0))
        .build();
    let mut pdf = AnnotatedPdf::open(bytes).unwrap();

    let index = pdf.insert_page_after(1, PageTemplate::Grid).unwrap();

    assert_eq!(index, 2);
    assert_eq!(
        page_sizes(&pdf),
        vec![
            (100.0, 100.0),
            (200.0, 200.0),
            (200.0, 200.0),
            (300.0, 300.0)
        ]
    );
}

#[test]
fn insert_rejects_out_of_range_indices() {
    let mut pdf = AnnotatedPdf::open(two_pages()).unwrap();

    let err = pdf.insert_page_after(2, PageTemplate::Blank).unwrap_err();

    assert!(
        matches!(
            err,
            Error::PageOutOfRange {
                requested: 2,
                count: 2
            }
        ),
        "{err}"
    );
    assert_eq!(pdf.page_count(), 2);
}

#[test]
fn blank_page_stays_white_and_grid_page_shows_lines() {
    let mut pdf = AnnotatedPdf::open(two_pages()).unwrap();
    pdf.insert_page_after(0, PageTemplate::Blank).unwrap();
    pdf.insert_page_after(1, PageTemplate::Grid).unwrap();
    let bytes = pdf.save().unwrap();

    let blank = render_page(bytes.clone(), 1);
    let grid = render_page(bytes, 2);

    assert_eq!(blank.size().width(), 200);
    assert_eq!(non_white_pixels(&blank), 0, "blank page must stay white");
    let grid_pixels = non_white_pixels(&grid);
    assert!(
        grid_pixels > 2_000,
        "grid page should show many grid line pixels, got {grid_pixels}"
    );

    // The first vertical grid line sits at x = GRID_STEP_PT (5 mm).
    let line_x = (GRID_STEP_PT as u32) - 1..=(GRID_STEP_PT as u32) + 1;
    let darkest = line_x
        .map(|x| grid.pixel(x, 120).unwrap())
        .map(|px| px[0].min(px[1]).min(px[2]))
        .min()
        .unwrap();
    assert!(
        darkest < 245,
        "expected a grid line near x={GRID_STEP_PT}, got {darkest}"
    );
}

#[test]
fn grid_spacing_is_five_millimetres() {
    let five_mm_pt = 5.0 / 25.4 * 72.0;

    assert!((GRID_STEP_PT - five_mm_pt).abs() < 0.01, "{GRID_STEP_PT}");
}

#[test]
fn inserted_page_survives_incremental_and_compact_save() {
    let mut pdf = AnnotatedPdf::open(two_pages()).unwrap();
    pdf.insert_page_after(0, PageTemplate::Grid).unwrap();

    let incremental = pdf.save().unwrap();
    let reopened = AnnotatedPdf::open(incremental.clone()).unwrap();
    assert_eq!(reopened.page_count(), 3);
    assert_eq!(
        page_sizes(&reopened),
        vec![(200.0, 300.0), (200.0, 300.0), (400.0, 500.0)]
    );
    assert!(non_white_pixels(&render_page(incremental, 1)) > 2_000);

    let mut pdf = AnnotatedPdf::open(two_pages()).unwrap();
    pdf.insert_page_after(1, PageTemplate::Grid).unwrap();
    let compact = pdf.save_compact().unwrap();
    let reopened = AnnotatedPdf::open(compact.clone()).unwrap();
    assert_eq!(reopened.page_count(), 3);
    assert_eq!(page_sizes(&reopened)[2], (400.0, 500.0));
    assert!(non_white_pixels(&render_page(compact, 2)) > 2_000);
}

#[test]
fn existing_annotations_move_with_their_pages() {
    let mut pdf = AnnotatedPdf::open(two_pages()).unwrap();
    pdf.write_annotations(&[stroke_on(1, 7)]).unwrap();

    pdf.insert_page_after(0, PageTemplate::Blank).unwrap();

    let annotations = pdf.read_annotations().unwrap();
    assert_eq!(annotations.len(), 1);
    assert_eq!(
        annotations[0].page, 2,
        "annotation shifted to the next page"
    );
    assert_eq!(annotations[0].stroke.id, StrokeId::new(7));

    // New annotations on the inserted page can be added alongside.
    pdf.write_annotations(&[stroke_on(2, 7), stroke_on(1, 8)])
        .unwrap();
    let annotations = pdf.read_annotations().unwrap();
    assert_eq!(
        annotations.iter().map(|ink| ink.page).collect::<Vec<_>>(),
        vec![1, 2]
    );
}

#[test]
fn inserting_twice_keeps_everything_consistent() {
    let mut pdf = AnnotatedPdf::open(two_pages()).unwrap();
    pdf.insert_page_after(0, PageTemplate::Blank).unwrap();
    let index = pdf.insert_page_after(1, PageTemplate::Grid).unwrap();
    assert_eq!(index, 2);
    assert_eq!(pdf.page_count(), 4);

    let bytes = pdf.save().unwrap();
    let mut reopened = AnnotatedPdf::open(bytes).unwrap();
    let after = reopened.insert_page_after(3, PageTemplate::Blank).unwrap();
    assert_eq!(after, 4);
    assert_eq!(reopened.page_count(), 5);
    assert_eq!(page_sizes(&reopened)[4], (400.0, 500.0));
}
