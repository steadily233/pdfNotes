//! Behavioural tests for the domain value types.

use pdfnotes_core::{
    Error, MAX_DPI, MAX_PIXEL_SIDE, MIN_DPI, PageSize, PixelSize, RenderSpec, RenderedPage,
};

fn a4() -> PageSize {
    PageSize::new(595.276, 841.89).expect("A4 dimensions are valid")
}

// --- PageSize ---------------------------------------------------------------

#[test]
fn page_size_exposes_its_dimensions() {
    let size = PageSize::new(200.0, 400.0).unwrap();

    assert_eq!(size.width_pt(), 200.0);
    assert_eq!(size.height_pt(), 400.0);
    assert_eq!(size.aspect_ratio(), 0.5);
}

#[test]
fn page_size_rejects_non_positive_dimensions() {
    for (width, height) in [(0.0, 100.0), (100.0, 0.0), (-1.0, 100.0), (100.0, -1.0)] {
        let err = PageSize::new(width, height).unwrap_err();
        assert!(
            matches!(err, Error::InvalidSpec(_)),
            "{width}x{height} -> {err}"
        );
    }
}

#[test]
fn page_size_rejects_non_finite_dimensions() {
    for (width, height) in [
        (f32::NAN, 100.0),
        (100.0, f32::INFINITY),
        (f32::NEG_INFINITY, 1.0),
    ] {
        let err = PageSize::new(width, height).unwrap_err();
        assert!(
            matches!(err, Error::InvalidSpec(_)),
            "{width}x{height} -> {err}"
        );
    }
}

// --- RenderSpec -------------------------------------------------------------

#[test]
fn render_spec_defaults_to_144_dpi() {
    let spec = RenderSpec::default();

    assert_eq!(spec.dpi(), 144.0);
    assert_eq!(spec.scale(), 2.0);
}

#[test]
fn render_spec_rejects_out_of_range_resolutions() {
    for dpi in [
        0.0,
        -1.0,
        MIN_DPI - 0.1,
        MAX_DPI + 0.1,
        f32::NAN,
        f32::INFINITY,
    ] {
        let err = RenderSpec::new(dpi).unwrap_err();
        assert!(matches!(err, Error::InvalidSpec(_)), "{dpi} dpi -> {err}");
    }
}

#[test]
fn render_spec_accepts_its_inclusive_bounds() {
    assert_eq!(RenderSpec::new(MIN_DPI).unwrap().dpi(), MIN_DPI);
    assert_eq!(RenderSpec::new(MAX_DPI).unwrap().dpi(), MAX_DPI);
}

#[test]
fn pixel_size_truncates_like_a_rasterizer() {
    // 595.276 * 1.0 = 595.276 -> 595, 841.89 * 1.0 = 841.89 -> 841
    let size = RenderSpec::new(72.0).unwrap().pixel_size(a4()).unwrap();
    assert_eq!(size, PixelSize::new(595, 841).unwrap());

    // 595.276 * 2.0 = 1190.552 -> 1190, 841.89 * 2.0 = 1683.78 -> 1683
    let size = RenderSpec::new(144.0).unwrap().pixel_size(a4()).unwrap();
    assert_eq!(size, PixelSize::new(1190, 1683).unwrap());

    // 595.276 * 300/72 = 2480.3 -> 2480, 841.89 * 300/72 = 3507.875 -> 3507
    let size = RenderSpec::new(300.0).unwrap().pixel_size(a4()).unwrap();
    assert_eq!(size, PixelSize::new(2480, 3507).unwrap());
}

#[test]
fn pixel_size_is_never_zero_for_tiny_pages() {
    let tiny = PageSize::new(1.0, 1.0).unwrap();
    let size = RenderSpec::new(MIN_DPI).unwrap().pixel_size(tiny).unwrap();

    assert_eq!(size, PixelSize::new(1, 1).unwrap());
}

#[test]
fn pixel_size_rejects_oversized_sides() {
    let huge = PageSize::new(5000.0, 5000.0).unwrap();
    let err = RenderSpec::new(600.0)
        .unwrap()
        .pixel_size(huge)
        .unwrap_err();

    assert!(matches!(err, Error::InvalidSpec(_)), "{err}");
}

#[test]
fn pixel_size_rejects_excessive_pixel_counts() {
    // 8333 x 8333 px = ~69M px > MAX_PIXELS, both sides below MAX_PIXEL_SIDE.
    let page = PageSize::new(3000.0, 3000.0).unwrap();
    let err = RenderSpec::new(200.0)
        .unwrap()
        .pixel_size(page)
        .unwrap_err();

    assert!(matches!(err, Error::InvalidSpec(_)), "{err}");
}

// --- PixelSize / RenderedPage ----------------------------------------------

#[test]
fn pixel_size_rejects_zero_and_oversized_dimensions() {
    assert!(matches!(PixelSize::new(0, 10), Err(Error::InvalidSpec(_))));
    assert!(matches!(PixelSize::new(10, 0), Err(Error::InvalidSpec(_))));
    assert!(matches!(
        PixelSize::new(MAX_PIXEL_SIDE + 1, 10),
        Err(Error::InvalidSpec(_))
    ));
    assert_eq!(PixelSize::new(2, 3).unwrap().pixel_count(), 6);
}

#[test]
fn rendered_page_validates_buffer_length() {
    let size = PixelSize::new(2, 2).unwrap();

    let err = RenderedPage::new(size, vec![0; 15]).unwrap_err();
    assert!(matches!(err, Error::InvalidSpec(_)), "{err}");

    let page = RenderedPage::new(size, vec![0; 16]).unwrap();
    assert_eq!(page.size(), size);
    assert_eq!(page.width(), 2);
    assert_eq!(page.height(), 2);
    assert_eq!(page.rgba().len(), 16);
}

#[test]
fn rendered_page_samples_pixels_row_major() {
    let mut rgba = vec![0u8; 3 * 2 * 4];
    rgba[..4].copy_from_slice(&[255, 0, 0, 255]);
    rgba[16..20].copy_from_slice(&[0, 0, 255, 128]);
    let page = RenderedPage::new(PixelSize::new(3, 2).unwrap(), rgba).unwrap();

    assert_eq!(page.pixel(0, 0), Some([255, 0, 0, 255]));
    assert_eq!(page.pixel(1, 0), Some([0, 0, 0, 0]));
    assert_eq!(page.pixel(1, 1), Some([0, 0, 255, 128]));
    assert_eq!(page.pixel(3, 0), None);
    assert_eq!(page.pixel(0, 2), None);
}

#[test]
fn rendered_page_consumes_into_rgba_buffer() {
    let page = RenderedPage::new(PixelSize::new(1, 1).unwrap(), vec![1, 2, 3, 4]).unwrap();

    assert_eq!(page.into_rgba(), vec![1, 2, 3, 4]);
}
