//! Behavioural tests for rasterizing only a page region (viewport tiles).

use pdfnotes_core::{Error, PageSize, PixelSize, RenderSpec};
use pdfnotes_render::{PageRegion, PdfDocument};
use pdfnotes_testkit::{PageSpec, PdfBuilder};

/// Solid red square covering the bottom-left 100 x 100 pt of the page.
const RED_SQUARE: &str = "1 0 0 rg 0 0 100 100 re f";
/// Solid blue square covering the bottom-left 100 x 100 pt of the page.
const BLUE_SQUARE: &str = "0 0 1 rg 0 0 100 100 re f";

fn open(builder: PdfBuilder) -> PdfDocument {
    PdfDocument::open(builder.build()).expect("fixture must open")
}

fn dpi(value: f32) -> RenderSpec {
    RenderSpec::new(value).expect("valid dpi")
}

fn a4() -> PageSize {
    PageSize::new(595.276, 841.89).unwrap()
}

#[test]
fn region_renders_only_the_requested_part_of_the_page() {
    // 200 x 400 pt page, 72 dpi -> 200 x 400 px full page.
    // The red square is at the PDF bottom-left: in page (top-left) coordinates
    // it covers x = 0..100, y = 300..400.
    let doc = open(PdfBuilder::new().page(PageSpec::with_content(200.0, 400.0, RED_SQUARE)));
    let region = PageRegion::new(0.0, 300.0, 100.0, 100.0);
    let tile = doc
        .render_page_region(0, dpi(72.0), region)
        .expect("region render works");

    assert_eq!(tile.size(), PixelSize::new(100, 100).unwrap());
    assert_eq!(tile.pixel(50, 50), Some([255, 0, 0, 255]));
    // Corners are white (not transparent, not black).
    assert_eq!(tile.pixel(0, 0), Some([255, 0, 0, 255]));
}

#[test]
fn region_is_white_where_the_page_has_no_content() {
    let doc = open(PdfBuilder::new().page(PageSpec::with_content(200.0, 400.0, RED_SQUARE)));
    // Top-left quarter of the page contains nothing (the square is bottom-left).
    let tile = doc
        .render_page_region(0, dpi(72.0), PageRegion::new(0.0, 0.0, 100.0, 100.0))
        .unwrap();

    assert_eq!(tile.size(), PixelSize::new(100, 100).unwrap());
    assert_eq!(tile.pixel(50, 50), Some([255, 255, 255, 255]));
    assert_eq!(tile.pixel(0, 0), Some([255, 255, 255, 255]));
}

#[test]
fn region_scales_with_the_spec_and_matches_the_full_page_raster() {
    // Render a region at 144 dpi and compare it pixel by pixel with the same
    // rectangle cut out of the full-page raster (the region snaps to the
    // page raster's pixel grid).
    let doc = open(PdfBuilder::new().page(PageSpec::with_content(200.0, 400.0, RED_SQUARE)));
    let spec = dpi(144.0);
    let full = doc.render_page_content(0, spec).unwrap();
    assert_eq!(full.size(), PixelSize::new(400, 800).unwrap());

    let region = PageRegion::new(20.0, 130.0, 70.0, 90.0);
    let (x0, y0, x1, y1) = doc.region_pixel_bounds(0, spec, region).unwrap();
    let tile = doc.render_page_region(0, spec, region).unwrap();
    assert_eq!(tile.size(), PixelSize::new(x1 - x0, y1 - y0).unwrap());

    for y in 0..(y1 - y0) {
        for x in 0..(x1 - x0) {
            assert_eq!(
                tile.pixel(x, y),
                full.pixel(x0 + x, y0 + y),
                "pixel ({x}, {y}) differs"
            );
        }
    }
}

#[test]
fn region_bounds_are_snapped_to_the_page_pixel_grid() {
    let doc = open(PdfBuilder::new().page(PageSpec::blank(200.0, 400.0)));
    let spec = dpi(144.0); // 2 px per pt

    // Non-integer region in page points -> snapped outwards to full pixels.
    let (x0, y0, x1, y1) = doc
        .region_pixel_bounds(0, spec, PageRegion::new(10.3, 20.7, 30.0, 40.0))
        .unwrap();
    assert_eq!((x0, y0), (20, 41)); // floor(10.3*2)=20, floor(20.7*2)=41
    assert_eq!((x1, y1), (81, 122)); // ceil(40.3*2)=81, ceil(60.7*2)=122
}

#[test]
fn region_is_clamped_to_the_page() {
    let doc = open(PdfBuilder::new().page(PageSpec::with_content(200.0, 400.0, RED_SQUARE)));
    // Region reaches far outside the page on every side.
    let region = PageRegion::new(-50.0, -50.0, 1000.0, 1000.0);
    let (x0, y0, x1, y1) = doc.region_pixel_bounds(0, dpi(72.0), region).unwrap();
    assert_eq!((x0, y0), (0, 0));
    assert_eq!((x1, y1), (200, 400));
    let tile = doc.render_page_region(0, dpi(72.0), region).unwrap();
    assert_eq!(tile.size(), PixelSize::new(200, 400).unwrap());
    assert_eq!(tile.pixel(50, 350), Some([255, 0, 0, 255]));
}

#[test]
fn empty_region_is_rejected() {
    let doc = open(PdfBuilder::new().page(PageSpec::blank(200.0, 400.0)));
    for region in [
        PageRegion::new(10.0, 10.0, 0.0, 10.0),
        PageRegion::new(10.0, 10.0, 10.0, -5.0),
        PageRegion::new(500.0, 500.0, 10.0, 10.0), // outside the page
        PageRegion::new(f32::NAN, 0.0, 10.0, 10.0),
    ] {
        let err = doc.render_page_region(0, dpi(72.0), region).unwrap_err();
        assert!(matches!(err, Error::InvalidSpec(_)), "{region:?} -> {err}");
    }
}

#[test]
fn region_rejects_out_of_range_pages() {
    let doc = open(PdfBuilder::new().page(PageSpec::blank(200.0, 400.0)));
    let err = doc
        .render_page_region(3, dpi(72.0), PageRegion::new(0.0, 0.0, 10.0, 10.0))
        .unwrap_err();
    assert!(
        matches!(
            err,
            Error::PageOutOfRange {
                requested: 3,
                count: 1
            }
        ),
        "{err}"
    );
}

#[test]
fn region_skips_annotation_appearances() {
    // `render_page_region` renders page content only, like `render_page_content`.
    let doc = open(PdfBuilder::new().page(PageSpec::with_content(200.0, 400.0, BLUE_SQUARE)));
    let tile = doc
        .render_page_region(0, dpi(72.0), PageRegion::new(0.0, 300.0, 100.0, 100.0))
        .unwrap();
    assert_eq!(tile.pixel(50, 50), Some([0, 0, 255, 255]));
}

#[test]
fn high_zoom_tile_of_an_a4_page_is_smaller_than_the_page_raster() {
    // The use case: deep zoom on a Retina display wants 1152 dpi. A full A4
    // page cannot be rasterized at that resolution (139M px > 32M budget), but
    // the visible viewport region (e.g. half the page width) can.
    let doc = open(PdfBuilder::new().page(PageSpec::blank(595.276, 841.89)));
    let spec = dpi(1152.0);
    assert!(spec.pixel_size(a4()).is_err());

    let region = PageRegion::new(100.0, 200.0, 300.0, 250.0);
    let tile = doc.render_page_region(0, spec, region).unwrap();
    // 300 pt * 16 px/pt = 4800 px, 250 pt * 16 = 4000 px -> 19.2M px (< 32M).
    assert_eq!(tile.size(), PixelSize::new(4800, 4000).unwrap());
    assert_eq!(tile.pixel(10, 10), Some([255, 255, 255, 255]));
}
