//! Decodes encoded image files (PNG / JPEG) into egui color images for the
//! image elements. Done once per image and cached as a GPU texture.

use eframe::egui;

/// Decodes a PNG (8-bit, any color type handled by the `png` crate's
/// transformations) into a premultiplied egui `ColorImage`.
pub fn decode_png(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let info = reader.next_frame(&mut buffer).ok()?;
    let data = &buffer[..info.buffer_size()];
    let width = info.width as usize;
    let height = info.height as usize;
    let mut pixels = Vec::with_capacity(width * height);
    match info.color_type {
        png::ColorType::Rgba => {
            for px in data.chunks_exact(4) {
                pixels.push(egui::Color32::from_rgba_unmultiplied(
                    px[0], px[1], px[2], px[3],
                ));
            }
        }
        png::ColorType::Rgb => {
            for px in data.chunks_exact(3) {
                pixels.push(egui::Color32::from_rgb(px[0], px[1], px[2]));
            }
        }
        png::ColorType::Grayscale => {
            for value in data {
                pixels.push(egui::Color32::from_gray(*value));
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for px in data.chunks_exact(2) {
                pixels.push(egui::Color32::from_rgba_unmultiplied(
                    px[0], px[0], px[0], px[1],
                ));
            }
        }
        png::ColorType::Indexed => return None,
    }
    Some(egui::ColorImage::new([width, height], pixels))
}

/// Decodes a JPEG file into an egui `ColorImage` (via the `zune-jpeg`/`jpeg-decoder`
/// crate — pure Rust).
pub fn decode_jpeg(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(bytes));
    let pixels = decoder.decode().ok()?;
    let info = decoder.info()?;
    let width = info.width as usize;
    let height = info.height as usize;
    let mut colors = Vec::with_capacity(width * height);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            for px in pixels.chunks_exact(3) {
                colors.push(egui::Color32::from_rgb(px[0], px[1], px[2]));
            }
        }
        jpeg_decoder::PixelFormat::L8 => {
            for value in &pixels {
                colors.push(egui::Color32::from_gray(*value));
            }
        }
        jpeg_decoder::PixelFormat::L16 => {
            for value in pixels.chunks_exact(2) {
                colors.push(egui::Color32::from_gray(value[0]));
            }
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            for px in pixels.chunks_exact(4) {
                let r = (255 - px[0]).saturating_sub(px[3] >> 1);
                let g = (255 - px[1]).saturating_sub(px[3] >> 1);
                let b = (255 - px[2]).saturating_sub(px[3] >> 1);
                colors.push(egui::Color32::from_rgb(r, g, b));
            }
        }
    }
    Some(egui::ColorImage::new([width, height], colors))
}

/// Detects format and pixel size, and returns an [`ImageElement`] ready to
/// place. Returns `None` for unsupported or unreadable files.
pub fn image_element_from_bytes(bytes: Vec<u8>) -> Option<(pdfnotes_ink::ImageFormat, u32, u32)> {
    pdfnotes_ink::image::image_dimensions(&bytes)
}
