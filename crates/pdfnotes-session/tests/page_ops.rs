//! Page deletion and reordering through the document session.

use pdfnotes_core::PageSize;
use pdfnotes_ink::{InkCanvas, InkPoint, Tool};
use pdfnotes_session::Session;
use pdfnotes_testkit::{PageSpec, PdfBuilder};

fn page() -> PageSize {
    PageSize::new(300.0, 400.0).unwrap()
}

fn pdf() -> Vec<u8> {
    PdfBuilder::new()
        .page(PageSpec::blank(300.0, 400.0))
        .page(PageSpec::blank(300.0, 400.0))
        .page(PageSpec::blank(300.0, 400.0))
        .page(PageSpec::blank(300.0, 400.0))
        .build()
}

fn draw_on(session: &mut Session, page_index: usize, x: f32) {
    let canvas = session.ink_mut();
    canvas.set_tool(Tool::Pen);
    canvas.set_stabilizer_strength(0.0);
    canvas.set_page(page_index);
    canvas.pointer_down(InkPoint::new(x, 10.0), page());
    canvas.pointer_move(InkPoint::new(x + 40.0, 40.0), page());
    canvas.pointer_up();
}

#[test]
fn deleting_a_page_updates_the_document_and_the_ink() {
    let mut session = Session::open(pdf()).unwrap();
    draw_on(&mut session, 0, 10.0);
    draw_on(&mut session, 1, 50.0);
    draw_on(&mut session, 2, 90.0);
    session.sync(1000);

    session.delete_page(1, 1000).unwrap();

    assert_eq!(session.page_count(), 3);
    // The stroke of the deleted page is gone; the stroke on the later page
    // shifted down by one.
    let pages: Vec<usize> = session.ink().strokes().iter().map(|s| s.page).collect();
    assert_eq!(pages, vec![0, 1]);
    let xs: Vec<f32> = session
        .ink()
        .strokes()
        .iter()
        .map(|stroke| stroke.points[0].x)
        .collect();
    assert_eq!(xs, vec![10.0, 90.0]);
    assert!(session.is_dirty());
}

#[test]
fn deleting_a_page_persists_through_save_and_reopen() {
    let mut session = Session::open(pdf()).unwrap();
    draw_on(&mut session, 2, 90.0);
    session.sync(1000);
    session.delete_page(1, 1000).unwrap();

    let bytes = session.save().unwrap();
    let reopened = Session::open(bytes).unwrap();
    assert_eq!(reopened.page_count(), 3);
    let strokes = reopened.ink().strokes();
    assert_eq!(strokes.len(), 1);
    assert_eq!(strokes[0].page, 1);
    assert!((strokes[0].points[0].x - 90.0).abs() < 0.01);
}

#[test]
fn deleting_the_only_page_is_an_error() {
    let mut session = Session::open(pdf()).unwrap();
    session.delete_page(0, 1000).unwrap();
    session.delete_page(0, 1000).unwrap();
    session.delete_page(0, 1000).unwrap();
    assert_eq!(session.page_count(), 1);
    assert!(session.delete_page(0, 1000).is_err());
}

#[test]
fn deleting_an_out_of_range_page_is_an_error() {
    let mut session = Session::open(pdf()).unwrap();
    assert!(session.delete_page(4, 1000).is_err());
    assert_eq!(session.page_count(), 4);
}

#[test]
fn reordering_pages_updates_the_view_and_keeps_their_ink() {
    let mut session = Session::open(pdf()).unwrap();
    draw_on(&mut session, 0, 10.0);
    draw_on(&mut session, 3, 200.0);
    session.sync(1000);

    session.move_page(3, 0, 1000).unwrap();

    assert_eq!(session.page_count(), 4);
    let strokes = session.ink().strokes();
    assert_eq!(strokes.len(), 2);
    // Page 3 ("x = 200") is now page 0; page 0 is now page 1.
    let moved = strokes
        .iter()
        .find(|stroke| (stroke.points[0].x - 200.0).abs() < 0.01)
        .unwrap();
    assert_eq!(moved.page, 0);
    let other = strokes
        .iter()
        .find(|stroke| (stroke.points[0].x - 10.0).abs() < 0.01)
        .unwrap();
    assert_eq!(other.page, 1);
    assert!(session.is_dirty());
}

#[test]
fn reordering_persists_through_save_and_reopen() {
    let mut session = Session::open(pdf()).unwrap();
    draw_on(&mut session, 3, 200.0);
    session.sync(1000);
    session.move_page(0, 3, 1000).unwrap();

    let bytes = session.save().unwrap();
    let reopened = Session::open(bytes).unwrap();
    assert_eq!(reopened.page_count(), 4);
    let strokes = reopened.ink().strokes();
    assert_eq!(strokes.len(), 1);
    assert_eq!(strokes[0].page, 2);
}

#[test]
fn page_sizes_follow_the_reorder() {
    let mixed = PdfBuilder::new()
        .page(PageSpec::blank(300.0, 400.0))
        .page(PageSpec::blank(500.0, 600.0))
        .build();
    let mut session = Session::open(mixed).unwrap();
    session.move_page(1, 0, 1000).unwrap();
    assert_eq!(
        session.pdf().page_size(0).unwrap().width_pt(),
        500.0,
        "the moved page keeps its size"
    );
}

#[test]
fn page_operations_leave_a_clean_session_clean() {
    let mut session = Session::open(pdf()).unwrap();
    session.delete_page(1, 1000).unwrap();
    assert!(session.is_dirty());
    // Undo is a canvas concept; a page operation is not undoable — after the
    // save the document is clean again.
    session.sync(1000);
    session.save().unwrap();
    assert!(!session.is_dirty());
    let _ = InkCanvas::new(0);
}
