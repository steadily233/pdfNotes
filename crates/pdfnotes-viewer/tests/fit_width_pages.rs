//! Per-page fit-width for mixed page sizes.
//!
//! `fit_width_per_page(true)` makes every page fill the viewport width on its
//! own: pages of different widths each get their own zoom instead of the
//! widest page's zoom. The default (widest page) stays the same.

use pdfnotes_core::PageSize;
use pdfnotes_viewer::ViewerState;

fn size(width_pt: f32, height_pt: f32) -> PageSize {
    PageSize::new(width_pt, height_pt).unwrap()
}

fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 1e-2,
        "actual {actual}, expected {expected}"
    );
}

/// A4 portrait (595 pt) followed by A4 landscape (842 pt) inside an 842-wide
/// viewport: per-page fit is 1.0 for the landscape and 842/595 ≈ 1.415 for the
/// portrait page.
fn mixed() -> ViewerState {
    let mut state = ViewerState::new(vec![size(595.0, 842.0), size(842.0, 595.0)]);
    state.set_viewport_size(842.0, 600.0);
    state.goto_page(0);
    state
}

#[test]
fn by_default_every_page_uses_the_widest_page_zoom() {
    let state = mixed();
    // The widest page is 842 pt -> zoom 1.0 for all pages.
    assert_close(state.zoom(), 1.0);
    let (_, _, w0, _) = state.page_rect(0).unwrap();
    let (_, _, w1, _) = state.page_rect(1).unwrap();
    assert_close(w0, 595.0);
    assert_close(w1, 842.0);
    assert!(!state.fit_width_per_page());
}

#[test]
fn per_page_fit_width_fills_the_viewport_for_each_page() {
    let mut state = mixed();
    state.set_fit_width_per_page(true);
    state.goto_page(0);
    assert!(state.fit_width_per_page());

    let (x0, _, w0, h0) = state.page_rect(0).unwrap();
    let (x1, _, w1, h1) = state.page_rect(1).unwrap();
    // Both pages span the full viewport width.
    assert_close(w0, 842.0);
    assert_close(w1, 842.0);
    // Aspect ratios are kept.
    assert_close(h0 / w0, 842.0 / 595.0);
    assert_close(h1 / w1, 595.0 / 842.0);
    // Both are centred horizontally.
    assert_close(x0, 0.0);
    assert_close(x1, 0.0);
}

#[test]
fn per_page_fit_width_scale_for_page_and_projections_agree() {
    let mut state = mixed();
    state.set_fit_width_per_page(true);
    state.goto_page(0);
    let z0 = state.zoom_for_page(0).unwrap();
    let z1 = state.zoom_for_page(1).unwrap();
    assert_close(z0, 842.0 / 595.0);
    assert_close(z1, 1.0);

    // page_to_screen / screen_to_page use the page's own zoom.
    let (sx, sy) = state.page_to_screen(0, 100.0, 100.0).unwrap();
    assert_close(sx, 100.0 * z0);
    assert_close(sy, 100.0 * z0);
    let (px, py) = state.screen_to_page(0, sx, sy).unwrap();
    assert_close(px, 100.0);
    assert_close(py, 100.0);

    // page_at maps a viewport point on page 0 back through its own zoom.
    let hit = state.page_at(sx, sy).unwrap();
    assert_eq!(hit.0, 0);
    assert_close(hit.1.0, 100.0);
    assert_close(hit.1.1, 100.0);
}

#[test]
fn manual_zoom_and_per_page_fit_are_independent_toggles() {
    let mut state = mixed();
    state.set_fit_width_per_page(true);
    state.set_zoom(2.0);
    // Manual zoom wins over per-page fit until fit width is requested again.
    assert_close(state.zoom(), 2.0);
    assert_close(state.zoom_for_page(0).unwrap(), 2.0);
    state.fit_width();
    assert_close(state.zoom_for_page(0).unwrap(), 842.0 / 595.0);

    state.set_fit_width_per_page(false);
    assert_close(state.zoom_for_page(0).unwrap(), 1.0);
}

#[test]
fn scrolling_works_in_per_page_fit_width_mode() {
    let mut state = mixed();
    state.set_fit_width_per_page(true);
    state.goto_page(0);
    // Page 0 is tall (842/595 * 842 ≈ 1191 px tall), scroll past it.
    let (_, top0, _, h0) = state.page_rect(0).unwrap();
    assert_close(top0, 0.0);
    // Scroll by the height of page 0 plus the gap: page 1 should be at the
    // top (or as close as the bottom clamp allows — the document ends there).
    state.scroll_by_px(h0 + 12.0);
    let (_, top1, _, _) = state.page_rect(1).unwrap();
    assert!(
        (-2.0..20.0).contains(&top1),
        "page 1 near the top after scrolling: {top1}"
    );
    assert_eq!(state.current_page(), 1);
    // Scrolling up returns to page 0.
    state.scroll_by_px(-(h0 + 12.0));
    let (_, top0, _, _) = state.page_rect(0).unwrap();
    assert!(
        (top0 - 0.0).abs() < 2.0,
        "page 0 top after scrolling back: {top0}"
    );
    assert_eq!(state.current_page(), 0);
}

#[test]
fn page_count_and_sizes_do_not_change_in_per_page_mode() {
    let mut state = mixed();
    let before: Vec<Option<PageSize>> = (0..state.page_count())
        .map(|page| state.page_size(page))
        .collect();
    state.set_fit_width_per_page(true);
    let after: Vec<Option<PageSize>> = (0..state.page_count())
        .map(|page| state.page_size(page))
        .collect();
    assert_eq!(before, after);
    // Out-of-range pages have no zoom.
    assert!(state.zoom_for_page(99).is_none());
}
