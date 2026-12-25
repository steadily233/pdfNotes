//! Page management: deleting and reordering pages of an existing PDF.
//!
//! Deleting and reordering pages is an edit of the original — the document is
//! rebuilt without the removed pages / in the new order (the original page
//! objects and their content streams are reused, not copied).

use pdfnotes_core::PageSize;
use pdfnotes_ink::{InkCanvas, InkPoint, Tool};
use pdfnotes_pdf::AnnotatedPdf;
use pdfnotes_testkit::{PageSpec, PdfBuilder};

fn page_with_marker(label: &str) -> PageSpec {
    // A one-line text content stream; each page shows its own label.
    PageSpec::with_content(
        300.0,
        400.0,
        format!("BT /F1 12 Tf 20 370 Td ({label}) Tj ET"),
    )
}

fn builder() -> PdfBuilder {
    PdfBuilder::new()
        .page(page_with_marker("one"))
        .page(page_with_marker("two"))
        .page(page_with_marker("three"))
        .page(page_with_marker("four"))
}

fn pdf() -> Vec<u8> {
    builder().build()
}

fn labels(pdf: &[u8]) -> Vec<String> {
    // Count pages through the public API and read each page's text content by
    // rendering it small and checking the page's /Contents stream for the
    // marker (a cheap, deterministic check without a full text extractor).
    let mut doc = AnnotatedPdf::open(pdf.to_vec()).unwrap();
    let count = doc.page_count();
    let mut result = Vec::with_capacity(count);
    for page in 0..count {
        result.push(page_marker(&mut doc, page));
    }
    result
}

/// Extracts the parenthesised marker of a page via `page_size`/`save` is not
/// possible, so this helper uses a re-parse: the marker strings are unique in
/// the PDF, so the page's content stream can be found through `extract_pages`
/// of that single page.
fn page_marker(doc: &mut AnnotatedPdf, page: usize) -> String {
    let single = doc.extract_pages(&[page]).unwrap();
    for label in ["one", "two", "three", "four"] {
        if single.windows(label.len() + 2).any(|window| {
            window[0] == b'('
                && window[1..1 + label.len()] == *label.as_bytes()
                && window[1 + label.len()] == b')'
        }) {
            return label.to_string();
        }
    }
    "?".to_string()
}

#[test]
fn deleting_a_page_removes_it_and_keeps_the_order() {
    let mut doc = AnnotatedPdf::open(pdf()).unwrap();
    doc.delete_page(1).unwrap();

    assert_eq!(doc.page_count(), 3);
    assert_eq!(labels(&doc.save().unwrap()), ["one", "three", "four"]);
}

#[test]
fn deleting_the_first_and_last_page_works() {
    let mut doc = AnnotatedPdf::open(pdf()).unwrap();
    doc.delete_page(0).unwrap();
    assert_eq!(labels(&doc.save().unwrap()), ["two", "three", "four"]);
    doc.delete_page(2).unwrap();
    assert_eq!(labels(&doc.save().unwrap()), ["two", "three"]);
}

#[test]
fn deleting_an_out_of_range_page_is_an_error() {
    let mut doc = AnnotatedPdf::open(pdf()).unwrap();
    let err = doc.delete_page(4).unwrap_err();
    assert!(matches!(err, pdfnotes_core::Error::PageOutOfRange { .. }));
    assert_eq!(doc.page_count(), 4);
}

#[test]
fn deleting_the_only_page_is_rejected() {
    let one = PdfBuilder::new().page(page_with_marker("one")).build();
    let mut doc = AnnotatedPdf::open(one).unwrap();
    let err = doc.delete_page(0).unwrap_err();
    assert!(matches!(err, pdfnotes_core::Error::InvalidSpec(_)));
    assert_eq!(doc.page_count(), 1);
}

#[test]
fn reordering_moves_a_page_to_the_new_index() {
    let mut doc = AnnotatedPdf::open(pdf()).unwrap();
    doc.move_page(0, 2).unwrap();
    assert_eq!(doc.page_count(), 4);
    assert_eq!(
        labels(&doc.save().unwrap()),
        ["two", "three", "one", "four"]
    );
}

#[test]
fn moving_backwards_works_too() {
    let mut doc = AnnotatedPdf::open(pdf()).unwrap();
    doc.move_page(3, 0).unwrap();
    assert_eq!(
        labels(&doc.save().unwrap()),
        ["four", "one", "two", "three"]
    );
}

#[test]
fn moving_to_the_same_index_is_a_no_op() {
    let mut doc = AnnotatedPdf::open(pdf()).unwrap();
    let before = doc.save().unwrap();
    doc.move_page(1, 1).unwrap();
    assert_eq!(labels(&before), labels(&doc.save().unwrap()));
}

#[test]
fn moving_an_out_of_range_page_is_an_error() {
    let mut doc = AnnotatedPdf::open(pdf()).unwrap();
    let err = doc.move_page(4, 0).unwrap_err();
    assert!(matches!(err, pdfnotes_core::Error::PageOutOfRange { .. }));
    let err = doc.move_page(0, 4).unwrap_err();
    assert!(matches!(err, pdfnotes_core::Error::PageOutOfRange { .. }));
}

#[test]
fn page_operations_keep_page_sizes() {
    let mixed = PdfBuilder::new()
        .page(PageSpec::blank(300.0, 400.0))
        .page(PageSpec::blank(400.0, 300.0))
        .page(PageSpec::blank(200.0, 600.0))
        .build();
    let mut doc = AnnotatedPdf::open(mixed).unwrap();
    doc.move_page(2, 0).unwrap();
    doc.delete_page(1).unwrap();
    let out = doc.save().unwrap();
    let reopened = AnnotatedPdf::open(out).unwrap();
    assert_eq!(reopened.page_count(), 2);
    assert_eq!(
        reopened.page_size(0),
        Some(PageSize::new(200.0, 600.0).unwrap())
    );
    assert_eq!(
        reopened.page_size(1),
        Some(PageSize::new(400.0, 300.0).unwrap())
    );
}

#[test]
fn ink_annotations_follow_their_pages() {
    let mut doc = AnnotatedPdf::open(pdf()).unwrap();
    // Draw on page 1 ("two") and page 2 ("three").
    let page = PageSize::new(300.0, 400.0).unwrap();
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Pen);
    canvas.set_stabilizer_strength(0.0);
    canvas.set_page(1);
    canvas.pointer_down(InkPoint::new(10.0, 10.0), page);
    canvas.pointer_move(InkPoint::new(100.0, 50.0), page);
    canvas.pointer_up();
    canvas.set_page(2);
    canvas.pointer_down(InkPoint::new(20.0, 20.0), page);
    canvas.pointer_move(InkPoint::new(80.0, 60.0), page);
    canvas.pointer_up();
    doc.write_annotations(canvas.strokes()).unwrap();

    // Move page 2 ("three", with its stroke) to the front; the page order is
    // now three, one, two, four.
    doc.move_page(2, 0).unwrap();
    let reordered = AnnotatedPdf::open(doc.save().unwrap()).unwrap();
    let annotations = reordered.read_annotations().unwrap();
    assert_eq!(annotations.len(), 2);
    assert!(
        annotations
            .iter()
            .any(|ink| ink.page == 0 && (ink.stroke.points[0].x - 20.0).abs() < 0.01)
    );
    assert!(
        annotations
            .iter()
            .any(|ink| ink.page == 2 && (ink.stroke.points[0].x - 10.0).abs() < 0.01)
    );

    // Delete the page that carries the first stroke ("two", now index 2).
    let mut doc = reordered;
    doc.delete_page(2).unwrap();
    let reopened = AnnotatedPdf::open(doc.save().unwrap()).unwrap();
    let annotations = reopened.read_annotations().unwrap();
    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].page, 0);
    assert!((annotations[0].stroke.points[0].x - 20.0).abs() < 0.01);
}

#[test]
fn moving_a_page_with_its_annotations_to_the_end() {
    let mut doc = AnnotatedPdf::open(pdf()).unwrap();
    let page = PageSize::new(300.0, 400.0).unwrap();
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Pen);
    canvas.set_stabilizer_strength(0.0);
    canvas.set_page(1);
    canvas.pointer_down(InkPoint::new(10.0, 10.0), page);
    canvas.pointer_move(InkPoint::new(100.0, 50.0), page);
    canvas.pointer_up();
    doc.write_annotations(canvas.strokes()).unwrap();
    doc.move_page(1, 3).unwrap();

    // The moved page's annotation follows it to index 3.
    let reopened = AnnotatedPdf::open(doc.save().unwrap()).unwrap();
    let annotations = reopened.read_annotations().unwrap();
    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].page, 3);
    assert!((annotations[0].stroke.points[0].x - 10.0).abs() < 0.01);
}

#[test]
fn a_compacted_page_reorder_keeps_the_new_order() {
    let mut doc = AnnotatedPdf::open(pdf()).unwrap();
    doc.move_page(0, 3).unwrap();

    // Compact save: one clean revision with the page tree in its new order.
    let raw = doc.save_compact().unwrap();
    assert_eq!(labels(&raw), ["two", "three", "four", "one"]);
    let reopened = AnnotatedPdf::open(raw).unwrap();
    assert_eq!(reopened.page_count(), 4);
}

#[test]
fn deletion_is_incremental_friendly() {
    // The result must be a readable PDF in one file (no sidecar): after
    // delete the saved bytes parse and report the reduced page count.
    let mut doc = AnnotatedPdf::open(pdf()).unwrap();
    doc.delete_page(2).unwrap();
    let out = doc.save().unwrap();
    let reopened = AnnotatedPdf::open(out).unwrap();
    assert_eq!(reopened.page_count(), 3);
}
