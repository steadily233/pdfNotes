//! UniFFI facade over the pdfnotes crates for the mobile shells (Kotlin/Swift).
//!
//! The shells never touch the Rust crates directly: they call the `Session`
//! (one open document: PDF + ink + renderer + autosave) and `Viewer` (scroll /
//! zoom / page projection) objects defined in `notes_ffi.udl` and implemented
//! here. Coordinates are PDF points with a top-left origin and y pointing down
//! (the convention of `pdfnotes-ink` and `pdfnotes-viewer`); rendered pages
//! come back as straight RGBA8 bytes.
//!
//! The facade is intentionally thin: it maps the stringly-typed FFI surface
//! onto the typed Rust APIs and converts `pdfnotes_core::Error` to
//! [`NotesError`].

// UniFFI's generated scaffolding contains the FFI entry points
// (`#[unsafe(no_mangle)]` symbols) — the one place the workspace-wide
// `unsafe_code = "forbid"` cannot apply. Everything below this include is
// safe Rust; the generated code is UniFFI's own.
#![allow(unsafe_code)]

use pdfnotes_core::{PageSize, RenderSpec};
use pdfnotes_ink::{EraserMode, InkPoint, ShapeKind, StrokeSize, Tool};
use pdfnotes_session::Session as CoreSession;
use pdfnotes_viewer::ViewerState;

uniffi::include_scaffolding!("notes_ffi");

/// Version of the pdfnotes core library (informational).
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Zero-based page index and a point in page coordinates (PDF points).
#[derive(Debug, Clone, Copy)]
pub struct PointerEvent {
    /// Page the event is on (zero-based).
    pub page: u32,
    /// X coordinate in PDF points.
    pub x: f32,
    /// Y coordinate in PDF points.
    pub y: f32,
    /// Stylus pressure in 0..=1, if the device reports it.
    pub pressure: Option<f32>,
}

/// Raster of one page (or page region) as straight RGBA8 bytes.
#[derive(Debug, Clone)]
pub struct RenderedImage {
    /// Pixel width.
    pub width: u32,
    /// Pixel height.
    pub height: u32,
    /// Row-major RGBA, 4 bytes per pixel, top-left origin.
    pub rgba: Vec<u8>,
}

/// A page of the document.
#[derive(Debug, Clone, Copy)]
pub struct PageInfo {
    /// Zero-based page index.
    pub index: u32,
    /// Width in PDF points.
    pub width_pt: f32,
    /// Height in PDF points.
    pub height_pt: f32,
}

/// Summary of what changed after an ink edit.
#[derive(Debug, Clone, Copy)]
pub struct CommitResult {
    /// Whether the document has unsaved edits after the gesture.
    pub dirty: bool,
    /// Whether an undo step is available.
    pub can_undo: bool,
    /// Whether a redo step is available.
    pub can_redo: bool,
}

/// Result of hit-testing a viewport point.
#[derive(Debug, Clone, Copy)]
pub struct PageHit {
    /// Zero-based page index.
    pub page: u32,
    /// X in page coordinates (PDF points).
    pub x: f32,
    /// Y in page coordinates (PDF points).
    pub y: f32,
}

/// A stroke of the live preview.
#[derive(Debug, Clone)]
pub struct PreviewStroke {
    /// Flattened `[x0, y0, x1, y1, ...]` points in page coordinates.
    pub points: Vec<f32>,
    /// Stroke width in PDF points.
    pub width_pt: f32,
    /// "#rrggbb" colour of the stroke.
    pub color: String,
    /// Stroke alpha 0..=255.
    pub alpha: u8,
    /// Whether the stroke has constant width / butt caps (shapes, snapped
    /// highlights).
    pub sharp: bool,
}

/// Live shape being dragged (shape tool).
#[derive(Debug, Clone)]
pub struct ShapePreview {
    /// Shape kind ("rectangle", "ellipse", "line", "arrow").
    pub kind: String,
    /// Flattened `[x0, y0, ...]` page points.
    pub points: Vec<f32>,
}

/// A rectangle in page points.
#[derive(Debug, Clone, Copy)]
pub struct PageRect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// Errors surfaced to the shells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotesError {
    /// Invalid PDF bytes.
    InvalidPdf,
    /// A page index outside the document was requested.
    PageOutOfRange,
    /// Invalid argument value.
    InvalidSpec,
    /// Rasterizer failure.
    Render,
    /// Image encoding failure.
    Encode,
    /// File system access failed.
    Io,
}

impl std::fmt::Display for NotesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPdf => write!(f, "invalid PDF"),
            Self::PageOutOfRange => write!(f, "page out of range"),
            Self::InvalidSpec => write!(f, "invalid argument"),
            Self::Render => write!(f, "render failed"),
            Self::Encode => write!(f, "image encoding failed"),
            Self::Io => write!(f, "file access failed"),
        }
    }
}

impl std::error::Error for NotesError {}

impl From<pdfnotes_core::Error> for NotesError {
    fn from(err: pdfnotes_core::Error) -> Self {
        use pdfnotes_core::Error;
        match err {
            Error::InvalidPdf(_) => Self::InvalidPdf,
            Error::PageOutOfRange { .. } => Self::PageOutOfRange,
            Error::InvalidSpec(_) => Self::InvalidSpec,
            Error::Render(_) => Self::Render,
            Error::Encode(_) => Self::Encode,
            Error::Io(_) => Self::Io,
        }
    }
}

impl From<std::io::Error> for NotesError {
    fn from(_: std::io::Error) -> Self {
        Self::Io
    }
}

fn parse_tool(name: &str) -> Result<Tool, NotesError> {
    match name {
        "pen" => Ok(Tool::Pen),
        "fineliner" => Ok(Tool::FixedPen),
        "highlighter" | "marker" => Ok(Tool::Highlighter),
        "eraser" => Ok(Tool::Eraser),
        "lasso" => Ok(Tool::Lasso),
        "shape" => Ok(Tool::Shape),
        _ => Err(NotesError::InvalidSpec),
    }
}

fn tool_name(tool: Tool) -> &'static str {
    match tool {
        Tool::Pen => "pen",
        Tool::FixedPen => "fineliner",
        Tool::Highlighter => "highlighter",
        Tool::Eraser => "eraser",
        Tool::Lasso => "lasso",
        Tool::Shape => "shape",
    }
}

fn parse_size(name: &str) -> Result<StrokeSize, NotesError> {
    match name {
        "small" => Ok(StrokeSize::Small),
        "medium" => Ok(StrokeSize::Medium),
        "large" => Ok(StrokeSize::Large),
        _ => Err(NotesError::InvalidSpec),
    }
}

fn parse_eraser_mode(name: &str) -> Result<EraserMode, NotesError> {
    match name {
        "whole" | "object" => Ok(EraserMode::Object),
        "split" | "partial" => Ok(EraserMode::Partial),
        _ => Err(NotesError::InvalidSpec),
    }
}

fn parse_shape_kind(name: &str) -> Result<ShapeKind, NotesError> {
    match name {
        "rectangle" => Ok(ShapeKind::Rectangle),
        "ellipse" => Ok(ShapeKind::Ellipse),
        "line" => Ok(ShapeKind::Line),
        "arrow" => Ok(ShapeKind::Arrow),
        _ => Err(NotesError::InvalidSpec),
    }
}

fn parse_template(name: &str) -> Result<pdfnotes_pdf::PageTemplate, NotesError> {
    use pdfnotes_pdf::PageTemplate;
    match name {
        "blank" => Ok(PageTemplate::Blank),
        "grid" => Ok(PageTemplate::Grid),
        "ruled" => Ok(PageTemplate::Ruled),
        "dotted" => Ok(PageTemplate::Dotted),
        "isometric" => Ok(PageTemplate::Isometric),
        "hexagonal" => Ok(PageTemplate::Hexagonal),
        _ => Err(NotesError::InvalidSpec),
    }
}

fn parse_hex(hex: &str) -> Result<pdfnotes_ink::Rgba8, NotesError> {
    let hex = hex.trim_start_matches('#');
    if hex.len() != 6 {
        return Err(NotesError::InvalidSpec);
    }
    let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| NotesError::InvalidSpec)?;
    let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| NotesError::InvalidSpec)?;
    let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| NotesError::InvalidSpec)?;
    Ok(pdfnotes_ink::Rgba8::new(r, g, b, 255))
}

/// Maps a stroke to the flat FFI preview form.
fn preview_stroke(stroke: &pdfnotes_ink::Stroke) -> PreviewStroke {
    let mut points = Vec::with_capacity(stroke.points.len() * 2);
    for point in &stroke.points {
        points.push(point.x);
        points.push(point.y);
    }
    PreviewStroke {
        points,
        width_pt: stroke.style.width_pt,
        color: hex_of(stroke.style.color),
        alpha: stroke.style.color.a,
        sharp: stroke.sharp,
    }
}

fn hex_of(color: pdfnotes_ink::Rgba8) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

fn page_size(width_pt: f32, height_pt: f32) -> Result<PageSize, NotesError> {
    PageSize::new(width_pt, height_pt).map_err(NotesError::from)
}

fn render_spec(dpi: f32) -> Result<RenderSpec, NotesError> {
    RenderSpec::new(dpi).map_err(NotesError::from)
}

fn rendered_to_ffi(page: pdfnotes_core::RenderedPage) -> RenderedImage {
    RenderedImage {
        width: page.width(),
        height: page.height(),
        rgba: page.rgba().to_vec(),
    }
}

/// One open document: PDF bytes + ink canvas + renderer + autosave state.
///
/// UniFFI calls methods on `&self` (it hands out `Arc<Session>`), so the
/// mutable core session lives behind a `Mutex`.
#[derive(Debug)]
pub struct Session {
    inner: std::sync::Mutex<CoreSession>,
}

impl Session {
    /// Opens a PDF from bytes (the default constructor: `Session(bytes)` in
    /// Kotlin/Swift).
    pub fn new(document_bytes: Vec<u8>) -> Result<Self, NotesError> {
        let inner = CoreSession::open(document_bytes)?;
        Ok(Self {
            inner: std::sync::Mutex::new(inner),
        })
    }

    /// Opens a PDF from a file path.
    pub fn open_file(path: String) -> Result<Self, NotesError> {
        let inner = CoreSession::open_file(std::path::Path::new(&path))?;
        Ok(Self {
            inner: std::sync::Mutex::new(inner),
        })
    }

    /// Creates a new blank notebook (A4 pages in the given template).
    pub fn create_notebook(pages: u32, template: String) -> Result<Self, NotesError> {
        let template = parse_template(&template)?;
        let inner = CoreSession::create_notebook(pages as usize, template)?;
        Ok(Self {
            inner: std::sync::Mutex::new(inner),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CoreSession> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Number of pages.
    pub fn page_count(&self) -> u32 {
        self.lock().page_count() as u32
    }

    /// Size of a page in PDF points.
    pub fn page(&self, index: u32) -> Result<PageInfo, NotesError> {
        let session = self.lock();
        let size = session
            .pdf()
            .page_size(index as usize)
            .map_err(NotesError::from)?;
        Ok(PageInfo {
            index,
            width_pt: size.width_pt(),
            height_pt: size.height_pt(),
        })
    }

    /// Info about every page.
    pub fn pages(&self) -> Result<Vec<PageInfo>, NotesError> {
        // One lock for the whole list (self.page() would lock per page).
        let session = self.lock();
        let count = session.page_count();
        let pdf = session.pdf();
        let mut result = Vec::with_capacity(count);
        for index in 0..count {
            let size = pdf.page_size(index).map_err(NotesError::from)?;
            result.push(PageInfo {
                index: index as u32,
                width_pt: size.width_pt(),
                height_pt: size.height_pt(),
            });
        }
        Ok(result)
    }

    /// Rasterizes a page (content only — the shell draws the ink itself).
    pub fn render_page(&self, page: u32, dpi: f32) -> Result<RenderedImage, NotesError> {
        let spec = render_spec(dpi)?;
        // Take a handle to the rasterizer, then release the session lock before
        // the (potentially slow) rasterization: pointer input, page queries
        // and saves on the UI thread are not blocked while a page renders.
        let pdf = { self.lock().pdf_arc() };
        let rendered = pdf.render_page_content(page as usize, spec)?;
        Ok(rendered_to_ffi(rendered))
    }

    /// Rasterizes a page including its ink annotations.
    pub fn render_page_with_annotations(
        &self,
        page: u32,
        dpi: f32,
    ) -> Result<RenderedImage, NotesError> {
        let spec = render_spec(dpi)?;
        let pdf = { self.lock().pdf_arc() };
        let rendered = pdf.render_page(page as usize, spec)?;
        Ok(rendered_to_ffi(rendered))
    }

    /// Text lines of a page (for highlighter snapping).
    pub fn text_lines(&self, page: u32) -> Result<Vec<PageRect>, NotesError> {
        let session = self.lock();
        let lines = session.pdf().text_lines(page as usize)?;
        Ok(lines
            .into_iter()
            .map(|line| PageRect {
                x: line.x0,
                y: line.y0,
                width: line.x1 - line.x0,
                height: line.y1 - line.y0,
            })
            .collect())
    }

    /// The current tool ("pen", "fineliner", "highlighter", "eraser",
    /// "lasso", "shape").
    pub fn tool(&self) -> String {
        tool_name(self.lock().ink().tool()).to_string()
    }

    /// Switches the tool.
    pub fn set_tool(&self, name: String) -> Result<(), NotesError> {
        let tool = parse_tool(&name)?;
        self.lock().ink_mut().set_tool(tool);
        Ok(())
    }

    /// Stroke size preset ("small", "medium", "large").
    pub fn set_size(&self, name: String) -> Result<(), NotesError> {
        let size = parse_size(&name)?;
        self.lock().ink_mut().set_size(size);
        Ok(())
    }

    /// Colour of the active tool as "#rrggbb".
    pub fn color(&self) -> String {
        hex_of(self.lock().ink().color())
    }

    /// Sets the colour of the active tool ("#rrggbb").
    pub fn set_color(&self, hex: String) -> Result<(), NotesError> {
        let color = parse_hex(&hex)?;
        self.lock().ink_mut().set_color(color);
        Ok(())
    }

    /// Eraser mode ("whole" or "split").
    pub fn set_eraser_mode(&self, mode: String) -> Result<(), NotesError> {
        let mode = parse_eraser_mode(&mode)?;
        self.lock().ink_mut().set_eraser_mode(mode);
        Ok(())
    }

    /// Shape kind for the shape tool ("rectangle", "ellipse", "line", "arrow").
    pub fn set_shape_kind(&self, kind: String) -> Result<(), NotesError> {
        let kind = parse_shape_kind(&kind)?;
        self.lock().ink_mut().set_shape_kind(kind);
        Ok(())
    }

    /// Stabiliser strength 0..=0.9.
    pub fn set_stabilizer(&self, strength: f32) {
        self.lock().ink_mut().set_stabilizer_strength(strength);
    }

    /// Current page the canvas draws on.
    pub fn ink_page(&self) -> u32 {
        self.lock().ink().page() as u32
    }

    /// Switches the canvas page.
    pub fn set_ink_page(&self, page: u32) {
        self.lock().ink_mut().set_page(page as usize);
    }

    /// Starts a stroke/erase/lasso/shape gesture.
    pub fn pointer_down(
        &self,
        event: PointerEvent,
        page_width_pt: f32,
        page_height_pt: f32,
    ) -> Result<(), NotesError> {
        let size = page_size(page_width_pt, page_height_pt)?;
        let mut session = self.lock();
        let text_lines = if session.ink().tool() == Tool::Highlighter {
            session
                .pdf()
                .text_lines(event.page as usize)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let ink = session.ink_mut();
        ink.set_page(event.page as usize);
        if !text_lines.is_empty() {
            ink.set_text_lines(text_lines);
        }
        ink.pointer_down_with_pressure(InkPoint::new(event.x, event.y), event.pressure, size);
        Ok(())
    }

    /// Continues the gesture.
    pub fn pointer_move(
        &self,
        event: PointerEvent,
        page_width_pt: f32,
        page_height_pt: f32,
    ) -> Result<(), NotesError> {
        let size = page_size(page_width_pt, page_height_pt)?;
        self.lock().ink_mut().pointer_move_with_pressure(
            InkPoint::new(event.x, event.y),
            event.pressure,
            size,
        );
        Ok(())
    }

    /// Ends the gesture; returns whether the document became dirty.
    pub fn pointer_up(&self) -> CommitResult {
        let mut session = self.lock();
        session.ink_mut().pointer_up();
        CommitResult {
            dirty: session.is_dirty(),
            can_undo: session.ink().can_undo(),
            can_redo: session.ink().can_redo(),
        }
    }

    /// Cancels the active gesture.
    pub fn cancel(&self) {
        self.lock().ink_mut().cancel();
    }

    /// Whether there is something to undo.
    pub fn can_undo(&self) -> bool {
        self.lock().ink().can_undo()
    }

    /// Whether there is something to redo.
    pub fn can_redo(&self) -> bool {
        self.lock().ink().can_redo()
    }

    /// Undoes the last change.
    pub fn undo(&self) -> bool {
        self.lock().ink_mut().undo()
    }

    /// Redoes the last undone change.
    pub fn redo(&self) -> bool {
        self.lock().ink_mut().redo()
    }

    /// Deletes the lasso selection.
    pub fn delete_selection(&self) -> bool {
        self.lock().ink_mut().delete_selection()
    }

    /// Clears the selection.
    pub fn clear_selection(&self) {
        self.lock().ink_mut().clear_selection();
    }

    /// Selection bounds in page points, or none.
    pub fn selection_bounds(&self) -> Option<PageRect> {
        let session = self.lock();
        let (min_x, min_y, max_x, max_y) = session.ink().selection_bounds()?;
        Some(PageRect {
            x: min_x,
            y: min_y,
            width: max_x - min_x,
            height: max_y - min_y,
        })
    }

    /// Scales the selection by `factor`.
    pub fn scale_selection(
        &self,
        factor: f32,
        page_width_pt: f32,
        page_height_pt: f32,
    ) -> Result<bool, NotesError> {
        let size = page_size(page_width_pt, page_height_pt)?;
        Ok(self.lock().ink_mut().scale_selection(factor, size))
    }

    /// Rotates the selection by `angle` radians.
    pub fn rotate_selection(
        &self,
        angle: f32,
        page_width_pt: f32,
        page_height_pt: f32,
    ) -> Result<bool, NotesError> {
        let size = page_size(page_width_pt, page_height_pt)?;
        Ok(self.lock().ink_mut().rotate_selection(angle, size))
    }

    /// Starts an interactive scale gesture.
    pub fn begin_scale(&self) {
        self.lock().ink_mut().begin_scale();
    }

    /// Applies the live scale factor of an interactive scale gesture.
    pub fn scale_gesture(
        &self,
        factor: f32,
        page_width_pt: f32,
        page_height_pt: f32,
    ) -> Result<(), NotesError> {
        let size = page_size(page_width_pt, page_height_pt)?;
        self.lock().ink_mut().scale_gesture(factor, size);
        Ok(())
    }

    /// Ends the scale gesture (one undo step when something changed).
    pub fn end_scale(&self) {
        self.lock().ink_mut().end_scale();
    }

    /// Cancels the scale gesture and restores the selection.
    pub fn cancel_scale(&self) {
        self.lock().ink_mut().cancel_scale();
    }

    /// Starts an interactive rotate gesture.
    pub fn begin_rotate(&self) {
        self.lock().ink_mut().begin_rotate();
    }

    /// Applies the live angle (radians) of an interactive rotate gesture.
    pub fn rotate_gesture(
        &self,
        angle: f32,
        page_width_pt: f32,
        page_height_pt: f32,
    ) -> Result<(), NotesError> {
        let size = page_size(page_width_pt, page_height_pt)?;
        self.lock().ink_mut().rotate_gesture(angle, size);
        Ok(())
    }

    /// Ends the rotate gesture (one undo step when something changed).
    pub fn end_rotate(&self) {
        self.lock().ink_mut().end_rotate();
    }

    /// Cancels the rotate gesture and restores the selection.
    pub fn cancel_rotate(&self) {
        self.lock().ink_mut().cancel_rotate();
    }

    /// The live preview strokes: the active stroke while drawing, or for a
    /// highlighter over text the snapped highlight(s) that releasing commits.
    pub fn active_preview(&self) -> Vec<PreviewStroke> {
        self.lock()
            .ink()
            .active_preview()
            .iter()
            .map(preview_stroke)
            .collect()
    }

    /// Monotonic ink revision: changes whenever the committed strokes or
    /// images changed.
    pub fn ink_revision(&self) -> u64 {
        self.lock().ink().revision()
    }

    /// The committed strokes of one page for vector drawing by the shell.
    pub fn strokes_on_page(&self, page: u32) -> Vec<PreviewStroke> {
        let session = self.lock();
        session
            .ink()
            .strokes_on_page(page as usize)
            .map(preview_stroke)
            .collect()
    }

    /// The shape currently being dragged, or none.
    pub fn active_shape(&self) -> Option<ShapePreview> {
        let session = self.lock();
        let (kind, points) = session.ink().active_shape()?;
        let kind = match kind {
            ShapeKind::Rectangle => "rectangle",
            ShapeKind::Ellipse => "ellipse",
            ShapeKind::Line => "line",
            ShapeKind::Arrow => "arrow",
        };
        let mut flat = Vec::with_capacity(points.len() * 2);
        for point in &points {
            flat.push(point.x);
            flat.push(point.y);
        }
        Some(ShapePreview {
            kind: kind.to_string(),
            points: flat,
        })
    }

    /// The lasso polygon being drawn, flattened `[x0, y0, ...]`.
    pub fn lasso_path(&self) -> Option<Vec<f32>> {
        let session = self.lock();
        let path = session.ink().lasso_path()?;
        let mut flat = Vec::with_capacity(path.len() * 2);
        for point in path {
            flat.push(point.x);
            flat.push(point.y);
        }
        Some(flat)
    }

    /// The lasso selection handles as
    /// `[scale_x, scale_y, centre_x, centre_y, rotate_x, rotate_y]`, or `None`
    /// without a selection: the scale handle is the bottom-right corner of
    /// the bounds, the rotation handle sits 26 pt above the top edge (centre).
    pub fn selection_handles(&self) -> Option<Vec<f32>> {
        let session = self.lock();
        let ink = session.ink();
        if ink.tool() != Tool::Lasso {
            return None;
        }
        let (min_x, min_y, max_x, max_y) = ink.selection_bounds()?;
        let cx = (min_x + max_x) / 2.0;
        let cy = (min_y + max_y) / 2.0;
        // Matches the desktop's ROTATE_HANDLE_OFFSET_PT (26 pt above the top
        // edge, centred horizontally).
        const ROTATE_HANDLE_OFFSET_PT: f32 = 26.0;
        Some(vec![
            max_x,
            max_y,
            cx,
            cy,
            cx,
            min_y - ROTATE_HANDLE_OFFSET_PT,
        ])
    }

    /// Places a PNG/JPEG image (encoded bytes) on the current page, centred at
    /// 60 % of the page width (aspect kept), as a selectable object.
    pub fn insert_image(
        &self,
        data: Vec<u8>,
        page_width_pt: f32,
        page_height_pt: f32,
    ) -> Result<(), NotesError> {
        let size = page_size(page_width_pt, page_height_pt)?;
        let (format, pixel_width, pixel_height) =
            pdfnotes_ink::image::image_dimensions(&data).ok_or(NotesError::InvalidSpec)?;
        let (origin, width_pt, height_pt) =
            pdfnotes_ink::image::centered_placement(size, pixel_width, pixel_height, 0.6);
        let image = pdfnotes_ink::ImageElement {
            id: pdfnotes_ink::StrokeId::new(0),
            page: 0,
            origin,
            width_pt,
            height_pt,
            pixel_width,
            pixel_height,
            data,
            format,
        };
        let mut session = self.lock();
        let ink = session.ink_mut();
        ink.add_image(image, size);
        // Keep the lasso tool for moving/scaling the new image right away.
        ink.set_tool(Tool::Lasso);
        Ok(())
    }

    /// Number of strokes on the current page.
    pub fn stroke_count(&self) -> u32 {
        let session = self.lock();
        let page = session.ink().page();
        session.ink().strokes_on_page(page).count() as u32
    }

    /// Inserts a page after `after`.
    pub fn insert_page(&self, after: u32, template: String) -> Result<u32, NotesError> {
        let template = parse_template(&template)?;
        let index = self.lock().insert_page_after(after as usize, template, 0)?;
        Ok(index as u32)
    }

    /// Deletes a page.
    pub fn delete_page(&self, page: u32) -> Result<(), NotesError> {
        self.lock().delete_page(page as usize, 0)?;
        Ok(())
    }

    /// Moves a page.
    pub fn move_page(&self, from: u32, to: u32) -> Result<(), NotesError> {
        self.lock().move_page(from as usize, to as usize, 0)?;
        Ok(())
    }

    /// Whether the document has unsaved edits.
    pub fn is_dirty(&self) -> bool {
        self.lock().is_dirty()
    }

    /// Records the edit time after an edit.
    pub fn sync(&self, now_ms: u64) -> bool {
        self.lock().sync(now_ms)
    }

    /// Whether an autosave is due at `now_ms`.
    pub fn autosave_due(&self, now_ms: u64) -> bool {
        self.lock().autosave_due(now_ms)
    }

    /// Serializes the document with its ink into PDF bytes (empty when clean).
    pub fn save(&self) -> Result<Vec<u8>, NotesError> {
        Ok(self.lock().save()?)
    }

    /// Saves the document to a file path (atomic write).
    pub fn save_to_file(&self, path: String) -> Result<bool, NotesError> {
        Ok(self.lock().save_to_file(std::path::Path::new(&path))?)
    }

    /// Exports selected pages (zero-based) as a self-contained PDF.
    pub fn export_pages(&self, pages: Vec<u32>) -> Result<Vec<u8>, NotesError> {
        let pages: Vec<usize> = pages.into_iter().map(|p| p as usize).collect();
        Ok(self.lock().export_pages(&pages)?)
    }

    /// Exports selected pages as PNG files into `out_dir`.
    pub fn export_pages_as_png(
        &self,
        pages: Vec<u32>,
        dpi: f32,
        out_dir: String,
    ) -> Result<Vec<String>, NotesError> {
        let spec = render_spec(dpi)?;
        let pages: Vec<usize> = pages.into_iter().map(|p| p as usize).collect();
        let paths =
            self.lock()
                .export_pages_as_png(&pages, spec, std::path::Path::new(&out_dir))?;
        Ok(paths
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect())
    }
}

/// Headless view state: continuous scroll, zoom, page projection.
///
/// UniFFI hands out `Arc<Viewer>` and calls methods on `&self`, so the
/// mutable state sits behind a `Mutex`.
#[derive(Debug)]
pub struct Viewer {
    state: std::sync::Mutex<ViewerState>,
}

fn rect_of((x, y, w, h): (f32, f32, f32, f32)) -> PageRect {
    PageRect {
        x,
        y,
        width: w,
        height: h,
    }
}

impl Viewer {
    /// Creates a viewer for pages of the given sizes (width, height pairs in
    /// PDF points).
    pub fn new(page_sizes: Vec<f32>) -> Self {
        let mut pages = Vec::new();
        let mut iter = page_sizes.into_iter();
        while let (Some(w), Some(h)) = (iter.next(), iter.next()) {
            if let Ok(size) = PageSize::new(w, h) {
                pages.push(size);
            }
        }
        Self {
            state: std::sync::Mutex::new(ViewerState::new(pages)),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ViewerState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Sets the visible viewport size in logical pixels.
    pub fn set_viewport_size(&self, width: f32, height: f32) {
        self.lock().set_viewport_size(width, height);
    }

    /// Current zoom (logical pixels per PDF point).
    pub fn zoom(&self) -> f32 {
        self.lock().zoom()
    }

    /// Sets a manual zoom factor (anchored at the viewport centre).
    pub fn set_zoom(&self, zoom: f32) {
        self.lock().set_zoom(zoom);
    }

    /// Zooms in one step.
    pub fn zoom_in(&self) {
        self.lock().zoom_in();
    }

    /// Zooms out one step.
    pub fn zoom_out(&self) {
        self.lock().zoom_out();
    }

    /// Returns to fit-width mode.
    pub fn fit_width(&self) {
        self.lock().fit_width();
    }

    /// Vertical scroll offset in PDF points from the top of the document.
    pub fn scroll_pt(&self) -> f32 {
        self.lock().scroll_pt()
    }

    /// Scrolls by a pixel delta (positive = down).
    pub fn scroll_by_px(&self, delta_px: f32) {
        self.lock().scroll_by_px(delta_px);
    }

    /// Horizontal pan offset in logical pixels.
    pub fn pan_x(&self) -> f32 {
        self.lock().pan_x()
    }

    /// Pans horizontally by a pixel delta.
    pub fn pan_x_by(&self, delta_px: f32) {
        self.lock().pan_x_by(delta_px);
    }

    /// Zooms keeping the content point under `(x, y)` fixed.
    pub fn zoom_by_at(&self, factor: f32, x: f32, y: f32) {
        self.lock().zoom_by_at(factor, x, y);
    }

    /// Jumps to a page.
    pub fn goto_page(&self, page: u32) -> bool {
        self.lock().goto_page(page as usize)
    }

    /// Current page index.
    pub fn current_page(&self) -> u32 {
        self.lock().current_page() as u32
    }

    /// Page indices overlapping the viewport.
    pub fn visible_pages(&self) -> Vec<u32> {
        self.lock()
            .visible_pages()
            .into_iter()
            .map(|page| page as u32)
            .collect()
    }

    /// Page rectangle in viewport-local logical pixels, or none.
    pub fn page_rect(&self, page: u32) -> Option<PageRect> {
        self.lock().page_rect(page as usize).map(rect_of)
    }

    /// Maps a viewport point to the page under it and page coordinates.
    pub fn page_at(&self, x: f32, y: f32) -> Option<PageHit> {
        let (page, (px, py)) = self.lock().page_at(x, y)?;
        Some(PageHit {
            page: page as u32,
            x: px,
            y: py,
        })
    }

    /// Maps a page point to viewport-local logical pixels.
    pub fn page_to_screen(&self, page: u32, page_x: f32, page_y: f32) -> Option<PageRect> {
        let (x, y) = self.lock().page_to_screen(page as usize, page_x, page_y)?;
        Some(PageRect {
            x,
            y,
            width: 0.0,
            height: 0.0,
        })
    }

    /// Maps a viewport point on a page to page coordinates.
    pub fn screen_to_page(&self, page: u32, x: f32, y: f32) -> Option<PageRect> {
        let (px, py) = self.lock().screen_to_page(page as usize, x, y)?;
        Some(PageRect {
            x: px,
            y: py,
            width: 0.0,
            height: 0.0,
        })
    }
}
