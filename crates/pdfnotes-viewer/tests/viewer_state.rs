//! Behavioural tests for the headless viewer view-model.

use pdfnotes_core::PageSize;
use pdfnotes_viewer::{MAX_ZOOM, MIN_ZOOM, ViewerState};

fn a4_state() -> ViewerState {
    // A4-ish page: 595.276 x 841.89 pt.
    let page = PageSize::new(595.276, 841.89).unwrap();
    let mut state = ViewerState::new(3, page);
    state.set_viewport_size(1000.0, 800.0);
    state
}

// --- initial state ----------------------------------------------------------

#[test]
fn starts_on_first_page_in_fit_width_mode() {
    let state = a4_state();

    assert_eq!(state.page(), 0);
    assert_eq!(state.page_count(), 3);
    assert!(state.is_fit_width());
    assert_eq!(state.pan(), (0.0, 0.0));
}

#[test]
fn page_count_is_at_least_one() {
    let state = ViewerState::new(0, PageSize::new(100.0, 100.0).unwrap());

    assert_eq!(state.page_count(), 1);
}

// --- fit width --------------------------------------------------------------

#[test]
fn fit_width_fills_the_viewport_width_and_keeps_aspect_ratio() {
    let page = PageSize::new(200.0, 400.0).unwrap();
    let mut state = ViewerState::new(1, page);
    state.set_viewport_size(400.0, 800.0);

    assert_eq!(state.zoom(), 2.0);
    assert_eq!(state.content_size(), (400.0, 800.0));
}

#[test]
fn fit_width_follows_viewport_resizes() {
    let page = PageSize::new(200.0, 400.0).unwrap();
    let mut state = ViewerState::new(1, page);
    state.set_viewport_size(400.0, 800.0);

    state.set_viewport_size(600.0, 800.0);

    assert_eq!(state.zoom(), 3.0);
    assert_eq!(state.content_size(), (600.0, 1200.0));
}

// --- manual zoom ------------------------------------------------------------

#[test]
fn zoom_by_switches_to_manual_mode_and_keeps_subject_zoom() {
    let mut state = a4_state();
    let fit = state.zoom();

    state.zoom_by(1.5);

    assert!(!state.is_fit_width());
    assert!((state.zoom() - fit * 1.5).abs() < 1e-4);
}

#[test]
fn zoom_is_clamped_to_supported_range() {
    let mut state = a4_state();

    state.zoom_by(1_000_000.0);
    assert_eq!(state.zoom(), MAX_ZOOM);

    state.zoom_by(0.000_000_1);
    assert_eq!(state.zoom(), MIN_ZOOM);
}

#[test]
fn zoom_steps_are_multiplicative() {
    let mut state = a4_state();
    state.set_zoom(1.0);

    state.zoom_in();
    let zoomed_in: f32 = state.zoom();
    state.zoom_out();

    assert!(zoomed_in > 1.0);
    assert!((state.zoom() - 1.0).abs() < 1e-5);
}

#[test]
fn invalid_zoom_values_are_ignored() {
    let mut state = a4_state();
    state.set_zoom(1.5);

    state.zoom_by(f32::NAN);
    state.zoom_by(-2.0);
    state.zoom_by(0.0);
    state.zoom_by(f32::INFINITY);
    state.set_zoom(f32::NAN);

    assert_eq!(state.zoom(), 1.5);
}

#[test]
fn manual_zoom_is_not_changed_by_viewport_resizes() {
    let mut state = a4_state();
    state.set_zoom(2.0);

    state.set_viewport_size(300.0, 300.0);

    assert_eq!(state.zoom(), 2.0);
    assert!(!state.is_fit_width());
}

#[test]
fn fit_width_returns_to_fit_mode_and_resets_pan() {
    let mut state = a4_state();
    state.set_zoom(4.0);
    state.pan_by(100.0, 100.0);
    assert_ne!(state.pan(), (0.0, 0.0));

    state.fit_width();

    assert!(state.is_fit_width());
    assert_eq!(state.pan(), (0.0, 0.0));
}

// --- panning ----------------------------------------------------------------

#[test]
fn pan_is_centered_when_content_fits_the_viewport() {
    // Landscape page: fit-width content 400 x 200 fits a 400 x 800 viewport.
    let page = PageSize::new(200.0, 100.0).unwrap();
    let mut state = ViewerState::new(1, page);
    state.set_viewport_size(400.0, 800.0);

    state.pan_by(500.0, -500.0);

    assert_eq!(state.pan(), (0.0, 0.0));
}

#[test]
fn fit_width_still_allows_vertical_panning_of_tall_pages() {
    // Portrait page at fit-width: width matches the viewport, height overflows.
    let mut state = a4_state();
    let (content_width, content_height) = state.content_size();
    assert!((content_width - 1000.0).abs() < 1e-3);

    state.pan_by(500.0, 5000.0);

    assert_eq!(state.pan().0, 0.0);
    assert_eq!(state.pan().1, (content_height - 800.0) / 2.0);
}

#[test]
fn panning_is_clamped_to_the_content_bounds() {
    // 200 x 400 pt page, viewport 400 x 800, zoom 4 -> content 800 x 1600.
    let page = PageSize::new(200.0, 400.0).unwrap();
    let mut state = ViewerState::new(1, page);
    state.set_viewport_size(400.0, 800.0);
    state.set_zoom(4.0);

    // Max pan: (800 - 400) / 2 = 200 horizontally, (1600 - 800) / 2 = 400 vertically.
    state.pan_by(50.0, 50.0);
    assert_eq!(state.pan(), (50.0, 50.0));

    state.pan_by(5000.0, 5000.0);
    assert_eq!(state.pan(), (200.0, 400.0));

    state.pan_by(-9999.0, -9999.0);
    assert_eq!(state.pan(), (-200.0, -400.0));
}

#[test]
fn zooming_out_clamps_an_existing_pan() {
    let page = PageSize::new(200.0, 400.0).unwrap();
    let mut state = ViewerState::new(1, page);
    state.set_viewport_size(400.0, 800.0);
    state.set_zoom(4.0);
    state.pan_by(5000.0, 5000.0);

    state.set_zoom(2.0);

    // Content now equals the viewport -> pan must be zero.
    assert_eq!(state.pan(), (0.0, 0.0));
}

#[test]
fn shrinking_the_viewport_clamps_an_existing_pan() {
    let page = PageSize::new(200.0, 400.0).unwrap();
    let mut state = ViewerState::new(1, page);
    state.set_viewport_size(400.0, 800.0);
    state.set_zoom(4.0);
    state.pan_by(200.0, 400.0);

    // Viewport grows to 700 x 1500: max pan becomes (800-700)/2=50, (1600-1500)/2=50.
    state.set_viewport_size(700.0, 1500.0);

    assert_eq!(state.pan(), (50.0, 50.0));
}

// --- page navigation --------------------------------------------------------

#[test]
fn next_and_prev_page_stop_at_the_bounds() {
    let mut state = ViewerState::new(2, PageSize::new(100.0, 100.0).unwrap());

    assert_eq!(state.prev_page(), None);
    assert_eq!(state.page(), 0);

    assert_eq!(state.next_page(), Some(1));
    assert_eq!(state.next_page(), None);
    assert_eq!(state.page(), 1);

    assert_eq!(state.prev_page(), Some(0));
}

#[test]
fn goto_page_accepts_valid_indices_and_ignores_invalid_ones() {
    let mut state = ViewerState::new(3, PageSize::new(100.0, 100.0).unwrap());

    assert_eq!(state.goto_page(2), Some(2));
    assert_eq!(state.page(), 2);

    assert_eq!(state.goto_page(3), None);
    assert_eq!(state.page(), 2);
}

#[test]
fn changing_pages_resets_pan_but_keeps_zoom_mode() {
    let mut state = ViewerState::new(2, PageSize::new(200.0, 400.0).unwrap());
    state.set_viewport_size(400.0, 800.0);
    state.set_zoom(4.0);
    state.pan_by(100.0, 100.0);

    state.next_page();
    state.set_page_size(PageSize::new(200.0, 400.0).unwrap());

    assert_eq!(state.pan(), (0.0, 0.0));
    assert_eq!(state.zoom(), 4.0);
}

#[test]
fn setting_a_new_page_size_reclamps_pan() {
    let page = PageSize::new(200.0, 400.0).unwrap();
    let mut state = ViewerState::new(2, page);
    state.set_viewport_size(400.0, 800.0);
    state.set_zoom(4.0);
    state.pan_by(100.0, 400.0);

    state.fit_width();
    state.set_zoom(4.0);
    // Wide page: content 1600 > viewport 400 -> pan allowed.
    state.set_page_size(PageSize::new(400.0, 200.0).unwrap());
    state.pan_by(5000.0, 5000.0);

    assert_eq!(state.pan().0, (1600.0 - 400.0) / 2.0);
    assert_eq!(state.pan().1, 0.0);
}
