//! The annotation canvas: strokes, tool state machine, selection and undo.
//!
//! This is the GUI-independent heart of the drawing tools. The UI shell feeds
//! pointer events ([`InkCanvas::pointer_down`], [`InkCanvas::pointer_move`],
//! [`InkCanvas::pointer_up`]) in page coordinates and reads back the strokes to
//! paint. All behaviour is deterministic and unit-tested.

use pdfnotes_core::PageSize;

use crate::geometry::{InkPoint, distance_to_polyline, point_in_polygon, segments_intersect};
use crate::smoothing::{DEFAULT_STABILIZER_STRENGTH, Stabilizer};
use crate::stroke::{Rgba8, Stroke, StrokeId, StrokeKind, StrokeSize, StrokeStyle};

/// Radius of the object eraser in PDF points.
pub const ERASER_RADIUS_PT: f32 = 8.0;
/// Minimum distance between two samples of a drawn stroke, in PDF points.
pub const MIN_POINT_DISTANCE_PT: f32 = 0.75;
/// Minimum distance between two samples of the lasso path, in PDF points.
pub const LASSO_MIN_STEP_PT: f32 = 1.0;
/// Extra tolerance (beyond half the stroke width) when grabbing a selected
/// stroke with the lasso tool, in PDF points.
pub const SELECTION_HIT_TOLERANCE_PT: f32 = 6.0;
/// Maximum number of undo steps kept in memory.
pub const MAX_UNDO: usize = 100;
/// Lowest alpha accepted for a highlighter colour.
pub const MIN_HIGHLIGHTER_ALPHA: u8 = 16;
/// Highest alpha accepted for a highlighter colour (highlighters stay
/// translucent so text underneath remains readable).
pub const MAX_HIGHLIGHTER_ALPHA: u8 = 200;

/// How the eraser treats a touched stroke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EraserMode {
    /// Remove the whole stroke (default).
    #[default]
    Object,
    /// Remove only the part under the eraser, splitting the stroke into pieces.
    Partial,
}

/// The active tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// Draws opaque pen strokes.
    Pen,
    /// Draws wide, translucent highlighter strokes.
    Highlighter,
    /// Removes strokes whose geometry is touched by the eraser radius.
    Eraser,
    /// Selects strokes enclosed by or crossing a drawn polygon; dragging a
    /// selected stroke moves it.
    Lasso,
}

impl Tool {
    /// The stroke style produced by this tool for the given size preset, or
    /// `None` for non-drawing tools.
    pub fn stroke_style(self, size: StrokeSize) -> Option<StrokeStyle> {
        match self {
            Self::Pen => Some(StrokeStyle::pen(size)),
            Self::Highlighter => Some(StrokeStyle::highlighter(size)),
            Self::Eraser | Self::Lasso => None,
        }
    }

    /// The stroke kind this tool draws, or `None` for non-drawing tools.
    pub const fn stroke_kind(self) -> Option<StrokeKind> {
        match self {
            Self::Pen => Some(StrokeKind::Pen),
            Self::Highlighter => Some(StrokeKind::Highlighter),
            Self::Eraser | Self::Lasso => None,
        }
    }
}

/// Small default colour palettes for the two drawing tools (the first entry
/// is the tool's default colour, see [`StrokeStyle::PEN`] and
/// [`StrokeStyle::HIGHLIGHTER`]).
pub mod palettes {
    use crate::stroke::Rgba8;

    /// Pen colours: near black, blue, red, green, purple.
    pub const PEN: [Rgba8; 5] = [
        Rgba8::new(26, 26, 26, 255),
        Rgba8::new(31, 94, 214, 255),
        Rgba8::new(206, 46, 46, 255),
        Rgba8::new(38, 150, 74, 255),
        Rgba8::new(126, 64, 190, 255),
    ];

    /// Highlighter colours: yellow, green, pink, blue, orange (translucent).
    pub const HIGHLIGHTER: [Rgba8; 5] = [
        Rgba8::new(255, 224, 77, 120),
        Rgba8::new(120, 232, 132, 120),
        Rgba8::new(255, 122, 178, 120),
        Rgba8::new(120, 196, 255, 120),
        Rgba8::new(255, 170, 70, 120),
    ];

    /// The palette for a tool, or `&[]` for non-drawing tools.
    pub const fn for_tool(tool: crate::canvas::Tool) -> &'static [Rgba8] {
        match tool {
            crate::canvas::Tool::Pen => &PEN,
            crate::canvas::Tool::Highlighter => &HIGHLIGHTER,
            crate::canvas::Tool::Eraser | crate::canvas::Tool::Lasso => &[],
        }
    }
}

/// State of an interactive (drag) scale gesture.
#[derive(Debug, Clone, PartialEq)]
struct ScaleGesture {
    snapshot: Vec<Stroke>,
    /// Ids of the scaled strokes (selection at gesture start).
    selection: Vec<StrokeId>,
    centre: (f32, f32),
}

#[derive(Debug, Clone, PartialEq)]
enum Interaction {
    Idle,
    Drawing {
        stroke: Stroke,
        /// Clamped raw pointer position of the latest sample (used to end the
        /// committed stroke exactly at the pen position despite stabilizer lag).
        last_raw: InkPoint,
        /// Real stylus pressures collected so far, aligned with `stroke.points`;
        /// empty when the pointer has no pressure support.
        pressures: Vec<f32>,
        /// Whether any sample of this gesture carried a real pressure.
        has_real_pressure: bool,
        /// Clamped pressure of the latest sample (used when the stroke is
        /// terminated exactly at the raw pointer position).
        last_pressure: Option<f32>,
    },
    Erasing {
        /// Previous erase point, so a fast drag erases along the segment
        /// between samples instead of leaving gaps.
        last: Option<InkPoint>,
    },
    Lasso {
        points: Vec<InkPoint>,
    },
    Moving {
        start: InkPoint,
        origin: Vec<(StrokeId, Vec<InkPoint>)>,
        changed: bool,
    },
}

/// Editable ink annotations for one document.
///
/// Strokes are tagged with a page index, so one canvas serves the whole
/// document; only strokes of the current page are drawn, erased and selected.
/// Undo/redo works on whole-canvas snapshots (cheap for note-sized documents).
#[derive(Debug, Clone)]
pub struct InkCanvas {
    strokes: Vec<Stroke>,
    next_id: u64,
    page: usize,
    tool: Tool,
    eraser_mode: EraserMode,
    size: StrokeSize,
    /// Colour used for new pen strokes.
    pen_color: Rgba8,
    /// Colour used for new highlighter strokes.
    highlighter_color: Rgba8,
    stabilizer: Stabilizer,
    selection: Vec<StrokeId>,
    interaction: Interaction,
    /// Snapshot taken at the start of a mutating gesture; consumed by
    /// [`InkCanvas::record_undo`] on its first actual change.
    gesture_snapshot: Option<Vec<Stroke>>,
    /// Snapshot + pivot of an interactive scale gesture (see
    /// [`InkCanvas::begin_scale`]).
    scale_gesture: Option<ScaleGesture>,
    undo: Vec<Vec<Stroke>>,
    redo: Vec<Vec<Stroke>>,
    /// Monotonic counter bumped on every change to the stroke list; lets
    /// callers (autosave) detect edits cheaply.
    revision: u64,
}

impl InkCanvas {
    /// Creates an empty canvas for the given zero-based page, with [`Tool::Pen`].
    pub fn new(page: usize) -> Self {
        Self {
            strokes: Vec::new(),
            next_id: 1,
            page,
            tool: Tool::Pen,
            eraser_mode: EraserMode::Partial,
            size: StrokeSize::Medium,
            pen_color: StrokeStyle::PEN.color,
            highlighter_color: StrokeStyle::HIGHLIGHTER.color,
            stabilizer: Stabilizer::new(DEFAULT_STABILIZER_STRENGTH),
            selection: Vec::new(),
            interaction: Interaction::Idle,
            gesture_snapshot: None,
            scale_gesture: None,
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
        }
    }

    /// Zero-based index of the current page.
    pub const fn page(&self) -> usize {
        self.page
    }

    /// The active tool.
    pub const fn tool(&self) -> Tool {
        self.tool
    }

    /// How the eraser treats touched strokes (whole object or partial split).
    pub const fn eraser_mode(&self) -> EraserMode {
        self.eraser_mode
    }

    /// Sets the eraser mode. Does not affect existing strokes.
    pub fn set_eraser_mode(&mut self, mode: EraserMode) {
        self.eraser_mode = mode;
    }

    /// The size preset used for new pen and highlighter strokes.
    pub const fn size(&self) -> StrokeSize {
        self.size
    }

    /// Changes the size preset used for new strokes. Existing strokes keep
    /// their width.
    pub fn set_size(&mut self, size: StrokeSize) {
        self.size = size;
    }

    /// Colour of the active drawing tool: the highlighter colour while the
    /// highlighter is active, the pen colour otherwise (the eraser and lasso
    /// report the pen colour).
    pub const fn color(&self) -> Rgba8 {
        match self.tool.stroke_kind() {
            Some(StrokeKind::Highlighter) => self.highlighter_color,
            _ => self.pen_color,
        }
    }

    /// Sets the colour for new strokes of the active drawing tool (pen or
    /// highlighter, see [`InkCanvas::color`]). Existing strokes keep their
    /// colour.
    ///
    /// Highlighter colours are normalised: an opaque alpha is replaced by the
    /// default translucent highlighter alpha, and any other alpha is clamped
    /// to `MIN_HIGHLIGHTER_ALPHA..=MAX_HIGHLIGHTER_ALPHA`.
    pub fn set_color(&mut self, color: Rgba8) {
        match self.tool.stroke_kind() {
            Some(StrokeKind::Highlighter) => {
                let alpha = if color.a == u8::MAX {
                    StrokeStyle::HIGHLIGHTER.color.a
                } else {
                    color.a.clamp(MIN_HIGHLIGHTER_ALPHA, MAX_HIGHLIGHTER_ALPHA)
                };
                self.highlighter_color = Rgba8::new(color.r, color.g, color.b, alpha);
            }
            _ => self.pen_color = color,
        }
    }

    /// The colour for strokes of the given kind.
    const fn color_for(&self, kind: StrokeKind) -> Rgba8 {
        match kind {
            StrokeKind::Pen => self.pen_color,
            StrokeKind::Highlighter => self.highlighter_color,
        }
    }

    /// Effective stabilizer strength used while drawing.
    pub fn stabilizer_strength(&self) -> f32 {
        self.stabilizer.strength()
    }

    /// Changes the stabilizer strength (clamped to the supported range).
    pub fn set_stabilizer_strength(&mut self, strength: f32) {
        let mut stabilizer = Stabilizer::new(strength);
        // Keep the current smoothed position out of the picture: the next
        // stroke starts fresh.
        stabilizer.reset();
        self.stabilizer = stabilizer;
    }

    /// Monotonic revision counter, incremented whenever the stroke list
    /// changes (stroke committed, moved, erased, deleted, undo/redo,
    /// [`InkCanvas::replace_strokes`]). Selection, tool or page changes do not
    /// bump it.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// All strokes of all pages, in creation order.
    pub fn strokes(&self) -> &[Stroke] {
        &self.strokes
    }

    /// Inserts a blank page at `index` (zero-based): all strokes on that page
    /// or later move one page down, and so do the active page and the
    /// undo/redo history.
    ///
    /// Cancels the active gesture, clears the selection and bumps
    /// [`InkCanvas::revision`] (the document changed).
    pub fn insert_page_at(&mut self, index: usize) {
        self.abort_interaction();
        self.selection.clear();
        self.scale_gesture = None;
        shift_pages(&mut self.strokes, index);
        shift_pages_in_history(&mut self.undo, index);
        shift_pages_in_history(&mut self.redo, index);
        if self.page >= index {
            self.page += 1;
        }
        self.revision += 1;
    }

    /// Replaces the whole canvas content with external strokes (for example
    /// annotations loaded from a PDF).
    ///
    /// Drops any active gesture, clears the selection and resets undo/redo
    /// history: loading a document is not an undoable edit. Stroke ids are
    /// kept, but new strokes allocated afterwards never reuse an id at or
    /// below the largest loaded one.
    pub fn replace_strokes(&mut self, strokes: Vec<Stroke>) {
        self.abort_interaction();
        self.selection.clear();
        self.undo.clear();
        self.redo.clear();
        let highest = strokes
            .iter()
            .map(|stroke| stroke.id.value())
            .max()
            .unwrap_or(0);
        self.next_id = self.next_id.max(highest + 1);
        self.strokes = strokes;
    }

    /// Strokes belonging to the given page, in creation order.
    pub fn strokes_on_page(&self, page: usize) -> impl Iterator<Item = &Stroke> + '_ {
        self.strokes
            .iter()
            .filter(move |stroke| stroke.page == page)
    }

    /// Ids of the currently selected strokes (lasso tool).
    pub fn selection(&self) -> &[StrokeId] {
        &self.selection
    }

    /// The stroke currently being drawn, for live preview.
    pub fn active_stroke(&self) -> Option<&Stroke> {
        match &self.interaction {
            Interaction::Drawing { stroke, .. } => Some(stroke),
            _ => None,
        }
    }

    /// The lasso path currently being drawn, for live preview.
    pub fn lasso_path(&self) -> Option<&[InkPoint]> {
        match &self.interaction {
            Interaction::Lasso { points } => Some(points),
            _ => None,
        }
    }

    /// Whether there is something to undo.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether there is something to redo.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Switches the current page. Cancels the active gesture and clears the
    /// selection.
    pub fn set_page(&mut self, page: usize) {
        if self.page == page {
            return;
        }
        self.cancel();
        self.page = page;
        self.selection.clear();
    }

    /// Switches the tool. Cancels the active gesture; leaving the lasso tool
    /// also clears the selection.
    pub fn set_tool(&mut self, tool: Tool) {
        if self.tool == tool {
            return;
        }
        self.cancel();
        self.tool = tool;
        if tool != Tool::Lasso {
            self.selection.clear();
        }
    }

    /// Handles a primary-button press at `point` (page coordinates).
    ///
    /// * Pen / highlighter start a new stroke.
    /// * The eraser removes strokes at `point` immediately.
    /// * The lasso starts moving the selection when `point` touches a selected
    ///   stroke, otherwise it starts a new selection polygon.
    pub fn pointer_down(&mut self, point: InkPoint, page_size: PageSize) {
        self.pointer_down_with_pressure(point, None, page_size);
    }

    /// Like [`InkCanvas::pointer_down`], but with an optional real pointer
    /// pressure in `0..=1` (stylus / Apple Pencil / pen tablet; `None` for a
    /// plain mouse or touch input).
    ///
    /// When a gesture carries real pressure samples, the committed stroke
    /// stores them (smoothed) as [`crate::Stroke::pressures`] instead of the
    /// speed-simulated pressures. Out-of-range values are clamped; non-finite
    /// values are ignored.
    pub fn pointer_down_with_pressure(
        &mut self,
        point: InkPoint,
        pressure: Option<f32>,
        page_size: PageSize,
    ) {
        self.abort_interaction();
        let clamped = point.clamped(page_size);
        let pressure = pressure.and_then(clamp_pressure);

        match self.tool {
            Tool::Pen | Tool::Highlighter => {
                let mut style = self
                    .tool
                    .stroke_style(self.size)
                    .unwrap_or(StrokeStyle::PEN);
                style.color = self.color_for(style.kind);
                let id = self.allocate_id();
                // No snapshot at pointer-down: the undo snapshot for a new
                // stroke is simply the stroke list before the commit, taken
                // once in `pointer_up` (avoids cloning all strokes twice).
                self.stabilizer.reset();
                let start = self.stabilizer.push(clamped);
                self.interaction = Interaction::Drawing {
                    stroke: Stroke {
                        id,
                        page: self.page,
                        style,
                        points: vec![start],
                        pressures: Vec::new(),
                    },
                    last_raw: clamped,
                    pressures: pressure.map(|value| vec![value]).unwrap_or_default(),
                    has_real_pressure: pressure.is_some(),
                    last_pressure: pressure,
                };
            }
            Tool::Eraser => {
                self.gesture_snapshot = Some(self.strokes.clone());
                self.interaction = Interaction::Erasing {
                    last: Some(clamped),
                };
                self.erase_at(clamped);
            }
            Tool::Lasso => {
                if !self.selection.is_empty() && self.hits_selection(clamped) {
                    let origin = self
                        .strokes
                        .iter()
                        .filter(|stroke| self.selection.contains(&stroke.id))
                        .map(|stroke| (stroke.id, stroke.points.clone()))
                        .collect();
                    self.gesture_snapshot = Some(self.strokes.clone());
                    self.interaction = Interaction::Moving {
                        start: clamped,
                        origin,
                        changed: false,
                    };
                } else {
                    self.selection.clear();
                    self.interaction = Interaction::Lasso {
                        points: vec![clamped],
                    };
                }
            }
        }
    }

    /// Handles pointer movement while the primary button is down.
    pub fn pointer_move(&mut self, point: InkPoint, page_size: PageSize) {
        self.pointer_move_with_pressure(point, None, page_size);
    }

    /// Like [`InkCanvas::pointer_move`], but with an optional real pointer
    /// pressure in `0..=1` (see [`InkCanvas::pointer_down_with_pressure`]).
    pub fn pointer_move_with_pressure(
        &mut self,
        point: InkPoint,
        pressure: Option<f32>,
        page_size: PageSize,
    ) {
        let clamped = point.clamped(page_size);
        let pressure = pressure.and_then(clamp_pressure);

        match std::mem::replace(&mut self.interaction, Interaction::Idle) {
            Interaction::Idle => {}
            mut drawing @ Interaction::Drawing { .. } => {
                // Stabilization only applies to drawing; other tools ignore it.
                let stabilized = self.stabilizer.push(clamped);
                if let Interaction::Drawing {
                    stroke,
                    last_raw,
                    pressures,
                    has_real_pressure,
                    last_pressure,
                } = &mut drawing
                {
                    *last_raw = clamped;
                    if let Some(value) = pressure {
                        *has_real_pressure = true;
                        *last_pressure = Some(value);
                    }
                    let last = stroke.points.last().copied().unwrap_or(stabilized);
                    if last.distance_to(stabilized) >= MIN_POINT_DISTANCE_PT {
                        stroke.points.push(stabilized);
                        if *has_real_pressure {
                            pressures.push(pressure.or(*last_pressure).unwrap_or(0.5));
                        }
                    }
                }
                self.interaction = drawing;
            }
            erasing @ Interaction::Erasing { .. } => {
                let previous = match erasing {
                    Interaction::Erasing { last } => last,
                    _ => None,
                };
                if let Some(previous) = previous {
                    // Erase along the path between samples so quick drags
                    // leave no gaps (sample at most half a radius apart).
                    let step = (ERASER_RADIUS_PT / 2.0).max(0.5);
                    let length = previous.distance_to(clamped);
                    let segments = ((length / step).ceil() as usize).max(1);
                    for index in 1..segments {
                        let t = index as f32 / segments as f32;
                        self.erase_at(InkPoint::new(
                            previous.x + (clamped.x - previous.x) * t,
                            previous.y + (clamped.y - previous.y) * t,
                        ));
                    }
                }
                self.erase_at(clamped);
                self.interaction = Interaction::Erasing {
                    last: Some(clamped),
                };
            }
            mut lasso @ Interaction::Lasso { .. } => {
                if let Interaction::Lasso { points } = &mut lasso {
                    let last = points.last().copied().unwrap_or(clamped);
                    if last.distance_to(clamped) >= LASSO_MIN_STEP_PT {
                        points.push(clamped);
                    }
                }
                self.interaction = lasso;
            }
            mut moving @ Interaction::Moving { .. } => {
                self.apply_move(&mut moving, clamped, page_size);
                self.interaction = moving;
            }
        }
    }

    /// Handles the release of the primary button, committing the gesture.
    pub fn pointer_up(&mut self) {
        match std::mem::replace(&mut self.interaction, Interaction::Idle) {
            Interaction::Idle | Interaction::Erasing { .. } | Interaction::Moving { .. } => {
                self.gesture_snapshot = None;
            }
            Interaction::Drawing {
                mut stroke,
                last_raw,
                mut pressures,
                has_real_pressure,
                last_pressure,
            } => {
                let snapshot = self.strokes.clone();
                self.push_undo(snapshot);
                // End the stroke at the actual pen position, not at the lagging
                // stabilized position.
                if let Some(last) = stroke.points.last().copied()
                    && last.distance_to(last_raw) >= MIN_POINT_DISTANCE_PT
                {
                    stroke.points.push(last_raw);
                    if has_real_pressure {
                        pressures.push(last_pressure.unwrap_or(0.5));
                    }
                }
                // Store the raw sampled points. The Excalidraw-like smoothing
                // (streamline) and variable width happen in `stroke_outline`;
                // no Chaikin refinement is applied to the stored centerline.
                // Real stylus pressure is kept when a gesture carried any,
                // otherwise pressure is simulated from speed at render time.
                stroke.pressures = if has_real_pressure && pressures.len() == stroke.points.len() {
                    pressures
                } else {
                    Vec::new()
                };
                self.strokes.push(stroke);
                self.revision += 1;
            }
            Interaction::Lasso { points } => {
                self.apply_lasso_selection(&points);
                self.gesture_snapshot = None;
            }
        }
    }

    /// Aborts the active gesture.
    ///
    /// * Drawing and lasso: the in-progress stroke/path is dropped.
    /// * Moving: the selected strokes return to where the gesture started.
    /// * Erasing: changes already made stay (they can be undone).
    pub fn cancel(&mut self) {
        self.cancel_scale();
        let interaction = std::mem::replace(&mut self.interaction, Interaction::Idle);
        self.gesture_snapshot = None;
        if let Interaction::Moving {
            origin, changed, ..
        } = interaction
        {
            for (id, original_points) in origin {
                if let Some(stroke) = self.strokes.iter_mut().find(|stroke| stroke.id == id) {
                    stroke.points = original_points;
                }
            }
            if changed {
                self.undo.pop();
            }
        }
    }

    /// Deletes all selected strokes as one undo step. Returns `false` if the
    /// selection was empty.
    pub fn delete_selection(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let snapshot = self.strokes.clone();
        self.push_undo(snapshot);
        let selection = std::mem::take(&mut self.selection);
        self.strokes
            .retain(|stroke| !selection.contains(&stroke.id));
        self.revision += 1;
        true
    }

    /// Deselects everything without touching the strokes.
    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    /// Bounding box of the selected strokes on the current page as
    /// `(min_x, min_y, max_x, max_y)` in page points, or `None` when nothing
    /// is selected.
    pub fn selection_bounds(&self) -> Option<(f32, f32, f32, f32)> {
        let mut result: Option<(f32, f32, f32, f32)> = None;
        for stroke in &self.strokes {
            if stroke.page != self.page || !self.selection.contains(&stroke.id) {
                continue;
            }
            if let Some((min_x, min_y, max_x, max_y)) = stroke.bounds() {
                result = Some(match result {
                    None => (min_x, min_y, max_x, max_y),
                    Some((a, b, c, d)) => (a.min(min_x), b.min(min_y), c.max(max_x), d.max(max_y)),
                });
            }
        }
        result
    }

    /// Starts an interactive scale gesture: records the current strokes and
    /// the pivot (centre of the selection bounds). Call
    /// [`InkCanvas::scale_gesture`] while dragging, then
    /// [`InkCanvas::end_scale`] (one undo step) or [`InkCanvas::cancel_scale`].
    ///
    /// Does nothing when nothing is selected.
    pub fn begin_scale(&mut self) {
        let Some((min_x, min_y, max_x, max_y)) = self.selection_bounds() else {
            return;
        };
        let selection: Vec<StrokeId> = self
            .strokes
            .iter()
            .filter(|stroke| stroke.page == self.page && self.selection.contains(&stroke.id))
            .map(|stroke| stroke.id)
            .collect();
        self.scale_gesture = Some(ScaleGesture {
            snapshot: self.strokes.clone(),
            selection,
            centre: ((min_x + max_x) / 2.0, (min_y + max_y) / 2.0),
        });
    }

    /// Applies an absolute scale `factor` relative to the gesture's start
    /// snapshot (live preview, no undo step yet). Does nothing without an
    /// active gesture.
    pub fn scale_gesture(&mut self, factor: f32, page_size: PageSize) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let Some(gesture) = self.scale_gesture.clone() else {
            return;
        };
        let mut strokes = gesture.snapshot.clone();
        for stroke in &mut strokes {
            if !gesture.selection.contains(&stroke.id) {
                continue;
            }
            let (cx, cy) = gesture.centre;
            stroke.points = stroke
                .points
                .iter()
                .map(|point| {
                    InkPoint::new(cx + (point.x - cx) * factor, cy + (point.y - cy) * factor)
                        .clamped(page_size)
                })
                .collect();
        }
        if strokes != self.strokes {
            self.strokes = strokes;
            self.revision += 1;
        }
    }

    /// Ends the interactive scale gesture, recording one undo step if the
    /// strokes changed. Does nothing without an active gesture.
    pub fn end_scale(&mut self) {
        if let Some(gesture) = self.scale_gesture.take()
            && gesture.snapshot != self.strokes
        {
            self.push_undo(gesture.snapshot);
        }
    }

    /// Cancels the interactive scale gesture and restores the strokes.
    pub fn cancel_scale(&mut self) {
        if let Some(gesture) = self.scale_gesture.take() {
            self.strokes = gesture.snapshot;
            self.revision += 1;
        }
    }

    /// Scales the selected strokes uniformly around the centre of their
    /// bounding box by `factor`, clamped to the page area (`page_size`). One
    /// undo step.
    ///
    /// Returns `false` when nothing is selected or `factor` is not a positive
    /// finite number.
    pub fn scale_selection(&mut self, factor: f32, page_size: PageSize) -> bool {
        if !factor.is_finite() || factor <= 0.0 {
            return false;
        }
        let Some((min_x, min_y, max_x, max_y)) = self.selection_bounds() else {
            return false;
        };
        let centre_x = (min_x + max_x) / 2.0;
        let centre_y = (min_y + max_y) / 2.0;
        let snapshot = self.strokes.clone();
        let selection: Vec<StrokeId> = self
            .strokes
            .iter()
            .filter(|stroke| stroke.page == self.page && self.selection.contains(&stroke.id))
            .map(|stroke| stroke.id)
            .collect();
        let mut changed = false;
        for stroke in &mut self.strokes {
            if !selection.contains(&stroke.id) {
                continue;
            }
            let scaled: Vec<InkPoint> = stroke
                .points
                .iter()
                .map(|point| {
                    let x = centre_x + (point.x - centre_x) * factor;
                    let y = centre_y + (point.y - centre_y) * factor;
                    InkPoint::new(x, y).clamped(page_size)
                })
                .collect();
            if scaled != stroke.points {
                stroke.points = scaled;
                changed = true;
            }
        }
        if !changed {
            return false;
        }
        self.revision += 1;
        self.push_undo(snapshot);
        true
    }

    /// Undoes the last change. Returns `false` if there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        self.abort_interaction();
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.strokes, previous);
        self.redo.push(current);
        self.selection.clear();
        self.revision += 1;
        true
    }

    /// Redoes the last undone change. Returns `false` if there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        self.abort_interaction();
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.strokes, next);
        self.undo.push(current);
        self.selection.clear();
        self.revision += 1;
        true
    }

    // --- internals ----------------------------------------------------------

    fn allocate_id(&mut self) -> StrokeId {
        let id = StrokeId::new(self.next_id);
        self.next_id += 1;
        id
    }

    /// Drops active gesture state without touching strokes or history.
    fn abort_interaction(&mut self) {
        self.interaction = Interaction::Idle;
        self.gesture_snapshot = None;
    }

    /// Records the gesture's start snapshot as an undo step (once per gesture).
    fn record_undo(&mut self) {
        if let Some(snapshot) = self.gesture_snapshot.take() {
            self.push_undo(snapshot);
        }
    }

    fn push_undo(&mut self, snapshot: Vec<Stroke>) {
        self.undo.push(snapshot);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn hits_selection(&self, point: InkPoint) -> bool {
        self.strokes.iter().any(|stroke| {
            self.selection.contains(&stroke.id)
                && stroke.page == self.page
                && distance_to_polyline(point, &stroke.points)
                    <= SELECTION_HIT_TOLERANCE_PT + stroke.style.width_pt / 2.0
        })
    }

    fn apply_move(&mut self, moving: &mut Interaction, point: InkPoint, page_size: PageSize) {
        let Interaction::Moving {
            start,
            origin,
            changed,
        } = moving
        else {
            return;
        };
        let delta_x = point.x - start.x;
        let delta_y = point.y - start.y;
        if delta_x == 0.0 && delta_y == 0.0 {
            return;
        }

        let mut any_change = false;
        for (id, original_points) in origin.iter() {
            if let Some(stroke) = self.strokes.iter_mut().find(|stroke| stroke.id == *id) {
                let moved: Vec<InkPoint> = original_points
                    .iter()
                    .map(|pt| InkPoint::new(pt.x + delta_x, pt.y + delta_y).clamped(page_size))
                    .collect();
                if stroke.points != moved {
                    stroke.points = moved;
                    any_change = true;
                }
            }
        }

        if any_change {
            self.revision += 1;
            if !*changed {
                *changed = true;
                self.record_undo();
            }
        }
    }

    fn erase_at(&mut self, point: InkPoint) {
        let page = self.page;
        match self.eraser_mode {
            EraserMode::Object => {
                let mut removed = false;
                self.strokes.retain(|stroke| {
                    let hit = stroke.page == page
                        && distance_to_polyline(point, &stroke.points)
                            <= ERASER_RADIUS_PT + stroke.style.width_pt / 2.0;
                    removed |= hit;
                    !hit
                });
                if removed {
                    self.revision += 1;
                    self.record_undo();
                    self.selection
                        .retain(|id| self.strokes.iter().any(|stroke| stroke.id == *id));
                }
            }
            EraserMode::Partial => self.erase_partial_at(point),
        }
    }

    /// Removes the parts of the page's strokes under the eraser, splitting
    /// touched strokes into the remaining pieces.
    fn erase_partial_at(&mut self, point: InkPoint) {
        let page = self.page;
        let mut changed = false;
        let mut next_strokes: Vec<Stroke> = Vec::with_capacity(self.strokes.len());
        let mut new_ids: Vec<(StrokeId, StrokeId)> = Vec::new();
        for stroke in std::mem::take(&mut self.strokes) {
            let radius = ERASER_RADIUS_PT + stroke.style.width_pt / 2.0;
            let hit = stroke.page == page && distance_to_polyline(point, &stroke.points) <= radius;
            if !hit {
                next_strokes.push(stroke);
                continue;
            }
            // A stroke without stored pressures uses speed-simulated pressure
            // at render time. Splitting must keep that convention: do not
            // invent per-point pressures (that would suddenly render the
            // remaining pieces much thicker).
            let has_stored_pressures =
                !stroke.pressures.is_empty() && stroke.pressures.len() == stroke.points.len();
            let pieces = split_polyline(&stroke.points, &stroke.pressures, point, radius);
            if pieces.len() == 1 && pieces[0].0 == stroke.points {
                next_strokes.push(stroke);
                continue;
            }
            changed = true;
            let mut first = Some(stroke.id);
            for (points, pressures) in pieces {
                let id = if let Some(id) = first.take() {
                    id
                } else {
                    let id = self.allocate_id();
                    new_ids.push((stroke.id, id));
                    id
                };
                next_strokes.push(Stroke {
                    id,
                    page: stroke.page,
                    style: stroke.style,
                    points,
                    pressures: if has_stored_pressures {
                        pressures
                    } else {
                        Vec::new()
                    },
                });
            }
        }
        self.strokes = next_strokes;
        if changed {
            self.revision += 1;
            self.record_undo();
            // Keep selection consistent: ids of split strokes that vanished
            // are dropped, new piece ids inherit nothing.
            let existing: Vec<StrokeId> = self
                .strokes
                .iter()
                .filter(|stroke| stroke.page == page)
                .map(|stroke| stroke.id)
                .collect();
            for (old, new) in new_ids {
                if self.selection.contains(&old) {
                    self.selection.push(new);
                }
            }
            self.selection.retain(|id| existing.contains(id));
        }
    }

    fn apply_lasso_selection(&mut self, polygon: &[InkPoint]) {
        self.selection.clear();
        if polygon.len() < 3 {
            return;
        }
        self.selection = self
            .strokes
            .iter()
            .filter(|stroke| stroke.page == self.page && stroke_intersects_polygon(stroke, polygon))
            .map(|stroke| stroke.id)
            .collect();
    }
}

/// Splits a polyline (with aligned pressures) at the circle centred at
/// `center` with `radius`, returning the pieces outside the circle. Points and
/// pressures are interpolated at the circle crossing.
///
/// A piece with a single point is kept only when the original polyline had a
/// single point too; otherwise empty/degenerate pieces are dropped.
fn split_polyline(
    points: &[InkPoint],
    pressures: &[f32],
    center: InkPoint,
    radius: f32,
) -> Vec<(Vec<InkPoint>, Vec<f32>)> {
    if points.is_empty() {
        return Vec::new();
    }
    let pressure_at = |index: usize| pressures.get(index).copied().unwrap_or(1.0);
    let single = points.len() == 1;
    if single {
        if points[0].distance_to(center) > radius {
            return vec![(points.to_vec(), vec![pressure_at(0)])];
        }
        return Vec::new();
    }

    let mut pieces: Vec<Vec<(InkPoint, f32)>> = Vec::new();
    let mut current: Vec<(InkPoint, f32)> = Vec::new();
    let push = |piece: &mut Vec<(InkPoint, f32)>, point: InkPoint, pressure: f32| {
        if piece
            .last()
            .is_some_and(|(last, _)| last.distance_to(point) < 1e-3)
        {
            return;
        }
        piece.push((point, pressure));
    };
    if points[0].distance_to(center) > radius {
        push(&mut current, points[0], pressure_at(0));
    }

    for (index, pair) in points.windows(2).enumerate() {
        let a = pair[0];
        let b = pair[1];
        let (pa, pb) = (pressure_at(index), pressure_at(index + 1));
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let fx = a.x - center.x;
        let fy = a.y - center.y;
        let qa = dx * dx + dy * dy;
        if qa <= f32::EPSILON {
            continue;
        }
        let qb = 2.0 * (fx * dx + fy * dy);
        let qc = fx * fx + fy * fy - radius * radius;
        let disc = qb * qb - 4.0 * qa * qc;
        if disc <= 0.0 {
            if qc > 0.0 {
                // Fully outside.
                push(&mut current, b, pb);
            } else if !current.is_empty() {
                // Fully inside: cut here.
                pieces.push(std::mem::take(&mut current));
            }
            continue;
        }
        let root = disc.sqrt();
        let raw_in = (-qb - root) / (2.0 * qa);
        let raw_out = (-qb + root) / (2.0 * qa);
        if raw_out <= 0.0 || raw_in >= 1.0 {
            // The circle does not intersect the segment itself (both roots
            // outside [0, 1]).
            if qc > 0.0 {
                push(&mut current, b, pb);
            } else if !current.is_empty() {
                pieces.push(std::mem::take(&mut current));
            }
            continue;
        }
        let t_in = raw_in.clamp(0.0, 1.0);
        let t_out = raw_out.clamp(0.0, 1.0);
        let point_at = |t: f32| InkPoint::new(a.x + dx * t, a.y + dy * t);
        if t_in > 0.0 && raw_in > 0.0 {
            push(&mut current, point_at(t_in), pa + (pb - pa) * t_in);
        }
        if !current.is_empty() {
            pieces.push(std::mem::take(&mut current));
        }
        if t_out < 1.0 && raw_out < 1.0 {
            push(&mut current, point_at(t_out), pa + (pb - pa) * t_out);
            push(&mut current, b, pb);
        }
    }
    if !current.is_empty() {
        pieces.push(current);
    }

    pieces
        .into_iter()
        .filter(|piece| single || piece.len() >= 2)
        .map(|piece| {
            let (points, pressures): (Vec<_>, Vec<_>) = piece.into_iter().unzip();
            (points, pressures)
        })
        .collect()
}

/// Clamps a raw pointer pressure to `0..=1`; returns `None` for non-finite values.
fn clamp_pressure(value: f32) -> Option<f32> {
    value.is_finite().then(|| value.clamp(0.0, 1.0))
}

/// Whether any point of the stroke lies inside `polygon` or any segment of the
/// stroke intersects an edge of `polygon`.
fn stroke_intersects_polygon(stroke: &Stroke, polygon: &[InkPoint]) -> bool {
    if stroke
        .points
        .iter()
        .any(|point| point_in_polygon(*point, polygon))
    {
        return true;
    }
    let count = polygon.len();
    let stroke_segments: Vec<(InkPoint, InkPoint)> = match stroke.points.as_slice() {
        [] => Vec::new(),
        [only] => vec![(*only, *only)],
        points => points.windows(2).map(|pair| (pair[0], pair[1])).collect(),
    };
    stroke_segments.into_iter().any(|(a, b)| {
        (0..count)
            .any(|index| segments_intersect(a, b, polygon[index], polygon[(index + 1) % count]))
    })
}

/// Moves every stroke on `index` or later one page down.
fn shift_pages(strokes: &mut [Stroke], index: usize) {
    for stroke in strokes {
        if stroke.page >= index {
            stroke.page += 1;
        }
    }
}

fn shift_pages_in_history(history: &mut [Vec<Stroke>], index: usize) {
    for snapshot in history {
        shift_pages(snapshot, index);
    }
}
