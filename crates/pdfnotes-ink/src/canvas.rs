//! The annotation canvas: strokes, tool state machine, selection and undo.
//!
//! This is the GUI-independent heart of the drawing tools. The UI shell feeds
//! pointer events ([`InkCanvas::pointer_down`], [`InkCanvas::pointer_move`],
//! [`InkCanvas::pointer_up`]) in page coordinates and reads back the strokes to
//! paint. All behaviour is deterministic and unit-tested.

use pdfnotes_core::PageSize;

use crate::geometry::{InkPoint, distance_to_polyline, point_in_polygon, segments_intersect};
use crate::outline::pressures_for_stroke;
use crate::smoothing::{DEFAULT_STABILIZER_STRENGTH, Stabilizer, smooth_scalars, smooth_stroke};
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

#[derive(Debug, Clone, PartialEq)]
enum Interaction {
    Idle,
    Drawing {
        stroke: Stroke,
        /// Clamped raw pointer position of the latest sample (used to end the
        /// committed stroke exactly at the pen position despite stabilizer lag).
        last_raw: InkPoint,
    },
    Erasing,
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
            size: StrokeSize::Medium,
            pen_color: StrokeStyle::PEN.color,
            highlighter_color: StrokeStyle::HIGHLIGHTER.color,
            stabilizer: Stabilizer::new(DEFAULT_STABILIZER_STRENGTH),
            selection: Vec::new(),
            interaction: Interaction::Idle,
            gesture_snapshot: None,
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
        self.abort_interaction();
        let clamped = point.clamped(page_size);

        match self.tool {
            Tool::Pen | Tool::Highlighter => {
                let mut style = self
                    .tool
                    .stroke_style(self.size)
                    .unwrap_or(StrokeStyle::PEN);
                style.color = self.color_for(style.kind);
                let id = self.allocate_id();
                self.gesture_snapshot = Some(self.strokes.clone());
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
                };
            }
            Tool::Eraser => {
                self.gesture_snapshot = Some(self.strokes.clone());
                self.interaction = Interaction::Erasing;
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
        let clamped = point.clamped(page_size);

        match std::mem::replace(&mut self.interaction, Interaction::Idle) {
            Interaction::Idle => {}
            mut drawing @ Interaction::Drawing { .. } => {
                // Stabilization only applies to drawing; other tools ignore it.
                let stabilized = self.stabilizer.push(clamped);
                if let Interaction::Drawing { stroke, last_raw } = &mut drawing {
                    *last_raw = clamped;
                    let last = stroke.points.last().copied().unwrap_or(stabilized);
                    if last.distance_to(stabilized) >= MIN_POINT_DISTANCE_PT {
                        stroke.points.push(stabilized);
                    }
                }
                self.interaction = drawing;
            }
            erasing @ Interaction::Erasing => {
                self.interaction = erasing;
                self.erase_at(clamped);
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
            Interaction::Idle | Interaction::Erasing | Interaction::Moving { .. } => {
                self.gesture_snapshot = None;
            }
            Interaction::Drawing {
                mut stroke,
                last_raw,
            } => {
                self.record_undo();
                // End the stroke at the actual pen position, not at the lagging
                // stabilized position.
                if let Some(last) = stroke.points.last().copied()
                    && last.distance_to(last_raw) >= MIN_POINT_DISTANCE_PT
                {
                    stroke.points.push(last_raw);
                }
                // Simulate ballpoint-like pressure from the sampling speed and
                // refine points and pressures together into a smooth curve.
                let pressures = pressures_for_stroke(&stroke.points, stroke.style.width_pt);
                stroke.pressures = smooth_scalars(&pressures);
                stroke.points = smooth_stroke(&stroke.points);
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
