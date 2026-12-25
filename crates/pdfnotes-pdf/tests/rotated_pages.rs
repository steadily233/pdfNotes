//! Annotations on rotated pages (`/Rotate 90/180/270`).
//!
//! Pdfnotes ink coordinates are in the *displayed* page space (what the user
//! sees, top-left origin, y down). The PDF user space of a rotated page is
//! the unrotated `/MediaBox` (bottom-left origin, y up), so the writer and the
//! reader must map between the two. These tests pin the mapping for all four
//! rotations and check that an annotation lands where the ink is.

use pdfnotes_core::PageSize;
use pdfnotes_ink::{InkPoint, Stroke, StrokeId, StrokeStyle};
use pdfnotes_pdf::AnnotatedPdf;
use pdfnotes_testkit::{PageSpec, PdfBuilder, Rotation};

fn stroke(page: usize, points: &[(f32, f32)]) -> Stroke {
    Stroke {
        id: StrokeId::new(1),
        page,
        style: StrokeStyle::PEN,
        points: points.iter().map(|&(x, y)| InkPoint::new(x, y)).collect(),
        pressures: Vec::new(),
        sharp: false,
    }
}

fn rotated_pdf(rotation: Rotation) -> Vec<u8> {
    PdfBuilder::new()
        .page(PageSpec::blank(200.0, 400.0).rotate(rotation))
        .build()
}

/// The `/InkList` polyline of the single annotation, as written to the PDF
/// (PDF user space: bottom-left origin, y up, unrotated MediaBox).
fn ink_list_points(pdf: &[u8]) -> Vec<(f32, f32)> {
    let doc = lopdf::Document::load_mem(pdf).unwrap();
    let pages = doc.get_pages();
    let page_id = *pages.get(&1).unwrap();
    let page = doc.get_dictionary(page_id).unwrap();
    let annots = page.get(b"Annots").unwrap().as_array().unwrap();
    let annot = doc
        .get_dictionary(annots[0].as_reference().unwrap())
        .unwrap();
    let list = annot.get(b"InkList").unwrap().as_array().unwrap();
    // [[[x y] [x y] ...]]
    let polyline = list[0].as_array().unwrap();
    polyline
        .iter()
        .map(|point| {
            let xy = point.as_array().unwrap();
            (xy[0].as_float().unwrap(), xy[1].as_float().unwrap())
        })
        .collect()
}

/// `(x, y)` in displayed page space (top-left, y down) -> PDF user space.
fn mapped(x: f32, y: f32, width: f32, height: f32, rotation: Rotation) -> (f32, f32) {
    match rotation {
        Rotation::None => (x, height - y),
        Rotation::Clockwise90 => (y, x),
        Rotation::Clockwise180 => (width - x, y),
        Rotation::Clockwise270 => (width - y, height - x),
    }
}

#[test]
fn a_stroke_on_a_rotated_page_is_written_in_the_unrotated_user_space() {
    for rotation in [
        Rotation::None,
        Rotation::Clockwise90,
        Rotation::Clockwise180,
        Rotation::Clockwise270,
    ] {
        let mut doc = AnnotatedPdf::open(rotated_pdf(rotation)).unwrap();
        // The displayed page is 200 x 400 (portrait) upright; for 90/270 the
        // displayed page is 400 x 200 (landscape).
        let (dw, dh) = match rotation {
            Rotation::None | Rotation::Clockwise180 => (200.0, 400.0),
            Rotation::Clockwise90 | Rotation::Clockwise270 => (400.0, 200.0),
        };
        // A short horizontal stroke across the displayed page, well away
        // from the edges so every mapped point stays inside the page.
        let points = [(60.0, 80.0), (140.0, 80.0)];
        doc.write_annotations(&[stroke(0, &points)]).unwrap();
        let bytes = doc.save().unwrap();

        let written = ink_list_points(&bytes);
        assert_eq!(written.len(), 2, "{rotation:?}");
        for (i, &(x, y)) in points.iter().enumerate() {
            let (ex, ey) = mapped(x, y, 200.0, 400.0, rotation);
            assert!(
                (written[i].0 - ex).abs() < 0.01 && (written[i].1 - ey).abs() < 0.01,
                "{rotation:?} point {i}: written {:?}, expected ({ex}, {ey})",
                written[i]
            );
            // and it is inside the unrotated MediaBox
            assert!(written[i].0 >= 0.0 && written[i].0 <= 200.0, "{rotation:?}");
            assert!(written[i].1 >= 0.0 && written[i].1 <= 400.0, "{rotation:?}");
        }
        let _ = (dw, dh);
    }
}

#[test]
fn a_stroke_on_a_rotated_page_reads_back_unchanged() {
    for rotation in [
        Rotation::None,
        Rotation::Clockwise90,
        Rotation::Clockwise180,
        Rotation::Clockwise270,
    ] {
        let mut doc = AnnotatedPdf::open(rotated_pdf(rotation)).unwrap();
        let points = [(60.0, 80.0), (140.0, 80.0)];
        doc.write_annotations(&[stroke(0, &points)]).unwrap();
        let bytes = doc.save().unwrap();

        let reopened = AnnotatedPdf::open(bytes).unwrap();
        let annotations = reopened.read_annotations().unwrap();
        assert_eq!(annotations.len(), 1, "{rotation:?}");
        let back = &annotations[0].stroke.points;
        assert_eq!(back.len(), 2, "{rotation:?}");
        for (i, &(x, y)) in points.iter().enumerate() {
            assert!(
                (back[i].x - x).abs() < 0.01 && (back[i].y - y).abs() < 0.01,
                "{rotation:?} point {i}: read {:?}, expected ({x}, {y})",
                back[i]
            );
        }
    }
}

#[test]
fn page_size_of_a_rotated_page_reports_the_displayed_size() {
    // `AnnotatedPdf::page_size` is used by the writer/reader for annotations;
    // the displayed (rotated) size is the one the shells and the renderer use.
    let doc = AnnotatedPdf::open(rotated_pdf(Rotation::Clockwise90)).unwrap();
    assert_eq!(doc.page_size(0), Some(PageSize::new(400.0, 200.0).unwrap()));
}

#[test]
fn an_annotation_lands_visually_where_the_ink_is_on_a_rotated_page() {
    // Write a horizontal stroke near the top-left of the *displayed* page on
    // a 90°-rotated page, render the PDF with the rasterizer (which applies
    // the rotation and paints annotation appearances) and check the ink shows
    // up near the top-left of the rendered image.
    let mut doc = AnnotatedPdf::open(rotated_pdf(Rotation::Clockwise90)).unwrap();
    // Displayed page is 400 wide x 200 high; ink near (60..140, 40).
    doc.write_annotations(&[stroke(0, &[(60.0, 40.0), (140.0, 40.0)])])
        .unwrap();
    let bytes = doc.save().unwrap();

    let rendered = pdfnotes_render::PdfDocument::open(bytes)
        .unwrap()
        .render_page(0, pdfnotes_core::RenderSpec::new(72.0).unwrap())
        .unwrap();
    assert_eq!(rendered.size().width(), 400);
    assert_eq!(rendered.size().height(), 200);

    let dark =
        |x: u32, y: u32| -> bool { rendered.pixel(x, y).map(|px| px[0] < 200).unwrap_or(false) };
    // Search for dark pixels in the top-left region (where the ink was drawn).
    let mut top_left = 0;
    for y in 0..80 {
        for x in 0..200 {
            if dark(x, y) {
                top_left += 1;
            }
        }
    }
    assert!(
        top_left > 100,
        "expected ink near the top-left of the displayed page, found {top_left} dark pixels"
    );
}

#[test]
fn an_image_on_a_rotated_page_lands_where_it_was_placed() {
    use pdfnotes_ink::{ImageElement, ImageFormat};
    // Displayed page for 90° is 400 x 200; place a 100 x 50 image at (60, 40).
    let image = ImageElement {
        id: StrokeId::new(5),
        page: 0,
        origin: InkPoint::new(60.0, 40.0),
        width_pt: 100.0,
        height_pt: 50.0,
        pixel_width: 2,
        pixel_height: 1,
        data: vec![0, 0, 0],
        format: ImageFormat::Png,
    };
    let mut doc = AnnotatedPdf::open(rotated_pdf(Rotation::Clockwise90)).unwrap();
    doc.write_images(std::slice::from_ref(&image)).unwrap();
    let bytes = doc.save().unwrap();

    // The /Rect of the image annotation is in PDF user space (the unrotated
    // MediaBox 200 x 400): the displayed rectangle (60..160, 40..90) maps to
    // x 40..90, y 60..160.
    let d = lopdf::Document::load_mem(&bytes).unwrap();
    let page_id = *d.get_pages().get(&1).unwrap();
    let page = d.get_dictionary(page_id).unwrap();
    let annots = page.get(b"Annots").unwrap().as_array().unwrap();
    let annot = d.get_dictionary(annots[0].as_reference().unwrap()).unwrap();
    let rect: Vec<f32> = annot
        .get(b"Rect")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_float().unwrap())
        .collect();
    // x0 = 40 (y=40), y0 = 60 (x=60), x1 = 90 (y=90), y1 = 160 (x=160).
    assert!((rect[0] - 40.0).abs() < 0.01, "rect {rect:?}");
    assert!((rect[1] - 60.0).abs() < 0.01, "rect {rect:?}");
    assert!((rect[2] - 90.0).abs() < 0.01, "rect {rect:?}");
    assert!((rect[3] - 160.0).abs() < 0.01, "rect {rect:?}");

    // And the image reads back unchanged (displayed placement).
    let reopened = AnnotatedPdf::open(bytes).unwrap();
    let images = reopened.read_images().unwrap();
    assert_eq!(images.len(), 1);
    assert!((images[0].origin.x - 60.0).abs() < 0.01);
    assert!((images[0].origin.y - 40.0).abs() < 0.01);
    assert!((images[0].width_pt - 100.0).abs() < 0.01);
    assert!((images[0].height_pt - 50.0).abs() < 0.01);
}
