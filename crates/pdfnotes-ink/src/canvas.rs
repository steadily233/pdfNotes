//! The annotation canvas: strokes, tool state machine, selection and undo.
//!
//! This is the GUI-independent heart of the drawing tools. The UI shell feeds
//! pointer events ([`InkCanvas::pointer_down`], [`InkCanvas::pointer_move`],
//! [`InkCanvas::pointer_up`]) in page coordinates and reads back the strokes to
//! paint. All behaviour is deterministic and unit-tested.

use pdfnotes_core::{PageSize, TextLine};

use crate::geometry::{
    InkPoint, distance_between_segments, distance_to_polyline, point_in_polygon, polyline_bounds,
    polyline_hits_capsule, segments_intersect,
};
use crate::highlight::snap_highlighter_to_lines;
use crate::image::{ImageElement, scale_rect};
use crate::shapes::{ShapeKind, shape_points};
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
    /// Draws a geometric shape (see [`InkCanvas::shape_kind`]) by dragging.
    Shape,
    /// Constant-width fineliner: fixed stroke width from start to end (no
    /// pressure/taper), suitable for tidy notes.
    FixedPen,
}

impl Tool {
    /// The stroke style produced by this tool for the given size preset, or
    /// `None` for non-drawing tools.
    pub fn stroke_style(self, size: StrokeSize) -> Option<StrokeStyle> {
        match self {
            Self::Pen | Self::Shape => Some(StrokeStyle::pen(size)),
            Self::Highlighter => Some(StrokeStyle::highlighter(size)),
            Self::FixedPen => Some(StrokeStyle::fixed_pen(size)),
            Self::Eraser | Self::Lasso => None,
        }
    }

    /// The stroke kind this tool draws, or `None` for non-drawing tools.
    pub const fn stroke_kind(self) -> Option<StrokeKind> {
        match self {
            Self::Pen | Self::Shape => Some(StrokeKind::Pen),
            Self::Highlighter => Some(StrokeKind::Highlighter),
            Self::FixedPen => Some(StrokeKind::FixedPen),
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
            crate::canvas::Tool::Pen
            | crate::canvas::Tool::Shape
            | crate::canvas::Tool::FixedPen => &PEN,
            crate::canvas::Tool::Highlighter => &HIGHLIGHTER,
            crate::canvas::Tool::Eraser | crate::canvas::Tool::Lasso => &[],
        }
    }
}

/// Snapshot of the full editable state (strokes + images) for undo/redo.
#[derive(Debug, Clone, PartialEq, Default)]
struct HistoryEntry {
    strokes: Vec<Stroke>,
    images: Vec<ImageElement>,
}

/// State of an interactive (drag) scale gesture.
#[derive(Debug, Clone, PartialEq)]
struct ScaleGesture {
    snapshot: HistoryEntry,
    /// Ids of the scaled strokes (selection at gesture start).
    selection: Vec<StrokeId>,
    centre: (f32, f32),
}

/// State of an interactive rotate gesture (the selection turns around the
/// centre of its bounding box; angles are absolute, relative to the snapshot).
#[derive(Debug, Clone, PartialEq)]
struct RotateGesture {
    snapshot: HistoryEntry,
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
    /// Dragging a geometric shape from `start` to the current pointer.
    Shaping {
        start: InkPoint,
        current: InkPoint,
        style: StrokeStyle,
    },
    Lasso {
        points: Vec<InkPoint>,
    },
    Moving {
        start: InkPoint,
        origin: Vec<(StrokeId, Vec<InkPoint>)>,
        /// Original image placement (id, origin, width, height).
        origin_images: Vec<(StrokeId, InkPoint, f32, f32)>,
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
    /// Raster images placed on the pages (screenshots etc.).
    images: Vec<ImageElement>,
    next_id: u64,
    page: usize,
    tool: Tool,
    shape_kind: ShapeKind,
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
    gesture_snapshot: Option<HistoryEntry>,
    /// Snapshot + pivot of an interactive scale gesture (see
    /// [`InkCanvas::begin_scale`]).
    scale_gesture: Option<ScaleGesture>,
    /// Snapshot + pivot of an interactive rotate gesture (see
    /// [`InkCanvas::begin_rotate`]).
    rotate_gesture: Option<RotateGesture>,
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    /// Text lines of the current page (see [`InkCanvas::set_text_lines`]):
    /// highlighter strokes drawn over them snap to the line on release.
    text_lines: Vec<TextLine>,
    /// Monotonic counter bumped on every change to the stroke list; lets
    /// callers (autosave) detect edits cheaply.
    revision: u64,
}

impl InkCanvas {
    /// Creates an empty canvas for the given zero-based page, with [`Tool::Pen`].
    pub fn new(page: usize) -> Self {
        Self {
            strokes: Vec::new(),
            images: Vec::new(),
            next_id: 1,
            page,
            tool: Tool::Pen,
            shape_kind: ShapeKind::Rectangle,
            eraser_mode: EraserMode::Object,
            size: StrokeSize::Medium,
            pen_color: StrokeStyle::PEN.color,
            highlighter_color: StrokeStyle::HIGHLIGHTER.color,
            stabilizer: Stabilizer::new(DEFAULT_STABILIZER_STRENGTH),
            selection: Vec::new(),
            interaction: Interaction::Idle,
            gesture_snapshot: None,
            scale_gesture: None,
            rotate_gesture: None,
            undo: Vec::new(),
            redo: Vec::new(),
            text_lines: Vec::new(),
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

    /// The geometric shape drawn by [`Tool::Shape`].
    pub const fn shape_kind(&self) -> ShapeKind {
        self.shape_kind
    }

    /// Chooses the geometric shape drawn by [`Tool::Shape`]. Cancels a shape
    /// currently being dragged.
    pub fn set_shape_kind(&mut self, kind: ShapeKind) {
        if self.shape_kind == kind {
            return;
        }
        self.cancel();
        self.shape_kind = kind;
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

    /// The colour used for new pen/fineliner/shape strokes (independent of
    /// the active tool).
    pub const fn pen_color(&self) -> Rgba8 {
        self.pen_color
    }

    /// Sets the pen colour (pen, fineliner and shape strokes).
    pub fn set_pen_color(&mut self, color: Rgba8) {
        self.pen_color = color;
    }

    /// The colour used for new highlighter strokes (independent of the active
    /// tool).
    pub const fn highlighter_color(&self) -> Rgba8 {
        self.highlighter_color
    }

    /// Sets the highlighter colour, with the same alpha normalisation as
    /// [`InkCanvas::set_color`] (an opaque alpha gets the default translucent
    /// alpha; others are clamped to the allowed range).
    pub fn set_highlighter_color(&mut self, color: Rgba8) {
        let alpha = if color.a == u8::MAX {
            StrokeStyle::HIGHLIGHTER.color.a
        } else {
            color.a.clamp(MIN_HIGHLIGHTER_ALPHA, MAX_HIGHLIGHTER_ALPHA)
        };
        self.highlighter_color = Rgba8::new(color.r, color.g, color.b, alpha);
    }

    /// The colour for strokes of the given kind.
    const fn color_for(&self, kind: StrokeKind) -> Rgba8 {
        match kind {
            StrokeKind::Pen | StrokeKind::FixedPen => self.pen_color,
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

    /// All images of all pages.
    pub fn images(&self) -> &[ImageElement] {
        &self.images
    }

    /// Images placed on the given page.
    pub fn images_on_page(&self, page: usize) -> impl Iterator<Item = &ImageElement> + '_ {
        self.images.iter().filter(move |image| image.page == page)
    }

    /// Finds an image by id.
    pub fn image(&self, id: StrokeId) -> Option<&ImageElement> {
        self.images.iter().find(|image| image.id == id)
    }

    /// Places a new image on the current page (one undo step). Returns the
    /// element. The image is clamped to the page.
    pub fn add_image(&mut self, mut image: ImageElement, page_size: PageSize) -> ImageElement {
        let id = self.allocate_id();
        image.id = id;
        image.page = self.page;
        image.width_pt = image.width_pt.max(1.0);
        image.height_pt = image.height_pt.max(1.0);
        // Clamp fully inside the page (shrink if needed).
        image.width_pt = image.width_pt.min(page_size.width_pt());
        image.height_pt = image.height_pt.min(page_size.height_pt());
        image.origin.x = image
            .origin
            .x
            .clamp(0.0, (page_size.width_pt() - image.width_pt).max(0.0));
        image.origin.y = image
            .origin
            .y
            .clamp(0.0, (page_size.height_pt() - image.height_pt).max(0.0));
        let snapshot_s = self.strokes.clone();
        let snapshot_i = self.images.clone();
        self.push_undo_with_images(snapshot_s, snapshot_i);
        self.images.push(image.clone());
        self.revision += 1;
        image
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
        for image in &mut self.images {
            if image.page >= index {
                image.page += 1;
            }
        }
        shift_pages_in_history(&mut self.undo, index);
        shift_pages_in_history(&mut self.redo, index);
        if self.page >= index {
            self.page += 1;
        }
        self.revision += 1;
    }

    /// Deletes the page at `index` (zero-based): strokes and images of that
    /// page are dropped, later pages shift up one, and the undo/redo history
    /// is rewritten the same way (undo does not bring a deleted page's ink
    /// back, since the page itself is gone).
    ///
    /// Cancels the active gesture, clears the selection and bumps
    /// [`InkCanvas::revision`] (the document changed).
    pub fn delete_page_at(&mut self, index: usize) {
        self.abort_interaction();
        self.selection.clear();
        self.scale_gesture = None;
        self.strokes.retain(|stroke| stroke.page != index);
        self.strokes.iter_mut().for_each(|stroke| {
            if stroke.page > index {
                stroke.page -= 1;
            }
        });
        self.images.retain(|image| image.page != index);
        self.images.iter_mut().for_each(|image| {
            if image.page > index {
                image.page -= 1;
            }
        });
        delete_page_in_history(&mut self.undo, index);
        delete_page_in_history(&mut self.redo, index);
        if self.page > index {
            self.page -= 1;
        }
        self.text_lines.clear();
        self.revision += 1;
    }

    /// Moves the page at index `from` to index `to` (its index after the
    /// move): the ink and the undo/redo history follow their pages, the active
    /// page keeps showing the same document page.
    ///
    /// Cancels the active gesture, clears the selection and bumps
    /// [`InkCanvas::revision`] (the document changed).
    pub fn move_page(&mut self, from: usize, to: usize) {
        if from == to {
            return;
        }
        self.abort_interaction();
        self.selection.clear();
        self.scale_gesture = None;
        let remap = |page: usize| -> usize {
            if page == from {
                to
            } else if from < to && page > from && page <= to {
                page - 1
            } else if to < from && page < from && page >= to {
                page + 1
            } else {
                page
            }
        };
        for stroke in &mut self.strokes {
            stroke.page = remap(stroke.page);
        }
        for image in &mut self.images {
            image.page = remap(image.page);
        }
        move_page_in_history(&mut self.undo, from, to);
        move_page_in_history(&mut self.redo, from, to);
        self.page = remap(self.page);
        self.text_lines.clear();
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

    /// Replaces the image elements with external ones (e.g. read from a PDF).
    pub fn replace_images(&mut self, images: Vec<ImageElement>) {
        let highest = images
            .iter()
            .map(|image| image.id.value())
            .max()
            .unwrap_or(0);
        self.next_id = self.next_id.max(highest + 1);
        self.images = images;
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
    ///
    /// A highlighter drawn over text already shows the snapped highlight(s)
    /// that releasing would commit (a free stroke keeps its raw shape).
    pub fn active_stroke(&self) -> Option<&Stroke> {
        match &self.interaction {
            Interaction::Drawing { stroke, .. } => Some(stroke),
            _ => None,
        }
    }

    /// All strokes of the live preview: the active stroke, or for a
    /// highlighter over text one straight highlight per touched text line
    /// (the exact strokes [`InkCanvas::pointer_up`] will commit).
    pub fn active_preview(&self) -> Vec<Stroke> {
        let Some(stroke) = self.active_stroke() else {
            return Vec::new();
        };
        if stroke.style.kind == StrokeKind::Highlighter && !self.text_lines.is_empty() {
            let snapped = snap_highlighter_to_lines(stroke, &self.text_lines);
            if !snapped.is_empty() {
                return snapped;
            }
        }
        vec![stroke.clone()]
    }

    /// The shape currently being dragged (page points, for live preview), or
    /// `None` when no shape drag is in progress.
    pub fn active_shape(&self) -> Option<(ShapeKind, Vec<InkPoint>)> {
        match &self.interaction {
            Interaction::Shaping { start, current, .. } => Some((
                self.shape_kind,
                shape_points(self.shape_kind, *start, *current),
            )),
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

    /// Switches the current page. Cancels the active gesture, clears the
    /// selection and drops the text lines of the previous page.
    pub fn set_page(&mut self, page: usize) {
        if self.page == page {
            return;
        }
        self.cancel();
        self.page = page;
        self.selection.clear();
        self.text_lines.clear();
    }

    /// Sets the text lines of the current page (page points, top-left origin,
    /// y down; see `pdfnotes_render::PdfDocument::text_lines`).
    ///
    /// Highlighter strokes that touch one of these lines are snapped to the
    /// line when the stroke is committed (see
    /// [`crate::highlight::snap_highlighter_to_lines`]): they become straight
    /// horizontal highlights centred on the text line and spanning its text
    /// extent. Use an empty slice to disable snapping.
    pub fn set_text_lines(&mut self, lines: Vec<TextLine>) {
        self.text_lines = lines;
    }

    /// The text lines currently set for this page.
    pub fn text_lines(&self) -> &[TextLine] {
        &self.text_lines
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
            Tool::Pen | Tool::Highlighter | Tool::FixedPen => {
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
                        sharp: false,
                    },
                    last_raw: clamped,
                    pressures: pressure.map(|value| vec![value]).unwrap_or_default(),
                    has_real_pressure: pressure.is_some(),
                    last_pressure: pressure,
                };
            }
            Tool::Eraser => {
                self.gesture_snapshot = Some(self.snapshot());
                self.interaction = Interaction::Erasing {
                    last: Some(clamped),
                };
                self.erase_along(clamped, clamped);
            }
            Tool::Shape => {
                let mut style = Tool::Shape
                    .stroke_style(self.size)
                    .unwrap_or(StrokeStyle::PEN);
                style.color = self.pen_color;
                self.interaction = Interaction::Shaping {
                    start: clamped,
                    current: clamped,
                    style,
                };
            }
            Tool::Lasso => {
                if !self.selection.is_empty() && self.hits_selection(clamped) {
                    let origin = self
                        .strokes
                        .iter()
                        .filter(|stroke| self.selection.contains(&stroke.id))
                        .map(|stroke| (stroke.id, stroke.points.clone()))
                        .collect();
                    self.gesture_snapshot = Some(self.snapshot());
                    let origin_images = self
                        .images
                        .iter()
                        .filter(|image| self.selection.contains(&image.id))
                        .map(|image| (image.id, image.origin, image.width_pt, image.height_pt))
                        .collect();
                    self.interaction = Interaction::Moving {
                        start: clamped,
                        origin,
                        origin_images,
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
            mut erasing @ Interaction::Erasing { .. } => {
                let previous = match erasing {
                    Interaction::Erasing { last } => last,
                    _ => None,
                };
                let from = previous.unwrap_or(clamped);
                if let Interaction::Erasing { last } = &mut erasing {
                    *last = Some(clamped);
                }
                self.interaction = erasing;
                // One single-pass erase for the whole swept drag step (no gap
                // between samples, no per-sample rescans of every stroke).
                self.erase_along(from, clamped);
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
            mut shaping @ Interaction::Shaping { .. } => {
                if let Interaction::Shaping { current, .. } = &mut shaping {
                    *current = clamped;
                }
                self.interaction = shaping;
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
            Interaction::Shaping {
                start,
                current,
                style,
            } => {
                let points = shape_points(self.shape_kind, start, current);
                if points.len() >= 2 {
                    let snapshot = self.snapshot();
                    self.push_undo_entry(snapshot);
                    let id = self.allocate_id();
                    self.strokes.push(Stroke {
                        id,
                        page: self.page,
                        style,
                        points,
                        pressures: Vec::new(),
                        sharp: true,
                    });
                    self.revision += 1;
                }
            }
            Interaction::Drawing {
                mut stroke,
                last_raw,
                mut pressures,
                has_real_pressure,
                last_pressure,
            } => {
                let snapshot = self.snapshot();
                self.push_undo_entry(snapshot);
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
                // A constant-width fineliner ignores pressure entirely.
                stroke.pressures = if stroke.style.kind != StrokeKind::FixedPen
                    && has_real_pressure
                    && pressures.len() == stroke.points.len()
                {
                    pressures
                } else {
                    Vec::new()
                };
                stroke.sharp = false;
                // Highlighter over text: snap the stroke to the touched text
                // line(s) — one straight highlight per line (GoodNotes-style).
                // Strokes that touch no text line stay free.
                let snapped = if stroke.style.kind == StrokeKind::Highlighter {
                    snap_highlighter_to_lines(&stroke, &self.text_lines)
                } else {
                    Vec::new()
                };
                if snapped.is_empty() {
                    self.strokes.push(stroke);
                } else {
                    for (index, mut snapped_stroke) in snapped.into_iter().enumerate() {
                        if index > 0 {
                            snapped_stroke.id = self.allocate_id();
                        }
                        self.strokes.push(snapped_stroke);
                    }
                }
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
            origin,
            origin_images,
            changed,
            ..
        } = interaction
        {
            for (id, original_points) in origin {
                if let Some(stroke) = self.strokes.iter_mut().find(|stroke| stroke.id == id) {
                    stroke.points = original_points;
                }
            }
            for (id, original_origin, width, height) in origin_images {
                if let Some(image) = self.images.iter_mut().find(|image| image.id == id) {
                    image.origin = original_origin;
                    image.width_pt = width;
                    image.height_pt = height;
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
        let snapshot = self.snapshot();
        self.push_undo_entry(snapshot);
        let selection = std::mem::take(&mut self.selection);
        self.strokes
            .retain(|stroke| !selection.contains(&stroke.id));
        self.images.retain(|image| !selection.contains(&image.id));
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
        for image in &self.images {
            if image.page != self.page || !self.selection.contains(&image.id) {
                continue;
            }
            let (min_x, min_y, max_x, max_y) = image.bounds();
            result = Some(match result {
                None => (min_x, min_y, max_x, max_y),
                Some((a, b, c, d)) => (a.min(min_x), b.min(min_y), c.max(max_x), d.max(max_y)),
            });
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
        let mut selection: Vec<StrokeId> = self
            .strokes
            .iter()
            .filter(|stroke| stroke.page == self.page && self.selection.contains(&stroke.id))
            .map(|stroke| stroke.id)
            .collect();
        selection.extend(
            self.images
                .iter()
                .filter(|image| image.page == self.page && self.selection.contains(&image.id))
                .map(|image| image.id),
        );
        self.scale_gesture = Some(ScaleGesture {
            snapshot: self.snapshot(),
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
        let mut entry = gesture.snapshot.clone();
        for image in &mut entry.images {
            if !gesture.selection.contains(&image.id) {
                continue;
            }
            let centre = gesture.centre;
            let (origin, width, height) = scale_rect(
                image.origin,
                image.width_pt,
                image.height_pt,
                centre,
                factor,
            );
            image.origin = InkPoint::new(
                origin.x.clamp(0.0, (page_size.width_pt() - width).max(0.0)),
                origin
                    .y
                    .clamp(0.0, (page_size.height_pt() - height).max(0.0)),
            );
            image.width_pt = width.min(page_size.width_pt());
            image.height_pt = height.min(page_size.height_pt());
        }
        for stroke in &mut entry.strokes {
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
        if entry.strokes != self.strokes || entry.images != self.images {
            self.strokes = entry.strokes;
            self.images = entry.images;
            self.revision += 1;
        }
    }

    /// Ends the interactive scale gesture, recording one undo step if the
    /// strokes changed. Does nothing without an active gesture.
    pub fn end_scale(&mut self) {
        if let Some(gesture) = self.scale_gesture.take()
            && (gesture.snapshot.strokes != self.strokes || gesture.snapshot.images != self.images)
        {
            self.push_undo_entry(gesture.snapshot);
        }
    }

    /// Cancels the interactive scale gesture and restores the strokes.
    pub fn cancel_scale(&mut self) {
        if let Some(gesture) = self.scale_gesture.take() {
            self.strokes = gesture.snapshot.strokes;
            self.images = gesture.snapshot.images;
            self.revision += 1;
        }
    }

    /// Starts an interactive rotate gesture: records the current state and
    /// the pivot (centre of the selection bounds). Call
    /// [`InkCanvas::rotate_gesture`] while dragging, then
    /// [`InkCanvas::end_rotate`] (one undo step) or [`InkCanvas::cancel_rotate`].
    ///
    /// Does nothing when nothing is selected.
    pub fn begin_rotate(&mut self) {
        let Some((min_x, min_y, max_x, max_y)) = self.selection_bounds() else {
            return;
        };
        let mut selection: Vec<StrokeId> = self
            .strokes
            .iter()
            .filter(|stroke| stroke.page == self.page && self.selection.contains(&stroke.id))
            .map(|stroke| stroke.id)
            .collect();
        selection.extend(
            self.images
                .iter()
                .filter(|image| image.page == self.page && self.selection.contains(&image.id))
                .map(|image| image.id),
        );
        self.rotate_gesture = Some(RotateGesture {
            snapshot: self.snapshot(),
            selection,
            centre: ((min_x + max_x) / 2.0, (min_y + max_y) / 2.0),
        });
    }

    /// Applies an absolute rotation `angle` (radians, clockwise on screen)
    /// relative to the gesture's start snapshot (live preview, no undo step
    /// yet). Does nothing without an active gesture.
    pub fn rotate_gesture(&mut self, angle: f32, page_size: PageSize) {
        if !angle.is_finite() {
            return;
        }
        let Some(gesture) = self.rotate_gesture.clone() else {
            return;
        };
        let mut entry = gesture.snapshot.clone();
        rotate_entry(
            &mut entry,
            &gesture.selection,
            gesture.centre,
            angle,
            page_size,
        );
        if entry.strokes != self.strokes || entry.images != self.images {
            self.strokes = entry.strokes;
            self.images = entry.images;
            self.revision += 1;
        }
    }

    /// Ends the interactive rotate gesture, recording one undo step if the
    /// selection changed. Does nothing without an active gesture.
    pub fn end_rotate(&mut self) {
        if let Some(gesture) = self.rotate_gesture.take()
            && (gesture.snapshot.strokes != self.strokes || gesture.snapshot.images != self.images)
        {
            self.push_undo_entry(gesture.snapshot);
        }
    }

    /// Cancels the interactive rotate gesture and restores the strokes.
    pub fn cancel_rotate(&mut self) {
        if let Some(gesture) = self.rotate_gesture.take() {
            self.strokes = gesture.snapshot.strokes;
            self.images = gesture.snapshot.images;
            self.revision += 1;
        }
    }

    /// Rotates the selected strokes and images by `angle` radians (clockwise
    /// on screen) around the centre of their bounding box, clamped to the page
    /// area (`page_size`). One undo step.
    ///
    /// Returns `false` when nothing is selected or `angle` is not finite.
    /// Images are rotated in 90° steps: the bounding box is turned around the
    /// centre and the width/height follow the rotation (an image has no
    /// rotation attribute of its own in the PDF annotation).
    pub fn rotate_selection(&mut self, angle: f32, page_size: PageSize) -> bool {
        if !angle.is_finite() {
            return false;
        }
        let Some((min_x, min_y, max_x, max_y)) = self.selection_bounds() else {
            return false;
        };
        let centre = ((min_x + max_x) / 2.0, (min_y + max_y) / 2.0);
        let selection: Vec<StrokeId> = self
            .strokes
            .iter()
            .filter(|stroke| stroke.page == self.page && self.selection.contains(&stroke.id))
            .map(|stroke| stroke.id)
            .collect::<Vec<_>>();
        let mut selection = selection;
        selection.extend(
            self.images
                .iter()
                .filter(|image| image.page == self.page && self.selection.contains(&image.id))
                .map(|image| image.id),
        );
        let snapshot = self.snapshot();
        let mut entry = snapshot.clone();
        rotate_entry(&mut entry, &selection, centre, angle, page_size);
        if entry.strokes == self.strokes && entry.images == self.images {
            return false;
        }
        self.strokes = entry.strokes;
        self.images = entry.images;
        self.revision += 1;
        self.push_undo_entry(snapshot);
        true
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
        let snapshot = self.snapshot();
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
        for image in &mut self.images {
            if image.page != self.page || !self.selection.contains(&image.id) {
                continue;
            }
            let (origin, width, height) = scale_rect(
                image.origin,
                image.width_pt,
                image.height_pt,
                (centre_x, centre_y),
                factor,
            );
            let width = width.min(page_size.width_pt());
            let height = height.min(page_size.height_pt());
            let origin = InkPoint::new(
                origin.x.clamp(0.0, (page_size.width_pt() - width).max(0.0)),
                origin
                    .y
                    .clamp(0.0, (page_size.height_pt() - height).max(0.0)),
            );
            if image.origin != origin || image.width_pt != width || image.height_pt != height {
                image.origin = origin;
                image.width_pt = width;
                image.height_pt = height;
                changed = true;
            }
        }
        if !changed {
            return false;
        }
        self.revision += 1;
        self.push_undo_entry(snapshot);
        true
    }

    /// Undoes the last change. Returns `false` if there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        self.abort_interaction();
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        let current = HistoryEntry {
            strokes: std::mem::replace(&mut self.strokes, previous.strokes),
            images: std::mem::replace(&mut self.images, previous.images),
        };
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
        let current = HistoryEntry {
            strokes: std::mem::replace(&mut self.strokes, next.strokes),
            images: std::mem::replace(&mut self.images, next.images),
        };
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
            self.push_undo_entry(snapshot);
        }
    }

    /// Current state snapshot (strokes + images).
    fn snapshot(&self) -> HistoryEntry {
        HistoryEntry {
            strokes: self.strokes.clone(),
            images: self.images.clone(),
        }
    }

    fn push_undo_entry(&mut self, snapshot: HistoryEntry) {
        self.undo.push(snapshot);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn push_undo_with_images(&mut self, strokes: Vec<Stroke>, images: Vec<ImageElement>) {
        self.push_undo_entry(HistoryEntry { strokes, images });
    }

    fn hits_selection(&self, point: InkPoint) -> bool {
        self.strokes.iter().any(|stroke| {
            self.selection.contains(&stroke.id)
                && stroke.page == self.page
                && distance_to_polyline(point, &stroke.points)
                    <= SELECTION_HIT_TOLERANCE_PT + stroke.style.width_pt / 2.0
        }) || self.images.iter().any(|image| {
            self.selection.contains(&image.id) && image.page == self.page && image.contains(point)
        })
    }

    fn apply_move(&mut self, moving: &mut Interaction, point: InkPoint, page_size: PageSize) {
        let Interaction::Moving {
            start,
            origin,
            origin_images,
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

        for (id, original_origin, width, height) in origin_images.iter() {
            if let Some(image) = self.images.iter_mut().find(|image| image.id == *id) {
                let max_x = (page_size.width_pt() - *width).max(0.0);
                let max_y = (page_size.height_pt() - *height).max(0.0);
                let moved_x = (original_origin.x + delta_x).clamp(0.0, max_x);
                let moved_y = (original_origin.y + delta_y).clamp(0.0, max_y);
                let moved = InkPoint::new(moved_x, moved_y);
                if image.origin != moved {
                    image.origin = moved;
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

    /// Erases everything the circular eraser touches while moving from
    /// `from` to `to` in one pass over the strokes.
    ///
    /// The hit test uses the capsule swept by the eraser (so a fast drag
    /// erases along its whole path) and a per-stroke bounding-box pre-check.
    fn erase_along(&mut self, from: InkPoint, to: InkPoint) {
        match self.eraser_mode {
            EraserMode::Object => self.erase_object_along(from, to),
            EraserMode::Partial => self.erase_partial_along(from, to),
        }
    }

    fn erase_object_along(&mut self, from: InkPoint, to: InkPoint) {
        let page = self.page;
        let (span_min_x, span_min_y, span_max_x, span_max_y) = capsule_bounds(from, to);
        let mut removed = false;
        self.strokes.retain(|stroke| {
            let hit = stroke.page == page
                && capsule_may_touch(stroke, span_min_x, span_min_y, span_max_x, span_max_y)
                && polyline_hits_capsule(
                    &stroke.points,
                    from,
                    to,
                    ERASER_RADIUS_PT + stroke.style.width_pt / 2.0,
                );
            removed |= hit;
            !hit
        });
        // Images under the eraser are removed as a whole too.
        self.images.retain(|image| {
            let hit = image.page == page
                && distance_to_segment_or_capsule(image, from, to) <= ERASER_RADIUS_PT;
            removed |= hit;
            !hit
        });
        if removed {
            self.revision += 1;
            self.record_undo();
            self.selection.retain(|id| {
                self.strokes.iter().any(|stroke| stroke.id == *id)
                    || self.images.iter().any(|image| image.id == *id)
            });
        }
    }

    /// Removes the parts of the page's strokes touched by the swept eraser,
    /// splitting them at the eraser circle (see [`InkCanvas::erase_along`]).
    fn erase_partial_along(&mut self, from: InkPoint, to: InkPoint) {
        let page = self.page;
        let (span_min_x, span_min_y, span_max_x, span_max_y) = capsule_bounds(from, to);
        let mut changed = false;
        let mut next_strokes: Vec<Stroke> = Vec::with_capacity(self.strokes.len());
        let mut new_ids: Vec<(StrokeId, StrokeId)> = Vec::new();

        for stroke in std::mem::take(&mut self.strokes) {
            if stroke.page != page
                || !capsule_may_touch(&stroke, span_min_x, span_min_y, span_max_x, span_max_y)
            {
                next_strokes.push(stroke);
                continue;
            }
            let reach = ERASER_RADIUS_PT + stroke.style.width_pt / 2.0;
            if !polyline_hits_capsule(&stroke.points, from, to, reach) {
                next_strokes.push(stroke);
                continue;
            }
            // A stroke without stored pressures uses speed-simulated pressure
            // at render time. Splitting must keep that convention: do not
            // invent per-point pressures (that would suddenly render the
            // remaining pieces much thicker).
            let has_stored_pressures =
                !stroke.pressures.is_empty() && stroke.pressures.len() == stroke.points.len();
            let original_len = stroke.points.len();
            let original_first = stroke.points.first().copied();
            let original_last = stroke.points.last().copied();

            // Split against overlapping eraser circles sampled along the
            // swept segment (step <= half the radius -> no gaps). Only the
            // circles whose centre lies in the stroke's (expanded) bounding box
            // are considered, so a long drag step does not walk all circles for
            // every stroke it touches.
            let (min_x, min_y, max_x, max_y) = polyline_bounds(&stroke.points).unwrap_or_default();
            let (pad_x0, pad_y0, pad_x1, pad_y1) =
                (min_x - reach, min_y - reach, max_x + reach, max_y + reach);
            let step = (reach * 0.5).max(0.5);
            let length = from.distance_to(to);
            let segments = if length <= f32::EPSILON {
                0
            } else {
                ((length / step).ceil() as usize).max(1)
            };
            let (first_circle, last_circle) =
                circle_range_along(from, to, segments, pad_x0, pad_y0, pad_x1, pad_y1);

            let mut pieces: Vec<(Vec<InkPoint>, Vec<f32>)> =
                vec![(stroke.points, stroke.pressures)];
            for index in first_circle..=last_circle {
                let t = if segments == 0 {
                    0.0
                } else {
                    index as f32 / segments as f32
                };
                let center =
                    InkPoint::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
                let mut next_pieces = Vec::with_capacity(pieces.len());
                for (points, pressures) in pieces {
                    // Skip pieces that are far away from this circle.
                    let near = polyline_bounds(&points).is_some_and(
                        |(p_min_x, p_min_y, p_max_x, p_max_y)| {
                            p_max_x >= center.x - reach
                                && p_min_x <= center.x + reach
                                && p_max_y >= center.y - reach
                                && p_min_y <= center.y + reach
                        },
                    );
                    if near {
                        next_pieces.extend(split_polyline(&points, &pressures, center, reach));
                    } else {
                        next_pieces.push((points, pressures));
                    }
                }
                pieces = next_pieces;
                if pieces.is_empty() {
                    break;
                }
            }

            let unchanged = pieces.len() == 1
                && pieces[0].0.len() == original_len
                && pieces[0].0.first().copied() == original_first
                && pieces[0].0.last().copied() == original_last;
            if unchanged {
                let (points, pressures) = pieces.remove(0);
                next_strokes.push(Stroke {
                    points,
                    pressures: if has_stored_pressures {
                        pressures
                    } else {
                        Vec::new()
                    },
                    ..stroke
                });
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
                    sharp: stroke.sharp,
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
        let mut selection: Vec<StrokeId> = self
            .strokes
            .iter()
            .filter(|stroke| stroke.page == self.page && stroke_intersects_polygon(stroke, polygon))
            .map(|stroke| stroke.id)
            .collect();
        for image in &self.images {
            if image.page != self.page {
                continue;
            }
            if image_intersects_polygon(image, polygon) {
                selection.push(image.id);
            }
        }
        self.selection = selection;
    }
}

/// Range of sampled circle indices along the segment `from`–`to` whose
/// centres can fall inside the expanded box `(min_x, min_y, max_x, max_y)`.
///
/// Projects the box corners onto the segment direction (axis-separable, so
/// only the four corners matter) and maps that parameter range to indices.
fn circle_range_along(
    from: InkPoint,
    to: InkPoint,
    segments: usize,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
) -> (usize, usize) {
    if segments == 0 {
        return (0, 0);
    }
    let dir_x = to.x - from.x;
    let dir_y = to.y - from.y;
    let len_sq = dir_x * dir_x + dir_y * dir_y;
    if len_sq <= f32::EPSILON {
        return (0, 0);
    }
    let mut t_min = f32::INFINITY;
    let mut t_max = f32::NEG_INFINITY;
    for (x, y) in [
        (min_x, min_y),
        (min_x, max_y),
        (max_x, min_y),
        (max_x, max_y),
    ] {
        let t = ((x - from.x) * dir_x + (y - from.y) * dir_y) / len_sq;
        t_min = t_min.min(t);
        t_max = t_max.max(t);
    }
    if t_max < 0.0 || t_min > 1.0 {
        // No circle centre can lie in the box; return an empty range.
        return (1, 0);
    }
    let first = (t_min.max(0.0) * segments as f32).floor() as usize;
    let last = (t_max.min(1.0) * segments as f32).ceil() as usize;
    (first.min(segments), last.min(segments))
}

/// Bounding box of the capsule swept by the eraser radius around `from`–`to`,
/// expanded by the largest possible stroke half-width margin later per stroke.
fn capsule_bounds(from: InkPoint, to: InkPoint) -> (f32, f32, f32, f32) {
    (
        from.x.min(to.x),
        from.y.min(to.y),
        from.x.max(to.x),
        from.y.max(to.y),
    )
}

/// Cheap bounding-box rejection: can the stroke possibly touch the eraser
/// capsule spanning `(span_min_x..=span_max_x, span_min_y..=span_max_y)`?
fn capsule_may_touch(
    stroke: &Stroke,
    span_min_x: f32,
    span_min_y: f32,
    span_max_x: f32,
    span_max_y: f32,
) -> bool {
    let reach = ERASER_RADIUS_PT + stroke.style.width_pt / 2.0;
    let Some((min_x, min_y, max_x, max_y)) = polyline_bounds(&stroke.points) else {
        return false;
    };
    max_x >= span_min_x - reach
        && min_x <= span_max_x + reach
        && max_y >= span_min_y - reach
        && min_y <= span_max_y + reach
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

/// Distance from an image rectangle to the capsule (segment `from`–`to`
/// with radius 0), i.e. the minimum distance between the rectangle and the
/// segment; `0` when the segment touches the rectangle.
fn distance_to_segment_or_capsule(image: &ImageElement, from: InkPoint, to: InkPoint) -> f32 {
    let (min_x, min_y, max_x, max_y) = image.bounds();
    if to.x >= min_x && to.x <= max_x && to.y >= min_y && to.y <= max_y {
        return 0.0;
    }
    if from.x >= min_x && from.x <= max_x && from.y >= min_y && from.y <= max_y {
        return 0.0;
    }
    let corners = [
        InkPoint::new(min_x, min_y),
        InkPoint::new(max_x, min_y),
        InkPoint::new(max_x, max_y),
        InkPoint::new(min_x, max_y),
    ];
    let edges = [
        (corners[0], corners[1]),
        (corners[1], corners[2]),
        (corners[2], corners[3]),
        (corners[3], corners[0]),
    ];
    // Segment crosses an edge -> distance 0.
    if edges
        .iter()
        .any(|(p, q)| segments_intersect(from, to, *p, *q))
    {
        return 0.0;
    }
    let polygon = [corners[0], corners[1], corners[2], corners[3]];
    if point_in_polygon(from, &polygon) || point_in_polygon(to, &polygon) {
        return 0.0;
    }
    edges
        .iter()
        .map(|(p, q)| distance_between_segments(from, to, *p, *q))
        .fold(f32::INFINITY, f32::min)
}

/// Whether an image intersects a lasso polygon: any image corner inside the
/// polygon, any polygon vertex inside the image, or any edge crossing.
fn image_intersects_polygon(image: &ImageElement, polygon: &[InkPoint]) -> bool {
    let (min_x, min_y, max_x, max_y) = image.bounds();
    let corners = [
        InkPoint::new(min_x, min_y),
        InkPoint::new(max_x, min_y),
        InkPoint::new(max_x, max_y),
        InkPoint::new(min_x, max_y),
    ];
    if corners
        .iter()
        .any(|corner| point_in_polygon(*corner, polygon))
    {
        return true;
    }
    if polygon.iter().any(|point| image.contains(*point)) {
        return true;
    }
    let count = polygon.len();
    (0..count).any(|i| {
        let a = polygon[i];
        let b = polygon[(i + 1) % count];
        [
            (corners[0], corners[1]),
            (corners[1], corners[2]),
            (corners[2], corners[3]),
            (corners[3], corners[0]),
        ]
        .iter()
        .any(|(p, q)| segments_intersect(a, b, *p, *q))
    })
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

fn shift_pages_in_history(history: &mut [HistoryEntry], index: usize) {
    for snapshot in history {
        shift_pages(&mut snapshot.strokes, index);
        for image in &mut snapshot.images {
            if image.page >= index {
                image.page += 1;
            }
        }
    }
}

/// Drops the ink of page `index` from every history snapshot and shifts the
/// later pages up one.
fn delete_page_in_history(history: &mut [HistoryEntry], index: usize) {
    for snapshot in history {
        snapshot.strokes.retain(|stroke| stroke.page != index);
        snapshot.strokes.iter_mut().for_each(|stroke| {
            if stroke.page > index {
                stroke.page -= 1;
            }
        });
        snapshot.images.retain(|image| image.page != index);
        snapshot.images.iter_mut().for_each(|image| {
            if image.page > index {
                image.page -= 1;
            }
        });
    }
}

/// Moves page `from` to `to` (its index after the move) in every history
/// snapshot.
fn move_page_in_history(history: &mut [HistoryEntry], from: usize, to: usize) {
    let remap = |page: usize| -> usize {
        if page == from {
            to
        } else if from < to && page > from && page <= to {
            page - 1
        } else if to < from && page < from && page >= to {
            page + 1
        } else {
            page
        }
    };
    for snapshot in history {
        for stroke in &mut snapshot.strokes {
            stroke.page = remap(stroke.page);
        }
        for image in &mut snapshot.images {
            image.page = remap(image.page);
        }
    }
}

/// Rotates the selected strokes and images of `entry` by `angle` radians
/// (clockwise on screen, y down) around `centre`, clamping the result to the
/// page. Images are turned in 90° steps: the box is rotated around its centre
/// and the width/height follow the rotation.
fn rotate_entry(
    entry: &mut HistoryEntry,
    selection: &[StrokeId],
    centre: (f32, f32),
    angle: f32,
    page_size: PageSize,
) {
    let (sin, cos) = angle.sin_cos();
    let cx = centre.0;
    let cy = centre.1;
    for stroke in &mut entry.strokes {
        if !selection.contains(&stroke.id) {
            continue;
        }
        stroke.points = stroke
            .points
            .iter()
            .map(|point| {
                let dx = point.x - cx;
                let dy = point.y - cy;
                InkPoint::new(cx + dx * cos - dy * sin, cy + dx * sin + dy * cos).clamped(page_size)
            })
            .collect();
    }
    let quarter_turns_exact = angle / std::f32::consts::FRAC_PI_2;
    let quarter_turns = quarter_turns_exact.round();
    let quarter_turns_valid = (quarter_turns_exact - quarter_turns).abs() < 1e-4;
    for image in &mut entry.images {
        if !selection.contains(&image.id) {
            continue;
        }
        let (old_w, old_h) = (image.width_pt, image.height_pt);
        let image_centre = (image.origin.x + old_w / 2.0, image.origin.y + old_h / 2.0);
        let (dx, dy) = (image_centre.0 - cx, image_centre.1 - cy);
        let new_centre = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
        let (new_w, new_h) = if quarter_turns_valid && (quarter_turns as i64).rem_euclid(2) == 1 {
            (old_h, old_w)
        } else {
            (old_w, old_h)
        };
        let width = new_w.min(page_size.width_pt());
        let height = new_h.min(page_size.height_pt());
        let origin = InkPoint::new(new_centre.0 - width / 2.0, new_centre.1 - height / 2.0);
        image.width_pt = width;
        image.height_pt = height;
        image.origin = InkPoint::new(
            origin.x.clamp(0.0, (page_size.width_pt() - width).max(0.0)),
            origin
                .y
                .clamp(0.0, (page_size.height_pt() - height).max(0.0)),
        );
    }
}
