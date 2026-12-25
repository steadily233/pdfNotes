//! Behavioural tests for pen/highlighter colour presets.

use pdfnotes_core::PageSize;
use pdfnotes_ink::{
    InkCanvas, InkPoint, Rgba8, StrokeKind, StrokeSize, StrokeStyle, Tool, palettes,
};

fn p(x: f32, y: f32) -> InkPoint {
    InkPoint::new(x, y)
}

fn page() -> PageSize {
    PageSize::new(200.0, 400.0).unwrap()
}

fn stroke_once(canvas: &mut InkCanvas) {
    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move(p(40.0, 10.0), page());
    canvas.pointer_up();
}

#[test]
fn pen_and_highlighter_have_small_default_palettes() {
    let pen = palettes::PEN;
    let highlighter = palettes::HIGHLIGHTER;
    assert!(pen.len() >= 3 && pen.len() <= 6, "pen palette: {pen:?}");
    assert!(
        highlighter.len() >= 3 && highlighter.len() <= 6,
        "highlighter palette: {highlighter:?}"
    );
    // The default pen colour is the first preset.
    assert_eq!(pen[0], StrokeStyle::PEN.color);
    // The default highlighter colour is the first preset.
    assert_eq!(highlighter[0], StrokeStyle::HIGHLIGHTER.color);
    // Pen presets are opaque, highlighter presets translucent.
    assert!(pen.iter().all(|color| color.a == 255));
    assert!(highlighter.iter().all(|color| color.a < 255));
    // A dark ink, a blue ink and a red ink are all on offer.
    assert!(
        pen.iter()
            .any(|color| color.r < 60 && color.g < 60 && color.b < 60)
    );
    assert!(pen.iter().any(|color| color.b > color.r));
    assert!(pen.iter().any(|color| color.r > color.b));
}

#[test]
fn setting_a_pen_color_applies_to_new_pen_strokes() {
    let mut canvas = InkCanvas::new(0);
    let blue = Rgba8::new(30, 80, 220, 255);
    canvas.set_color(blue);
    assert_eq!(canvas.color(), blue);

    canvas.set_tool(Tool::Pen);
    stroke_once(&mut canvas);

    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.style.kind, StrokeKind::Pen);
    assert_eq!(stroke.style.color, blue);
    assert_eq!(stroke.style.width_pt, StrokeStyle::PEN.width_pt);
}

#[test]
fn pen_and_highlighter_colors_are_kept_separately() {
    let mut canvas = InkCanvas::new(0);
    let red = Rgba8::new(220, 40, 40, 255);
    let green_marker = Rgba8::new(80, 220, 80, 120);

    canvas.set_tool(Tool::Pen);
    canvas.set_color(red);
    canvas.set_tool(Tool::Highlighter);
    canvas.set_color(green_marker);

    // Switching back to the pen restores the pen colour.
    canvas.set_tool(Tool::Pen);
    assert_eq!(canvas.color(), red);
    stroke_once(&mut canvas);
    assert_eq!(canvas.strokes()[0].style.color, red);

    // And the highlighter still has its own colour.
    canvas.set_tool(Tool::Highlighter);
    assert_eq!(canvas.color(), green_marker);
    stroke_once(&mut canvas);
    let highlight = canvas.strokes().last().unwrap();
    assert_eq!(highlight.style.kind, StrokeKind::Highlighter);
    assert_eq!(highlight.style.color, green_marker);
}

#[test]
fn a_highlighter_color_keeps_its_alpha_whatever_the_input_channel_is() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Highlighter);
    // Opaque input is normalised to the highlighter's translucent default alpha.
    canvas.set_color(Rgba8::new(255, 80, 80, 255));
    assert_eq!(canvas.color().a, StrokeStyle::HIGHLIGHTER.color.a);
    assert_eq!(canvas.color().r, 255);

    // A custom alpha within the allowed band is kept.
    canvas.set_color(Rgba8::new(255, 80, 80, 90));
    assert_eq!(canvas.color().a, 90);
}

#[test]
fn color_presets_combine_with_size_presets() {
    let mut canvas = InkCanvas::new(0);
    let blue = palettes::PEN[1];
    canvas.set_color(blue);
    canvas.set_size(StrokeSize::Large);
    stroke_once(&mut canvas);

    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.style.color, blue);
    assert_eq!(
        stroke.style.width_pt,
        StrokeStyle::PEN_WIDTH_PT * StrokeSize::Large.scale()
    );
}

#[test]
fn setting_a_highlight_color_while_the_pen_is_active_does_not_change_the_pen_starting_color() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Pen);
    let pen_color = canvas.color();
    canvas.set_tool(Tool::Highlighter);
    canvas.set_color(Rgba8::new(255, 0, 255, 120));
    canvas.set_tool(Tool::Pen);
    assert_eq!(canvas.color(), pen_color);
}

#[test]
fn the_canvas_reports_the_color_of_the_current_tool() {
    let mut canvas = InkCanvas::new(0);
    assert_eq!(canvas.color(), StrokeStyle::PEN.color);
    canvas.set_tool(Tool::Highlighter);
    assert_eq!(canvas.color(), StrokeStyle::HIGHLIGHTER.color);
    // Non-drawing tools report the pen colour (mode stays on the last drawing tool).
    canvas.set_tool(Tool::Eraser);
    assert_eq!(canvas.color(), StrokeStyle::PEN.color);
}

#[test]
fn pen_and_highlighter_colours_are_independently_settable() {
    let mut canvas = InkCanvas::new(0);
    // Both colours can be read and written regardless of the active tool (a
    // document remembers its pen and highlighter colour).
    let pen = Rgba8::new(10, 20, 30, 255);
    let marker = Rgba8::new(250, 230, 80, 120);
    canvas.set_pen_color(pen);
    canvas.set_highlighter_color(marker);
    assert_eq!(canvas.pen_color(), pen);
    assert_eq!(canvas.highlighter_color(), marker);

    // The active-tool colour is derived from them.
    canvas.set_tool(Tool::Pen);
    assert_eq!(canvas.color(), pen);
    canvas.set_tool(Tool::Highlighter);
    assert_eq!(canvas.color(), marker);

    // New strokes use the stored colours without switching tools.
    stroke_once(&mut canvas);
    assert_eq!(canvas.strokes()[0].style.color, marker);
    canvas.set_tool(Tool::Pen);
    stroke_once(&mut canvas);
    assert_eq!(canvas.strokes()[1].style.color, pen);
}

#[test]
fn set_highlighter_color_normalises_alpha_like_set_color() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_highlighter_color(Rgba8::new(255, 200, 0, 255));
    let stored = canvas.highlighter_color();
    assert_eq!((stored.r, stored.g, stored.b), (255, 200, 0));
    assert!(
        stored.a > 0 && stored.a < 255,
        "opaque highlighter alpha becomes translucent: {}",
        stored.a
    );
}
