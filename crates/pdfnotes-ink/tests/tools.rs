//! Behavioural tests for the tool state machine (pen, highlighter, eraser,
//! lasso), undo/redo, selection and page handling.

use pdfnotes_core::PageSize;
use pdfnotes_ink::{
    EraserMode, InkCanvas, InkPoint, MAX_UNDO, Stroke, StrokeId, StrokeKind, StrokeSize,
    StrokeStyle, Tool,
};

fn p(x: f32, y: f32) -> InkPoint {
    InkPoint::new(x, y)
}

fn page() -> PageSize {
    PageSize::new(200.0, 400.0).unwrap()
}

fn dot_points(stroke: &Stroke) -> Vec<(f32, f32)> {
    stroke.points.iter().map(|pt| (pt.x, pt.y)).collect()
}

/// Draws a straight single-segment stroke with the current tool, without the
/// stabilizer so that exact coordinates can be asserted.
fn draw_line(canvas: &mut InkCanvas, from: (f32, f32), to: (f32, f32)) {
    let previous = canvas.stabilizer_strength();
    canvas.set_stabilizer_strength(0.0);
    canvas.pointer_down(p(from.0, from.1), page());
    canvas.pointer_move(p(to.0, to.1), page());
    canvas.pointer_up();
    canvas.set_stabilizer_strength(previous);
}

/// Draws a closed square lasso around the given rectangle (clockwise).
fn lasso_rect(canvas: &mut InkCanvas, min: (f32, f32), max: (f32, f32)) {
    canvas.pointer_down(p(min.0, min.1), page());
    canvas.pointer_move(p(max.0, min.1), page());
    canvas.pointer_move(p(max.0, max.1), page());
    canvas.pointer_move(p(min.0, max.1), page());
    canvas.pointer_up();
}

// --- drawing ----------------------------------------------------------------

#[test]
fn pen_draws_a_stroke_from_pointer_down_move_up() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_stabilizer_strength(0.0);

    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move(p(20.0, 12.0), page());
    canvas.pointer_move(p(30.0, 14.0), page());
    canvas.pointer_up();

    assert_eq!(canvas.strokes().len(), 1);
    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.page, 0);
    assert_eq!(stroke.style, StrokeStyle::PEN);
    // Points are stored raw: the Excalidraw-style smoothing (streamline) and
    // variable width happen at render time in `stroke_outline`.
    assert_eq!(
        dot_points(stroke),
        vec![(10.0, 10.0), (20.0, 12.0), (30.0, 14.0)]
    );
    assert!(
        stroke.pressures.is_empty(),
        "pressure is simulated on render"
    );
}

#[test]
fn pen_defaults_to_tool_pen() {
    let canvas = InkCanvas::new(0);

    assert_eq!(canvas.tool(), Tool::Pen);
    assert!(!canvas.can_undo());
    assert!(!canvas.can_redo());
    assert!(canvas.selection().is_empty());
}

#[test]
fn points_closer_than_the_minimum_distance_are_dropped() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_stabilizer_strength(0.0);

    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move(p(10.1, 10.1), page());
    canvas.pointer_move(p(10.2, 10.4), page());
    canvas.pointer_move(p(12.0, 10.0), page());
    canvas.pointer_up();

    assert_eq!(
        dot_points(&canvas.strokes()[0]),
        vec![(10.0, 10.0), (12.0, 10.0)]
    );
}

#[test]
fn a_single_click_creates_a_dot_stroke() {
    let mut canvas = InkCanvas::new(0);

    canvas.pointer_down(p(40.0, 50.0), page());
    canvas.pointer_up();

    assert_eq!(dot_points(&canvas.strokes()[0]), vec![(40.0, 50.0)]);
}

#[test]
fn points_are_clamped_to_the_page() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_stabilizer_strength(0.0);

    canvas.pointer_down(p(-20.0, -20.0), page());
    canvas.pointer_move(p(500.0, 900.0), page());
    canvas.pointer_up();

    assert_eq!(
        dot_points(&canvas.strokes()[0]),
        vec![(0.0, 0.0), (200.0, 400.0)]
    );
}

#[test]
fn highlighter_uses_the_highlighter_style() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Highlighter);

    draw_line(&mut canvas, (10.0, 10.0), (100.0, 10.0));

    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.style, StrokeStyle::HIGHLIGHTER);
    assert_eq!(stroke.style.kind, StrokeKind::Highlighter);
    assert!(stroke.style.width_pt > StrokeStyle::PEN.width_pt);
    assert!(stroke.style.color.a < 255);
}

#[test]
fn active_stroke_is_visible_while_drawing_and_gone_afterwards() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_stabilizer_strength(0.0);

    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move(p(20.0, 10.0), page());
    let active = canvas.active_stroke().expect("active stroke while drawing");
    assert_eq!(dot_points(active), vec![(10.0, 10.0), (20.0, 10.0)]);
    assert!(canvas.strokes().is_empty());

    canvas.pointer_up();
    assert!(canvas.active_stroke().is_none());
}

#[test]
fn move_and_up_without_a_previous_down_are_ignored() {
    let mut canvas = InkCanvas::new(0);

    canvas.pointer_move(p(10.0, 10.0), page());
    canvas.pointer_up();

    assert!(canvas.strokes().is_empty());
    assert!(!canvas.can_undo());
}

#[test]
fn strokes_are_tied_to_the_page_they_were_drawn_on() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (10.0, 10.0), (50.0, 10.0));

    canvas.set_page(1);
    draw_line(&mut canvas, (10.0, 50.0), (50.0, 50.0));

    assert_eq!(canvas.strokes().len(), 2);
    assert_eq!(canvas.strokes_on_page(0).count(), 1);
    assert_eq!(canvas.strokes_on_page(1).count(), 1);
    assert_eq!(canvas.strokes_on_page(2).count(), 0);
}

// --- undo / redo ------------------------------------------------------------

#[test]
fn undo_and_redo_restore_drawn_strokes() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (10.0, 10.0), (50.0, 10.0));
    draw_line(&mut canvas, (10.0, 20.0), (50.0, 20.0));

    assert!(canvas.undo());
    assert_eq!(canvas.strokes().len(), 1);
    assert!(canvas.can_redo());
    assert!(canvas.undo());
    assert_eq!(canvas.strokes().len(), 0);
    assert!(!canvas.undo());

    assert!(canvas.redo());
    assert_eq!(canvas.strokes().len(), 1);
    assert!(canvas.redo());
    assert_eq!(canvas.strokes().len(), 2);
    assert!(!canvas.redo());
}

#[test]
fn a_new_stroke_clears_the_redo_stack() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (10.0, 10.0), (50.0, 10.0));
    canvas.undo();
    assert!(canvas.can_redo());

    draw_line(&mut canvas, (10.0, 20.0), (50.0, 20.0));

    assert!(!canvas.can_redo());
    assert_eq!(canvas.strokes().len(), 1);
}

#[test]
fn undo_history_is_capped() {
    let mut canvas = InkCanvas::new(0);
    for _ in 0..MAX_UNDO + 5 {
        canvas.pointer_down(p(10.0, 10.0), page());
        canvas.pointer_up();
    }

    let mut undos = 0;
    while canvas.undo() {
        undos += 1;
    }
    assert_eq!(undos, MAX_UNDO);
    assert_eq!(canvas.strokes().len(), 5);
}

// --- eraser -----------------------------------------------------------------

#[test]
fn eraser_removes_strokes_touched_by_its_radius() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_eraser_mode(EraserMode::Object);
    draw_line(&mut canvas, (10.0, 10.0), (100.0, 10.0));
    canvas.set_tool(Tool::Eraser);

    // 5 pt away from the horizontal line -> closer than the 8 pt radius.
    canvas.pointer_down(p(50.0, 15.0), page());
    canvas.pointer_up();

    assert!(canvas.strokes().is_empty());
    assert!(canvas.undo());
    assert_eq!(canvas.strokes().len(), 1);
}

#[test]
fn eraser_leaves_far_strokes_alone() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (10.0, 10.0), (100.0, 10.0));
    canvas.set_tool(Tool::Eraser);

    canvas.pointer_down(p(50.0, 100.0), page());
    canvas.pointer_up();

    assert_eq!(canvas.strokes().len(), 1);
    // The missed erase left no undo step of its own: one undo removes the drawing.
    assert!(canvas.undo());
    assert!(canvas.strokes().is_empty());
    assert!(!canvas.undo());
}

#[test]
fn eraser_accounts_for_the_stroke_width() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_eraser_mode(EraserMode::Object);
    canvas.set_tool(Tool::Highlighter);
    draw_line(&mut canvas, (10.0, 100.0), (100.0, 100.0));
    canvas.set_tool(Tool::Pen);
    draw_line(&mut canvas, (10.0, 200.0), (100.0, 200.0));
    canvas.set_tool(Tool::Eraser);

    // 13 pt away: within eraser 8 + highlighter 6 = 14, outside eraser 8 + pen 1.1.
    canvas.pointer_down(p(50.0, 113.0), page());
    canvas.pointer_up();
    canvas.pointer_down(p(50.0, 213.0), page());
    canvas.pointer_up();

    assert_eq!(canvas.strokes().len(), 1);
    assert_eq!(canvas.active_stroke(), None);
    assert_eq!(canvas.strokes()[0].style, StrokeStyle::PEN);
}

#[test]
fn dragging_the_eraser_removes_several_strokes_in_one_gesture() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_eraser_mode(EraserMode::Object);
    draw_line(&mut canvas, (10.0, 50.0), (100.0, 50.0));
    draw_line(&mut canvas, (10.0, 100.0), (100.0, 100.0));
    draw_line(&mut canvas, (10.0, 300.0), (100.0, 300.0));
    canvas.set_tool(Tool::Eraser);

    canvas.pointer_down(p(50.0, 50.0), page());
    canvas.pointer_move(p(50.0, 100.0), page());
    canvas.pointer_up();

    assert_eq!(canvas.strokes().len(), 1);
    // The whole eraser gesture is one undo step.
    assert!(canvas.undo());
    assert_eq!(canvas.strokes().len(), 3);
}

#[test]
fn eraser_only_removes_strokes_on_the_current_page() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (10.0, 50.0), (100.0, 50.0));
    canvas.set_page(1);
    canvas.set_tool(Tool::Eraser);

    canvas.pointer_down(p(50.0, 50.0), page());
    canvas.pointer_up();

    assert_eq!(canvas.strokes().len(), 1);
    assert_eq!(canvas.strokes_on_page(0).count(), 1);
}

// --- lasso ------------------------------------------------------------------

#[test]
fn lasso_selects_strokes_inside_the_polygon() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (20.0, 20.0), (60.0, 20.0)); // inside
    draw_line(&mut canvas, (120.0, 300.0), (160.0, 300.0)); // outside
    canvas.set_tool(Tool::Lasso);

    lasso_rect(&mut canvas, (10.0, 10.0), (100.0, 100.0));

    let ids: Vec<_> = canvas.selection().to_vec();
    assert_eq!(ids.len(), 1);
    assert_eq!(ids[0], canvas.strokes()[0].id);
}

#[test]
fn lasso_also_selects_strokes_it_crosses() {
    let mut canvas = InkCanvas::new(0);
    // Starts outside left, ends outside right, crosses the lasso.
    draw_line(&mut canvas, (0.0, 50.0), (200.0, 50.0));
    canvas.set_tool(Tool::Lasso);

    lasso_rect(&mut canvas, (80.0, 20.0), (120.0, 80.0));

    assert_eq!(canvas.selection().len(), 1);
}

#[test]
fn a_too_short_lasso_selects_nothing_and_clears_the_selection() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (20.0, 20.0), (60.0, 20.0));
    canvas.set_tool(Tool::Lasso);
    lasso_rect(&mut canvas, (10.0, 10.0), (100.0, 100.0));
    assert_eq!(canvas.selection().len(), 1);

    // Only two points -> not a polygon.
    canvas.pointer_down(p(5.0, 5.0), page());
    canvas.pointer_move(p(6.0, 6.0), page());
    canvas.pointer_up();

    assert!(canvas.selection().is_empty());
}

#[test]
fn lasso_ignores_strokes_on_other_pages() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (20.0, 20.0), (60.0, 20.0));
    canvas.set_page(1);
    canvas.set_tool(Tool::Lasso);

    lasso_rect(&mut canvas, (10.0, 10.0), (100.0, 100.0));

    assert!(canvas.selection().is_empty());
}

#[test]
fn lasso_exposes_its_path_while_drawing() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Lasso);

    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move(p(50.0, 10.0), page());
    let path = canvas.lasso_path().expect("lasso path while dragging");
    assert_eq!(path.len(), 2);

    canvas.pointer_up();
    assert!(canvas.lasso_path().is_none());
}

#[test]
fn dragging_a_selected_stroke_moves_it() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (20.0, 20.0), (60.0, 20.0));
    canvas.set_tool(Tool::Lasso);
    lasso_rect(&mut canvas, (10.0, 10.0), (100.0, 100.0));

    canvas.pointer_down(p(40.0, 20.0), page());
    canvas.pointer_move(p(55.0, 45.0), page());
    canvas.pointer_up();

    assert_eq!(
        dot_points(&canvas.strokes()[0]),
        vec![(35.0, 45.0), (75.0, 45.0)]
    );
    assert_eq!(canvas.selection().len(), 1);

    // One undo step for the whole move.
    assert!(canvas.undo());
    assert_eq!(
        dot_points(&canvas.strokes()[0]),
        vec![(20.0, 20.0), (60.0, 20.0)]
    );
}

#[test]
fn undo_after_a_move_restores_the_original_position() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (20.0, 20.0), (60.0, 20.0));
    canvas.set_tool(Tool::Lasso);
    lasso_rect(&mut canvas, (10.0, 10.0), (100.0, 100.0));
    canvas.pointer_down(p(40.0, 20.0), page());
    canvas.pointer_move(p(55.0, 45.0), page());
    canvas.pointer_up();

    // Undo the move, then undo the drawing: two separate steps.
    assert!(canvas.undo());
    assert_eq!(
        dot_points(&canvas.strokes()[0]),
        vec![(20.0, 20.0), (60.0, 20.0)]
    );
    assert!(canvas.undo());
    assert!(canvas.strokes().is_empty());
}

#[test]
fn moving_clamps_strokes_to_the_page() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (150.0, 350.0), (190.0, 350.0));
    canvas.set_tool(Tool::Lasso);
    lasso_rect(&mut canvas, (1.0, 1.0), (199.0, 399.0));

    canvas.pointer_down(p(170.0, 350.0), page());
    canvas.pointer_move(p(199.0, 399.0), page());
    canvas.pointer_up();

    // Delta (29, 49): first point (179, 399), second point clamps at x = 200.
    assert_eq!(
        dot_points(&canvas.strokes()[0]),
        vec![(179.0, 399.0), (200.0, 399.0)]
    );
}

#[test]
fn pointer_down_outside_the_selection_starts_a_new_lasso() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (20.0, 20.0), (60.0, 20.0));
    canvas.set_tool(Tool::Lasso);
    lasso_rect(&mut canvas, (10.0, 10.0), (100.0, 100.0));
    assert_eq!(canvas.selection().len(), 1);

    lasso_rect(&mut canvas, (150.0, 300.0), (180.0, 350.0));

    assert!(canvas.selection().is_empty());
    // The stroke did not move.
    assert_eq!(
        dot_points(&canvas.strokes()[0]),
        vec![(20.0, 20.0), (60.0, 20.0)]
    );
}

#[test]
fn deleting_the_selection_removes_selected_strokes_and_can_be_undone() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (20.0, 20.0), (60.0, 20.0));
    draw_line(&mut canvas, (120.0, 300.0), (160.0, 300.0));
    canvas.set_tool(Tool::Lasso);
    lasso_rect(&mut canvas, (10.0, 10.0), (100.0, 100.0));

    assert!(canvas.delete_selection());

    assert_eq!(canvas.strokes().len(), 1);
    assert!(canvas.selection().is_empty());
    assert!(!canvas.delete_selection());

    assert!(canvas.undo());
    assert_eq!(canvas.strokes().len(), 2);
    assert_eq!(canvas.selection().len(), 0);
}

#[test]
fn clear_selection_deselects_without_touching_strokes() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (20.0, 20.0), (60.0, 20.0));
    canvas.set_tool(Tool::Lasso);
    lasso_rect(&mut canvas, (10.0, 10.0), (100.0, 100.0));

    canvas.clear_selection();

    assert!(canvas.selection().is_empty());
    assert_eq!(canvas.strokes().len(), 1);
}

// --- cancel / tool and page switching ---------------------------------------

#[test]
fn cancel_aborts_an_active_drawing_and_a_lasso() {
    let mut canvas = InkCanvas::new(0);
    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move(p(30.0, 10.0), page());
    canvas.cancel();
    assert!(canvas.active_stroke().is_none());
    assert!(canvas.strokes().is_empty());
    assert!(!canvas.can_undo());

    canvas.set_tool(Tool::Lasso);
    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move(p(50.0, 10.0), page());
    canvas.cancel();
    canvas.pointer_up();
    assert!(canvas.lasso_path().is_none());
}

#[test]
fn cancel_restores_the_original_position_while_moving() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (20.0, 20.0), (60.0, 20.0));
    canvas.set_tool(Tool::Lasso);
    lasso_rect(&mut canvas, (10.0, 10.0), (100.0, 100.0));

    canvas.pointer_down(p(40.0, 20.0), page());
    canvas.pointer_move(p(55.0, 45.0), page());
    canvas.cancel();
    canvas.pointer_up();

    assert_eq!(
        dot_points(&canvas.strokes()[0]),
        vec![(20.0, 20.0), (60.0, 20.0)]
    );
    // The cancelled move left no undo step of its own: one undo removes the stroke.
    assert!(canvas.undo());
    assert!(canvas.strokes().is_empty());
}

#[test]
fn switching_away_from_the_lasso_clears_the_selection() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (20.0, 20.0), (60.0, 20.0));
    canvas.set_tool(Tool::Lasso);
    lasso_rect(&mut canvas, (10.0, 10.0), (100.0, 100.0));

    canvas.set_tool(Tool::Pen);

    assert!(canvas.selection().is_empty());
}

#[test]
fn changing_the_page_clears_the_selection_and_aborts_interactions() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (20.0, 20.0), (60.0, 20.0));
    canvas.set_tool(Tool::Lasso);
    lasso_rect(&mut canvas, (10.0, 10.0), (100.0, 100.0));
    assert_eq!(canvas.selection().len(), 1);

    canvas.set_page(1);

    assert_eq!(canvas.page(), 1);
    assert!(canvas.selection().is_empty());

    canvas.set_tool(Tool::Pen);
    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.set_page(0);
    assert!(canvas.active_stroke().is_none());
    canvas.pointer_up();
    assert_eq!(canvas.strokes().len(), 1);
}

// --- smoothing, stabilizer and sizes ---------------------------------------

#[test]
fn points_are_stored_raw_and_smoothed_only_at_render_time() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_stabilizer_strength(0.0);

    canvas.pointer_down(p(0.0, 0.0), page());
    canvas.pointer_move(p(50.0, 0.0), page());
    canvas.pointer_move(p(50.0, 50.0), page());
    let active_len = canvas.active_stroke().unwrap().points.len();
    canvas.pointer_up();

    let committed = &canvas.strokes()[0];
    assert_eq!(active_len, 3, "the live preview shows the sampled points");
    assert_eq!(committed.points.len(), 3, "the centerline is stored raw");
    assert_eq!(committed.points.first().copied(), Some(p(0.0, 0.0)));
    assert_eq!(committed.points.last().copied(), Some(p(50.0, 50.0)));
    // The smooth look comes from the outline, not from the stored centerline.
    let outline = pdfnotes_ink::stroke_outline(committed);
    assert!(outline.vertices.len() > committed.points.len());
}

#[test]
fn default_stabilizer_is_a_gentle_goodnotes_like_filter() {
    let canvas = InkCanvas::new(0);
    assert_eq!(canvas.stabilizer_strength(), 0.35);
}

#[test]
fn raised_stabilizer_reduces_jitter_while_drawing() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_stabilizer_strength(0.5);
    assert!(canvas.stabilizer_strength() > 0.0);

    canvas.pointer_down(p(100.0, 100.0), page());
    canvas.pointer_move(p(108.0, 100.0), page());
    canvas.pointer_move(p(92.0, 100.0), page());
    canvas.pointer_move(p(108.0, 100.0), page());

    let active = canvas.active_stroke().unwrap();
    let max_deviation = active
        .points
        .iter()
        .map(|pt| (pt.x - 100.0).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_deviation <= 4.5,
        "stabilizer should halve the 8 pt jitter, got {max_deviation}"
    );
    assert!(active.points.len() >= 2);
    canvas.pointer_up();
}

#[test]
fn stabilizer_strength_is_clamped_and_restored_between_gestures() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_stabilizer_strength(0.3);
    assert_eq!(canvas.stabilizer_strength(), 0.3);

    canvas.set_stabilizer_strength(5.0);
    assert_eq!(canvas.stabilizer_strength(), 0.9);
    canvas.set_stabilizer_strength(-1.0);
    assert_eq!(canvas.stabilizer_strength(), 0.0);
}

#[test]
fn set_size_changes_the_width_of_new_strokes_only() {
    let mut canvas = InkCanvas::new(0);
    assert_eq!(canvas.size(), StrokeSize::Medium);

    draw_line(&mut canvas, (10.0, 10.0), (50.0, 10.0));
    let medium_pen_width = canvas.strokes()[0].style.width_pt;
    assert_eq!(medium_pen_width, StrokeStyle::PEN.width_pt);

    canvas.set_size(StrokeSize::Large);
    draw_line(&mut canvas, (10.0, 30.0), (50.0, 30.0));
    assert!(canvas.strokes()[1].style.width_pt > medium_pen_width);
    assert_eq!(
        canvas.strokes()[0].style.width_pt,
        medium_pen_width,
        "existing strokes keep their width"
    );

    canvas.set_tool(Tool::Highlighter);
    draw_line(&mut canvas, (10.0, 60.0), (50.0, 60.0));
    assert!(canvas.strokes()[2].style.width_pt > StrokeStyle::HIGHLIGHTER.width_pt);
    assert_eq!(
        canvas.strokes()[2].style.width_pt,
        StrokeStyle::highlighter(StrokeSize::Large).width_pt
    );

    canvas.set_size(StrokeSize::Small);
    draw_line(&mut canvas, (10.0, 80.0), (50.0, 80.0));
    assert!(canvas.strokes()[3].style.width_pt < StrokeStyle::HIGHLIGHTER.width_pt);
}

#[test]
fn committed_strokes_store_no_pressures_without_real_pressure_input() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_stabilizer_strength(0.0);

    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move(p(30.0, 15.0), page());
    canvas.pointer_move(p(60.0, 10.0), page());
    canvas.pointer_up();

    let stroke = &canvas.strokes()[0];
    assert!(stroke.pressures.is_empty());
}

#[test]
fn the_stroke_ends_at_the_last_raw_pointer_position_despite_the_stabilizer() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_stabilizer_strength(0.9);
    assert!(canvas.stabilizer_strength() > 0.0);

    canvas.pointer_down(p(10.0, 10.0), page());
    // A small step (below the catch-up distance) lags behind the pointer.
    canvas.pointer_move(p(20.0, 10.0), page());
    let active_end = canvas
        .active_stroke()
        .unwrap()
        .points
        .last()
        .copied()
        .unwrap();
    assert!(
        active_end.x < 19.0,
        "stabilizer should still lag on small steps: {active_end:?}"
    );
    // A fast flick beyond the catch-up distance snaps to the pointer.
    canvas.pointer_move(p(120.0, 10.0), page());
    let flick_end = canvas
        .active_stroke()
        .unwrap()
        .points
        .last()
        .copied()
        .unwrap();
    assert_eq!(
        flick_end,
        p(120.0, 10.0),
        "fast flicks catch up immediately"
    );
    canvas.pointer_up();

    let committed = &canvas.strokes()[0];
    assert_eq!(committed.points.first().copied(), Some(p(10.0, 10.0)));
    assert_eq!(
        committed.points.last().copied(),
        Some(p(120.0, 10.0)),
        "the committed stroke must reach the pen position"
    );
}

#[test]
fn replace_strokes_loads_external_ink_and_keeps_ids_and_order() {
    let mut canvas = InkCanvas::new(0);
    let first = Stroke {
        id: StrokeId::new(10),
        page: 0,
        style: StrokeStyle::PEN,
        points: vec![p(1.0, 2.0), p(3.0, 4.0)],
        pressures: vec![0.5, 0.9],
        sharp: false,
    };
    let second = Stroke {
        id: StrokeId::new(20),
        page: 1,
        style: StrokeStyle::highlighter(StrokeSize::Large),
        points: vec![p(10.0, 20.0)],
        pressures: Vec::new(),
        sharp: false,
    };

    canvas.replace_strokes(vec![first.clone(), second.clone()]);

    assert_eq!(canvas.strokes(), &[first, second]);
    // Undo history is reset: loading a document is not an undoable gesture.
    assert!(!canvas.can_undo());
    assert!(!canvas.can_redo());
    // New strokes never reuse ids from the loaded document.
    canvas.replace_strokes(vec![]);
    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_up();
    assert!(canvas.strokes()[0].id.value() > 20);
}

#[test]
fn replace_strokes_drops_the_active_gesture_and_selection() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_tool(Tool::Lasso);
    canvas.pointer_down(p(0.0, 0.0), page());
    canvas.pointer_move(p(50.0, 0.0), page());
    canvas.pointer_move(p(50.0, 50.0), page());
    canvas.pointer_move(p(0.0, 50.0), page());
    canvas.pointer_up();
    canvas.set_tool(Tool::Pen);
    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move(p(30.0, 30.0), page());

    canvas.replace_strokes(vec![]);

    assert!(canvas.active_stroke().is_none());
    assert!(canvas.selection().is_empty());
    assert!(canvas.strokes().is_empty());
}

#[test]
fn revision_tracks_document_mutations_but_not_gestures_that_change_nothing() {
    let mut canvas = InkCanvas::new(0);
    let initial = canvas.revision();
    assert_eq!(initial, 0);

    // Merely moving the pointer or cancelling does not change the document.
    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move(p(30.0, 20.0), page());
    canvas.cancel();
    assert_eq!(canvas.revision(), initial);

    // Committing a stroke does.
    canvas.pointer_down(p(10.0, 10.0), page());
    canvas.pointer_move(p(40.0, 20.0), page());
    canvas.pointer_up();
    let after_stroke = canvas.revision();
    assert!(after_stroke > initial);

    // Undo and redo change the document too.
    canvas.undo();
    assert!(canvas.revision() > after_stroke);
    let after_undo = canvas.revision();
    canvas.redo();
    assert!(canvas.revision() > after_undo);
    let after_redo = canvas.revision();

    // Selecting (a view-only operation) does not.
    canvas.set_tool(Tool::Lasso);
    canvas.pointer_down(p(0.0, 0.0), page());
    canvas.pointer_move(p(50.0, 0.0), page());
    canvas.pointer_move(p(50.0, 50.0), page());
    canvas.pointer_move(p(0.0, 50.0), page());
    canvas.pointer_up();
    assert!(!canvas.selection().is_empty());
    assert_eq!(canvas.revision(), after_redo);

    // Erasing a stroke changes it.
    canvas.set_tool(Tool::Eraser);
    canvas.pointer_down(p(20.0, 15.0), page());
    canvas.pointer_up();
    assert!(canvas.revision() > after_redo);
}

// --- page insertion ---------------------------------------------------------

#[test]
fn inserting_a_page_shifts_strokes_and_active_page() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (10.0, 10.0), (50.0, 10.0));
    canvas.set_page(1);
    draw_line(&mut canvas, (10.0, 20.0), (50.0, 20.0));

    canvas.insert_page_at(1);

    let pages: Vec<usize> = canvas.strokes().iter().map(|stroke| stroke.page).collect();
    assert_eq!(pages, vec![0, 2]);
    assert_eq!(canvas.page(), 2, "the active page follows its strokes");
    assert_eq!(canvas.strokes_on_page(1).count(), 0);

    canvas.insert_page_at(0);
    let pages: Vec<usize> = canvas.strokes().iter().map(|stroke| stroke.page).collect();
    assert_eq!(pages, vec![1, 3]);
    assert_eq!(canvas.page(), 3);
}

#[test]
fn inserting_a_page_clears_the_selection_and_bumps_the_revision() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (20.0, 20.0), (60.0, 20.0));
    canvas.set_tool(Tool::Lasso);
    lasso_rect(&mut canvas, (10.0, 10.0), (100.0, 100.0));
    assert_eq!(canvas.selection().len(), 1);
    let revision = canvas.revision();

    canvas.insert_page_at(0);

    assert!(canvas.selection().is_empty());
    assert!(canvas.revision() > revision);
    assert_eq!(canvas.strokes()[0].page, 1);
}

#[test]
fn undo_after_page_insertion_keeps_shifted_pages() {
    let mut canvas = InkCanvas::new(0);
    draw_line(&mut canvas, (10.0, 10.0), (50.0, 10.0));
    canvas.set_page(1);
    draw_line(&mut canvas, (10.0, 20.0), (50.0, 20.0));

    canvas.insert_page_at(1);
    assert!(canvas.undo());
    assert_eq!(canvas.strokes().len(), 1);
    assert_eq!(canvas.strokes()[0].page, 0);

    assert!(canvas.redo());
    let pages: Vec<usize> = canvas.strokes().iter().map(|stroke| stroke.page).collect();
    assert_eq!(pages, vec![0, 2]);
}

#[test]
fn fixed_pen_tool_draws_constant_width_strokes_in_pen_colour() {
    let mut canvas = InkCanvas::new(0);
    canvas.set_stabilizer_strength(0.0);
    canvas.set_tool(Tool::FixedPen);
    canvas.set_size(StrokeSize::Large);
    let red = pdfnotes_ink::palettes::PEN[2];
    canvas.set_color(red);
    canvas.pointer_down_with_pressure(p(10.0, 10.0), Some(0.1), page());
    canvas.pointer_move(p(40.0, 12.0), page());
    canvas.pointer_move_with_pressure(p(80.0, 10.0), Some(0.9), page());
    canvas.pointer_up();

    let stroke = &canvas.strokes()[0];
    assert_eq!(stroke.style.kind, StrokeKind::FixedPen);
    assert_eq!(stroke.style.color, red);
    assert_eq!(
        stroke.style.width_pt,
        StrokeStyle::fixed_pen(StrokeSize::Large).width_pt
    );
    // A fineliner ignores pressure: no pressures stored, no thinning.
    assert!(stroke.pressures.is_empty());
}
