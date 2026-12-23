//! Tests for mapping between page coordinates (PDF points, top-left origin)
//! and viewport-local logical pixels.

use pdfnotes_core::PageSize;
use pdfnotes_viewer::ViewerState;

fn assert_close(actual: (f32, f32), expected: (f32, f32)) {
    assert!(
        (actual.0 - expected.0).abs() < 1e-3 && (actual.1 - expected.1).abs() < 1e-3,
        "actual {actual:?}, expected {expected:?}"
    );
}

#[test]
fn fit_width_content_rect_starts_at_the_viewport_origin() {
    let mut state = ViewerState::new(1, PageSize::new(200.0, 400.0).unwrap());
    state.set_viewport_size(400.0, 800.0);

    assert_eq!(state.content_rect(), (0.0, 0.0, 400.0, 800.0));
}

#[test]
fn content_smaller_than_the_viewport_is_centered() {
    let mut state = ViewerState::new(1, PageSize::new(200.0, 100.0).unwrap());
    state.set_viewport_size(400.0, 800.0);

    // Fit width: zoom 2, content 400 x 200 -> centered vertically at y = 300.
    assert_close(
        (state.content_rect().0, state.content_rect().1),
        (0.0, 300.0),
    );
    assert_close(
        (state.content_rect().2, state.content_rect().3),
        (400.0, 200.0),
    );
}

#[test]
fn screen_to_page_inverts_page_to_screen_with_pan_and_zoom() {
    let mut state = ViewerState::new(1, PageSize::new(200.0, 400.0).unwrap());
    state.set_viewport_size(400.0, 800.0);
    state.set_zoom(4.0);
    state.pan_by(100.0, 150.0);

    // content 800 x 1600, rect origin = ((400-800)/2+100, (800-1600)/2+150) = (-100, -250)
    assert_close(
        (state.content_rect().0, state.content_rect().1),
        (-100.0, -250.0),
    );
    assert_close(state.page_to_screen(50.0, 100.0), (100.0, 150.0));
    assert_close(state.screen_to_page(100.0, 150.0), (50.0, 100.0));
    assert_close(state.screen_to_page(0.0, 0.0), (25.0, 62.5));
}

#[test]
fn page_to_screen_roundtrips_through_screen_to_page() {
    let mut state = ViewerState::new(1, PageSize::new(595.276, 841.89).unwrap());
    state.set_viewport_size(1000.0, 700.0);

    for page_point in [(0.0, 0.0), (123.45, 678.9), (595.276, 841.89)] {
        let screen = state.page_to_screen(page_point.0, page_point.1);
        let back = state.screen_to_page(screen.0, screen.1);
        assert_close(back, page_point);
    }
}

#[test]
fn projection_follows_page_size_changes() {
    let mut state = ViewerState::new(2, PageSize::new(200.0, 400.0).unwrap());
    state.set_viewport_size(400.0, 800.0);
    state.set_zoom(1.0);
    // Content 200 x 400 centered in 400 x 800 -> origin (100, 200).
    assert_close(state.page_to_screen(200.0, 400.0), (300.0, 600.0));

    state.set_page_size(PageSize::new(400.0, 200.0).unwrap());
    // Content 400 x 200 in 400 x 800 -> origin (0, 300).
    assert_close(state.page_to_screen(400.0, 200.0), (400.0, 500.0));
}
