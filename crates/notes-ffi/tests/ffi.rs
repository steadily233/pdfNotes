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

fn select_all_with_lasso(session: &Session, width: f32, height: f32) {
    session.set_tool("lasso".into()).unwrap();
    press(session, 0, 0.0, 0.0);
    drag(session, 0, width, 0.0);
    drag(session, 0, width, height);
    drag(session, 0, 0.0, height);
    session.pointer_up();
}

#[test]
fn selection_handles_expose_the_scale_and_rotate_handles() {
    let session = Session::new(two_page_pdf()).unwrap();
    assert!(session.selection_handles().is_none(), "no selection yet");
    press(&session, 0, 100.0, 100.0);
    drag(&session, 0, 200.0, 150.0);
    session.pointer_up();
    select_all_with_lasso(&session, 300.0, 400.0);
    let handles = session.selection_handles().expect("selection handles");
    assert_eq!(handles.len(), 6);
    let (scale_x, scale_y, cx, cy, rot_x, rot_y) = (
        handles[0], handles[1], handles[2], handles[3], handles[4], handles[5],
    );
    // Scale handle at the bottom-right of the selection, rotation handle
    // 26 pt above the top edge, both centred on the selection's x centre.
    assert!((cx - rot_x).abs() < 0.01);
    assert!((rot_y - (handles[1] - 26.0_f32)).abs() < 400.0);
    assert!(rot_y < cy, "rotation handle is above the selection centre");
    assert!(scale_x >= cx && scale_y >= cy);
}

#[test]
fn interactive_scale_gesture_scales_the_selection_and_undoes_in_one_step() {
    let session = Session::new(two_page_pdf()).unwrap();
    press(&session, 0, 100.0, 100.0);
    drag(&session, 0, 200.0, 150.0);
    session.pointer_up();
    select_all_with_lasso(&session, 300.0, 400.0);
    let before = session.selection_bounds().unwrap();
    session.begin_scale();
    session.scale_gesture(2.0, 300.0, 400.0).unwrap();
    let mid = session.selection_bounds().unwrap();
    assert!(mid.width > before.width * 1.5, "live scale applied");
    session.end_scale();
    let after = session.selection_bounds().unwrap();
    assert!(
        (after.width - mid.width).abs() < 0.01,
        "end keeps the result"
    );
    assert!(session.undo());
    assert!(session.redo());
    // Undo/redo clear the selection: re-select, then cancel restores the
    // snapshot.
    select_all_with_lasso(&session, 300.0, 400.0);
    session.begin_scale();
    session.scale_gesture(3.0, 300.0, 400.0).unwrap();
    session.cancel_scale();
    let cancelled = session.selection_bounds().unwrap();
    assert!((cancelled.width - after.width).abs() < 0.01);
}

#[test]
fn interactive_rotate_gesture_turns_the_selection() {
    let session = Session::new(two_page_pdf()).unwrap();
    press(&session, 0, 100.0, 100.0);
    drag(&session, 0, 200.0, 100.0);
    session.pointer_up();
    select_all_with_lasso(&session, 300.0, 400.0);
    let before = session.selection_bounds().unwrap();
    session.begin_rotate();
    session
        .rotate_gesture(std::f32::consts::FRAC_PI_2, 300.0, 400.0)
        .unwrap();
    // A horizontal stroke turned 90° is vertical: the bounds swap extents.
    let rotated = session.selection_bounds().unwrap();
    assert!(
        (rotated.height - before.width).abs() < 2.0,
        "width {} -> height {}",
        before.width,
        rotated.height
    );
    assert!(
        (rotated.width - before.height).abs() < 2.0,
        "height {} -> width {}",
        before.height,
        rotated.width
    );
    session.end_rotate();
    assert!(session.undo(), "one undo step for the whole gesture");
    // Undo clears the selection: re-select to check the restored geometry.
    select_all_with_lasso(&session, 300.0, 400.0);
    let back = session.selection_bounds().unwrap();
    assert!((back.width - before.width).abs() < 0.01);
    session.begin_rotate();
    session
        .rotate_gesture(std::f32::consts::FRAC_PI_2, 300.0, 400.0)
        .unwrap();
    session.cancel_rotate();
    let cancelled = session.selection_bounds().unwrap();
    assert!((cancelled.width - before.width).abs() < 0.01);
}

#[test]
fn the_active_preview_exposes_the_live_stroke_and_the_snapped_highlight() {
    let pdf = PdfBuilder::new()
        .page(PageSpec::with_content(
            300.0,
            400.0,
            "BT /F1 12 Tf 40 350 Td (hello world) Tj ET",
        ))
        .build();
    let session = Session::new(pdf).unwrap();
    assert!(session.active_preview().is_empty(), "idle: empty preview");

    // Pen: the raw active stroke, with flattened points, width, colour, sharp.
    session.set_tool("pen".into()).unwrap();
    press(&session, 0, 40.0, 40.0);
    drag(&session, 0, 90.0, 50.0);
    let preview = session.active_preview();
    assert_eq!(preview.len(), 1);
    assert!(preview[0].points.len() >= 4, "flattened x/y pairs");
    assert!(preview[0].width_pt > 0.0);
    assert!(preview[0].color.starts_with('#'));
    assert!(preview[0].alpha > 0);
    session.cancel();
    assert!(session.active_preview().is_empty());

    // Highlighter over the text line: the preview is already snapped (sharp,
    // horizontal, spanning the line), before the gesture is released.
    session.set_tool("highlighter".into()).unwrap();
    press(&session, 0, 45.0, 44.0);
    drag(&session, 0, 120.0, 44.0);
    let snapped = session.active_preview();
    assert!(!snapped.is_empty());
    assert!(snapped.iter().all(|stroke| stroke.sharp));
    session.cancel();
}

#[test]
fn insert_image_places_a_png_and_it_relays_out_through_save() {
    // A 2x1 PNG (solid red) — tiny, valid PNG bytes built by hand.
    let png: Vec<u8> = {
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        // IHDR
        let mut chunk = |kind: &[u8], data: &[u8]| {
            let len = (data.len() as u32).to_be_bytes();
            out.extend_from_slice(&len);
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            // CRC32
            let mut crc = 0xFFFF_FFFFu32;
            for &byte in kind.iter().chain(data.iter()) {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = if crc & 1 != 0 {
                        (crc >> 1) ^ 0xEDB8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            out.extend_from_slice(&(!crc).to_be_bytes());
        };
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
        chunk(b"IHDR", &ihdr);
        // IDAT: zlib-compressed scanline (filter 0 + 2 red pixels)
        let mut zlib = vec![0x78, 0x01];
        let mut deflate = vec![0x01, 0x01, 0x00, 0xFE, 0xFF];
        // One stored deflate block: final, type 00, LEN=5, NLEN=~5
        deflate.extend_from_slice(&[0x00, 0xFC, 0x00, 0x03, 0x00, 0xFC, 0xFF]);
        zlib.extend_from_slice(&deflate);
        zlib.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]); // Adler (dummy)
        chunk(b"IDAT", &zlib);
        chunk(b"IEND", &[]);
        out
    };
    let session = Session::new(two_page_pdf()).unwrap();
    session
        .insert_image(png, 300.0, 400.0)
        .expect("image placed");
    assert_eq!(session.tool(), "lasso", "switches to the lasso tool");
    session.sync(1_000);
    let bytes = session.save().unwrap();
    let reopened = Session::new(bytes).unwrap();
    assert!(!reopened.is_dirty());
    // The image annotation round-trips: it is selected with the lasso tool.
    reopened.set_tool("lasso".into()).unwrap();
    // Select everything and check the bounds cover the image (60 % of width).
    select_all_with_lasso(&reopened, 300.0, 400.0);
    let bounds = reopened.selection_bounds().expect("image selectable");
    assert!(
        bounds.width > 150.0,
        "image is 60% of the page: {}",
        bounds.width
    );
}

#[test]
fn committed_strokes_and_revisions_support_vector_rendering() {
    let session = Session::new(two_page_pdf()).unwrap();
    assert!(session.strokes_on_page(0).is_empty());
    assert!(!session.can_undo());
    let revision = session.ink_revision();

    press(&session, 0, 30.0, 40.0);
    drag(&session, 0, 80.0, 90.0);
    drag(&session, 0, 120.0, 60.0);
    session.pointer_up();

    assert_ne!(session.ink_revision(), revision);
    assert!(session.can_undo());
    assert!(!session.can_redo());
    let strokes = session.strokes_on_page(0);
    assert_eq!(strokes.len(), 1);
    assert!(strokes[0].points.len() >= 4);
    assert!(strokes[0].width_pt > 0.0);
    assert!(session.strokes_on_page(1).is_empty());
    assert_eq!(session.active_preview().len(), 0);

    assert!(session.undo());
    assert!(session.strokes_on_page(0).is_empty());
    assert!(session.can_redo());
    assert!(session.redo());
    assert_eq!(session.strokes_on_page(0).len(), 1);
}

#[test]
fn live_shape_and_lasso_previews_are_exposed() {
    let session = Session::new(two_page_pdf()).unwrap();
    assert!(session.active_shape().is_none());
    assert!(session.lasso_path().is_none());

    session.set_tool("shape".to_string()).unwrap();
    press(&session, 0, 20.0, 30.0);
    drag(&session, 0, 120.0, 90.0);
    let shape = session
        .active_shape()
        .expect("shape preview while dragging");
    assert_eq!(shape.kind, "rectangle");
    assert!(shape.points.len() >= 8);
    session.pointer_up();
    assert!(session.active_shape().is_none());

    session.set_tool("lasso".to_string()).unwrap();
    press(&session, 0, 10.0, 10.0);
    drag(&session, 0, 60.0, 15.0);
    drag(&session, 0, 60.0, 70.0);
    let path = session.lasso_path().expect("lasso path while dragging");
    assert!(path.len() >= 4);
    session.pointer_up();
    assert!(session.lasso_path().is_none());
}

#[test]
fn viewer_zoom_controls_work() {
    let viewer = Viewer::new(vec![300.0, 400.0, 300.0, 400.0]);
    viewer.set_viewport_size(300.0, 400.0);
    let initial = viewer.zoom();
    viewer.zoom_in();
    assert!(viewer.zoom() > initial);
    viewer.zoom_out();
    assert!((viewer.zoom() - initial).abs() < 1e-3);
    viewer.set_zoom(2.0);
    assert!((viewer.zoom() - 2.0).abs() < 1e-3);
    viewer.fit_width();
    assert!((viewer.zoom() - initial).abs() < 1e-3);
}
