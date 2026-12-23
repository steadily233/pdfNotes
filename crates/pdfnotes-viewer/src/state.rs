//! Headless view-model of the page viewer: page selection, zoom and pan.
//!
//! No GUI types here — the desktop (and later mobile) shells feed input into
//! [`ViewerState`] and read back the effective zoom, content size and pan
//! offset for drawing. Everything is deterministic and unit-tested.

use pdfnotes_core::PageSize;

/// Smallest manual zoom factor (1.0 = one PDF point per logical pixel).
pub const MIN_ZOOM: f32 = 0.1;
/// Largest manual zoom factor.
pub const MAX_ZOOM: f32 = 8.0;

/// Multiplicative step used by [`ViewerState::zoom_in`] and [`ViewerState::zoom_out`].
const ZOOM_STEP: f32 = 1.25;

#[derive(Debug, Clone, Copy, PartialEq)]
enum ZoomMode {
    FitWidth,
    Manual(f32),
}

/// The state of a single-page viewer.
///
/// * `zoom` is the number of logical pixels per PDF point. `FitWidth` derives
///   it from the viewport width and the current page width.
/// * `pan` is the offset of the page's centre from the viewport's centre, in
///   logical pixels, clamped so the page never leaves the viewport.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewerState {
    page_count: usize,
    page: usize,
    page_size: PageSize,
    viewport: (f32, f32),
    mode: ZoomMode,
    pan: (f32, f32),
}

impl ViewerState {
    /// Creates a viewer on page 0 in fit-width mode.
    pub fn new(page_count: usize, page_size: PageSize) -> Self {
        Self {
            page_count: page_count.max(1),
            page: 0,
            page_size,
            viewport: (1.0, 1.0),
            mode: ZoomMode::FitWidth,
            pan: (0.0, 0.0),
        }
    }

    /// Zero-based index of the current page.
    pub const fn page(&self) -> usize {
        self.page
    }

    /// Number of pages (always at least 1).
    pub const fn page_count(&self) -> usize {
        self.page_count
    }

    /// Physical size of the current page in PDF points.
    pub const fn page_size(&self) -> PageSize {
        self.page_size
    }

    /// Size of the visible canvas area in logical pixels.
    pub const fn viewport_size(&self) -> (f32, f32) {
        self.viewport
    }

    /// Updates the current page size (after a page change) and clamps the pan.
    pub fn set_page_size(&mut self, page_size: PageSize) {
        self.page_size = page_size;
        self.clamp_pan();
    }

    /// Updates the canvas size in logical pixels and clamps the pan.
    pub fn set_viewport_size(&mut self, width: f32, height: f32) {
        self.viewport = (width.max(1.0), height.max(1.0));
        self.clamp_pan();
    }

    /// Logical pixels per PDF point.
    ///
    /// In fit-width mode this is derived from the viewport width and is never
    /// clamped: a huge page simply fits at a small zoom.
    pub fn zoom(&self) -> f32 {
        match self.mode {
            ZoomMode::FitWidth => (self.viewport.0 / self.page_size.width_pt()).max(f32::EPSILON),
            ZoomMode::Manual(zoom) => zoom,
        }
    }

    /// True while the viewer is in fit-width mode.
    pub const fn is_fit_width(&self) -> bool {
        matches!(self.mode, ZoomMode::FitWidth)
    }

    /// On-screen size of the page in logical pixels.
    pub fn content_size(&self) -> (f32, f32) {
        let zoom = self.zoom();
        (
            self.page_size.width_pt() * zoom,
            self.page_size.height_pt() * zoom,
        )
    }

    /// Current pan offset in logical pixels (see [`ViewerState`]).
    pub const fn pan(&self) -> (f32, f32) {
        self.pan
    }

    /// Page rectangle in viewport-local logical pixels as `(x, y, width, height)`.
    pub fn content_rect(&self) -> (f32, f32, f32, f32) {
        let (width, height) = self.content_size();
        (
            (self.viewport.0 - width) / 2.0 + self.pan.0,
            (self.viewport.1 - height) / 2.0 + self.pan.1,
            width,
            height,
        )
    }

    /// Converts a viewport-local point (logical pixels) to page coordinates
    /// (PDF points, origin at the top-left of the page, y growing downward).
    pub fn screen_to_page(&self, x: f32, y: f32) -> (f32, f32) {
        let (left, top, _, _) = self.content_rect();
        let zoom = self.zoom();
        ((x - left) / zoom, (y - top) / zoom)
    }

    /// Converts page coordinates (PDF points, top-left origin) to viewport-local
    /// logical pixels. Inverse of [`ViewerState::screen_to_page`].
    pub fn page_to_screen(&self, page_x: f32, page_y: f32) -> (f32, f32) {
        let (left, top, _, _) = self.content_rect();
        let zoom = self.zoom();
        (left + page_x * zoom, top + page_y * zoom)
    }

    /// Advances to the next page, resetting the pan. Returns the new page index
    /// or `None` if already on the last page.
    pub fn next_page(&mut self) -> Option<usize> {
        if self.page + 1 < self.page_count {
            self.page += 1;
            self.pan = (0.0, 0.0);
            Some(self.page)
        } else {
            None
        }
    }

    /// Moves to the previous page, resetting the pan. Returns the new page
    /// index or `None` if already on the first page.
    pub fn prev_page(&mut self) -> Option<usize> {
        if self.page > 0 {
            self.page -= 1;
            self.pan = (0.0, 0.0);
            Some(self.page)
        } else {
            None
        }
    }

    /// Jumps to a zero-based page index, resetting the pan. Out-of-range
    /// indices are ignored and return `None`.
    pub fn goto_page(&mut self, page: usize) -> Option<usize> {
        if page < self.page_count {
            self.page = page;
            self.pan = (0.0, 0.0);
            Some(page)
        } else {
            None
        }
    }

    /// Multiplies the current zoom by `factor` and switches to manual mode.
    /// Non-finite or non-positive factors are ignored.
    pub fn zoom_by(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.set_zoom(self.zoom() * factor);
        }
    }

    /// Zooms in one step (see [`ZOOM_STEP`]).
    pub fn zoom_in(&mut self) {
        self.zoom_by(ZOOM_STEP);
    }

    /// Zooms out one step (see [`ZOOM_STEP`]).
    pub fn zoom_out(&mut self) {
        self.zoom_by(1.0 / ZOOM_STEP);
    }

    /// Sets a manual zoom factor, clamped to `MIN_ZOOM..=MAX_ZOOM`.
    /// Non-finite values are ignored.
    pub fn set_zoom(&mut self, zoom: f32) {
        if zoom.is_finite() {
            self.mode = ZoomMode::Manual(zoom.clamp(MIN_ZOOM, MAX_ZOOM));
            self.clamp_pan();
        }
    }

    /// Returns to fit-width mode and re-centres the page.
    pub fn fit_width(&mut self) {
        self.mode = ZoomMode::FitWidth;
        self.pan = (0.0, 0.0);
    }

    /// Moves the pan by `(dx, dy)` logical pixels, clamped to the content bounds.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        if dx.is_finite() && dy.is_finite() {
            self.pan = (self.pan.0 + dx, self.pan.1 + dy);
            self.clamp_pan();
        }
    }

    fn clamp_pan(&mut self) {
        let (content_width, content_height) = self.content_size();
        let max_x = ((content_width - self.viewport.0) / 2.0).max(0.0);
        let max_y = ((content_height - self.viewport.1) / 2.0).max(0.0);
        self.pan = (
            self.pan.0.clamp(-max_x, max_x),
            self.pan.1.clamp(-max_y, max_y),
        );
    }
}
