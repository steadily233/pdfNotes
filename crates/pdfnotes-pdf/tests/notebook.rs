//! Tests for creating a brand-new notebook PDF (no existing PDF needed).

use pdfnotes_core::{Error, RenderSpec};
use pdfnotes_ink::{InkPoint, Stroke, StrokeId, StrokeStyle};
use pdfnotes_pdf::{A4_HEIGHT_PT, A4_WIDTH_PT, AnnotatedPdf, PageTemplate, new_notebook};
use pdfnotes_render::PdfDocument;

fn render_page(bytes: Vec<u8>, page: usize) -> pdfnotes_core::RenderedPage {
    let doc = PdfDocument::open(bytes).expect("notebook renders");
    doc.render_page(page, RenderSpec::new(72.0).unwrap())
        .expect("page renders")
}

fn non_white_pixels(page: &pdfnotes_core::RenderedPage) -> usize {
    page.rgba()
        .chunks_exact(4)
        .filter(|px| px[0] < 250 || px[1] < 250 || px[2] < 250)
        .count()
}

#[test]
fn new_blank_notebook_has_the_requested_pages_in_a4() {
    let bytes = new_notebook(3, PageTemplate::Blank).unwrap();

    let pdf = AnnotatedPdf::open(bytes).unwrap();
    assert_eq!(pdf.page_count(), 3);
    for page in 0..3 {
        let size = pdf.page_size(page).unwrap();
        assert!((size.width_pt() - A4_WIDTH_PT).abs() < 0.01, "{size:?}");
        assert!((size.height_pt() - A4_HEIGHT_PT).abs() < 0.01, "{size:?}");
    }
    assert!(pdf.read_annotations().unwrap().is_empty());
}

#[test]
fn blank_notebook_pages_render_pure_white() {
    let bytes = new_notebook(2, PageTemplate::Blank).unwrap();

    for page in 0..2 {
        let rendered = render_page(bytes.clone(), page);
        assert_eq!(non_white_pixels(&rendered), 0, "page {page} must be blank");
    }
}

#[test]
fn grid_notebook_pages_all_render_a_grid() {
    let bytes = new_notebook(2, PageTemplate::Grid).unwrap();

    for page in 0..2 {
        let rendered = render_page(bytes.clone(), page);
        assert!(
            non_white_pixels(&rendered) > 5_000,
            "page {page} should show the grid, got {}",
            non_white_pixels(&rendered)
        );
    }
}

#[test]
fn notebook_rejects_zero_pages() {
    let err = new_notebook(0, PageTemplate::Blank).unwrap_err();

    assert!(matches!(err, Error::InvalidSpec(_)), "{err}");
}

#[test]
fn a_created_notebook_accepts_annotations_and_roundtrips() {
    let bytes = new_notebook(2, PageTemplate::Grid).unwrap();
    let mut pdf = AnnotatedPdf::open(bytes).unwrap();
    let stroke = Stroke {
        id: StrokeId::new(1),
        page: 1,
        style: StrokeStyle::PEN,
        points: vec![InkPoint::new(40.0, 60.0), InkPoint::new(120.0, 80.0)],
        pressures: vec![0.8, 0.8],
        sharp: false,
    };

    pdf.write_annotations(std::slice::from_ref(&stroke))
        .unwrap();
    let saved = pdf.save().unwrap();

    let reopened = AnnotatedPdf::open(saved.clone()).unwrap();
    assert_eq!(reopened.page_count(), 2);
    let annotations = reopened.read_annotations().unwrap();
    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].page, 1);
    assert_eq!(annotations[0].stroke.points, stroke.points);
    assert!(non_white_pixels(&render_page(saved, 1)) > 5_000);
}

#[test]
fn custom_page_size_and_single_page_notebooks_work() {
    let bytes = pdfnotes_pdf::new_notebook_with_size(
        pdfnotes_core::PageSize::new(300.0, 400.0).unwrap(),
        1,
        PageTemplate::Blank,
    )
    .unwrap();

    let pdf = AnnotatedPdf::open(bytes).unwrap();
    assert_eq!(pdf.page_count(), 1);
    assert_eq!(pdf.page_size(0).unwrap().width_pt(), 300.0);
    assert_eq!(pdf.page_size(0).unwrap().height_pt(), 400.0);
}

#[test]
fn new_pages_can_be_inserted_into_a_created_notebook() {
    let mut pdf = AnnotatedPdf::open(new_notebook(1, PageTemplate::Blank).unwrap()).unwrap();

    let index = pdf.insert_page_after(0, PageTemplate::Grid).unwrap();

    assert_eq!(index, 1);
    assert_eq!(pdf.page_count(), 2);
    let bytes = pdf.save().unwrap();
    assert!(non_white_pixels(&render_page(bytes, 1)) > 5_000);
}

#[test]
fn every_template_is_offered_and_labelled() {
    assert_eq!(PageTemplate::ALL.len(), 6);
    assert_eq!(PageTemplate::ALL[0], PageTemplate::Blank);
    for template in PageTemplate::ALL {
        assert!(!template.label().is_empty());
    }
    assert_eq!(PageTemplate::Ruled.label(), "Ruled");
    assert_eq!(PageTemplate::Hexagonal.label(), "Hexagonal");
}

fn render_dots(bytes: Vec<u8>, page: usize) -> usize {
    non_white_pixels(&render_page(bytes, page))
}

#[test]
fn ruled_pages_render_horizontal_lines() {
    let bytes = new_notebook(1, PageTemplate::Ruled).unwrap();
    let rendered = render_page(bytes.clone(), 0);
    let dark = non_white_pixels(&rendered);
    assert!(dark > 2_000, "ruled page must show lines, got {dark}");

    // The lines are horizontal: a row that contains a line has many dark
    // pixels across the width; rows between lines are nearly empty.
    let width = rendered.size().width() as usize;
    let height = rendered.size().height() as usize;
    let mut rows_with_lines = 0;
    let mut empty_rows = 0;
    for y in 0..height {
        let dark = (0..width)
            .filter(|&x| {
                let px = rendered.pixel(x as u32, y as u32).unwrap_or([255; 4]);
                px[0] < 250 || px[1] < 250 || px[2] < 250
            })
            .count();
        if dark > width / 2 {
            rows_with_lines += 1;
        } else if dark == 0 {
            empty_rows += 1;
        }
    }
    assert!(
        rows_with_lines >= 3,
        "expected ruled lines, got {rows_with_lines} rows"
    );
    assert!(empty_rows > height / 2, "the gaps between lines stay white");
}

#[test]
fn dotted_pages_render_dots_on_a_lattice() {
    let bytes = new_notebook(1, PageTemplate::Dotted).unwrap();
    let rendered = render_page(bytes.clone(), 0);
    let dark = non_white_pixels(&rendered);
    assert!(dark > 1_000, "dotted page must show dots, got {dark}");
    // A dotted page is much sparser than a square grid of the same step.
    let grid_dark = render_dots(new_notebook(1, PageTemplate::Grid).unwrap(), 0);
    assert!(
        dark * 3 < grid_dark,
        "dots ({dark}) should be much fewer pixels than grid lines ({grid_dark})"
    );
}

#[test]
fn isometric_pages_render_diagonal_lines() {
    let bytes = new_notebook(1, PageTemplate::Isometric).unwrap();
    let rendered = render_page(bytes.clone(), 0);
    let dark = non_white_pixels(&rendered);
    assert!(dark > 2_000, "isometric page must show lines, got {dark}");

    // A diagonal line: pixels on a horizontal scan row are not a single
    // contiguous block of the full width (unlike a ruled page).
    let width = rendered.size().width() as usize;
    let height = rendered.size().height() as usize;
    let mut has_partial_row = false;
    for y in (0..height).step_by(7) {
        let dark = (0..width)
            .filter(|&x| {
                let px = rendered.pixel(x as u32, y as u32).unwrap_or([255; 4]);
                px[0] < 250 || px[1] < 250 || px[2] < 250
            })
            .count();
        if dark > 0 && dark < width {
            has_partial_row = true;
            break;
        }
    }
    assert!(has_partial_row, "expected diagonal (partial-width) lines");
}

#[test]
fn hexagonal_pages_render_a_honeycomb() {
    let bytes = new_notebook(1, PageTemplate::Hexagonal).unwrap();
    let rendered = render_page(bytes.clone(), 0);
    let dark = non_white_pixels(&rendered);
    assert!(dark > 2_000, "hexagonal page must show lines, got {dark}");

    // Vertices: a vertical scan column intersects the honeycomb at several
    // separate bands (hexagon edges), not one solid line.
    let width = rendered.size().width() as usize;
    let height = rendered.size().height() as usize;
    let mut transitions = 0usize;
    let mut previous = false;
    for y in 0..height {
        let px = rendered
            .pixel((width / 2) as u32, y as u32)
            .unwrap_or([255; 4]);
        let dark = px[0] < 250 || px[1] < 250 || px[2] < 250;
        if dark != previous {
            transitions += 1;
        }
        previous = dark;
    }
    assert!(
        transitions >= 20,
        "expected a honeycomb of many edge crossings, got {transitions}"
    );
}

#[test]
fn inserted_ruled_and_dotted_pages_are_inserted_like_grid_pages() {
    let mut pdf = AnnotatedPdf::open(new_notebook(1, PageTemplate::Blank).unwrap()).unwrap();
    assert_eq!(pdf.insert_page_after(0, PageTemplate::Ruled).unwrap(), 1);
    assert_eq!(pdf.insert_page_after(1, PageTemplate::Dotted).unwrap(), 2);
    assert_eq!(pdf.page_count(), 3);
    let bytes = pdf.save().unwrap();
    assert!(non_white_pixels(&render_page(bytes.clone(), 1)) > 2_000);
    assert!(non_white_pixels(&render_page(bytes, 2)) > 1_000);
}

#[test]
fn all_templates_are_allowed_in_a_new_notebook() {
    for template in PageTemplate::ALL {
        let bytes = new_notebook(2, template).unwrap();
        let pdf = AnnotatedPdf::open(bytes).unwrap();
        assert_eq!(pdf.page_count(), 2);
        assert!(pdf.page_size(0).unwrap().width_pt() > 500.0);
    }
}

#[test]
fn template_page_content_stays_compact() {
    // Every template's page content is tiny: the dense patterns are tiled
    // (hexagonal) or built from short repeated segments (dotted, isometric).
    for template in PageTemplate::ALL {
        let bytes = new_notebook(1, template).unwrap();
        assert!(
            bytes.len() < 200_000,
            "{} page content is too large: {} bytes",
            template.label(),
            bytes.len()
        );
    }
    // The hexagonal page is the big outlier in the old per-cell version; the
    // tiled implementation must stay almost as small as a grid page.
    let hex = new_notebook(1, PageTemplate::Hexagonal).unwrap();
    let grid = new_notebook(1, PageTemplate::Grid).unwrap();
    assert!(
        hex.len() < grid.len() * 2,
        "hexagonal ({}) should be close to grid ({}) in size",
        hex.len(),
        grid.len()
    );
}
