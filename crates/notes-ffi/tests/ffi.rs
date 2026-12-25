//! Tests for the UniFFI facade: the shell-facing API of `notes-ffi`.
//!
//! These call the same Rust methods the generated Kotlin/Swift bindings call
//! (`Session::new`, `render_page`, `pointer_down` …), so they cover the whole
//! mobile contract without a device.

use notes_ffi::{NotesError, PointerEvent, Session, Viewer};
use pdfnotes_testkit::{PageSpec, PdfBuilder};

fn two_page_pdf() -> Vec<u8> {
    PdfBuilder::new()
        .page(PageSpec::blank(300.0, 400.0))
        .page(PageSpec::blank(300.0, 400.0))
        .build()
}

fn press(session: &Session, page: u32, x: f32, y: f32) {
    session
        .pointer_down(
            PointerEvent {
                page,
                x,
                y,
                pressure: None,
            },
            300.0,
            400.0,
        )
        .unwrap();
}

fn drag(session: &Session, page: u32, x: f32, y: f32) {
    session
        .pointer_move(
            PointerEvent {
                page,
                x,
                y,
                pressure: None,
            },
            300.0,
            400.0,
        )
        .unwrap();
}

#[test]
fn opening_pdf_bytes_gives_a_session_with_pages() {
    let session = Session::new(two_page_pdf()).unwrap();
    assert_eq!(session.page_count(), 2);
    let page = session.page(0).unwrap();
    assert_eq!(page.index, 0);
    assert_eq!(page.width_pt, 300.0);
    assert_eq!(page.height_pt, 400.0);
    let pages = session.pages().unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[1].index, 1);
}

#[test]
fn invalid_pdf_bytes_are_a_typed_error() {
    let err = Session::new(b"not a pdf".to_vec()).unwrap_err();
    assert_eq!(err, NotesError::InvalidPdf);
}

#[test]
fn render_page_returns_rgba_bytes_of_the_right_size() {
    let session = Session::new(two_page_pdf()).unwrap();
    let image = session.render_page(0, 72.0).unwrap();
    assert_eq!(image.width, 300);
    assert_eq!(image.height, 400);
    assert_eq!(image.rgba.len(), (300 * 400 * 4) as usize);
    // A blank page is white.
    assert!(
        image
            .rgba
            .chunks_exact(4)
            .all(|px| px[0] > 250 && px[1] > 250 && px[2] > 250)
    );
    // Out-of-range page -> typed error.
    assert_eq!(
        session.render_page(9, 72.0).unwrap_err(),
        NotesError::PageOutOfRange
    );
    assert_eq!(
        session.render_page(0, 0.5).unwrap_err(),
        NotesError::InvalidSpec
    );
}

#[test]
fn drawing_a_stroke_flows_from_pointer_events_through_to_the_saved_pdf() {
    let session = Session::new(two_page_pdf()).unwrap();
    assert_eq!(session.tool(), "pen");
    session.set_tool("pen".into()).unwrap();
    session.set_size("large".into()).unwrap();
    session.set_color("#ff0000".into()).unwrap();
    assert_eq!(session.color(), "#ff0000");

    session.set_ink_page(1);
    press(&session, 1, 20.0, 20.0);
    drag(&session, 1, 60.0, 40.0);
    drag(&session, 1, 120.0, 30.0);
    let commit = session.pointer_up();
    assert!(commit.can_undo);
    session.sync(1_000);
    assert!(session.is_dirty());

    let bytes = session.save().unwrap();
    let reopened = Session::new(bytes).unwrap();
    assert_eq!(reopened.page_count(), 2);
    assert_eq!(reopened.stroke_count(), 0, "fresh canvas starts on page 0");
    reopened.set_ink_page(1);
    assert_eq!(reopened.stroke_count(), 1, "the stroke round-tripped");
}

#[test]
fn tools_sizes_colours_and_modes_are_stringly_typed() {
    let session = Session::new(two_page_pdf()).unwrap();
    for tool in [
        "pen",
        "fineliner",
        "highlighter",
        "eraser",
        "lasso",
        "shape",
    ] {
        session.set_tool(tool.into()).unwrap();
        assert_eq!(session.tool(), tool);
    }
    assert_eq!(
        session.set_tool("nope".into()).unwrap_err(),
        NotesError::InvalidSpec
    );
    assert_eq!(
        session.set_size("huge".into()).unwrap_err(),
        NotesError::InvalidSpec
    );
    assert_eq!(
        session.set_color("red".into()).unwrap_err(),
        NotesError::InvalidSpec
    );
    session.set_color("#0a141e".into()).unwrap();
    assert_eq!(session.color(), "#0a141e");
    session.set_shape_kind("ellipse".into()).unwrap();
    assert_eq!(
        session.set_shape_kind("blob".into()).unwrap_err(),
        NotesError::InvalidSpec
    );
    session.set_eraser_mode("split".into()).unwrap();
    assert_eq!(
        session.set_eraser_mode("melt".into()).unwrap_err(),
        NotesError::InvalidSpec
    );
    session.set_stabilizer(0.5);
    session.set_eraser_mode("whole".into()).unwrap();
    for size in ["small", "medium", "large"] {
        session.set_size(size.into()).unwrap();
    }
}

#[test]
fn undo_redo_and_delete_selection_work_through_the_facade() {
    let session = Session::new(two_page_pdf()).unwrap();
    press(&session, 0, 10.0, 10.0);
    drag(&session, 0, 60.0, 40.0);
    session.pointer_up();
    assert_eq!(session.stroke_count(), 1);
    assert!(session.undo());
    assert_eq!(session.stroke_count(), 0);
    assert!(session.redo());
    assert_eq!(session.stroke_count(), 1);
    // Lasso-select everything and delete.
    session.set_tool("lasso".into()).unwrap();
    press(&session, 0, 0.0, 0.0);
    drag(&session, 0, 300.0, 0.0);
    drag(&session, 0, 300.0, 400.0);
    drag(&session, 0, 0.0, 400.0);
    session.pointer_up();
    assert!(session.selection_bounds().is_some());
    assert!(session.delete_selection());
    assert_eq!(session.stroke_count(), 0);
    session.clear_selection();
    assert!(session.selection_bounds().is_none());
}

#[test]
fn page_management_and_templates_work_over_the_facade() {
    let session = Session::new(two_page_pdf()).unwrap();
    let inserted = session.insert_page(0, "ruled".into()).unwrap();
    assert_eq!(inserted, 1);
    assert_eq!(session.page_count(), 3);
    session.delete_page(1).unwrap();
    assert_eq!(session.page_count(), 2);
    session.move_page(0, 1).unwrap();
    assert_eq!(session.page_count(), 2);
    assert!(matches!(
        session.insert_page(0, "nope".into()),
        Err(NotesError::InvalidSpec)
    ));
    assert!(matches!(
        session.delete_page(5),
        Err(NotesError::PageOutOfRange)
    ));

    // A new notebook in the hexagonal template renders lines.
    let notebook = Session::create_notebook(2, "hexagonal".into()).unwrap();
    assert_eq!(notebook.page_count(), 2);
    let image = notebook.render_page(0, 72.0).unwrap();
    let dark = image
        .rgba
        .chunks_exact(4)
        .filter(|px| px[0] < 250 || px[1] < 250 || px[2] < 250)
        .count();
    assert!(dark > 500, "hexagonal notebook page has lines ({dark})");
}

#[test]
fn save_to_file_and_open_file_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.pdf");
    let session = Session::new(two_page_pdf()).unwrap();
    press(&session, 0, 15.0, 15.0);
    drag(&session, 0, 75.0, 55.0);
    session.pointer_up();
    session.sync(1_000);
    assert!(
        session
            .save_to_file(path.to_string_lossy().into_owned())
            .unwrap()
    );

    let reopened = Session::open_file(path.to_string_lossy().into_owned()).unwrap();
    assert_eq!(reopened.page_count(), 2);
    assert_eq!(reopened.stroke_count(), 1);
    assert!(!reopened.is_dirty());
}

#[test]
fn text_lines_are_exposed_as_rectangles() {
    let pdf = PdfBuilder::new()
        .page(PageSpec::with_content(
            300.0,
            400.0,
            "BT /F1 12 Tf 40 350 Td (hello) Tj ET",
        ))
        .build();
    let session = Session::new(pdf).unwrap();
    let lines = session.text_lines(0).unwrap();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].width > 10.0);
    assert!(lines[0].height > 5.0);
    // Out-of-range page is a typed error.
    assert_eq!(
        session.text_lines(7).unwrap_err(),
        NotesError::PageOutOfRange
    );
}

#[test]
fn selection_scale_and_rotate_work_through_the_facade() {
    let session = Session::new(two_page_pdf()).unwrap();
    press(&session, 0, 100.0, 100.0);
    drag(&session, 0, 200.0, 100.0);
    session.pointer_up();
    session.set_tool("lasso".into()).unwrap();
    press(&session, 0, 0.0, 0.0);
    drag(&session, 0, 300.0, 0.0);
    drag(&session, 0, 300.0, 400.0);
    drag(&session, 0, 0.0, 400.0);
    session.pointer_up();
    let before = session.selection_bounds().unwrap();
    assert!(session.scale_selection(2.0, 300.0, 400.0).unwrap());
    let after = session.selection_bounds().unwrap();
    assert!(after.width > before.width);
    assert!(
        session
            .rotate_selection(std::f32::consts::FRAC_PI_2, 300.0, 400.0)
            .unwrap()
    );
    assert!(session.selection_bounds().is_some());
}

#[test]
fn export_pages_gives_a_self_contained_pdf_and_pngs() {
    let session = Session::new(two_page_pdf()).unwrap();
    let pdf = session.export_pages(vec![1]).unwrap();
    let exported = Session::new(pdf).unwrap();
    assert_eq!(exported.page_count(), 1);

    let dir = tempfile::tempdir().unwrap();
    let files = session
        .export_pages_as_png(vec![0, 1], 72.0, dir.path().to_string_lossy().into_owned())
        .unwrap();
    assert_eq!(files.len(), 2);
    for file in &files {
        assert!(std::path::Path::new(file).is_file());
    }
}

#[test]
fn the_viewer_projects_pages_and_navigates() {
    let viewer = Viewer::new(vec![300.0, 400.0, 300.0, 400.0, 300.0, 400.0]);
    viewer.set_viewport_size(600.0, 800.0);
    assert!(viewer.zoom() > 0.0);
    assert_eq!(viewer.current_page(), 0);
    assert!(viewer.visible_pages().contains(&0));
    let rect = viewer.page_rect(0).unwrap();
    assert!(rect.width > 0.0 && rect.height > 0.0);

    assert!(viewer.goto_page(2));
    assert_eq!(viewer.current_page(), 2);
    viewer.scroll_by_px(-5000.0);
    assert_eq!(viewer.current_page(), 0);

    // Hit-testing: the centre of the first page is a point on page 0 with
    // page coordinates inside its bounds.
    let rect = viewer.page_rect(0).unwrap();
    let hit = viewer
        .page_at(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
        .unwrap();
    assert_eq!(hit.page, 0);
    assert!(hit.x > 0.0 && hit.x < 300.0);
    assert!(hit.y > 0.0 && hit.y < 400.0);
    // A point outside any page is none.
    assert!(viewer.page_at(-10_000.0, -10_000.0).is_none());

    // page <-> screen round-trips.
    let screen = viewer.page_to_screen(0, 50.0, 60.0).unwrap();
    let back = viewer.screen_to_page(0, screen.x, screen.y).unwrap();
    assert!((back.x - 50.0).abs() < 1.0);
    assert!((back.y - 60.0).abs() < 1.0);

    // Zooming at a point keeps things sane.
    viewer.zoom_by_at(2.0, 100.0, 100.0);
    assert!(viewer.zoom() > 0.0);
    viewer.pan_x_by(50.0);
    let _ = viewer.pan_x();
    let _ = viewer.scroll_pt();
}

#[test]
fn core_version_is_reported() {
    assert!(!notes_ffi::core_version().is_empty());
}
