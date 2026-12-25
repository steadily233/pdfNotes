//! Text line extraction from the page's content stream.
//!
//! hayro's interpreter delivers every shown glyph run to a [`Device`]. The
//! device below only records glyph geometry (inked outline box + advance box),
//! then groups the glyphs into lines.

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, RenderContent, SoftMask, interpret_page,
};
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::{BezPath, Point, Rect, Shape};
use pdfnotes_core::{Result, TextLine};

/// Glyphs further apart than this multiple of the line height start a new
/// line box (e.g. separate table columns on the same baseline).
const LINE_GAP_FACTOR: f32 = 2.5;
/// Minimum fraction of vertical overlap for two glyphs to be on the same line.
const LINE_OVERLAP_FRACTION: f32 = 0.4;

/// One recorded glyph in page points (top-left origin, y down).
#[derive(Debug, Clone)]
struct RawGlyph {
    /// Inked extent `(x0, y0, x1, y1)` from the glyph outline, if it has one.
    ink: Option<(f32, f32, f32, f32)>,
    /// Advance box `(x0, y0, x1, y1)` (glyph origin to the next glyph origin).
    advance: (f32, f32, f32, f32),
}

impl RawGlyph {
    /// The glyph's usable extent: the inked box if available, else the advance.
    fn extent(&self) -> (f32, f32, f32, f32) {
        self.ink.unwrap_or(self.advance)
    }
}

/// A device that collects glyph boxes instead of painting them.
struct TextCollector {
    glyphs: Vec<RawGlyph>,
}

impl<'a> Device<'a> for TextCollector {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }

    fn draw_glyph_run(&mut self, glyph_run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for positioned in glyph_run.glyphs() {
            // The glyph outline is in font units (1000 per em); `positioned`
            // maps it into text space, `props.transform` into page space (the
            // context was created with the page's display transform, so the
            // result is in page points, y down, top-left origin).
            let transform = props.transform * positioned.transform();
            let advance = match &**positioned {
                Glyph::Outline(outline) => outline.advance_width().unwrap_or(0.0),
                Glyph::Type3(type3) => type3.advance_width().unwrap_or(0.0),
            };
            let origin = transform * Point::new(0.0, 0.0);
            let end = transform * Point::new(f64::from(advance), 0.0);
            let advance = (
                origin.x.min(end.x) as f32,
                origin.y.min(end.y) as f32,
                origin.x.max(end.x) as f32,
                origin.y.max(end.y) as f32,
            );
            let ink = match &**positioned {
                Glyph::Outline(outline) => {
                    let bbox = (transform * outline.outline()).bounding_box();
                    if bbox.width() > 0.0 || bbox.height() > 0.0 {
                        Some((
                            bbox.x0 as f32,
                            bbox.y0 as f32,
                            bbox.x1 as f32,
                            bbox.y1 as f32,
                        ))
                    } else {
                        None
                    }
                }
                Glyph::Type3(_) => {
                    // Type 3 glyphs have no outline available here: approximate
                    // their height from the transform's vertical scale.
                    let y_scale = transform.as_coeffs()[3].abs();
                    let height = (y_scale * 1000.0 * 0.7) as f32;
                    let top = advance.1 - height;
                    Some((advance.0, top, advance.2, advance.3))
                }
            };
            if ink.is_none() && glyph_is_space(&positioned.as_unicode()) {
                // Whitespace: it only advances the pen (captured by the
                // neighbouring glyphs' advance boxes).
                continue;
            }
            if ink.is_none() && advance.2 <= advance.0 {
                // Invisible, zero-width glyph (e.g. a placeholder): ignore.
                continue;
            }
            self.glyphs.push(RawGlyph { ink, advance });
        }
    }

    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// Whether the unicode text of a glyph is whitespace only.
fn glyph_is_space(unicode: &Option<BfString>) -> bool {
    match unicode {
        None => false,
        Some(BfString::Char(c)) => c.is_whitespace(),
        Some(BfString::String(s)) => s.chars().all(char::is_whitespace),
    }
}

/// Grouping state of one text line while glyphs are inserted.
struct LineAccumulator {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl LineAccumulator {
    fn from_glyph(glyph: &RawGlyph) -> Self {
        let (x0, y0, x1, y1) = glyph.extent();
        Self { x0, y0, x1, y1 }
    }

    fn add(&mut self, glyph: &RawGlyph) {
        let (x0, y0, x1, y1) = glyph.extent();
        self.x0 = self.x0.min(x0);
        self.y0 = self.y0.min(y0);
        self.x1 = self.x1.max(x1);
        self.y1 = self.y1.max(y1);
    }

    /// Also grow the horizontal extent to the advance box (the advance end
    /// sits slightly past the inked edge of the last glyph).
    fn add_advance(&mut self, glyph: &RawGlyph) {
        self.x0 = self.x0.min(glyph.advance.0);
        self.x1 = self.x1.max(glyph.advance.2);
    }

    fn height(&self) -> f32 {
        (self.y1 - self.y0).max(0.1)
    }

    /// Horizontal distance to the line box (`0` when inside its x range).
    fn x_gap(&self, x0: f32, x1: f32) -> f32 {
        (self.x0 - x1).max(x0 - self.x1).max(0.0)
    }
}

/// Extracts the text lines of a page, in page points (top-left origin, y down),
/// sorted top to bottom and then left to right.
pub(crate) fn collect_text_lines(page: &Page<'_>) -> Result<Vec<TextLine>> {
    let cache = InterpreterCache::new();
    let settings = InterpreterSettings {
        render_content: RenderContent::PAGE,
        ..InterpreterSettings::default()
    };
    let (width, height) = page.render_dimensions();
    let transform = page.initial_transform(true).to_kurbo();
    let mut ctx = Context::new(
        transform,
        Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
        &cache,
        page.xref(),
        settings,
    );
    let mut collector = TextCollector { glyphs: Vec::new() };
    interpret_page(page, &mut ctx, &mut collector);

    Ok(group_into_lines(&collector.glyphs))
}

/// Groups glyphs into text line boxes.
fn group_into_lines(glyphs: &[RawGlyph]) -> Vec<TextLine> {
    // Sort top to bottom by the glyph's advance-box bottom (the text baseline
    // for horizontal text — all glyphs of a line share it, regardless of
    // ascenders/descenders), then left to right.
    let mut ordered: Vec<&RawGlyph> = glyphs.iter().collect();
    ordered.sort_by(|a, b| {
        a.advance
            .3
            .total_cmp(&b.advance.3)
            .then(a.advance.0.total_cmp(&b.advance.0))
    });

    let mut lines: Vec<LineAccumulator> = Vec::new();
    for glyph in ordered {
        let (gx0, gy0, gx1, gy1) = glyph.extent();
        let gheight = (gy1 - gy0).max(0.1);
        let gcenter = (gy0 + gy1) * 0.5;

        // Find the horizontally nearest line whose vertical band overlaps this
        // glyph's.
        let mut best: Option<(usize, f32)> = None;
        for (index, line) in lines.iter().enumerate() {
            let overlap = line.y1.min(gy1) - line.y0.max(gy0);
            let min_height = line.height().min(gheight);
            let centre_inside =
                gcenter >= line.y0 - min_height * 0.25 && gcenter <= line.y1 + min_height * 0.25;
            if overlap < min_height * LINE_OVERLAP_FRACTION && !centre_inside {
                continue;
            }
            let gap = line.x_gap(gx0, gx1);
            if best.is_none_or(|(_, best_gap)| gap < best_gap) {
                best = Some((index, gap));
            }
        }

        match best {
            Some((index, gap)) if gap <= lines[index].height().max(gheight) * LINE_GAP_FACTOR => {
                let line = &mut lines[index];
                line.add(glyph);
                line.add_advance(glyph);
            }
            _ => {
                let mut line = LineAccumulator::from_glyph(glyph);
                line.add_advance(glyph);
                lines.push(line);
            }
        }
    }

    let mut result: Vec<TextLine> = lines
        .into_iter()
        .filter(|line| line.x1 > line.x0 && line.y1 > line.y0)
        .map(|line| TextLine::new(line.x0, line.y0, line.x1, line.y1))
        .collect();
    result.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    result
}
