//! PNG encoding and decoding of [`RenderedPage`] buffers.

use std::fs;
use std::io::Cursor;
use std::path::Path;

use pdfnotes_core::{Error, PixelSize, RenderedPage, Result};

/// Encodes a rendered page as 8-bit RGBA PNG.
pub fn encode_png(page: &RenderedPage) -> Result<Vec<u8>> {
    let mut buffer = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buffer, page.width(), page.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|err| Error::Encode(err.to_string()))?;
        writer
            .write_image_data(page.rgba())
            .map_err(|err| Error::Encode(err.to_string()))?;
        writer
            .finish()
            .map_err(|err| Error::Encode(err.to_string()))?;
    }
    Ok(buffer)
}

/// Decodes an 8-bit RGBA PNG back into a [`RenderedPage`].
///
/// Used by tests and later by the app's import path for scanned pages.
pub fn decode_png(bytes: &[u8]) -> Result<RenderedPage> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder
        .read_info()
        .map_err(|err| Error::Encode(err.to_string()))?;
    let mut buffer = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|err| Error::Encode(err.to_string()))?;

    let size = PixelSize::new(info.width, info.height)?;
    let mut rgba = Vec::with_capacity(size.pixel_count() as usize * 4);
    match info.color_type {
        png::ColorType::Rgba => rgba.extend_from_slice(&buffer[..info.buffer_size()]),
        png::ColorType::Rgb => {
            for px in buffer[..info.buffer_size()].chunks_exact(3) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        png::ColorType::Grayscale => {
            for value in &buffer[..info.buffer_size()] {
                rgba.extend_from_slice(&[*value, *value, *value, 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for px in buffer[..info.buffer_size()].chunks_exact(2) {
                rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        png::ColorType::Indexed => {
            return Err(Error::Encode("indexed PNGs are not supported".into()));
        }
    }

    RenderedPage::new(size, rgba)
}

/// Writes a rendered page as a PNG file, creating parent directories as needed.
pub fn write_png(path: &Path, page: &RenderedPage) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, encode_png(page)?)?;
    Ok(())
}
