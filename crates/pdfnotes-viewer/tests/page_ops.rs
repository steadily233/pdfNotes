//! Page deletion and reordering on the viewer state (camera + page list).

use pdfnotes_core::PageSize;
use pdfnotes_viewer::ViewerState;

fn a4() -> PageSize {
    PageSize::new(595.0, 842.0).unwrap()
}

fn wide() -> PageSize {
    PageSize::new(842.0, 595.0).unwrap()
}

fn viewer(pages: Vec<PageSize>) -> ViewerState {
    let mut state = ViewerState::new(pages);
    state.set_viewport_size(800.0, 600.0);
    state
}

#[test]
fn deleting_a_page_shrinks_the_document() {
    let mut state = viewer(vec![a4(), a4(), a4()]);
    state.delete_page(1);

    assert_eq!(state.page_count(), 2);
    assert_eq!(state.pages().len(), 2);
}

#[test]
fn deleting_a_page_before_the_current_one_keeps_the_view_on_the_same_page() {
    let mut state = viewer(vec![a4(), a4(), a4(), a4()]);
    state.goto_page(2);
    let scroll_before = state.scroll_pt();

    state.delete_page(0);

    // The page that was page 2 (top of viewport) is now page 1; the view does
    // not jump to a different part of the document (the page top stays at the
    // viewport top, which is a smaller scroll offset now that one page above
    // it is gone).
    assert_eq!(state.page_count(), 3);
    assert_eq!(state.current_page(), 1);
    assert!(state.scroll_pt() < scroll_before);
    let (_, top, _, _) = state.page_rect(1).unwrap();
    assert!(top.abs() < 1.0, "page 1 starts at the viewport top: {top}");
    let _ = scroll_before;
    state.goto_page(1);
    assert!((state.scroll_pt() - scroll_before).abs() > 1.0);
}

#[test]
fn deleting_the_page_in_view_scrolls_to_a_valid_page() {
    let mut state = viewer(vec![a4(), a4()]);
    state.goto_page(1);
    state.delete_page(1);

    assert_eq!(state.page_count(), 1);
    assert_eq!(state.current_page(), 0);
    assert!(state.scroll_pt() <= state.max_scroll_pt() + 1e-3);
}

#[test]
fn deleting_an_out_of_range_page_is_a_no_op() {
    let mut state = viewer(vec![a4(), a4()]);
    state.delete_page(5);
    assert_eq!(state.page_count(), 2);
    state.delete_page(2);
    assert_eq!(state.page_count(), 2);
}

#[test]
fn moving_a_page_keeps_the_current_page_on_the_moved_content() {
    let mut state = viewer(vec![a4(), a4(), a4(), a4()]);
    state.goto_page(0);

    state.move_page(0, 3);

    assert_eq!(state.page_count(), 4);
    assert_eq!(state.current_page(), 3, "the camera follows the moved page");
}

#[test]
fn moving_a_page_changes_the_page_sizes_in_order() {
    let mut state = viewer(vec![a4(), wide(), a4()]);
    assert_eq!(state.page_size(1).unwrap().width_pt(), 842.0);

    state.move_page(1, 0);
    assert_eq!(state.page_size(0).unwrap().width_pt(), 842.0);
    assert_eq!(state.page_size(1).unwrap().width_pt(), 595.0);
}

#[test]
fn moving_a_page_backwards_remaps_the_view() {
    let mut state = viewer(vec![a4(), a4(), a4()]);
    state.goto_page(2);
    state.move_page(2, 0);
    assert_eq!(state.current_page(), 0);
}

#[test]
fn out_of_range_moves_are_ignored() {
    let mut state = viewer(vec![a4(), a4()]);
    state.move_page(0, 5);
    state.move_page(2, 0);
    assert_eq!(state.page_count(), 2);
    assert_eq!(state.page_size(0).unwrap().width_pt(), 595.0);
}
