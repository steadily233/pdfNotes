//! Behavioural tests for the PDF rasterization backend.

use pdfnotes_core::{Error, PageSize, PixelSize, RenderSpec, RenderedPage};
use pdfnotes_render::PdfDocument;
use pdfnotes_testkit::{PageSpec, PdfBuilder, Rotation};

/// Solid red square covering the bottom-left 100 x 100 pt of the page.
const RED_SQUARE: &str = "1 0 0 rg 0 0 100 100 re f";
/// Solid blue square covering the bottom-left 100 x 100 pt of the page.
const BLUE_SQUARE: &str = "0 0 1 rg 0 0 100 100 re f";

fn open(builder: PdfBuilder) -> PdfDocument {
    PdfDocument::open(builder.build()).expect("fixture must open")
}

fn count_pixels(page: &RenderedPage, color: [u8; 4]) -> usize {
    page.rgba()
        .chunks_exact(4)
        .filter(|px| *px == color)
        .count()
}

fn dpi(value: f32) -> RenderSpec {
    RenderSpec::new(value).expect("valid dpi")
}

// --- Document metadata ------------------------------------------------------

#[test]
fn page_count_and_sizes_match_the_document() {
    let doc = open(
        PdfBuilder::new()
            .page(PageSpec::blank(200.0, 400.0))
            .page(PageSpec::blank(612.0, 792.0)),
    );

    assert_eq!(doc.page_count(), 2);
    assert_eq!(
        doc.page_size(0).unwrap(),
        PageSize::new(200.0, 400.0).unwrap()
    );
    assert_eq!(
        doc.page_size(1).unwrap(),
        PageSize::new(612.0, 792.0).unwrap()
    );
}

#[test]
fn rotated_page_reports_swapped_size() {
    let doc =
        open(PdfBuilder::new().page(PageSpec::blank(200.0, 400.0).rotate(Rotation::Clockwise90)));

    assert_eq!(
        doc.page_size(0).unwrap(),
        PageSize::new(400.0, 200.0).unwrap()
    );
}

#[test]
fn invalid_pdf_is_rejected() {
    let err = PdfDocument::open(b"this is definitely not a pdf".to_vec()).unwrap_err();

    assert!(matches!(err, Error::InvalidPdf(_)), "{err}");
}

#[test]
fn out_of_range_pages_are_rejected() {
    let doc = open(PdfBuilder::new().page(PageSpec::blank(100.0, 100.0)));

    let err = doc.page_size(1).unwrap_err();
    assert!(
        matches!(
            err,
            Error::PageOutOfRange {
                requested: 1,
                count: 1
            }
        ),
        "{err}"
    );

    let err = doc.render_page(9, dpi(72.0)).unwrap_err();
    assert!(
        matches!(
            err,
            Error::PageOutOfRange {
                requested: 9,
                count: 1
            }
        ),
        "{err}"
    );
}

// --- Rendering --------------------------------------------------------------

#[test]
fn blank_page_renders_opaque_white() {
    let doc = open(PdfBuilder::new().page(PageSpec::blank(200.0, 400.0)));
    let page = doc.render_page(0, dpi(72.0)).unwrap();

    assert_eq!(page.size(), PixelSize::new(200, 400).unwrap());
    assert_eq!(page.rgba().len(), 200 * 400 * 4);
    assert_eq!(page.pixel(0, 0), Some([255, 255, 255, 255]));
    assert_eq!(page.pixel(100, 200), Some([255, 255, 255, 255]));
    assert_eq!(page.pixel(199, 399), Some([255, 255, 255, 255]));
}

#[test]
fn painted_content_is_visible_at_the_expected_place() {
    let doc = open(PdfBuilder::new().page(PageSpec::with_content(200.0, 400.0, RED_SQUARE)));
    let page = doc.render_page(0, dpi(72.0)).unwrap();

    // PDF origin is bottom-left, image origin is top-left: the 100x100 pt
    // square at the PDF bottom-left ends up in the bottom 100 rows.
    assert_eq!(page.pixel(50, 350), Some([255, 0, 0, 255]));
    assert_eq!(page.pixel(50, 50), Some([255, 255, 255, 255]));
    assert_eq!(page.pixel(150, 350), Some([255, 255, 255, 255]));

    let red = count_pixels(&page, [255, 0, 0, 255]);
    assert!((9_900..=10_100).contains(&red), "red pixel count: {red}");
}

#[test]
fn resizing_scales_the_rendered_content() {
    let doc = open(PdfBuilder::new().page(PageSpec::with_content(200.0, 400.0, RED_SQUARE)));
    let page = doc.render_page(0, dpi(144.0)).unwrap();

    assert_eq!(page.size(), PixelSize::new(400, 800).unwrap());
    // 50pt * 2 = 100px from the left, 50pt * 2 = 100px from the bottom.
    assert_eq!(page.pixel(100, 700), Some([255, 0, 0, 255]));
    assert_eq!(page.pixel(300, 100), Some([255, 255, 255, 255]));

    let red = count_pixels(&page, [255, 0, 0, 255]);
    assert!((39_600..=40_400).contains(&red), "red pixel count: {red}");
}

#[test]
fn rotated_page_is_rendered_with_swapped_dimensions() {
    let doc = open(
        PdfBuilder::new()
            .page(PageSpec::with_content(200.0, 400.0, RED_SQUARE).rotate(Rotation::Clockwise90)),
    );
    let page = doc.render_page(0, dpi(72.0)).unwrap();

    assert_eq!(page.size(), PixelSize::new(400, 200).unwrap());
    assert!(count_pixels(&page, [255, 0, 0, 255]) > 9_500);
}

#[test]
fn each_page_renders_its_own_content() {
    let doc = open(
        PdfBuilder::new()
            .page(PageSpec::with_content(200.0, 400.0, RED_SQUARE))
            .page(PageSpec::with_content(200.0, 400.0, BLUE_SQUARE)),
    );

    let first = doc.render_page(0, dpi(72.0)).unwrap();
    let second = doc.render_page(1, dpi(72.0)).unwrap();

    assert_eq!(first.pixel(50, 350), Some([255, 0, 0, 255]));
    assert_eq!(second.pixel(50, 350), Some([0, 0, 255, 255]));
}

#[test]
fn rendered_dimensions_match_the_pixel_size_contract() {
    // 595.276 x 841.89 pt is A4 in PDF points.
    let doc = open(PdfBuilder::new().page(PageSpec::blank(595.276, 841.89)));
    let page_size = doc.page_size(0).unwrap();

    for value in [72.0, 144.0, 300.0] {
        let spec = dpi(value);
        let expected = spec.pixel_size(page_size).unwrap();
        let page = doc.render_page(0, spec).unwrap();

        assert_eq!(page.size(), expected, "mismatch at {value} dpi");
    }
}

#[test]
fn rendering_is_deterministic() {
    let doc = open(PdfBuilder::new().page(PageSpec::with_content(200.0, 400.0, RED_SQUARE)));

    let first = doc.render_page(0, dpi(72.0)).unwrap();
    let second = doc.render_page(0, dpi(72.0)).unwrap();

    assert_eq!(first, second);
}

#[test]
fn document_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<PdfDocument>();
}
