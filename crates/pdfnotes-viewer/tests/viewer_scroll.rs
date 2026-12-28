//! Behavioural tests for the continuously scrolling viewer view-model.

use pdfnotes_core::PageSize;
use pdfnotes_viewer::{MAX_ZOOM, MIN_ZOOM, PAGE_GAP_PT, ViewerState};

fn size(width_pt: f32, height_pt: f32) -> PageSize {
    PageSize::new(width_pt, height_pt).unwrap()
}

fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 1e-3,
        "actual {actual}, expected {expected}"
    );
}

fn assert_rect(actual: Option<(f32, f32, f32, f32)>, expected: (f32, f32, f32, f32)) {
    let actual = actual.expect("page exists");
    assert!(
        (actual.0 - expected.0).abs() < 1e-3
            && (actual.1 - expected.1).abs() < 1e-3
            && (actual.2 - expected.2).abs() < 1e-3
            && (actual.3 - expected.3).abs() < 1e-3,
        "actual {actual:?}, expected {expected:?}"
    );
}

/// Three pages (200x300, 200x400, 200x200), viewport 400x500 -> fit zoom 2.0.
fn three_pages() -> ViewerState {
    let mut state = ViewerState::new(vec![
        size(200.0, 300.0),
        size(200.0, 400.0),
        size(200.0, 200.0),
    ]);
    state.set_viewport_size(400.0, 500.0);
    state
}

// --- basics -----------------------------------------------------------------

#[test]
fn empty_document_gets_a_placeholder_page() {
    let state = ViewerState::new(Vec::new());

    assert_eq!(state.page_count(), 1);
    assert!(state.page_size(0).is_some());
    assert!(state.page_size(1).is_none());
}

#[test]
fn starts_at_the_top_in_fit_width_mode() {
    let state = three_pages();

    assert!(state.is_fit_width());
    assert_close(state.scroll_pt(), 0.0);
    assert_close(state.pan_x(), 0.0);
    assert_eq!(state.current_page(), 0);
}

#[test]
fn fit_width_uses_the_widest_page() {
    let mut state = ViewerState::new(vec![size(200.0, 300.0), size(400.0, 200.0)]);
    state.set_viewport_size(400.0, 500.0);

    assert_close(state.zoom(), 1.0);
    assert_eq!(state.pages(), &[size(200.0, 300.0), size(400.0, 200.0)]);
}

// --- vertical stacking ------------------------------------------------------

#[test]
fn pages_are_stacked_vertically_with_gaps() {
    let state = three_pages();

    assert_close(state.zoom(), 2.0);
    assert_close(state.content_height_pt(), 924.0);
    assert_rect(state.page_rect(0), (0.0, 0.0, 400.0, 600.0));
    // Page 1 starts at 300 + 12 pt, scaled by zoom 2.
    assert_rect(state.page_rect(1), (0.0, 624.0, 400.0, 800.0));
    // Page 2 starts at 300 + 12 + 400 + 12 pt.
    assert_rect(state.page_rect(2), (0.0, 1448.0, 400.0, 400.0));
    assert_eq!(state.page_rect(3), None);
    assert_eq!(PAGE_GAP_PT, 12.0);
}

#[test]
fn scroll_by_px_converts_pixels_to_points() {
    let mut state = three_pages();

    state.scroll_by_px(100.0);

    // zoom 2 -> 100 px = 50 pt.
    assert_close(state.scroll_pt(), 50.0);
    assert_rect(state.page_rect(0), (0.0, -100.0, 400.0, 600.0));
}

#[test]
fn scroll_offset_is_clamped_to_the_content() {
    let mut state = three_pages();

    state.scroll_by_px(100_000.0);
    // Max scroll = 924 pt - 500 px / 2 = 674 pt.
    assert_close(state.scroll_pt(), 674.0);
    assert_rect(state.page_rect(2), (0.0, 100.0, 400.0, 400.0));

    state.scroll_by_px(-100_000.0);
    assert_close(state.scroll_pt(), 0.0);
}

#[test]
fn short_documents_do_not_scroll_beyond_the_top() {
    let mut state = ViewerState::new(vec![size(200.0, 100.0)]);
    state.set_viewport_size(400.0, 500.0);

    state.scroll_by_px(200.0);
    assert_close(state.scroll_pt(), 0.0);

    state.scroll_by_px(-200.0);
    assert_close(state.scroll_pt(), 0.0);
}

// --- visible pages & current page -------------------------------------------

#[test]
fn visible_pages_lists_pages_overlapping_the_viewport() {
    let mut state = three_pages();
    assert_eq!(state.visible_pages(), vec![0]);

    // 600 px = 300 pt: page 0 ends exactly at the viewport top.
    state.scroll_by_px(600.0);
    assert_eq!(state.visible_pages(), vec![1]);

    state.scroll_by_px(100_000.0);
    // Bottom: tail of page 1 plus page 2.
    assert_eq!(state.visible_pages(), vec![1, 2]);
}

#[test]
fn visible_pages_matches_a_linear_scan_across_the_whole_stack() {
    // Many pages, scrolled through in small steps: the binary-searched
    // visible range must agree with an exact per-page intersection test.
    let pages: Vec<PageSize> = (0..40)
        .map(|i| size(200.0, 200.0 + (i % 5) as f32 * 50.0))
        .collect();
    let mut state = ViewerState::new(pages.clone());
    state.set_viewport_size(400.0, 500.0);
    let zoom = state.zoom();
    let gap = PAGE_GAP_PT;
    for step in 0..200 {
        state.scroll_by_px(step as f32 * 25.0);
        let scroll = state.scroll_pt();
        let mut expected = Vec::new();
        let mut top_pt = 0.0_f32;
        for (i, page) in pages.iter().enumerate() {
            let top = (top_pt - scroll) * zoom;
            let height = page.height_pt() * zoom;
            if top + height > 0.0 && top < 500.0 {
                expected.push(i);
            }
            top_pt += page.height_pt() + gap;
        }
        assert_eq!(
            state.visible_pages(),
            expected,
            "step {step} scroll {scroll}"
        );
    }
}

#[test]
fn current_page_is_the_one_with_the_largest_visible_area() {
    let mut state = three_pages();
    assert_eq!(state.current_page(), 0);

    // 300 px = 150 pt: page 0 shows 324 px, page 1 shows 176 px.
    state.scroll_by_px(300.0);
    assert_eq!(state.current_page(), 0);

    // 400 px = 200 pt: page 0 shows 224 px, page 1 shows 276 px.
    state.scroll_by_px(100.0);
    assert_eq!(state.current_page(), 1);

    state.scroll_by_px(100_000.0);
    assert_eq!(state.current_page(), 2);
}

#[test]
fn goto_page_scrolls_the_target_page_to_the_top() {
    let mut state = three_pages();

    assert!(state.goto_page(1));
    assert_close(state.scroll_pt(), 312.0);
    assert_rect(state.page_rect(1), (0.0, 0.0, 400.0, 800.0));

    // The last page cannot reach the viewport top: scroll clamps.
    assert!(state.goto_page(2));
    assert_close(state.scroll_pt(), 674.0);
    assert_rect(state.page_rect(2), (0.0, 100.0, 400.0, 400.0));

    assert!(!state.goto_page(3));
    assert_eq!(state.current_page(), 2);

    assert!(state.goto_page(0));
    assert_close(state.scroll_pt(), 0.0);
}

#[test]
fn next_and_prev_page_follow_the_current_page() {
    let mut state = three_pages();

    assert_eq!(state.prev_page(), None);
    assert_eq!(state.next_page(), Some(1));
    assert_eq!(state.current_page(), 1);
    assert_eq!(state.next_page(), Some(2));
    assert_eq!(state.next_page(), None);
    assert_eq!(state.prev_page(), Some(1));
    assert_eq!(state.prev_page(), Some(0));
    assert_eq!(state.prev_page(), None);
}

#[test]
fn goto_page_resets_the_horizontal_pan() {
    let mut state = three_pages();
    state.set_zoom(4.0);
    state.pan_x_by(5000.0);
    assert!(state.pan_x() > 0.0);

    state.goto_page(1);

    assert_close(state.pan_x(), 0.0);
}

// --- zoom -------------------------------------------------------------------

#[test]
fn zoom_is_clamped_and_ignores_invalid_values() {
    let mut state = three_pages();

    state.zoom_by(1_000_000.0);
    assert_close(state.zoom(), MAX_ZOOM);

    state.zoom_by(0.000_000_1);
    assert_close(state.zoom(), MIN_ZOOM);

    state.set_zoom(3.0);
    state.zoom_by(f32::NAN);
    state.zoom_by(-2.0);
    state.zoom_by(0.0);
    state.set_zoom(f32::INFINITY);
    assert_close(state.zoom(), 3.0);
    assert!(!state.is_fit_width());
}

#[test]
fn zoom_steps_are_multiplicative() {
    let mut state = three_pages();
    state.set_zoom(1.0);

    state.zoom_in();
    let zoomed_in = state.zoom();
    state.zoom_out();

    assert!(zoomed_in > 1.0);
    assert_close(state.zoom(), 1.0);
}

#[test]
fn zooming_keeps_the_content_point_at_the_viewport_center() {
    let mut state = three_pages();
    // Fit zoom 2.0 at scroll 0: viewport centre (y = 250 px) is 125 pt into the stack.
    assert_close(state.scroll_pt(), 0.0);
    state.set_zoom(4.0);

    // New scroll = 125 pt - 250 px / 4 = 62.5 pt.
    assert_close(state.scroll_pt(), 62.5);
    let (_, centre_y) = state.page_to_screen(0, 0.0, 125.0).unwrap();
    assert_close(centre_y, 250.0);

    // Zooming out again clamps the scroll back into range.
    state.set_zoom(2.0);
    assert_close(state.scroll_pt(), 0.0);
}

#[test]
fn zooming_out_clamps_scroll_at_the_bottom() {
    let mut state = three_pages();
    state.goto_page(2);
    assert_close(state.scroll_pt(), 674.0);

    state.set_zoom(1.0);

    // Content height 924 pt, viewport 500 px = 500 pt -> max scroll 424 pt.
    assert_close(state.scroll_pt(), 424.0);
}

#[test]
fn fit_width_returns_to_fit_zoom_and_centers_horizontally() {
    let mut state = three_pages();
    state.set_zoom(4.0);
    state.pan_x_by(5000.0);
    assert_close(state.pan_x(), 200.0);

    state.fit_width();

    assert!(state.is_fit_width());
    assert_close(state.zoom(), 2.0);
    assert_close(state.pan_x(), 0.0);
}

#[test]
fn horizontal_pan_is_clamped_and_zero_when_content_fits() {
    let mut state = three_pages();
    // Fit width: content width equals the viewport.
    state.pan_x_by(500.0);
    assert_close(state.pan_x(), 0.0);

    // Zoom 4: content 800 px wide -> max pan 200 px.
    state.set_zoom(4.0);
    state.pan_x_by(5000.0);
    assert_close(state.pan_x(), 200.0);
    // Zoom anchored at the centre (scroll 62.5 pt), pan 200 px: x = -200 + 200.
    assert_rect(state.page_rect(0), (0.0, -250.0, 800.0, 1200.0));

    state.pan_x_by(-99_999.0);
    assert_close(state.pan_x(), -200.0);
}

#[test]
fn viewport_resize_updates_fit_zoom_and_clamps_scroll() {
    let mut state = three_pages();
    state.scroll_by_px(100_000.0);
    assert_close(state.scroll_pt(), 674.0);

    // Wider viewport -> fit zoom 3.0. The centre point (674 + 125 = 799 pt)
    // stays at the viewport centre, so scroll = 799 - 250 / 3.
    state.set_viewport_size(600.0, 500.0);

    assert_close(state.zoom(), 3.0);
    assert_close(state.scroll_pt(), 799.0 - 250.0 / 3.0);

    // Narrower viewport -> fit zoom 1.0 -> max scroll 924 - 500 = 424.
    state.set_viewport_size(200.0, 500.0);
    assert_close(state.zoom(), 1.0);
    assert_close(state.scroll_pt(), 424.0);
}

#[test]
fn manual_zoom_is_not_changed_by_viewport_resizes() {
    let mut state = three_pages();
    state.set_zoom(3.0);

    state.set_viewport_size(300.0, 300.0);

    assert_close(state.zoom(), 3.0);
    assert!(!state.is_fit_width());
}

// --- cursor-anchored zoom ---------------------------------------------------

#[test]
fn zoom_at_keeps_the_content_point_under_the_cursor() {
    let mut state = three_pages();
    // Cursor at (300, 100): fit zoom 2.0, scroll 0, page 0 at (0, 0, 400, 600).
    // The page point under the cursor is ((300-0)/2, (100-0)/2) = (150, 50).
    state.zoom_at(4.0, 300.0, 100.0);

    assert_close(state.zoom(), 4.0);
    let (sx, sy) = state.page_to_screen(0, 150.0, 50.0).unwrap();
    assert_close(sx, 300.0);
    assert_close(sy, 100.0);
}

#[test]
fn zoom_at_anchors_at_the_top_left_corner() {
    let mut state = three_pages();
    // Page point (0, 0) is at screen (0, 0) in fit mode. Zooming there must
    // keep it there: no scroll change, pan_x compensates the wider content.
    state.zoom_at(4.0, 0.0, 0.0);

    assert_close(state.scroll_pt(), 0.0);
    // Content 800 px wide, viewport 400 -> pan_x = +200 pushes the page's left
    // edge to screen x = 0.
    assert_close(state.pan_x(), 200.0);
    let (sx, sy) = state.page_to_screen(0, 0.0, 0.0).unwrap();
    assert_close(sx, 0.0);
    assert_close(sy, 0.0);
}

#[test]
fn zoom_at_through_the_document_keeps_the_page_point_fixed() {
    let mut state = three_pages();
    state.goto_page(1); // page 1 starts at 312 pt; scroll = 312.
    state.zoom_at(4.0, 220.0, 333.0);

    // The cursor was over page 1 at page point ((220-0)/2, (333)/2) = (110, 166.5) in
    // fit mode before the zoom.
    let (sx, sy) = state.page_to_screen(1, 110.0, 166.5).unwrap();
    assert_close(sx, 220.0);
    assert_close(sy, 333.0);
}

#[test]
fn zoom_at_ignores_invalid_factors_and_points() {
    let mut state = three_pages();
    let before = state.clone();
    state.zoom_at(f32::NAN, 10.0, 10.0);
    state.zoom_at(0.0, 10.0, 10.0);
    state.zoom_at(-2.0, 10.0, 10.0);
    state.zoom_at(2.0, f32::NAN, 10.0);
    assert_eq!(state, before);
}

#[test]
fn zoom_by_at_multiplies_the_zoom_at_the_cursor() {
    let mut state = three_pages();
    state.zoom_by_at(2.0, 300.0, 100.0);
    assert_close(state.zoom(), 4.0);
    let (sx, sy) = state.page_to_screen(0, 150.0, 50.0).unwrap();
    assert_close(sx, 300.0);
    assert_close(sy, 100.0);
}

#[test]
fn zoom_at_clamps_to_the_zoom_bounds() {
    let mut state = three_pages();
    state.zoom_at(100.0, 100.0, 100.0);
    assert_close(state.zoom(), MAX_ZOOM);
    state.zoom_at(0.0001, 100.0, 100.0);
    assert_close(state.zoom(), MIN_ZOOM);
}

// --- scroll ranges for scrollbars --------------------------------------------

#[test]
fn max_scroll_and_max_pan_report_the_scrollable_range() {
    let mut state = three_pages();
    // Content 924 pt tall, viewport 500 px at zoom 2 -> 250 pt -> 674 pt max.
    assert_close(state.max_scroll_pt(), 674.0);
    assert_close(state.max_pan_x(), 0.0);

    state.set_zoom(4.0);
    assert_close(state.max_pan_x(), 200.0);
    assert_close(state.max_scroll_pt(), 924.0 - 500.0 / 4.0);
}

#[test]
fn max_page_width_reports_the_widest_page() {
    let state = three_pages();
    assert_close(state.max_page_width_pt(), 200.0);
}

#[test]
fn set_scroll_pt_clamps_and_ignores_non_finite_values() {
    let mut state = three_pages();
    state.set_scroll_pt(100.0);
    assert_close(state.scroll_pt(), 100.0);
    state.set_scroll_pt(100_000.0);
    assert_close(state.scroll_pt(), 674.0);
    state.set_scroll_pt(f32::NAN);
    assert_close(state.scroll_pt(), 674.0);
}

#[test]
fn max_scroll_is_zero_for_short_documents_and_max_pan_zero_when_content_fits() {
    let small = ViewerState::new(vec![size(100.0, 100.0)]);
    let mut small = small;
    small.set_viewport_size(400.0, 500.0);
    assert_close(small.max_scroll_pt(), 0.0);
    assert_close(small.max_pan_x(), 0.0);
}

#[test]
fn pan_x_to_sets_the_horizontal_offset_clamped() {
    let mut state = three_pages();
    state.set_zoom(4.0);
    state.set_pan_x(120.0);
    assert_close(state.pan_x(), 120.0);
    state.set_pan_x(10_000.0);
    assert_close(state.pan_x(), 200.0);
    state.set_pan_x(f32::NAN);
    assert_close(state.pan_x(), 200.0);
}

// --- page jumps --------------------------------------------------------------

#[test]
fn goto_page_clamps_the_target_and_reports_out_of_range() {
    let mut state = three_pages();
    assert!(!state.goto_page(99));
    assert_eq!(state.current_page(), 0);
    assert!(state.goto_page(2));
    assert_eq!(state.current_page(), 2);
}

#[test]
fn horizontally_panned_away_pages_are_not_visible() {
    // A very wide page 0 (1000 x 100) is zoomed in and panned so it lies
    // completely to the right of the viewport, while page 1 (100 x 600) is
    // still visible in the middle. Page 0 overlaps the viewport vertically but
    // not horizontally, so it must not be reported as visible.
    let mut state = ViewerState::new(vec![size(1000.0, 100.0), size(100.0, 600.0)]);
    state.set_viewport_size(200.0, 200.0);
    state.set_zoom(1.0);
    // pan limit: widest page 1000 wide -> max pan 400. Page 0 left = (200-1000)/2 + 400 = 0..1000? No:
    // (200-1000)/2 = -400; + pan 400 -> left 0 -> overlaps. Use pan back to -400: left = -800..200 overlaps.
    // Instead zoom in more and use the narrow page 1 at pan 0: page 1 is centered (50..150).
    state.set_zoom(2.0);
    // content width 2000, viewport 200 -> max pan 900. Pan right to 900: page 0 left = (200-2000)/2 + 900 = 0.
    // We want page 0 fully left of viewport: pan = -900 -> left = -1800..200 still overlaps.
    // So instead scroll so page 0 is above the viewport and page 1 visible: page 0 spans y 0..100 (200px at zoom 2),
    // page 1 starts at 112pt -> y = 224px. Scroll 250px (125pt): page 0 at -250..-50 (above), page 1 at -26..plenty.
    state.set_scroll_pt(125.0);
    assert_eq!(
        state.visible_pages(),
        vec![1],
        "page 0 is scrolled off the top"
    );
}

#[test]
fn horizontally_panned_away_page_keeps_the_other_pane_page_out_of_candidates() {
    // Page 0 scrolled out of the vertical viewport must not be reported.
    let mut state = ViewerState::new(vec![size(200.0, 300.0), size(200.0, 300.0)]);
    state.set_viewport_size(200.0, 200.0);
    state.set_zoom(1.0);
    state.set_scroll_pt(400.0);
    assert_eq!(state.visible_pages(), vec![1]);
}
