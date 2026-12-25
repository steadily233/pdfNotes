//! Tests for choosing rasterization resolutions and deciding when to re-render.

use pdfnotes_core::{MAX_DPI, MAX_PIXELS, MIN_DPI, PageSize, RenderSpec};
use pdfnotes_viewer::{
    DPI_STEP, RenderKey, dpi_for_zoom, needs_rerender, render_spec_for, render_spec_for_page,
};

fn key(page: usize, dpi: f32) -> RenderKey {
    RenderKey {
        page,
        spec: RenderSpec::new(dpi).unwrap(),
    }
}

#[test]
fn dpi_matches_zoom_and_device_pixel_ratio() {
    // 1 pt = 1/72 inch: zoom 1.0 on a 1x display -> 72 dpi.
    assert_eq!(dpi_for_zoom(1.0, 1.0), 72.0);
    // zoom 1.0 on a 2x display (Retina) -> 144 dpi.
    assert_eq!(dpi_for_zoom(1.0, 2.0), 144.0);
    // zoom 2.0 on a 2x display -> 288 dpi.
    assert_eq!(dpi_for_zoom(2.0, 2.0), 288.0);
}

#[test]
fn dpi_is_quantized_to_steps() {
    // 1.1 * 1.0 * 72 = 79.2 -> next multiple of DPI_STEP.
    let dpi = dpi_for_zoom(1.1, 1.0);
    assert_eq!(dpi % DPI_STEP, 0.0, "{dpi}");
    assert!((79.2..79.2 + DPI_STEP).contains(&dpi), "{dpi}");
}

#[test]
fn dpi_stays_within_supported_bounds() {
    for (zoom, ppp) in [(0.01, 1.0), (100.0, 3.0), (f32::NAN, 1.0), (1.0, f32::NAN)] {
        let dpi = dpi_for_zoom(zoom, ppp);
        assert!((MIN_DPI..=MAX_DPI).contains(&dpi), "{zoom}/{ppp} -> {dpi}");
        assert_eq!(dpi % DPI_STEP, 0.0, "{dpi}");
    }
    assert_eq!(dpi_for_zoom(50.0, 2.0), MAX_DPI);
}

#[test]
fn render_spec_uses_the_computed_dpi() {
    let spec = render_spec_for(1.0, 2.0);

    assert_eq!(spec.dpi(), 144.0);
}

#[test]
fn first_render_is_always_needed() {
    assert!(needs_rerender(None, key(0, 144.0)));
}

#[test]
fn same_page_and_similar_dpi_do_not_trigger_a_render() {
    assert!(!needs_rerender(Some(key(0, 144.0)), key(0, 144.0)));
    // Within 5 % tolerance.
    assert!(!needs_rerender(Some(key(0, 144.0)), key(0, 148.0)));
}

#[test]
fn clearly_different_dpi_triggers_a_render() {
    assert!(needs_rerender(Some(key(0, 144.0)), key(0, 216.0)));
    assert!(needs_rerender(Some(key(0, 288.0)), key(0, 144.0)));
}

#[test]
fn changing_the_page_always_triggers_a_render() {
    assert!(needs_rerender(Some(key(0, 144.0)), key(1, 144.0)));
}

fn a4() -> PageSize {
    PageSize::new(595.276, 841.89).unwrap()
}

#[test]
fn render_spec_for_page_uses_the_full_dpi_when_the_page_fits() {
    // A small page fits at the desired dpi, so nothing is capped.
    let small = PageSize::new(200.0, 300.0).unwrap();
    let spec = render_spec_for_page(8.0, 2.0, small);
    assert_eq!(spec.dpi(), dpi_for_zoom(8.0, 2.0));
}

#[test]
fn render_spec_for_page_caps_the_dpi_to_the_pixel_budget() {
    // A4 at zoom 8 on a Retina display wants 1152 dpi (9921 x 14031 px ~= 139M px),
    // far above the 32M pixel budget: the full-page raster is capped below it.
    let spec = render_spec_for_page(8.0, 2.0, a4());
    assert!(spec.dpi() < 1152.0, "{spec:?}");
    assert_eq!(spec.dpi() % DPI_STEP, 0.0);
    let pixels = spec
        .pixel_size(a4())
        .expect("capped spec must fit the page");
    assert!(
        pixels.pixel_count() <= MAX_PIXELS,
        "{}",
        pixels.pixel_count()
    );
    // The next DPI_STEP above would no longer fit (cap is tight).
    let next = RenderSpec::new(spec.dpi() + DPI_STEP).unwrap();
    assert!(
        next.pixel_size(a4()).is_err(),
        "{next:?} should exceed the budget"
    );
}

#[test]
fn render_spec_for_page_keeps_normal_zoom_resolutions() {
    // Normal zoom levels fit comfortably on A4 and keep the desired dpi.
    for (zoom, ppp) in [(1.0, 1.0), (1.0, 2.0), (2.0, 2.0), (4.0, 1.0)] {
        let spec = render_spec_for_page(zoom, ppp, a4());
        assert_eq!(spec.dpi(), dpi_for_zoom(zoom, ppp), "{zoom}/{ppp}");
    }
}

#[test]
fn render_spec_for_page_never_goes_below_the_minimum_dpi() {
    // Even an absurdly large page gets a valid spec.
    let huge = PageSize::new(50_000.0, 50_000.0).unwrap();
    let spec = render_spec_for_page(8.0, 2.0, huge);
    assert_eq!(spec.dpi(), MIN_DPI);
    let _ = MAX_DPI;
}
