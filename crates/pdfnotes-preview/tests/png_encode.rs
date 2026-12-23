//! Tests for PNG encoding/decoding of rendered pages.

use pdfnotes_core::{PixelSize, RenderedPage};
use pdfnotes_preview::png_encode::{decode_png, encode_png, write_png};

fn sample_page() -> RenderedPage {
    // 2 x 2 checkerboard with distinct, fully opaque pixels.
    let pixels = vec![
        255, 0, 0, 255, // (0, 0) red
        0, 255, 0, 255, // (1, 0) green
        0, 0, 255, 255, // (0, 1) blue
        255, 255, 255, 255, // (1, 1) white
    ];
    RenderedPage::new(PixelSize::new(2, 2).unwrap(), pixels).unwrap()
}

#[test]
fn encode_png_roundtrips_rgba_pixels() {
    let page = sample_page();

    let png = encode_png(&page).unwrap();
    let decoded = decode_png(&png).unwrap();

    assert_eq!(decoded, page);
}

#[test]
fn encoded_png_has_a_png_signature() {
    let png = encode_png(&sample_page()).unwrap();

    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
}

#[test]
fn encoded_png_uses_eight_bit_rgba() {
    let png = encode_png(&sample_page()).unwrap();

    let reader = png::Decoder::new(std::io::Cursor::new(png.as_slice()))
        .read_info()
        .unwrap();
    assert_eq!(reader.info().width, 2);
    assert_eq!(reader.info().height, 2);
    assert_eq!(reader.info().color_type, png::ColorType::Rgba);
    assert_eq!(reader.info().bit_depth, png::BitDepth::Eight);
}

#[test]
fn write_png_creates_missing_parent_directories() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/deeper/page.png");

    write_png(&path, &sample_page()).unwrap();

    let decoded = decode_png(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(decoded, sample_page());
}

#[test]
fn decode_png_rejects_garbage() {
    assert!(decode_png(b"not a png").is_err());
}
