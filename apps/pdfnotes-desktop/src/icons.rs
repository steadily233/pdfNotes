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
    /// Notebook with a plus (create a new notebook).
    NewNotebook,
    /// Two columns (toggle split screen).
    SplitView,
    /// Pen nib.
    Pen,
    /// Technical fineliner: fine straight nib (constant-width pen).
    FocusedPen,
    /// Highlighter marker.
    Marker,
    /// Eraser.
    Eraser,
    /// Lasso loop.
    Lasso,
    /// Shape picker: rectangle.
    ShapeRectangle,
    /// Shape picker: ellipse.
    ShapeEllipse,
    /// Shape picker: line.
    ShapeLine,
    /// Shape picker: arrow.
    ShapeArrow,
    /// Shape tool icon for the given shape kind.
    Shape(pdfnotes_ink::ShapeKind),
    /// Undo arrow.
    Undo,
    /// Redo arrow (mirrored undo).
    Redo,
    /// Trash can (delete selection).
    Trash,
    /// Page with a plus (insert a new page).
    AddPage,
    /// Page with a minus (delete the current page).
    DeletePage,
    /// Arrow up (move the page up in the list).
    MoveUp,
    /// Arrow down (move the page down in the list).
    MoveDown,
    /// Gear (settings menu).
    Settings,
    /// Tray with an up arrow (export).
    Export,
    /// Picture frame with mountains (insert image).
    Image,
    /// Sidebar layout icon (toggle the page sidebar).
    Sidebar,
    /// Colour wheel (free colour picker).
    ColorPicker,
    /// Grid of pages (page overview overlay).
    PageOverlay,
    /// Document page (a PDF file row in the file sidebar).
    File,
    /// Arrow pointing up out of a folder (parent folder in the file sidebar).
    Up,
    /// Empty page (blank page template).
    PageBlank,
    /// Squared page (grid page template).
    PageGrid,
    /// Ruled page (ruled page template).
    PageRuled,
    /// Dotted page (dotted page template).
    PageDotted,
    /// Isometric page (isometric page template).
    PageIsometric,
    /// Hexagonal page (hexagonal page template).
    PageHexagonal,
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
    let p = theme::c(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(vec2(BUTTON_SIZE, BUTTON_SIZE), egui::Sense::click());
    let hovered = enabled && response.hovered();
    let background = if selected && enabled {
        p.accent
    } else if hovered {
        p.accent_soft
    } else {
        Color32::TRANSPARENT
    };
    let color = if !enabled {
        p.icon_disabled
    } else if selected {
        p.icon_active
    } else {
        p.text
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

/// A small square icon button for tight rows (the page sidebar actions):
/// same look as [`icon_button`] at 20 x 20 px with an 4 px icon inset.
/// Returns `true` when clicked.
pub fn icon_button_small(ui: &mut egui::Ui, icon: Icon, enabled: bool, tooltip: &str) -> bool {
    const SIZE: f32 = 20.0;
    let p = theme::c(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(SIZE, SIZE), egui::Sense::click());
    let hovered = enabled && response.hovered();
    let color = if !enabled { p.icon_disabled } else { p.text };
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, egui::CornerRadius::same(5), p.accent_soft);
    }
    draw_icon(painter, rect.shrink(4.0), icon, color);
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
    let p = theme::c(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(vec2(BUTTON_SIZE - 6.0, BUTTON_SIZE), egui::Sense::click());
    let hovered = enabled && response.hovered();
    let center = rect.center();
    let radius = 9.0;
    {
        let painter = ui.painter();
        if hovered {
            painter.circle_filled(center, radius + 5.0, p.accent_soft);
        }
        let fill = egui::Color32::from_rgba_unmultiplied(color.r, color.g, color.b, color.a);
        painter.circle_filled(center, radius, fill);
        painter.circle_stroke(
            center,
            radius,
            Stroke::new(1.0_f32, Color32::from_black_alpha(60)),
        );
        if selected {
            painter.circle_stroke(center, radius + 3.0, Stroke::new(2.0_f32, p.accent));
        }
    }
    let response = response.on_hover_text(tooltip);
    enabled && response.clicked()
}

/// A full-width row for popover menus: icon on the left, label text next to
/// it. Returns `true` when clicked.
pub fn menu_item(ui: &mut egui::Ui, icon: Icon, label: &str, enabled: bool) -> bool {
    let p = theme::c(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(220.0, 36.0), egui::Sense::click());
    let hovered = enabled && response.hovered();
    let color = if enabled { p.text } else { p.icon_disabled };
    {
        let painter = ui.painter();
        if hovered {
            painter.rect_filled(rect, egui::CornerRadius::same(8), p.accent_soft);
        }
        let icon_rect =
            Rect::from_center_size(pos2(rect.min.x + 18.0, rect.center().y), vec2(18.0, 18.0));
        draw_icon(painter, icon_rect, icon, color);
        painter.text(
            pos2(rect.min.x + 38.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(13.5),
            color,
        );
    }
    enabled && response.clicked()
}

/// Draws `icon` into `rect` with the given color.
pub fn draw_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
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
        Icon::NewNotebook => {
            painter.add(Shape::closed_line(
                vec![
                    norm(rect, 0.24, 0.12),
                    norm(rect, 0.80, 0.12),
                    norm(rect, 0.80, 0.88),
                    norm(rect, 0.24, 0.88),
                ],
                stroke,
            ));
            painter.line_segment([norm(rect, 0.38, 0.12), norm(rect, 0.38, 0.88)], stroke);
            painter.line_segment([norm(rect, 0.48, 0.52), norm(rect, 0.72, 0.52)], stroke);
            painter.line_segment([norm(rect, 0.60, 0.40), norm(rect, 0.60, 0.64)], stroke);
        }
        Icon::SplitView => {
            let left = Rect::from_min_max(norm(rect, 0.12, 0.16), norm(rect, 0.46, 0.84));
            let right = Rect::from_min_max(norm(rect, 0.54, 0.16), norm(rect, 0.88, 0.84));
            painter.rect_stroke(
                left,
                egui::CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.rect_stroke(
                right,
                egui::CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Middle,
            );
        }
        Icon::ShapeRectangle => {
            let box_rect = Rect::from_min_max(norm(rect, 0.16, 0.26), norm(rect, 0.84, 0.74));
            painter.rect_stroke(
                box_rect,
                egui::CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Middle,
            );
        }
        Icon::ShapeEllipse => {
            let center = norm(rect, 0.50, 0.50);
            let points: Vec<Pos2> = (0..=24)
                .map(|step| {
                    let angle = std::f32::consts::TAU * step as f32 / 24.0;
                    pos2(
                        center.x + rect.width() * 0.34 * angle.cos(),
                        center.y + rect.height() * 0.26 * angle.sin(),
                    )
                })
                .collect();
            painter.add(Shape::line(points, stroke));
        }
        Icon::ShapeLine => {
            painter.line_segment([norm(rect, 0.16, 0.78), norm(rect, 0.84, 0.22)], stroke);
        }
        Icon::ShapeArrow => {
            painter.line_segment([norm(rect, 0.16, 0.78), norm(rect, 0.82, 0.22)], stroke);
            painter.line_segment([norm(rect, 0.82, 0.22), norm(rect, 0.60, 0.24)], stroke);
            painter.line_segment([norm(rect, 0.82, 0.22), norm(rect, 0.78, 0.46)], stroke);
        }
        Icon::Shape(kind) => {
            // Delegates to the dedicated per-kind icon.
            let icon = match kind {
                pdfnotes_ink::ShapeKind::Rectangle => Icon::ShapeRectangle,
                pdfnotes_ink::ShapeKind::Ellipse => Icon::ShapeEllipse,
                pdfnotes_ink::ShapeKind::Line => Icon::ShapeLine,
                pdfnotes_ink::ShapeKind::Arrow => Icon::ShapeArrow,
            };
            draw_icon(painter, rect, icon, color);
        }
        Icon::FocusedPen => {
            // Fine technical pen: slim barrel + straight needle tip.
            painter.line_segment(
                [norm(rect, 0.62, 0.28), norm(rect, 0.42, 0.50)],
                Stroke::new(2.6_f32, color),
            );
            painter.line_segment(
                [norm(rect, 0.68, 0.34), norm(rect, 0.76, 0.42)],
                Stroke::new(1.4_f32, color),
            );
            painter.add(Shape::line(
                vec![norm(rect, 0.42, 0.50), norm(rect, 0.20, 0.82)],
                Stroke::new(1.6_f32, color),
            ));
            // Small nib tip dot.
            painter.circle_filled(norm(rect, 0.20, 0.82), 1.6, color);
        }
        Icon::Pen => {
            painter.line_segment(
                [norm(rect, 0.74, 0.24), norm(rect, 0.38, 0.60)],
                Stroke::new(2.0_f32, color),
            );
            painter.line_segment(
                [norm(rect, 0.66, 0.18), norm(rect, 0.82, 0.34)],
                Stroke::new(1.8_f32, color),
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
                Stroke::new(3.2_f32, color),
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
        Icon::MoveUp => {
            // A simple upward arrow with a shaft.
            painter.line_segment([norm(rect, 0.50, 0.82), norm(rect, 0.50, 0.20)], stroke);
            painter.add(Shape::line(
                vec![
                    norm(rect, 0.26, 0.44),
                    norm(rect, 0.50, 0.20),
                    norm(rect, 0.74, 0.44),
                ],
                stroke,
            ));
        }
        Icon::MoveDown => {
            painter.line_segment([norm(rect, 0.50, 0.18), norm(rect, 0.50, 0.80)], stroke);
            painter.add(Shape::line(
                vec![
                    norm(rect, 0.26, 0.56),
                    norm(rect, 0.50, 0.80),
                    norm(rect, 0.74, 0.56),
                ],
                stroke,
            ));
        }
        Icon::DeletePage => {
            // A small page with a minus badge at its leader corner.
            let page = Rect::from_min_max(norm(rect, 0.24, 0.14), norm(rect, 0.68, 0.80));
            painter.rect_stroke(
                page,
                egui::CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.line_segment(
                [norm(rect, 0.34, 0.30), norm(rect, 0.58, 0.30)],
                Stroke::new(1.1_f32, color),
            );
            painter.line_segment(
                [norm(rect, 0.34, 0.42), norm(rect, 0.58, 0.42)],
                Stroke::new(1.1_f32, color),
            );
            painter.line_segment([norm(rect, 0.54, 0.80), norm(rect, 0.86, 0.80)], stroke);
        }
        Icon::AddPage => {
            painter.add(Shape::closed_line(
                vec![
                    norm(rect, 0.26, 0.86),
                    norm(rect, 0.26, 0.16),
                    norm(rect, 0.62, 0.16),
                    norm(rect, 0.76, 0.30),
                    norm(rect, 0.76, 0.86),
                ],
                stroke,
            ));
            painter.line_segment([norm(rect, 0.36, 0.62), norm(rect, 0.66, 0.62)], stroke);
            painter.line_segment([norm(rect, 0.51, 0.47), norm(rect, 0.51, 0.77)], stroke);
        }
        Icon::ColorPicker => {
            // A colour wheel: a ring with three inner dots.
            painter.circle_stroke(rect.center(), rect.width() * 0.36, stroke);
            painter.circle_filled(norm(rect, 0.50, 0.28), 2.0, color);
            painter.circle_filled(norm(rect, 0.36, 0.60), 2.0, color);
            painter.circle_filled(norm(rect, 0.64, 0.60), 2.0, color);
        }
        Icon::PageOverlay => {
            // A 2x2 grid of page rectangles.
            for (x, y) in [(0.14, 0.14), (0.54, 0.14), (0.14, 0.54), (0.54, 0.54)] {
                let cell = Rect::from_min_max(norm(rect, x, y), norm(rect, x + 0.32, y + 0.32));
                painter.rect_stroke(
                    cell,
                    egui::CornerRadius::same(1),
                    stroke,
                    egui::StrokeKind::Middle,
                );
            }
        }
        Icon::Image => {
            let frame = Rect::from_min_max(norm(rect, 0.12, 0.20), norm(rect, 0.88, 0.80));
            painter.rect_stroke(
                frame,
                egui::CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Middle,
            );
            // Two mountain peaks and a sun.
            painter.add(Shape::line(
                vec![
                    norm(rect, 0.16, 0.74),
                    norm(rect, 0.40, 0.46),
                    norm(rect, 0.56, 0.62),
                    norm(rect, 0.68, 0.52),
                    norm(rect, 0.84, 0.74),
                ],
                Stroke::new(1.4_f32, color),
            ));
            painter.circle_filled(norm(rect, 0.72, 0.34), 2.1, color);
        }
        Icon::Export => {
            painter.line_segment([norm(rect, 0.18, 0.74), norm(rect, 0.18, 0.88)], stroke);
            painter.line_segment([norm(rect, 0.82, 0.74), norm(rect, 0.82, 0.88)], stroke);
            painter.line_segment([norm(rect, 0.18, 0.88), norm(rect, 0.82, 0.88)], stroke);
            painter.line_segment([norm(rect, 0.50, 0.70), norm(rect, 0.50, 0.16)], stroke);
            painter.line_segment([norm(rect, 0.50, 0.16), norm(rect, 0.30, 0.36)], stroke);
            painter.line_segment([norm(rect, 0.50, 0.16), norm(rect, 0.70, 0.36)], stroke);
        }
        Icon::Sidebar => {
            let frame = Rect::from_min_max(norm(rect, 0.10, 0.18), norm(rect, 0.90, 0.82));
            painter.rect_stroke(
                frame,
                egui::CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.line_segment([norm(rect, 0.36, 0.18), norm(rect, 0.36, 0.82)], stroke);
            for y in [0.36, 0.50, 0.64] {
                painter.line_segment(
                    [norm(rect, 0.17, y), norm(rect, 0.29, y)],
                    Stroke::new(1.2_f32, color),
                );
            }
        }
        Icon::File => {
            // A page with a folded corner and two text lines.
            let page = vec![
                norm(rect, 0.26, 0.10),
                norm(rect, 0.60, 0.10),
                norm(rect, 0.76, 0.26),
                norm(rect, 0.76, 0.90),
                norm(rect, 0.26, 0.90),
            ];
            painter.add(Shape::closed_line(page, stroke));
            painter.line_segment([norm(rect, 0.60, 0.10), norm(rect, 0.60, 0.26)], stroke);
            painter.line_segment([norm(rect, 0.60, 0.26), norm(rect, 0.76, 0.26)], stroke);
            painter.line_segment(
                [norm(rect, 0.36, 0.50), norm(rect, 0.66, 0.50)],
                Stroke::new(1.2_f32, color),
            );
            painter.line_segment(
                [norm(rect, 0.36, 0.64), norm(rect, 0.66, 0.64)],
                Stroke::new(1.2_f32, color),
            );
            painter.line_segment(
                [norm(rect, 0.36, 0.78), norm(rect, 0.56, 0.78)],
                Stroke::new(1.2_f32, color),
            );
        }
        Icon::Up => {
            painter.line_segment([norm(rect, 0.50, 0.84), norm(rect, 0.50, 0.18)], stroke);
            painter.add(Shape::line(
                vec![
                    norm(rect, 0.24, 0.44),
                    norm(rect, 0.50, 0.18),
                    norm(rect, 0.76, 0.44),
                ],
                stroke,
            ));
        }
        Icon::Settings => {
            painter.circle_stroke(rect.center(), rect.width() * 0.20, stroke);
            for spoke in 0..8 {
                let angle = std::f32::consts::TAU * spoke as f32 / 8.0;
                let (sin, cos) = angle.sin_cos();
                let inner =
                    rect.center() + vec2(cos * rect.width() * 0.28, sin * rect.height() * 0.28);
                let outer =
                    rect.center() + vec2(cos * rect.width() * 0.42, sin * rect.height() * 0.42);
                painter.line_segment([inner, outer], Stroke::new(1.5_f32, color));
            }
        }
        Icon::PageBlank
        | Icon::PageGrid
        | Icon::PageRuled
        | Icon::PageDotted
        | Icon::PageIsometric
        | Icon::PageHexagonal => {
            let page = Rect::from_min_max(norm(rect, 0.22, 0.12), norm(rect, 0.78, 0.88));
            painter.rect_stroke(
                page,
                egui::CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Middle,
            );
            let lines = Stroke::new(1.0_f32, color);
            match icon {
                Icon::PageGrid => {
                    for fraction in [0.38, 0.62] {
                        painter.line_segment(
                            [norm(rect, fraction, 0.12), norm(rect, fraction, 0.88)],
                            lines,
                        );
                    }
                    for fraction in [0.37, 0.63] {
                        painter.line_segment(
                            [norm(rect, 0.22, fraction), norm(rect, 0.78, fraction)],
                            lines,
                        );
                    }
                }
                Icon::PageRuled => {
                    for fraction in [0.32, 0.50, 0.68] {
                        painter.line_segment(
                            [norm(rect, 0.22, fraction), norm(rect, 0.78, fraction)],
                            lines,
                        );
                    }
                }
                Icon::PageDotted => {
                    for y in [0.32, 0.50, 0.68] {
                        for x in [0.38, 0.62] {
                            painter.circle_filled(norm(rect, x, y), 1.5, color);
                        }
                    }
                }
                Icon::PageIsometric => {
                    for offset in [0.0, 0.30, 0.60] {
                        painter.line_segment(
                            [
                                norm(rect, 0.22 + offset * 0.4, 0.88 - offset),
                                norm(rect, 0.60 + offset * 0.4, 0.88 - offset - 0.30),
                            ],
                            lines,
                        );
                    }
                    for offset in [0.0, 0.30, 0.60] {
                        painter.line_segment(
                            [
                                norm(rect, 0.22 + offset * 0.4, 0.30 + offset),
                                norm(rect, 0.60 + offset * 0.4, 0.60 + offset),
                            ],
                            lines,
                        );
                    }
                }
                Icon::PageHexagonal => {
                    for (cx, cy) in [(0.50, 0.36), (0.50, 0.64), (0.34, 0.50), (0.66, 0.50)] {
                        let vertices: Vec<Pos2> = (0..6)
                            .map(|index| {
                                let angle = std::f32::consts::TAU * index as f32 / 6.0
                                    - std::f32::consts::FRAC_PI_2;
                                pos2(
                                    rect.min.x
                                        + rect.width() * cx
                                        + rect.width() * 0.10 * angle.cos(),
                                    rect.min.y
                                        + rect.height() * cy
                                        + rect.height() * 0.085 * angle.sin(),
                                )
                            })
                            .collect();
                        painter.add(Shape::closed_line(vertices, lines));
                    }
                }
                _ => {}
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
    let stroke = Stroke::new(1.8_f32, color);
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
