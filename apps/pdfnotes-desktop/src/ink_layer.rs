//! Retained ink layer for one page of a document.
//!
//! Committed strokes are rasterized into an `egui` texture with `vello_cpu`
//! (nonzero winding fill of the ribbon outline polygons — crossings and loops
//! fill correctly, and the rasterization is anti-aliased). The texture keeps
//! the page's vector ink at a resolution matching the current zoom, so each
//! frame only has to draw **one textured quad** regardless of how many strokes
//! the page contains.
//!
//! Updates are incremental: when strokes are added, moved, scaled or partially
//! erased, only the bounding region of the changed strokes is re-rasterized and
//! uploaded via `TextureHandle::set_partial`. A full page re-render only
//! happens when the zoom scale changed significantly or when most of the page
//! changed at once (e.g. undo of a large erase).

use std::collections::HashMap;

use eframe::egui;
use pdfnotes_core::PageSize;
use pdfnotes_ink::{InkPoint, Stroke, StrokeId, StrokeKind, stroke_fill_path};
use vello_cpu::kurbo::{Affine, BezPath, Point};
use vello_cpu::peniko::{Color, Fill};
use vello_cpu::{Pixmap, RenderContext, Resources};

/// Largest texture side in pixels (bounds memory and rasterization time).
const MAX_TEXTURE_SIDE: usize = 2048;
/// Largest total pixel count of one ink layer (~24 MB RGBA).
const MAX_TEXTURE_PIXELS: usize = 6_000_000;
/// If the dirty region covers more than this share of the texture, do a full
/// re-render instead of a partial update.
const FULL_REBUILD_SHARE: f32 = 0.45;
/// Margin (pixels) added around dirty regions (anti-aliasing bleed).
const DIRTY_PAD_PX: i32 = 3;
/// Extra margin (page points) around a stroke's bounding box for its width,
/// caps and anti-aliasing.
const STROKE_BBOX_MARGIN_PT: f32 = 1.5;

/// Signature of a stroke's render-relevant content. Any geometric or style
/// edit changes it (geometry edits always change the point count or at least
/// the first/last point — including moves, scaling and partial erasing).
#[derive(Debug, Clone, PartialEq)]
struct StrokeKey {
    points: usize,
    pressures: usize,
    first: (f32, f32),
    last: (f32, f32),
    width_bits: u32,
    kind: StrokeKind,
    color: [u8; 4],
    sharp: bool,
}

fn stroke_key(stroke: &Stroke) -> StrokeKey {
    let first = stroke
        .points
        .first()
        .map_or((0.0, 0.0), |point| (point.x, point.y));
    let last = stroke
        .points
        .last()
        .map_or((0.0, 0.0), |point| (point.x, point.y));
    StrokeKey {
        points: stroke.points.len(),
        pressures: stroke.pressures.len(),
        first,
        last,
        width_bits: stroke.style.width_pt.to_bits(),
        kind: stroke.style.kind,
        sharp: stroke.sharp,
        color: [
            stroke.style.color.r,
            stroke.style.color.g,
            stroke.style.color.b,
            stroke.style.color.a,
        ],
    }
}

/// Bounding box of a stroke in page points `(min_x, min_y, max_x, max_y)`,
/// padded for the stroke width, round caps and anti-aliasing.
fn stroke_bbox(stroke: &Stroke) -> (f32, f32, f32, f32) {
    let margin = stroke.style.width_pt * 0.5 + STROKE_BBOX_MARGIN_PT;
    let Some(first) = stroke.points.first() else {
        return (0.0, 0.0, 0.0, 0.0);
    };
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (first.x, first.y, first.x, first.y);
    for point in &stroke.points {
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
        max_x = max_x.max(point.x);
        max_y = max_y.max(point.y);
    }
    (
        min_x - margin,
        min_y - margin,
        max_x + margin,
        max_y + margin,
    )
}

/// Union of two optional boxes.
fn union_box(
    a: Option<(f32, f32, f32, f32)>,
    b: (f32, f32, f32, f32),
) -> Option<(f32, f32, f32, f32)> {
    Some(match a {
        Some((min_x, min_y, max_x, max_y)) => (
            min_x.min(b.0),
            min_y.min(b.1),
            max_x.max(b.2),
            max_y.max(b.3),
        ),
        None => b,
    })
}

/// Computes the texture scale and pixel size for a page: `desired` pixels per
/// point, clamped by the texture size/pixel limits. Returns the effective
/// scale (pixels per point) and `[width_px, height_px]`.
pub fn fit_scale(page_size: PageSize, desired_scale: f32) -> (f32, [usize; 2]) {
    let width_pt = page_size.width_pt().max(1.0);
    let height_pt = page_size.height_pt().max(1.0);
    let max_by_side = (MAX_TEXTURE_SIDE as f32 / width_pt).min(MAX_TEXTURE_SIDE as f32 / height_pt);
    let max_by_pixels = (MAX_TEXTURE_PIXELS as f32 / (width_pt * height_pt)).sqrt();
    let scale = desired_scale.max(0.02).min(max_by_side).min(max_by_pixels);
    let width = ((width_pt * scale).round() as usize).clamp(1, MAX_TEXTURE_SIDE);
    let height = ((height_pt * scale).round() as usize).clamp(1, MAX_TEXTURE_SIDE);
    (width as f32 / width_pt, [width, height])
}

/// Factor by which the desired screen resolution may exceed the ink texture's
/// resolution before committed ink is drawn as vector meshes instead of the
/// (too coarse) texture.
const VECTOR_INK_FACTOR: f32 = 1.4;

/// Whether committed ink should be drawn live as vector meshes instead of
/// from the retained ink texture.
///
/// The ink texture is capped at [`MAX_TEXTURE_SIDE`] / [`MAX_TEXTURE_PIXELS`]
/// pixels per page, so at deep zoom its resolution stays far below the displayed
/// resolution and strokes would look blurry/pixelated. When the desired screen
/// resolution (`desired_scale` = zoom × pixels_per_point, physical pixels per
/// page point) is more than 1.4× the texture's scale, the page's visible
/// strokes are painted as `stroke_outline` triangulations (crisp at any zoom).
/// At normal zoom the texture stays in use for performance.
pub fn should_use_vector_ink(texture_scale: f32, desired_scale: f32) -> bool {
    !texture_scale.is_finite()
        || !desired_scale.is_finite()
        || desired_scale > texture_scale * VECTOR_INK_FACTOR
}

/// Converts a page-space box to a clamped pixel rectangle `(x, y, w, h)` inside
/// the texture, or `None` when it is empty.
fn dirty_pixel_rect(
    bbox: (f32, f32, f32, f32),
    scale: f32,
    size_px: [usize; 2],
) -> Option<(usize, usize, usize, usize)> {
    let pad = DIRTY_PAD_PX as f32;
    let x0 = (bbox.0 * scale - pad).floor().max(0.0) as usize;
    let y0 = (bbox.1 * scale - pad).floor().max(0.0) as usize;
    let x1 = ((bbox.2 * scale + pad).ceil() as i64).clamp(0, size_px[0] as i64) as usize;
    let y1 = ((bbox.3 * scale + pad).ceil() as i64).clamp(0, size_px[1] as i64) as usize;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((x0, y0, x1 - x0, y1 - y0))
}

/// One committed stroke as currently rasterized into a layer.
struct DrawnStroke {
    key: StrokeKey,
    bbox: (f32, f32, f32, f32),
}

/// Rasterized ink texture of one page.
pub struct InkLayer {
    page: usize,
    page_size: PageSize,
    /// Texture pixels per page point.
    scale: f32,
    /// Texture dimensions in pixels.
    size_px: [usize; 2],
    texture: egui::TextureHandle,
    drawn: HashMap<StrokeId, DrawnStroke>,
    resources: Resources,
    /// Dark-mode rendering: near-black ink is drawn light so handwriting stays
    /// readable on the inverted dark page.
    dark: bool,
}

/// Converts an ink colour for dark mode: **achromatic** (black / grey)
/// strokes are inverted to light (so handwriting stays readable on the
/// inverted dark page); coloured strokes are kept as they are.
pub fn dark_ink_color(color: pdfnotes_ink::Rgba8) -> pdfnotes_ink::Rgba8 {
    if !is_neutral(color) {
        return color;
    }
    pdfnotes_ink::Rgba8::new(255 - color.r, 255 - color.g, 255 - color.b, color.a)
}

/// Whether a colour is a neutral (grey-scale) colour: its channels are close
/// to each other. Black pen ink is neutral, red/green/blue/purple are not.
fn is_neutral(color: pdfnotes_ink::Rgba8) -> bool {
    const NEUTRAL_SPREAD: u8 = 36;
    let max = color.r.max(color.g).max(color.b);
    let min = color.r.min(color.g).min(color.b);
    max - min <= NEUTRAL_SPREAD
}

impl InkLayer {
    /// Creates a layer for `page`, rasterizing all its strokes at
    /// `desired_scale` (clamped by [`fit_scale`]).
    pub fn new(
        ctx: &egui::Context,
        page: usize,
        page_size: PageSize,
        desired_scale: f32,
        all_strokes: &[Stroke],
        dark: bool,
    ) -> Self {
        let (scale, size_px) = fit_scale(page_size, desired_scale);
        let mut resources = Resources::default();
        let page_strokes: Vec<&Stroke> = all_strokes
            .iter()
            .filter(|stroke| stroke.page == page)
            .collect();
        let pixmap = render_pixmap(
            size_px,
            Affine::scale(f64::from(scale)),
            &page_strokes,
            &mut resources,
            dark,
        );
        let image = egui::ColorImage::from_rgba_premultiplied(size_px, pixmap.data_as_u8_slice());
        let texture = ctx.load_texture("ink-layer", image, egui::TextureOptions::LINEAR);

        let drawn = page_strokes
            .iter()
            .map(|stroke| {
                (
                    stroke.id,
                    DrawnStroke {
                        key: stroke_key(stroke),
                        bbox: stroke_bbox(stroke),
                    },
                )
            })
            .collect();

        Self {
            page,
            page_size,
            scale,
            size_px,
            texture,
            drawn,
            resources,
            dark,
        }
    }

    /// Whether this layer was rendered for dark mode.
    pub fn is_dark(&self) -> bool {
        self.dark
    }

    /// Texture pixels per page point.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The egui texture holding the rasterized ink (premultiplied alpha).
    pub fn texture_id(&self) -> egui::TextureId {
        self.texture.id()
    }

    /// Page size this layer was created for.
    pub fn page_size(&self) -> PageSize {
        self.page_size
    }

    /// Brings the texture up to date with the current strokes.
    ///
    /// Cheap no-op when nothing changed; otherwise only the dirty region of the
    /// changed strokes is re-rasterized and uploaded (or the whole page for a
    /// large or full-page change).
    pub fn sync(&mut self, all_strokes: &[Stroke]) {
        // Fast path: same number of strokes on the page and every one matches
        // the already rasterized signature.
        let page_count = all_strokes
            .iter()
            .filter(|stroke| stroke.page == self.page)
            .count();
        if page_count == self.drawn.len() {
            let unchanged = all_strokes
                .iter()
                .filter(|stroke| stroke.page == self.page)
                .all(|stroke| {
                    self.drawn
                        .get(&stroke.id)
                        .is_some_and(|existing| existing.key == stroke_key(stroke))
                });
            if unchanged {
                return;
            }
        }

        // Build the new set of page strokes and the union of changed regions.
        let mut next: HashMap<StrokeId, DrawnStroke> = HashMap::with_capacity(page_count);
        let mut dirty: Option<(f32, f32, f32, f32)> = None;
        for stroke in all_strokes.iter().filter(|stroke| stroke.page == self.page) {
            let key = stroke_key(stroke);
            if let Some(existing) = self.drawn.get(&stroke.id)
                && existing.key == key
            {
                next.insert(
                    stroke.id,
                    DrawnStroke {
                        key,
                        bbox: existing.bbox,
                    },
                );
                continue;
            }
            let bbox = stroke_bbox(stroke);
            if let Some(existing) = self.drawn.get(&stroke.id) {
                dirty = union_box(dirty, existing.bbox);
            }
            dirty = union_box(dirty, bbox);
            next.insert(stroke.id, DrawnStroke { key, bbox });
        }
        for (id, existing) in &self.drawn {
            if !next.contains_key(id) {
                dirty = union_box(dirty, existing.bbox);
            }
        }

        let Some(dirty) = dirty else {
            self.drawn = next;
            return;
        };

        let rect = dirty_pixel_rect(dirty, self.scale, self.size_px);
        let total_pixels = self.size_px[0] * self.size_px[1];
        let full = match rect {
            None => false,
            Some((_, _, width, height)) => {
                (width * height) as f32 > total_pixels as f32 * FULL_REBUILD_SHARE
            }
        };

        if full || rect.is_none() {
            // Re-render the whole page.
            let page_strokes: Vec<&Stroke> = all_strokes
                .iter()
                .filter(|stroke| stroke.page == self.page)
                .collect();
            let pixmap = render_pixmap(
                self.size_px,
                Affine::scale(f64::from(self.scale)),
                &page_strokes,
                &mut self.resources,
                self.dark,
            );
            let image =
                egui::ColorImage::from_rgba_premultiplied(self.size_px, pixmap.data_as_u8_slice());
            self.texture.set(image, egui::TextureOptions::LINEAR);
        } else if let Some((x0, y0, width, height)) = rect {
            // Re-render only the dirty region, from the strokes that touch it.
            let page_strokes: Vec<&Stroke> = all_strokes
                .iter()
                .filter(|stroke| stroke.page == self.page)
                .filter(|stroke| {
                    next.get(&stroke.id).is_some_and(|drawn| {
                        drawn.bbox.2 >= dirty.0
                            && drawn.bbox.0 <= dirty.2
                            && drawn.bbox.3 >= dirty.1
                            && drawn.bbox.1 <= dirty.3
                    })
                })
                .collect();
            let transform = Affine::translate((-(x0 as f64), -(y0 as f64)))
                * Affine::scale(f64::from(self.scale));
            let pixmap = render_pixmap(
                [width, height],
                transform,
                &page_strokes,
                &mut self.resources,
                self.dark,
            );
            let image = egui::ColorImage::from_rgba_premultiplied(
                [width, height],
                pixmap.data_as_u8_slice(),
            );
            self.texture
                .set_partial([x0, y0], image, egui::TextureOptions::LINEAR);
        }

        self.drawn = next;
    }
}

/// Rasterizes `strokes` (page coordinates, nonzero winding fill) into a
/// transparent pixmap of `size_px` pixels using `transform` (page pt -> px).
fn render_pixmap(
    size_px: [usize; 2],
    transform: Affine,
    strokes: &[&Stroke],
    resources: &mut Resources,
    dark: bool,
) -> Pixmap {
    let width = size_px[0].clamp(1, u16::MAX as usize) as u16;
    let height = size_px[1].clamp(1, u16::MAX as usize) as u16;
    let mut render_ctx = RenderContext::new(width, height);
    render_ctx.set_fill_rule(Fill::NonZero);
    render_ctx.set_transform(transform);
    for stroke in strokes {
        let polygon = stroke_fill_path(stroke);
        if polygon.len() < 3 {
            continue;
        }
        let color = if dark {
            dark_ink_color(stroke.style.color)
        } else {
            stroke.style.color
        };
        render_ctx.set_paint(Color::from_rgba8(color.r, color.g, color.b, color.a));
        render_ctx.fill_path(&polygon_path(&polygon));
    }
    render_ctx.flush();
    let mut pixmap = Pixmap::new(width, height);
    render_ctx.render(&mut pixmap, resources);
    pixmap
}

/// Converts a polygon of page points into a closed `BezPath`.
fn polygon_path(polygon: &[InkPoint]) -> BezPath {
    let mut path = BezPath::new();
    path.move_to(Point::new(f64::from(polygon[0].x), f64::from(polygon[0].y)));
    for point in &polygon[1..] {
        path.line_to(Point::new(f64::from(point.x), f64::from(point.y)));
    }
    path.close_path();
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfnotes_ink::StrokeStyle;

    fn page() -> PageSize {
        PageSize::new(595.276, 841.89).unwrap()
    }

    fn stroke(id: u64, x: f32, y: f32) -> Stroke {
        Stroke {
            id: StrokeId::new(id),
            page: 0,
            style: StrokeStyle::PEN,
            points: vec![
                InkPoint::new(x, y),
                InkPoint::new(x + 40.0, y + 5.0),
                InkPoint::new(x + 80.0, y),
            ],
            pressures: Vec::new(),
            sharp: false,
        }
    }

    #[test]
    fn fit_scale_respects_limits() {
        let (scale, size) = fit_scale(page(), 3.7);
        assert!(size[0] <= MAX_TEXTURE_SIDE && size[1] <= MAX_TEXTURE_SIDE);
        assert!(size[0] * size[1] <= MAX_TEXTURE_PIXELS);
        assert!((size[0] as f32 / page().width_pt() - scale).abs() < 1e-3);

        // Absurdly large page gets clamped instead of allocating a huge texture.
        let huge = PageSize::new(5000.0, 5000.0).unwrap();
        let (scale, size) = fit_scale(huge, 4.0);
        assert!(size[0] <= MAX_TEXTURE_SIDE && size[1] <= MAX_TEXTURE_SIDE);
        assert!(size[0] * size[1] <= MAX_TEXTURE_PIXELS);
        assert!(scale > 0.0 && scale < 4.0);
    }

    #[test]
    fn vector_ink_kicks_in_when_the_texture_is_too_coarse() {
        // Normal zoom: the texture resolution matches what the screen wants.
        assert!(!should_use_vector_ink(2.0, 2.0));
        assert!(!should_use_vector_ink(2.0, 2.8)); // up to 1.4x is fine
        // Deep zoom: the texture is capped at ~2048 px (A4: ~3.4 px/pt), the
        // screen wants zoom 8 * ppp 2 = 16 px/pt -> way beyond 1.4x.
        let (texture_scale, _) = fit_scale(page(), 16.0);
        assert!(texture_scale < 4.0, "{texture_scale}");
        assert!(should_use_vector_ink(texture_scale, 16.0));
        // Just past the 1.4 factor threshold.
        assert!(should_use_vector_ink(2.0, 2.81));
        // Non-finite values fall back to the crisp vector path.
        assert!(should_use_vector_ink(f32::NAN, 2.0));
        assert!(should_use_vector_ink(2.0, f32::INFINITY));
    }

    #[test]
    fn dirty_rect_is_padded_and_clamped() {
        let rect = dirty_pixel_rect((-5.0, -5.0, 100.0, 50.0), 2.0, [1000, 1000]).unwrap();
        assert_eq!(rect.0, 0);
        assert_eq!(rect.1, 0);
        assert!(rect.2 >= 200 && rect.3 >= 100);
        // Off-page box yields no rect.
        assert_eq!(
            dirty_pixel_rect((600.0, 900.0, 700.0, 950.0), 2.0, [1000, 1000]),
            None
        );
    }

    #[test]
    fn layer_creates_and_updates_its_texture_incrementally() {
        let ctx = egui::Context::default();
        let mut strokes = vec![stroke(1, 20.0, 30.0)];
        let mut layer = InkLayer::new(&ctx, 0, page(), 2.0, &strokes, false);
        let size = layer.texture.size();
        assert_eq!(layer.texture.size(), size);

        // Adding a stroke updates the same texture (no resize) and keeps working.
        strokes.push(stroke(2, 60.0, 120.0));
        layer.sync(&strokes);
        assert_eq!(layer.texture.size(), size);

        // Unchanged sync is a no-op.
        layer.sync(&strokes);
        assert_eq!(layer.texture.size(), size);

        // Removing and editing strokes is handled (partial or full rebuild).
        strokes[0].points.push(InkPoint::new(100.0, 10.0));
        layer.sync(&strokes);
        strokes.pop();
        layer.sync(&strokes);
        assert_eq!(layer.texture.size(), size);

        // Clearing everything leaves an empty layer.
        strokes.clear();
        layer.sync(&strokes);
        assert_eq!(layer.texture.size(), size);
    }
}

#[cfg(test)]
mod dark_tests {
    use super::*;

    fn c(r: u8, g: u8, b: u8) -> pdfnotes_ink::Rgba8 {
        pdfnotes_ink::Rgba8::new(r, g, b, 255)
    }

    #[test]
    fn black_ink_becomes_white_in_dark_mode() {
        assert_eq!(dark_ink_color(c(26, 26, 26)), c(229, 229, 229));
        assert_eq!(dark_ink_color(c(0, 0, 0)), c(255, 255, 255));
    }

    #[test]
    fn light_and_bright_colours_stay_unchanged() {
        // Yellow highlighter, red and green pen colours are bright enough.
        assert_eq!(dark_ink_color(c(255, 224, 77)), c(255, 224, 77));
        assert_eq!(dark_ink_color(c(206, 46, 46)), c(206, 46, 46));
        assert_eq!(dark_ink_color(c(38, 150, 74)), c(38, 150, 74));
        // Alpha is preserved when inverting.
        let inverted = dark_ink_color(pdfnotes_ink::Rgba8::new(20, 20, 20, 120));
        assert_eq!(
            (inverted.r, inverted.g, inverted.b, inverted.a),
            (235, 235, 235, 120)
        );
    }

    #[test]
    fn grey_tones_are_inverted() {
        assert_eq!(dark_ink_color(c(128, 128, 128)), c(127, 127, 127));
        assert_eq!(dark_ink_color(c(60, 60, 60)), c(195, 195, 195));
        // Dark grey with a tiny tint is still neutral.
        assert_eq!(dark_ink_color(c(40, 44, 42)), c(215, 211, 213));
    }
}
