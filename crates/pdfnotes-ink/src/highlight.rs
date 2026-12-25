//! Snapping highlighter strokes to text lines.
//!
//! GoodNotes-style highlighting: when a highlighter stroke is drawn over text
//! it is aligned with the text line instead of staying a free, wobbly stroke.
//! The page's text line boxes ([`pdfnotes_core::TextLine`], extracted from the
//! PDF's text operators by `pdfnotes-render`) are fed to the canvas via
//! [`crate::InkCanvas::set_text_lines`]; on release the committed highlighter
//! stroke is replaced by one straight highlight per touched line, centred on
//! the line and spanning its text extent plus a small margin.
//!
//! This is a snapping heuristic based on line boxes: the highlighter follows a
//! line when the drawn stroke passes within reach of the line's box (the text
//! height plus half the highlighter width). Strokes that do not touch any text
//! line stay free. Pages without text (e.g. scans/images) are unaffected.

use pdfnotes_core::TextLine;

use crate::geometry::InkPoint;
use crate::stroke::{Stroke, StrokeKind};

/// Margin in PDF points added left and right of the text line extent when a
/// highlighter is snapped to it.
pub const HIGHLIGHT_LINE_PAD_PT: f32 = 2.0;
/// Spacing (PDF points) of the samples used to test whether a stroke passes
/// near a text line (diagonals are tested along their whole path).
const SAMPLE_STEP_PT: f32 = 1.5;
/// Minimum horizontal tolerance (PDF points) around a line's x extent.
const MIN_X_TOLERANCE_PT: f32 = 6.0;

/// Returns the snapped highlighter strokes for `stroke` against `lines`, or an
/// empty vector when the stroke does not hit any text line (or is not a
/// highlighter stroke).
///
/// Every touched text line produces one straight horizontal highlight stroke:
/// two points at the line's vertical centre (`TextLine::center_y`), spanning
/// the line's text extent (left edge minus [`HIGHLIGHT_LINE_PAD_PT`] to right
/// edge plus [`HIGHLIGHT_LINE_PAD_PT`]), with `sharp = true` (butt caps,
/// exactly the text width) and no pressures (the highlighter is
/// constant-width). The returned strokes keep `stroke`'s id, page and style;
/// the canvas assigns fresh ids to all but the first.
///
/// A line is touched when one of the stroke's samples lies within the line's
/// box expanded by the line's half height plus half the highlighter width
/// vertically and by three quarters of the line height horizontally (at least
/// [`MIN_X_TOLERANCE_PT`]), so starting slightly beside or above the line
/// still snaps. Result order: top line first, then left to right.
pub fn snap_highlighter_to_lines(stroke: &Stroke, lines: &[TextLine]) -> Vec<Stroke> {
    if stroke.style.kind != StrokeKind::Highlighter || stroke.points.is_empty() || lines.is_empty()
    {
        return Vec::new();
    }
    let samples = sample_polyline(&stroke.points, SAMPLE_STEP_PT);
    let half_width = stroke.style.width_pt * 0.5;

    let mut hit_lines: Vec<TextLine> = Vec::new();
    for line in lines {
        if line.width() <= 0.0 || line.height() <= 0.0 {
            continue;
        }
        let y_tolerance = line.height() * 0.5 + half_width;
        let x_tolerance = (line.height() * 0.75).max(MIN_X_TOLERANCE_PT);
        let touched = samples.iter().any(|point| {
            point.x >= line.x0 - x_tolerance
                && point.x <= line.x1 + x_tolerance
                && point.y >= line.y0 - y_tolerance
                && point.y <= line.y1 + y_tolerance
        });
        if touched {
            hit_lines.push(*line);
        }
    }
    if hit_lines.is_empty() {
        return Vec::new();
    }
    hit_lines.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    hit_lines
        .into_iter()
        .map(|line| {
            let centre_y = line.center_y();
            Stroke {
                id: stroke.id,
                page: stroke.page,
                style: stroke.style,
                points: vec![
                    InkPoint::new(line.x0 - HIGHLIGHT_LINE_PAD_PT, centre_y),
                    InkPoint::new(line.x1 + HIGHLIGHT_LINE_PAD_PT, centre_y),
                ],
                pressures: Vec::new(),
                sharp: true,
            }
        })
        .collect()
}

/// Samples a polyline densely (every `step` points along each segment, plus
/// all original vertices) so that distance tests along the path are reliable.
fn sample_polyline(points: &[InkPoint], step: f32) -> Vec<InkPoint> {
    let step = if step.is_finite() && step > 0.01 {
        step
    } else {
        1.0
    };
    let mut out = Vec::with_capacity(points.len() * 4);
    if points.is_empty() {
        return out;
    }
    out.push(points[0]);
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let length = dx.hypot(dy);
        if length <= step {
            out.push(b);
            continue;
        }
        let count = (length / step).ceil() as usize;
        for index in 1..count {
            let t = index as f32 / count as f32;
            out.push(InkPoint::new(a.x + dx * t, a.y + dy * t));
        }
        out.push(b);
    }
    out
}
