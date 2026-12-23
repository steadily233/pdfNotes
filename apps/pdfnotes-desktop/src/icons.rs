//! Minimalistic vector icons drawn with egui's painter.
//!
//! No icon font or image assets: every glyph is a handful of lines, circles
//! and polygons drawn into a normalized `[0, 1]²` box, so icons stay crisp at
//! any DPI and the binary stays small.

use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};
use pdfnotes_ink::{Rgba8, StrokeSize};

use crate::theme;

/// Size of one icon button in the floating toolbar.
const BUTTON_SIZE: f32 = 34.0;
/// Inset of the glyph inside its button.
const ICON_INSET: f32 = 8.0;

/// All icons available in the toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// Folder (open document).
    Open,
    /// Pen nib.
    Pen,
    /// Highlighter marker.
    Marker,
    /// Eraser.
    Eraser,
    /// Lasso loop.
    Lasso,
    /// Undo arrow.
    Undo,
    /// Redo arrow (mirrored undo).
    Redo,
    /// Trash can (delete selection).
    Trash,
    /// Chevron left (previous page).
    PrevPage,
    /// Chevron right (next page).
    NextPage,
    /// Minus (zoom out).
    Minus,
    /// Plus (zoom in).
    Plus,
    /// Double arrow (fit width).
    FitWidth,
    /// Filled dot in one of the three stroke sizes.
    SizeDot(StrokeSize),
}

/// A square icon button. `selected` renders it accent-filled; `enabled`
/// controls whether it is clickable (disabled icons are drawn faded).
/// Returns `true` when clicked.
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(vec2(BUTTON_SIZE, BUTTON_SIZE), egui::Sense::click());
    let hovered = enabled && response.hovered();
    let background = if selected && enabled {
        theme::ACCENT
    } else if hovered {
        theme::ACCENT_SOFT
    } else {
        Color32::TRANSPARENT
    };
    let color = if !enabled {
        theme::ICON_DISABLED
    } else if selected {
        theme::ICON_ACTIVE
    } else {
        theme::TEXT
    };
    {
        let painter = ui.painter();
        if background != Color32::TRANSPARENT {
            painter.rect_filled(rect, egui::CornerRadius::same(9), background);
        }
        draw_icon(painter, rect.shrink(ICON_INSET), icon, color);
    }
    let response = response.on_hover_text(tooltip);
    enabled && response.clicked()
}

/// A compact text button in the same style as [`icon_button`] (e.g. `100%`).
/// Returns `true` when clicked.
pub fn text_button(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> bool {
    let width = 44.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, BUTTON_SIZE), egui::Sense::click());
    let hovered = enabled && response.hovered();
    let background = if selected && enabled {
        theme::ACCENT
    } else if hovered {
        theme::ACCENT_SOFT
    } else {
        Color32::TRANSPARENT
    };
    let color = if !enabled {
        theme::ICON_DISABLED
    } else if selected {
        theme::ICON_ACTIVE
    } else {
        theme::TEXT
    };
    {
        let painter = ui.painter();
        if background != Color32::TRANSPARENT {
            painter.rect_filled(rect, egui::CornerRadius::same(9), background);
        }
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(12.0),
            color,
        );
    }
    let response = response.on_hover_text(tooltip);
    enabled && response.clicked()
}

/// A round colour swatch button. The swatch is filled with `color`; when
/// `selected` an accent ring is drawn around it. Returns `true` when clicked.
pub fn color_swatch_button(
    ui: &mut egui::Ui,
    color: Rgba8,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(vec2(BUTTON_SIZE - 6.0, BUTTON_SIZE), egui::Sense::click());
    let hovered = enabled && response.hovered();
    let center = rect.center();
    let radius = 9.0;
    {
        let painter = ui.painter();
        if hovered {
            painter.circle_filled(center, radius + 5.0, theme::ACCENT_SOFT);
        }
        let fill = egui::Color32::from_rgba_unmultiplied(color.r, color.g, color.b, color.a);
        painter.circle_filled(center, radius, fill);
        painter.circle_stroke(
            center,
            radius,
            Stroke::new(1.0, Color32::from_black_alpha(60)),
        );
        if selected {
            painter.circle_stroke(center, radius + 3.0, Stroke::new(2.0, theme::ACCENT));
        }
    }
    let response = response.on_hover_text(tooltip);
    enabled && response.clicked()
}

/// Draws `icon` into `rect` with the given color.
pub fn draw_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let stroke = Stroke::new(1.6, color);
    match icon {
        Icon::Open => {
            let points = vec![
                norm(rect, 0.08, 0.80),
                norm(rect, 0.08, 0.22),
                norm(rect, 0.40, 0.22),
                norm(rect, 0.50, 0.36),
                norm(rect, 0.92, 0.36),
                norm(rect, 0.92, 0.80),
            ];
            painter.add(Shape::closed_line(points, stroke));
        }
        Icon::Pen => {
            painter.line_segment(
                [norm(rect, 0.74, 0.24), norm(rect, 0.38, 0.60)],
                Stroke::new(2.0, color),
            );
            painter.line_segment(
                [norm(rect, 0.66, 0.18), norm(rect, 0.82, 0.34)],
                Stroke::new(1.8, color),
            );
            painter.add(Shape::convex_polygon(
                vec![
                    norm(rect, 0.18, 0.82),
                    norm(rect, 0.30, 0.66),
                    norm(rect, 0.44, 0.74),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Marker => {
            painter.line_segment(
                [norm(rect, 0.76, 0.22), norm(rect, 0.44, 0.54)],
                Stroke::new(3.2, color),
            );
            painter.add(Shape::convex_polygon(
                vec![
                    norm(rect, 0.16, 0.84),
                    norm(rect, 0.26, 0.64),
                    norm(rect, 0.40, 0.72),
                    norm(rect, 0.34, 0.86),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Eraser => {
            let outline = vec![
                norm(rect, 0.24, 0.64),
                norm(rect, 0.56, 0.26),
                norm(rect, 0.86, 0.50),
                norm(rect, 0.54, 0.84),
            ];
            painter.add(Shape::closed_line(outline, stroke));
            painter.line_segment([norm(rect, 0.40, 0.46), norm(rect, 0.70, 0.68)], stroke);
        }
        Icon::Lasso => {
            let center = norm(rect, 0.52, 0.44);
            let rx = rect.width() * 0.36;
            let ry = rect.height() * 0.30;
            let loop_points: Vec<Pos2> = (0..=24)
                .map(|step| {
                    let angle = step as f32 / 24.0 * std::f32::consts::TAU;
                    pos2(center.x + rx * angle.cos(), center.y + ry * angle.sin())
                })
                .collect();
            painter.add(Shape::line(loop_points, stroke));
            painter.line_segment([norm(rect, 0.30, 0.70), norm(rect, 0.22, 0.88)], stroke);
            painter.circle_filled(norm(rect, 0.22, 0.88), 1.4, color);
        }
        Icon::Undo | Icon::Redo => {
            draw_undo(painter, rect, color, matches!(icon, Icon::Redo));
        }
        Icon::Trash => {
            painter.line_segment([norm(rect, 0.18, 0.28), norm(rect, 0.82, 0.28)], stroke);
            painter.add(Shape::line(
                vec![
                    norm(rect, 0.40, 0.28),
                    norm(rect, 0.40, 0.18),
                    norm(rect, 0.60, 0.18),
                    norm(rect, 0.60, 0.28),
                ],
                stroke,
            ));
            painter.add(Shape::line(
                vec![
                    norm(rect, 0.28, 0.28),
                    norm(rect, 0.32, 0.86),
                    norm(rect, 0.68, 0.86),
                    norm(rect, 0.72, 0.28),
                ],
                stroke,
            ));
            painter.line_segment([norm(rect, 0.43, 0.42), norm(rect, 0.43, 0.72)], stroke);
            painter.line_segment([norm(rect, 0.57, 0.42), norm(rect, 0.57, 0.72)], stroke);
        }
        Icon::PrevPage | Icon::NextPage => {
            let flip = matches!(icon, Icon::NextPage);
            let x = |value: f32| if flip { 1.0 - value } else { value };
            painter.add(Shape::line(
                vec![
                    norm(rect, x(0.62), 0.22),
                    norm(rect, x(0.36), 0.50),
                    norm(rect, x(0.62), 0.78),
                ],
                Stroke::new(1.9, color),
            ));
        }
        Icon::Minus => {
            painter.line_segment([norm(rect, 0.22, 0.50), norm(rect, 0.78, 0.50)], stroke);
        }
        Icon::Plus => {
            painter.line_segment([norm(rect, 0.22, 0.50), norm(rect, 0.78, 0.50)], stroke);
            painter.line_segment([norm(rect, 0.50, 0.22), norm(rect, 0.50, 0.78)], stroke);
        }
        Icon::FitWidth => {
            painter.line_segment([norm(rect, 0.20, 0.50), norm(rect, 0.80, 0.50)], stroke);
            for (tip_x, direction) in [(0.20, 1.0), (0.80, -1.0)] {
                painter.line_segment(
                    [
                        norm(rect, tip_x, 0.50),
                        norm(rect, tip_x + direction * 0.16, 0.34),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [
                        norm(rect, tip_x, 0.50),
                        norm(rect, tip_x + direction * 0.16, 0.66),
                    ],
                    stroke,
                );
            }
        }
        Icon::SizeDot(size) => {
            let radius = match size {
                StrokeSize::Small => 2.5,
                StrokeSize::Medium => 4.0,
                StrokeSize::Large => 6.0,
            };
            painter.circle_filled(rect.center(), radius, color);
        }
    }
}

/// Corner arrow pointing left (`mirrored` points it right for redo), like a
/// "turn back" / "return" arrow.
fn draw_undo(painter: &Painter, rect: Rect, color: Color32, mirrored: bool) {
    let stroke = Stroke::new(1.8, color);
    let map = |point: Pos2| -> Pos2 {
        if mirrored {
            pos2(rect.min.x + rect.max.x - point.x, point.y)
        } else {
            point
        }
    };

    // Shaft: down on the right, turning left into the arrowhead.
    painter.add(Shape::line(
        vec![
            map(norm(rect, 0.74, 0.84)),
            map(norm(rect, 0.74, 0.46)),
            map(norm(rect, 0.24, 0.46)),
        ],
        stroke,
    ));
    let tip = map(norm(rect, 0.24, 0.46));
    painter.line_segment([tip, map(norm(rect, 0.42, 0.28))], stroke);
    painter.line_segment([tip, map(norm(rect, 0.42, 0.64))], stroke);
}

/// Maps normalized coordinates `(0..1, 0..1)` into `rect`.
fn norm(rect: Rect, x: f32, y: f32) -> Pos2 {
    rect.min + vec2(x * rect.width(), y * rect.height())
}
