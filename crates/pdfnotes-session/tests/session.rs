//! Behavioural tests for the document session: open a PDF, draw ink on it,
//! save the ink back into the same file (no sidecar), reopen and verify.

use pdfnotes_core::{PageSize, RenderSpec};
use pdfnotes_ink::{InkPoint, Stroke, StrokeStyle, Tool};
use pdfnotes_session::{AUTOSAVE_DEBOUNCE_MS, Session};
use pdfnotes_testkit::{PageSpec, PdfBuilder};

fn blank_doc() -> Vec<u8> {
    PdfBuilder::new()
        .page(PageSpec::blank(595.0, 842.0))
        .page(PageSpec::blank(595.0, 842.0))
        .build()
}

fn page_size() -> PageSize {
    PageSize::new(595.0, 842.0).unwrap()
}

fn draw(canvas: &mut pdfnotes_ink::InkCanvas) {
    canvas.set_tool(Tool::Pen);
    canvas.pointer_down(InkPoint::new(100.0, 100.0), page_size());
    canvas.pointer_move(InkPoint::new(150.0, 130.0), page_size());
    canvas.pointer_move(InkPoint::new(200.0, 110.0), page_size());
    canvas.pointer_up();
}

#[test]
fn opening_a_plain_pdf_yields_a_clean_empty_session() {
    let session = Session::open(blank_doc()).unwrap();
    assert_eq!(session.page_count(), 2);
    assert_eq!(session.pdf().page_count(), 2);
    assert!(session.ink().strokes().is_empty());
    assert!(!session.is_dirty());
}

#[test]
fn opening_invalid_bytes_fails() {
    assert!(Session::open(b"not a pdf at all".to_vec()).is_err());
}

#[test]
fn drawing_marks_the_session_dirty() {
    let mut session = Session::open(blank_doc()).unwrap();
    draw(session.ink_mut());
    session.sync(1_000);
    assert!(session.is_dirty());
}

#[test]
fn saving_writes_the_ink_into_the_pdf_and_clears_the_dirty_flag() {
    let mut session = Session::open(blank_doc()).unwrap();
    draw(session.ink_mut());
    session.sync(1_000);
    let bytes = session.save().unwrap();
    assert!(!session.is_dirty());
    assert!(!session.ink().strokes().is_empty());

    let reopened = Session::open(bytes).unwrap();
    assert_eq!(
        reopened.ink().strokes().len(),
        session.ink().strokes().len()
    );
    assert_eq!(
        reopened.ink().strokes()[0].points,
        session.ink().strokes()[0].points
    );
    assert!(!reopened.is_dirty());
}

#[test]
fn saving_an_unchanged_session_is_a_no_op() {
    let mut session = Session::open(blank_doc()).unwrap();
    let before = session.current_bytes().to_vec();
    assert!(session.save().unwrap().is_empty());
    assert_eq!(session.current_bytes(), before.as_slice());
}

#[test]
fn save_updates_the_session_bytes_for_further_saves() {
    let mut session = Session::open(blank_doc()).unwrap();
    draw(session.ink_mut());
    session.sync(1_000);
    let first = session.save().unwrap();
    assert_eq!(session.current_bytes(), first.as_slice());

    // Draw a second stroke and save again: the second save must contain both.
    {
        let canvas = session.ink_mut();
        canvas.set_page(1);
        canvas.pointer_down(InkPoint::new(50.0, 50.0), page_size());
        canvas.pointer_move(InkPoint::new(90.0, 70.0), page_size());
        canvas.pointer_up();
    }
    session.sync(1_000);
    let second_bytes = session.save().unwrap();
    let reopened = Session::open(second_bytes).unwrap();
    assert_eq!(reopened.ink().strokes().len(), 2);
    assert_eq!(reopened.ink().strokes()[0].page, 0);
    assert_eq!(reopened.ink().strokes()[1].page, 1);
}

#[test]
fn an_erased_stroke_is_removed_from_the_saved_pdf() {
    let mut session = Session::open(blank_doc()).unwrap();
    draw(session.ink_mut());
    // Second stroke further down the page so erasing the first leaves it alone.
    {
        let canvas = session.ink_mut();
        canvas.pointer_down(InkPoint::new(100.0, 300.0), page_size());
        canvas.pointer_move(InkPoint::new(150.0, 330.0), page_size());
        canvas.pointer_up();
    }
    session.sync(1_000);
    let first = session.save().unwrap();
    let mut session = Session::open(first).unwrap();
    assert_eq!(session.ink().strokes().len(), 2);

    {
        let canvas = session.ink_mut();
        canvas.set_eraser_mode(pdfnotes_ink::EraserMode::Object);
        canvas.set_tool(Tool::Eraser);
        canvas.pointer_down(InkPoint::new(100.0, 100.0), page_size());
        canvas.pointer_up();
    }
    session.sync(1_000);
    assert!(session.is_dirty());
    let bytes = session.save().unwrap();
    let reopened = Session::open(bytes).unwrap();
    assert_eq!(reopened.ink().strokes().len(), 1);
}

#[test]
fn an_empty_ink_list_clears_all_annotations_from_the_pdf() {
    let mut session = Session::open(blank_doc()).unwrap();
    draw(session.ink_mut());
    session.sync(1_000);
    let first = session.save().unwrap();
    let mut session = Session::open(first).unwrap();
    assert_eq!(session.ink().strokes().len(), 1);

    {
        let canvas = session.ink_mut();
        canvas.set_tool(Tool::Lasso);
        canvas.pointer_down(InkPoint::new(0.0, 0.0), page_size());
        canvas.pointer_move(InkPoint::new(300.0, 0.0), page_size());
        canvas.pointer_move(InkPoint::new(300.0, 300.0), page_size());
        canvas.pointer_move(InkPoint::new(0.0, 300.0), page_size());
        canvas.pointer_up();
        canvas.delete_selection();
    }
    session.sync(1_000);
    let bytes = session.save().unwrap();
    let reopened = Session::open(bytes).unwrap();
    assert!(reopened.ink().strokes().is_empty());
}

#[test]
fn a_stroke_loaded_from_the_pdf_is_renderable_by_the_session_document() {
    let mut session = Session::open(blank_doc()).unwrap();
    draw(session.ink_mut());
    session.sync(1_000);
    let bytes = session.save().unwrap();

    let reopened = Session::open(bytes).unwrap();
    let rendered = reopened
        .pdf()
        .render_page(0, RenderSpec::new(72.0).unwrap())
        .unwrap();
    assert!(rendered.width() > 0 && rendered.height() > 0);
}

#[test]
fn replacing_strokes_with_the_same_content_does_not_dirty_the_session() {
    let mut session = Session::open(blank_doc()).unwrap();
    draw(session.ink_mut());
    session.sync(1_000);
    let bytes = session.save().unwrap();

    let mut reopened = Session::open(bytes).unwrap();
    // Loading the same annotations again is not an edit.
    let strokes: Vec<Stroke> = reopened.ink().strokes().to_vec();
    reopened.ink_mut().replace_strokes(strokes);
    reopened.sync(1_000);
    assert!(!reopened.is_dirty());
}

#[test]
fn autosave_writes_only_when_the_debounce_elapsed_after_the_last_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.pdf");
    std::fs::write(&path, blank_doc()).unwrap();

    let mut session = Session::open_file(&path).unwrap();
    draw(session.ink_mut());
    session.sync(1_000);
    // Edit happened at t = 1000 ms: autosave only falls due after the 15 s
    // interval, not on the previous short debounce.
    assert!(!session.autosave_due(1_200));
    assert!(!session.autosave_due(1_400));
    assert!(!session.autosave_due(15_000));
    assert!(session.autosave_due(16_000));

    let did_save = session.autosave_at(&path, 16_000).unwrap();
    assert!(did_save);
    assert!(!session.is_dirty());
    assert!(!session.autosave_due(40_000));

    // The file on disk now carries the ink.
    let on_disk = std::fs::read(&path).unwrap();
    let reopened = Session::open(on_disk).unwrap();
    assert_eq!(reopened.ink().strokes().len(), 1);
    // No sidecar files appeared next to the PDF.
    let entries: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(entries.len(), 1, "a sidecar file was created");
}

#[test]
fn autosave_at_does_nothing_when_clean() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.pdf");
    std::fs::write(&path, blank_doc()).unwrap();

    let mut session = Session::open_file(&path).unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(!session.autosave_at(&path, 10_000).unwrap());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn saving_to_a_path_writes_atomically_and_keeps_the_file_readable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.pdf");
    std::fs::write(&path, blank_doc()).unwrap();

    let mut session = Session::open_file(&path).unwrap();
    draw(session.ink_mut());
    session.sync(1_000);
    session.save_to_file(&path).unwrap();

    let reopened = Session::open_file(&path).unwrap();
    assert_eq!(reopened.ink().strokes().len(), 1);
    let entries: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(entries.len(), 1);
}

#[test]
fn a_stroke_keeps_its_style_through_the_session() {
    let mut session = Session::open(blank_doc()).unwrap();
    {
        let canvas = session.ink_mut();
        canvas.set_tool(Tool::Highlighter);
        canvas.pointer_down(InkPoint::new(20.0, 40.0), page_size());
        canvas.pointer_move(InkPoint::new(120.0, 40.0), page_size());
        canvas.pointer_up();
    }
    session.sync(1_000);
    let bytes = session.save().unwrap();
    let reopened = Session::open(bytes).unwrap();
    assert_eq!(reopened.ink().strokes()[0].style, StrokeStyle::HIGHLIGHTER);
}

// --- page insertion ---------------------------------------------------------

fn two_page_pdf() -> Vec<u8> {
    pdfnotes_testkit::PdfBuilder::new()
        .page(pdfnotes_testkit::PageSpec::blank(200.0, 300.0))
        .page(pdfnotes_testkit::PageSpec::blank(400.0, 500.0))
        .build()
}

fn draw_dot_on(session: &mut Session, page: usize) {
    let size = session.pdf().page_size(page).unwrap();
    let ink = session.ink_mut();
    ink.set_page(page);
    ink.pointer_down(pdfnotes_ink::InkPoint::new(20.0, 20.0), size);
    ink.pointer_move(pdfnotes_ink::InkPoint::new(60.0, 40.0), size);
    ink.pointer_up();
}

#[test]
fn insert_blank_page_updates_pages_ink_and_persists() {
    let mut session = Session::open(two_page_pdf()).unwrap();
    draw_dot_on(&mut session, 0);
    draw_dot_on(&mut session, 1);
    session.sync(1_000);
    assert!(session.is_dirty());

    let index = session
        .insert_page_after(0, pdfnotes_pdf::PageTemplate::Blank, 1_000)
        .unwrap();

    assert_eq!(index, 1);
    assert_eq!(session.page_count(), 3);
    let pages: Vec<usize> = session.ink().strokes().iter().map(|s| s.page).collect();
    assert_eq!(pages, vec![0, 2]);
    assert_eq!(
        session.pdf().page_size(1).unwrap(),
        pdfnotes_core::PageSize::new(200.0, 300.0).unwrap()
    );
    assert!(session.is_dirty(), "the new page must be written to disk");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("doc.pdf");
    std::fs::write(&path, session.current_bytes()).unwrap();
    assert!(session.save_to_file(&path).unwrap());
    assert!(!session.is_dirty());

    let reopened = Session::open_file(&path).unwrap();
    assert_eq!(reopened.page_count(), 3);
    let pages: Vec<usize> = reopened.ink().strokes().iter().map(|s| s.page).collect();
    assert_eq!(pages, vec![0, 2]);
}

#[test]
fn insert_grid_page_survives_reopen_and_renders_lines() {
    let mut session = Session::open(two_page_pdf()).unwrap();

    let index = session
        .insert_page_after(1, pdfnotes_pdf::PageTemplate::Grid, 1_000)
        .unwrap();
    assert_eq!(index, 2);
    let rendered = session
        .pdf()
        .render_page(2, pdfnotes_core::RenderSpec::new(72.0).unwrap())
        .unwrap();
    let non_white = rendered
        .rgba()
        .chunks_exact(4)
        .filter(|px| px[0] < 250 || px[1] < 250 || px[2] < 250)
        .count();
    assert!(non_white > 1_000, "grid lines expected, got {non_white}");

    let bytes = session.save().unwrap();
    let reopened = Session::open(bytes).unwrap();
    assert_eq!(reopened.page_count(), 3);
    assert_eq!(
        reopened.pdf().page_size(2).unwrap(),
        pdfnotes_core::PageSize::new(400.0, 500.0).unwrap()
    );
    let rendered = reopened
        .pdf()
        .render_page(2, pdfnotes_core::RenderSpec::new(72.0).unwrap())
        .unwrap();
    let non_white = rendered
        .rgba()
        .chunks_exact(4)
        .filter(|px| px[0] < 250 || px[1] < 250 || px[2] < 250)
        .count();
    assert!(non_white > 1_000, "grid must be persisted in the PDF");
}

#[test]
fn insert_page_rejects_out_of_range_indices() {
    let mut session = Session::open(two_page_pdf()).unwrap();

    let err = session
        .insert_page_after(5, pdfnotes_pdf::PageTemplate::Blank, 1_000)
        .unwrap_err();

    assert!(
        matches!(
            err,
            pdfnotes_core::Error::PageOutOfRange {
                requested: 5,
                count: 2
            }
        ),
        "{err}"
    );
    assert_eq!(session.page_count(), 2);
}

// --- persistence regressions ------------------------------------------------

/// Dark pixels of a page rendered for the editor (content only, no baked-in
/// annotation appearances).
fn dark_pixels(pdf: &pdfnotes_render::PdfDocument, page: usize) -> usize {
    let rendered = pdf
        .render_page_content(page, pdfnotes_core::RenderSpec::new(72.0).unwrap())
        .unwrap();
    rendered
        .rgba()
        .chunks_exact(4)
        .filter(|px| px[0] < 200)
        .count()
}

/// Dark pixels of a full render including annotation appearances.
fn dark_pixels_with_annotations(pdf: &pdfnotes_render::PdfDocument, page: usize) -> usize {
    let rendered = pdf
        .render_page(page, pdfnotes_core::RenderSpec::new(72.0).unwrap())
        .unwrap();
    rendered
        .rgba()
        .chunks_exact(4)
        .filter(|px| px[0] < 200)
        .count()
}

#[test]
fn saved_strokes_can_be_erased_after_reopening_and_the_erase_persists() {
    let bytes = two_page_pdf();
    let mut session = Session::open(bytes).unwrap();
    let size = session.pdf().page_size(0).unwrap();
    {
        let ink = session.ink_mut();
        ink.pointer_down(pdfnotes_ink::InkPoint::new(20.0, 20.0), size);
        ink.pointer_move(pdfnotes_ink::InkPoint::new(150.0, 20.0), size);
        ink.pointer_up();
    }
    session.sync(1);
    let saved = session.save().unwrap();
    let saved_pdf = pdfnotes_render::PdfDocument::open(saved.clone()).unwrap();
    assert!(
        dark_pixels_with_annotations(&saved_pdf, 0) > 0,
        "the ink annotation must be visible in the PDF"
    );

    // Reopen the saved file (a new session, like restarting the app): the
    // editable page background must not contain the ink, only the canvas does.
    let mut reopened = Session::open(saved).unwrap();
    assert_eq!(reopened.ink().strokes().len(), 1);
    assert_eq!(
        dark_pixels(reopened.pdf(), 0),
        0,
        "editor page raster must not bake saved strokes in"
    );

    // Erase the loaded stroke, save, and check the PDF is clean again.
    {
        let ink = reopened.ink_mut();
        ink.set_eraser_mode(pdfnotes_ink::EraserMode::Object);
        ink.set_tool(pdfnotes_ink::Tool::Eraser);
        ink.pointer_down(pdfnotes_ink::InkPoint::new(85.0, 20.0), size);
        ink.pointer_up();
    }
    assert!(reopened.ink().strokes().is_empty());
    reopened.sync(2);
    let cleaned = reopened.save().unwrap();

    let annotations = pdfnotes_pdf::AnnotatedPdf::open(cleaned.clone())
        .unwrap()
        .read_annotations()
        .unwrap();
    assert!(
        annotations.is_empty(),
        "annotation must be removed from the PDF"
    );
    let cleaned_pdf = pdfnotes_render::PdfDocument::open(cleaned).unwrap();
    assert_eq!(
        dark_pixels_with_annotations(&cleaned_pdf, 0),
        0,
        "erased stroke must not stay visible in the PDF"
    );
    assert_eq!(dark_pixels(&cleaned_pdf, 0), 0);
}

// --- new notebook -----------------------------------------------------------

#[test]
fn create_notebook_at_writes_a_pdf_and_opens_a_clean_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Notebook.pdf");

    let mut session =
        Session::create_notebook_at(&path, 2, pdfnotes_session::PageTemplate::Grid).unwrap();

    assert!(path.is_file());
    assert_eq!(session.page_count(), 2);
    assert!(!session.is_dirty());
    assert!(session.ink().strokes().is_empty());
    let page = session
        .pdf()
        .render_page(0, pdfnotes_core::RenderSpec::new(72.0).unwrap())
        .unwrap();
    let non_white = page
        .rgba()
        .chunks_exact(4)
        .filter(|px| px[0] < 250 || px[1] < 250 || px[2] < 250)
        .count();
    assert!(non_white > 5_000, "grid notebook page should show a grid");

    // The notebook behaves like any other document: add a page and save.
    session
        .insert_page_after(1, pdfnotes_session::PageTemplate::Blank, 1_000)
        .unwrap();
    assert!(session.save_to_file(&path).unwrap());
    let reopened = Session::open_file(&path).unwrap();
    assert_eq!(reopened.page_count(), 3);
    assert_eq!(
        reopened.pdf().page_size(2).unwrap(),
        pdfnotes_core::PageSize::new(pdfnotes_pdf::A4_WIDTH_PT, pdfnotes_pdf::A4_HEIGHT_PT)
            .unwrap()
    );
}

#[test]
fn create_notebook_rejects_zero_pages() {
    let err = Session::create_notebook(0, pdfnotes_session::PageTemplate::Blank).unwrap_err();

    assert!(matches!(err, pdfnotes_core::Error::InvalidSpec(_)), "{err}");
}

#[cfg(unix)]
#[test]
fn save_to_file_falls_back_to_writing_in_place_when_the_directory_is_read_only() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("doc.pdf");
    std::fs::write(&path, two_page_pdf()).unwrap();
    let mut session = Session::open(two_page_pdf()).unwrap();
    draw_dot_on(&mut session, 0);
    session.sync(1);

    // A read-only directory rejects the sibling temp file (EACCES); the
    // existing target file itself is still writable.
    let mut perms = std::fs::metadata(dir.path()).unwrap().permissions();
    perms.set_mode(0o555);
    std::fs::set_permissions(dir.path(), perms).unwrap();

    let result = session.save_to_file(&path);

    let mut restore = std::fs::metadata(dir.path()).unwrap().permissions();
    restore.set_mode(0o755);
    std::fs::set_permissions(dir.path(), restore).unwrap();

    assert!(
        result.unwrap(),
        "the in-place fallback must save the document"
    );
    assert!(!dir.path().join(".doc.pdf.pdfnotes-tmp").exists());
    let reopened = Session::open_file(&path).unwrap();
    assert_eq!(reopened.ink().strokes().len(), 1);
}

#[cfg(unix)]
#[test]
fn incremental_saves_append_to_the_existing_file_in_place() {
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.pdf");
    let mut session = Session::open(two_page_pdf()).unwrap();
    draw_dot_on(&mut session, 0);
    session.sync(1);

    // First save of a new file: full write (atomic replace).
    assert!(session.save_to_file(&path).unwrap());
    let inode_after_first = std::fs::metadata(&path).unwrap().ino();

    // Second save: incremental update -> appended in place, same inode.
    draw_dot_on(&mut session, 1);
    session.sync(2);
    assert!(session.save_to_file(&path).unwrap());
    let metadata = std::fs::metadata(&path).unwrap();
    assert_eq!(metadata.ino(), inode_after_first, "no full rewrite");
    assert_eq!(metadata.len() as usize, session.current_bytes().len());
    assert_eq!(std::fs::read(&path).unwrap(), session.current_bytes());

    let reopened = Session::open_file(&path).unwrap();
    assert_eq!(reopened.ink().strokes().len(), 2);
}

#[test]
fn autosave_interval_is_fifteen_seconds() {
    assert_eq!(AUTOSAVE_DEBOUNCE_MS, 15_000);
}

// --- export -----------------------------------------------------------------

#[test]
fn export_pages_as_pdf_contains_selected_pages_and_ink() {
    let mut session = Session::open(two_page_pdf()).unwrap();
    draw_dot_on(&mut session, 0);
    draw_dot_on(&mut session, 1);

    let bytes = session.export_pages(&[1]).unwrap();

    let exported = pdfnotes_pdf::AnnotatedPdf::open(bytes).unwrap();
    assert_eq!(exported.page_count(), 1);
    assert_eq!(
        exported.page_size(0).unwrap(),
        pdfnotes_core::PageSize::new(400.0, 500.0).unwrap()
    );
    let annotations = exported.read_annotations().unwrap();
    assert_eq!(annotations.len(), 1, "the ink of page 2 is exported");
    assert_eq!(annotations[0].page, 0);
}

#[test]
fn export_pages_as_png_writes_files_for_the_selected_pages() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("png");
    let session = Session::open(two_page_pdf()).unwrap();

    let paths = session
        .export_pages_as_png(&[0, 1], pdfnotes_core::RenderSpec::new(72.0).unwrap(), &out)
        .unwrap();

    assert_eq!(paths.len(), 2);
    for path in &paths {
        assert!(path.is_file(), "{path:?} missing");
    }
    assert!(paths[0].to_string_lossy().ends_with("-page1.png"));
    assert!(paths[1].to_string_lossy().ends_with("-page2.png"));
}

#[test]
fn export_rejects_empty_and_out_of_range_pages() {
    let mut session = Session::open(two_page_pdf()).unwrap();
    assert!(matches!(
        session.export_pages(&[]),
        Err(pdfnotes_core::Error::InvalidSpec(_))
    ));
    assert!(matches!(
        session.export_pages(&[5]),
        Err(pdfnotes_core::Error::PageOutOfRange {
            requested: 5,
            count: 2
        })
    ));
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        session.export_pages_as_png(
            &[],
            pdfnotes_core::RenderSpec::new(72.0).unwrap(),
            dir.path()
        ),
        Err(pdfnotes_core::Error::InvalidSpec(_))
    ));
}

// --- images -----------------------------------------------------------------

fn tiny_png() -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 4, 4);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[200u8, 30, 30, 255].repeat(16))
            .unwrap();
        writer.finish().unwrap();
    }
    bytes
}

#[test]
fn images_are_saved_into_the_pdf_and_loaded_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.pdf");
    std::fs::write(&path, two_page_pdf()).unwrap();
    let mut session = Session::open_file(&path).unwrap();
    let page = session.pdf().page_size(0).unwrap();
    let (origin, width_pt, height_pt) = pdfnotes_ink::image::centered_placement(page, 4, 4, 0.5);
    let image = pdfnotes_ink::ImageElement {
        id: pdfnotes_ink::StrokeId::new(0),
        page: 0,
        origin,
        width_pt,
        height_pt,
        pixel_width: 4,
        pixel_height: 4,
        data: tiny_png(),
        format: pdfnotes_ink::ImageFormat::Png,
    };
    session.ink_mut().add_image(image.clone(), page);
    session.sync(1_000);
    assert!(session.save_to_file(&path).unwrap());

    // Reopen: the image is back in the canvas and in the PDF.
    let reopened = Session::open_file(&path).unwrap();
    assert_eq!(reopened.ink().images().len(), 1);
    let loaded = &reopened.ink().images()[0];
    assert_eq!(loaded.page, 0);
    assert_eq!(loaded.data, image.data, "image bytes round-trip");
    assert_eq!(loaded.origin, image.origin);

    // And it renders into the exported PNG (the page raster includes it).
    let out = dir.path().join("png");
    let paths = reopened
        .export_pages_as_png(&[0], pdfnotes_core::RenderSpec::new(72.0).unwrap(), &out)
        .unwrap();
    let bytes = std::fs::read(&paths[0]).unwrap();
    let decoded = pdfnotes_preview::png_encode::decode_png(&bytes).unwrap();
    let red_pixels = decoded
        .rgba()
        .chunks_exact(4)
        .filter(|px| px[0] > 150 && px[1] < 80)
        .count();
    assert!(
        red_pixels > 100,
        "the red image is visible in the PNG export: {red_pixels}"
    );
}

#[test]
fn a_two_thousand_page_document_opens_draws_and_saves_quickly() {
    // Synthetic scale test: 2,000 blank pages. Open, draw on the last page and
    // save must all stay fast and linear (an accidental O(pages^2) would blow
    // the generous limits).
    let big = pdfnotes_pdf::new_notebook(2000, pdfnotes_pdf::PageTemplate::Blank).unwrap();
    let start = std::time::Instant::now();
    let mut session = Session::open(big).unwrap();
    assert_eq!(session.page_count(), 2000);
    // Generous limits: debug builds are ~20x slower than release, this only
    // catches accidental quadratic behaviour.
    let opened = start.elapsed();
    assert!(opened.as_secs() < 60, "open took {opened:?}");

    session.ink_mut().set_page(1999);
    draw(session.ink_mut());
    session.sync(1000);
    let path = std::env::temp_dir().join("pdfnotes-large-test.pdf");
    assert!(session.save_to_file(&path).unwrap());
    let total = start.elapsed();
    assert!(total.as_secs() < 90, "open+draw+save took {total:?}");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn open_shared_does_not_copy_the_document_bytes() {
    // One `Arc<Vec<u8>>` is shared between the session, the renderer and the
    // annotation writer: after opening, the buffer must still have exactly
    // one strong owner (the session's own reference).
    let bytes = std::sync::Arc::new(blank_doc());
    let session = Session::open_shared(std::sync::Arc::clone(&bytes)).unwrap();
    // Session, renderer, annotation writer — hayro holds a clone of the
    // renderer's Arc, so count a couple of extra owners (definitely not a
    // second copy of the bytes).
    let count = std::sync::Arc::strong_count(&bytes);
    assert!(
        (3..=6).contains(&count),
        "expected a few shared owners, got {count}"
    );
    // The session's bytes are the same allocation (no copy was made).
    assert!(std::ptr::eq(
        session.current_bytes().as_ptr(),
        bytes.as_ptr()
    ));
    drop(session);
    assert_eq!(std::sync::Arc::strong_count(&bytes), 1);
}

#[test]
fn a_leftover_temp_file_from_an_interrupted_save_is_removed_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("doc.pdf");
    std::fs::write(&path, blank_doc()).unwrap();
    // Simulate an interrupted atomic save: the temp sibling exists, truncated.
    let temp = dir.path().join(".doc.pdf.pdfnotes-tmp");
    std::fs::write(&temp, b"%PDF-1.7 truncated").unwrap();

    let session = Session::open_file(&path).unwrap();
    assert_eq!(session.page_count(), 2, "the real file stays the source");
    assert!(!temp.exists(), "the stale temp file is removed on open");
}

#[test]
fn saving_removes_a_leftover_temp_file_too() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("doc.pdf");
    std::fs::write(&path, blank_doc()).unwrap();
    let temp = dir.path().join(".doc.pdf.pdfnotes-tmp");
    std::fs::write(&temp, b"junk").unwrap();

    let mut session = Session::open_file(&path).unwrap();
    draw(session.ink_mut());
    session.sync(1_000);
    assert!(session.save_to_file(&path).unwrap());
    assert!(!temp.exists());
    // The file is still a valid document.
    let reopened = Session::open_file(&path).unwrap();
    assert_eq!(reopened.page_count(), 2);
}
