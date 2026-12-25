//! Tests for image elements: format detection, dimensions, placement.

use pdfnotes_core::PageSize;
use pdfnotes_ink::InkPoint;
use pdfnotes_ink::image::{
    ImageFormat, centered_placement, image_dimensions, jpeg_dimensions, png_dimensions, scale_rect,
};

/// Minimal PNG signature + IHDR header for a w x h image.
fn fake_png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    bytes.extend_from_slice(&[0, 0, 0, 13]);
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes
}

/// Minimal JPEG: SOI + SOF0 with width/height.
fn fake_jpeg(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8];
    bytes.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11]);
    bytes.push(8);
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&[3, 1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1]);
    bytes.extend_from_slice(&[0xFF, 0xD9]);
    bytes
}

#[test]
fn formats_are_detected_from_magic_bytes() {
    assert_eq!(
        ImageFormat::sniff(&fake_png(10, 20)),
        Some(ImageFormat::Png)
    );
    assert_eq!(
        ImageFormat::sniff(&fake_jpeg(10, 20)),
        Some(ImageFormat::Jpeg)
    );
    assert_eq!(ImageFormat::sniff(b"GIF89a"), None);
}

#[test]
fn png_and_jpeg_dimensions_are_parsed() {
    assert_eq!(png_dimensions(&fake_png(1920, 1080)), Some((1920, 1080)));
    assert_eq!(jpeg_dimensions(&fake_jpeg(800, 600)), Some((800, 600)));
    assert_eq!(
        image_dimensions(&fake_png(10, 20)),
        Some((ImageFormat::Png, 10, 20))
    );
    assert_eq!(
        image_dimensions(&fake_jpeg(10, 20)),
        Some((ImageFormat::Jpeg, 10, 20))
    );
    assert_eq!(png_dimensions(b"nope"), None);
    assert_eq!(jpeg_dimensions(b"nope"), None);
}

#[test]
fn centered_placement_keeps_the_aspect_ratio_and_centers_the_image() {
    let page = PageSize::new(595.0, 842.0).unwrap();
    // A wide screenshot: 60 % of the page width, height follows the aspect.
    let (origin, width, height) = centered_placement(page, 1600, 900, 0.6);
    assert!((width - 357.0).abs() < 0.1);
    assert!((height - 357.0 * 900.0 / 1600.0).abs() < 0.1);
    assert!((origin.x + width / 2.0 - 595.0 / 2.0).abs() < 0.1);
    assert!((origin.y + height / 2.0 - 842.0 / 2.0).abs() < 0.1);
}

#[test]
fn very_tall_images_are_shrunk_to_the_page_height() {
    let page = PageSize::new(595.0, 842.0).unwrap();
    let (origin, width, height) = centered_placement(page, 100, 2000, 0.8);
    assert!(height <= 842.0 + 0.1);
    assert!(width <= 595.0 * 0.8 + 0.1);
    assert!(origin.y >= -0.05 && origin.y + height <= 842.05);
}

#[test]
fn scale_rect_scales_around_the_centre() {
    let origin = InkPoint::new(100.0, 100.0);
    let (new_origin, w, h) = scale_rect(origin, 100.0, 50.0, (150.0, 125.0), 2.0);
    assert!((new_origin.x - 50.0).abs() < 0.01);
    assert!((new_origin.y - 75.0).abs() < 0.01);
    assert!((w - 200.0).abs() < 0.01);
    assert!((h - 100.0).abs() < 0.01);
}

// --- canvas integration ------------------------------------------------------

use pdfnotes_core::PageSize as PS;
use pdfnotes_ink::{ImageElement, InkCanvas, StrokeId, Tool};

fn page() -> PS {
    PS::new(400.0, 600.0).unwrap()
}

fn image(id: u64) -> ImageElement {
    ImageElement {
        id: StrokeId::new(id),
        page: 0,
        origin: InkPoint::new(100.0, 100.0),
        width_pt: 120.0,
        height_pt: 80.0,
        pixel_width: 1200,
        pixel_height: 800,
        data: fake_png(1200, 800),
        format: ImageFormat::Png,
    }
}

#[test]
fn add_image_places_it_on_the_current_page_and_undoes_in_one_step() {
    let mut canvas = InkCanvas::new(0);
    let added = canvas.add_image(image(1), page());

    assert_eq!(canvas.images().len(), 1);
    assert_eq!(added.page, 0);
    assert_eq!(canvas.images_on_page(0).count(), 1);
    assert_eq!(canvas.images_on_page(1).count(), 0);
    assert!(canvas.undo());
    assert!(canvas.images().is_empty());
    assert!(canvas.redo());
    assert_eq!(canvas.images().len(), 1);
}

#[test]
fn add_image_clamps_the_placement_to_the_page() {
    let mut canvas = InkCanvas::new(0);
    let mut far = image(1);
    far.origin = InkPoint::new(500.0, 700.0);
    let placed = canvas.add_image(far, page());
    assert!(placed.origin.x <= 400.0 - placed.width_pt + 0.01);
    assert!(placed.origin.y <= 600.0 - placed.height_pt + 0.01);

    let mut huge = image(2);
    huge.width_pt = 2000.0;
    huge.height_pt = 2000.0;
    let placed = canvas.add_image(huge, page());
    assert!(placed.width_pt <= 400.01);
    assert!(placed.height_pt <= 600.01);
}

#[test]
fn lasso_selects_an_image_and_the_selection_can_be_moved_deleted_and_scaled() {
    let mut canvas = InkCanvas::new(0);
    canvas.add_image(image(1), page());
    canvas.set_tool(Tool::Lasso);
    // Lasso around the image (100..220 x 100..180).
    canvas.pointer_down(InkPoint::new(50.0, 50.0), page());
    canvas.pointer_move(InkPoint::new(300.0, 50.0), page());
    canvas.pointer_move(InkPoint::new(300.0, 300.0), page());
    canvas.pointer_move(InkPoint::new(50.0, 300.0), page());
    canvas.pointer_up();
    assert_eq!(canvas.selection(), &[StrokeId::new(1)]);

    // Drag the image by 20/10.
    canvas.pointer_down(InkPoint::new(150.0, 140.0), page());
    canvas.pointer_move(InkPoint::new(170.0, 150.0), page());
    canvas.pointer_up();
    assert_eq!(canvas.images()[0].origin, InkPoint::new(120.0, 110.0));
    assert!(canvas.undo());
    assert_eq!(canvas.images()[0].origin, InkPoint::new(100.0, 100.0));
    assert!(canvas.redo());

    // Undo/redo clear the selection: lasso the image again, then scale it by
    // 1.5 around the bounds centre.
    canvas.pointer_down(InkPoint::new(50.0, 50.0), page());
    canvas.pointer_move(InkPoint::new(300.0, 50.0), page());
    canvas.pointer_move(InkPoint::new(300.0, 300.0), page());
    canvas.pointer_move(InkPoint::new(50.0, 300.0), page());
    canvas.pointer_up();
    assert_eq!(canvas.selection(), &[StrokeId::new(1)]);
    assert!(canvas.scale_selection(1.5, page()));
    assert!((canvas.images()[0].width_pt - 180.0).abs() < 0.01);
    assert!((canvas.images()[0].height_pt - 120.0).abs() < 0.01);

    // Select again and delete.
    canvas.pointer_down(InkPoint::new(100.0, 100.0), page());
    canvas.pointer_move(InkPoint::new(350.0, 350.0), page());
    canvas.pointer_move(InkPoint::new(100.0, 350.0), page());
    canvas.pointer_up();
    assert!(!canvas.selection().is_empty());
    assert!(canvas.delete_selection());
    assert!(canvas.images().is_empty());
    assert!(canvas.undo());
    assert_eq!(canvas.images().len(), 1);
}

#[test]
fn object_eraser_removes_an_image_under_the_eraser() {
    let mut canvas = InkCanvas::new(0);
    canvas.add_image(image(1), page());
    canvas.set_tool(Tool::Eraser);
    canvas.pointer_down(InkPoint::new(150.0, 140.0), page());
    canvas.pointer_up();
    assert!(canvas.images().is_empty());
    assert!(canvas.undo());
    assert_eq!(canvas.images().len(), 1);
}

#[test]
fn inserting_a_page_shifts_images_and_active_page() {
    let mut canvas = InkCanvas::new(0);
    canvas.add_image(image(1), page());
    canvas.insert_page_at(0);
    assert_eq!(canvas.images()[0].page, 1);
    assert_eq!(canvas.page(), 1, "the active page follows its content");
    canvas.insert_page_at(0);
    assert_eq!(canvas.images()[0].page, 2);
    assert_eq!(canvas.page(), 2);
}
