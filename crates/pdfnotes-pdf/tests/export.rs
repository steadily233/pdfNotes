//! Tests for exporting a page selection as a new PDF.

use pdfnotes_core::{Error, RenderSpec};
use pdfnotes_ink::{InkPoint, Stroke, StrokeId, StrokeStyle};
use pdfnotes_pdf::AnnotatedPdf;
use pdfnotes_render::PdfDocument;
use pdfnotes_testkit::{PageSpec, PdfBuilder};

fn doc_with_three_pages() -> Vec<u8> {
    PdfBuilder::new()
        .page(PageSpec::with_content(
            100.0,
            200.0,
            "1 0 0 rg 0 0 50 50 re f",
        ))
        .page(PageSpec::blank(300.0, 400.0))
        .page(PageSpec::blank(500.0, 600.0))
        .build()
}

fn annotated_doc() -> Vec<u8> {
    let mut pdf = AnnotatedPdf::open(doc_with_three_pages()).unwrap();
    let pen = Stroke {
        id: StrokeId::new(1),
        page: 1,
        style: StrokeStyle::PEN,
        points: vec![InkPoint::new(20.0, 20.0), InkPoint::new(120.0, 80.0)],
        pressures: Vec::new(),
        sharp: false,
    };
    pdf.write_annotations(std::slice::from_ref(&pen)).unwrap();
    pdf.save().unwrap()
}

fn rendered(bytes: Vec<u8>, page: usize) -> pdfnotes_core::RenderedPage {
    let doc = PdfDocument::open(bytes).expect("exported PDF must render");
    doc.render_page(page, RenderSpec::new(72.0).unwrap())
        .unwrap()
}

fn non_white(page: &pdfnotes_core::RenderedPage) -> usize {
    page.rgba()
        .chunks_exact(4)
        .filter(|px| px[0] < 250 || px[1] < 250 || px[2] < 250)
        .count()
}

#[test]
fn exporting_a_range_keeps_the_selected_pages_in_order() {
    let pdf = AnnotatedPdf::open(doc_with_three_pages()).unwrap();

    let bytes = pdf.extract_pages(&[2, 0]).unwrap();

    let exported = AnnotatedPdf::open(bytes.clone()).unwrap();
    assert_eq!(exported.page_count(), 2);
    assert_eq!(exported.page_size(0).unwrap().width_pt(), 500.0);
    assert_eq!(exported.page_size(1).unwrap().width_pt(), 100.0);
    // The content of the first exported page (originally page 2) is rendered.
    let first = rendered(bytes, 0);
    assert_eq!(first.size().width(), 500);
}

#[test]
fn exported_pdf_contains_the_ink_annotations_of_the_selected_pages() {
    let pdf = AnnotatedPdf::open(annotated_doc()).unwrap();

    // Page 2 (the last page) has no ink; selecting it must export clean.
    let clean = pdf.extract_pages(&[2]).unwrap();
    let exported = AnnotatedPdf::open(clean.clone()).unwrap();
    assert_eq!(exported.page_count(), 1);
    assert!(exported.read_annotations().unwrap().is_empty());

    // Selecting the annotated page 1 keeps the annotation, remapped to 0.
    let bytes = pdf.extract_pages(&[1]).unwrap();
    let exported = AnnotatedPdf::open(bytes.clone()).unwrap();
    assert_eq!(exported.page_count(), 1);
    let annotations = exported.read_annotations().unwrap();
    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].page, 0);
    assert_eq!(annotations[0].stroke.id, StrokeId::new(1));
    // The annotation is painted into the rendered export.
    assert!(non_white(&rendered(bytes, 0)) > 100);
}

#[test]
fn export_can_omit_annotations() {
    let pdf = AnnotatedPdf::open(annotated_doc()).unwrap();

    let bytes = pdf.extract_pages_without_ink(&[1]).unwrap();

    let exported = AnnotatedPdf::open(bytes.clone()).unwrap();
    assert!(exported.read_annotations().unwrap().is_empty());
    assert_eq!(non_white(&rendered(bytes, 0)), 0);
}

#[test]
fn exporting_an_empty_or_invalid_selection_is_rejected() {
    let pdf = AnnotatedPdf::open(doc_with_three_pages()).unwrap();

    assert!(matches!(
        pdf.extract_pages(&[]).unwrap_err(),
        Error::InvalidSpec(_)
    ));
    assert!(matches!(
        pdf.extract_pages(&[3]).unwrap_err(),
        Error::PageOutOfRange {
            requested: 3,
            count: 3
        }
    ));
}

#[test]
fn inserted_and_notebook_pages_export_cleanly() {
    // A notebook with a grid page and a blank page: both export with content.
    let mut notebook = AnnotatedPdf::open(
        pdfnotes_pdf::new_notebook(1, pdfnotes_pdf::PageTemplate::Grid).unwrap(),
    )
    .unwrap();
    notebook
        .insert_page_after(0, pdfnotes_pdf::PageTemplate::Blank)
        .unwrap();
    let bytes = notebook.extract_pages(&[0, 1]).unwrap();

    let exported = AnnotatedPdf::open(bytes.clone()).unwrap();
    assert_eq!(exported.page_count(), 2);
    assert!(non_white(&rendered(bytes.clone(), 0)) > 1000, "grid page");
    assert_eq!(non_white(&rendered(bytes, 1)), 0, "blank page");
}

// --- images ------------------------------------------------------------------

mod image_tests {
    use super::*;
    use pdfnotes_ink::{ImageElement, ImageFormat, InkCanvas, InkPoint, StrokeId};

    fn png_1x1() -> Vec<u8> {
        // Minimal PNG: signature + IHDR (1x1) + IDAT (one row, filter 0, RGBA
        // white) + IEND. Built with the png encoder for correctness.
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer
                .write_image_data(&[
                    255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
                ])
                .unwrap();
            writer.finish().unwrap();
        }
        bytes
    }

    fn image_element(id: u64, page: usize) -> ImageElement {
        ImageElement {
            id: StrokeId::new(id),
            page,
            origin: InkPoint::new(50.0, 60.0),
            width_pt: 120.0,
            height_pt: 90.0,
            pixel_width: 2,
            pixel_height: 2,
            data: png_1x1(),
            format: ImageFormat::Png,
        }
    }

    #[test]
    fn an_image_is_written_as_an_annotation_and_read_back_losslessly() {
        let mut pdf = AnnotatedPdf::open(doc_with_three_pages()).unwrap();
        let image = image_element(5, 1);

        pdf.write_images(std::slice::from_ref(&image)).unwrap();
        let bytes = pdf.save().unwrap();

        let reopened = AnnotatedPdf::open(bytes.clone()).unwrap();
        let images = reopened.read_images().unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].id, StrokeId::new(5));
        assert_eq!(images[0].page, 1);
        assert_eq!(images[0].origin, image.origin);
        assert_eq!(images[0].width_pt, image.width_pt);
        assert_eq!(images[0].height_pt, image.height_pt);
        assert_eq!(
            images[0].data, image.data,
            "image bytes survive the roundtrip"
        );

        // The exported/rendered PDF shows the image on the page.
        let rendered = rendered(bytes, 1);
        assert!(
            non_white(&rendered) > 100,
            "image pixels visible in the render"
        );
    }

    #[test]
    fn reading_into_a_canvas_loads_images_and_strokes_together() {
        let mut pdf = AnnotatedPdf::open(doc_with_three_pages()).unwrap();
        let pen = Stroke {
            id: StrokeId::new(1),
            page: 0,
            style: StrokeStyle::PEN,
            points: vec![InkPoint::new(10.0, 10.0), InkPoint::new(60.0, 40.0)],
            pressures: Vec::new(),
            sharp: false,
        };
        pdf.write_annotations(std::slice::from_ref(&pen)).unwrap();
        pdf.write_images(&[image_element(7, 0)]).unwrap();
        let bytes = pdf.save().unwrap();

        let reopened = AnnotatedPdf::open(bytes).unwrap();
        let mut canvas = InkCanvas::new(0);
        reopened.read_into_canvas(&mut canvas).unwrap();
        assert_eq!(canvas.strokes().len(), 1);
        assert_eq!(canvas.images().len(), 1);
        assert_eq!(canvas.images()[0].id, StrokeId::new(7));
    }

    #[test]
    fn rewriting_images_replaces_old_ones_without_duplicates() {
        let mut pdf = AnnotatedPdf::open(doc_with_three_pages()).unwrap();
        pdf.write_images(&[image_element(1, 0), image_element(2, 0)])
            .unwrap();
        pdf.write_images(&[image_element(2, 0)]).unwrap();
        let bytes = pdf.save().unwrap();

        let images = AnnotatedPdf::open(bytes).unwrap().read_images().unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].id, StrokeId::new(2));
    }

    #[test]
    fn images_and_ink_coexist_on_the_same_page() {
        let mut pdf = AnnotatedPdf::open(doc_with_three_pages()).unwrap();
        let pen = Stroke {
            id: StrokeId::new(1),
            page: 0,
            style: StrokeStyle::PEN,
            points: vec![InkPoint::new(10.0, 10.0), InkPoint::new(60.0, 40.0)],
            pressures: Vec::new(),
            sharp: false,
        };
        pdf.write_annotations(&[pen]).unwrap();
        pdf.write_images(&[image_element(2, 0)]).unwrap();
        pdf.write_annotations(&[]).unwrap();
        let bytes = pdf.save().unwrap();

        let format = AnnotatedPdf::open(bytes.clone()).unwrap();
        assert!(format.read_annotations().unwrap().is_empty(), "ink removed");
        assert_eq!(
            format.read_images().unwrap().len(),
            1,
            "image survives ink rewrite"
        );
    }
}
