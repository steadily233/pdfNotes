//! Headless view-model of the continuously scrolling document viewer.
//!
//! Pages are stacked vertically with a fixed gap; the viewer has a vertical
//! scroll offset (in PDF points) and an optional horizontal pan for zoomed-in
//! views. No GUI types here — the desktop (and later mobile) shells feed input
//! into [`ViewerState`] and read back the zoom, page rectangles and
//! projections for drawing. Everything is deterministic and unit-tested.

use pdfnotes_core::PageSize;

/// Smallest manual zoom factor (1.0 = one PDF point per logical pixel).
pub const MIN_ZOOM: f32 = 0.1;
/// Largest manual zoom factor.
pub const MAX_ZOOM: f32 = 8.0;
/// Vertical gap between two consecutive pages, in PDF points.
pub const PAGE_GAP_PT: f32 = 12.0;

/// Multiplicative step used by [`ViewerState::zoom_in`] and [`ViewerState::zoom_out`].
const ZOOM_STEP: f32 = 1.25;
/// Placeholder page (A4-ish) used when a document reports no pages.
const PLACEHOLDER_PAGE_PT: (f32, f32) = (595.276, 841.89);

#[derive(Debug, Clone, Copy, PartialEq)]
enum ZoomMode {
    FitWidth,
    Manual(f32),
}

/// The state of a continuously scrolling single-column viewer.
///
/// * `zoom` is the number of logical pixels per PDF point. `FitWidth` derives
///   it from the viewport width and the widest page, so no page is ever
///   clipped horizontally.
/// * `scroll_pt` is the vertical scroll offset into the page stack, measured
///   in PDF points from the top of the first page.
/// * `pan_x` is the horizontal offset of the page column from the viewport
///   centre, in logical pixels, clamped so the widest page stays in view.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewerState {
    pages: Vec<PageSize>,
    /// Vertical position of each page's top edge in PDF points from the stack top.
    page_tops_pt: Vec<f32>,
    content_height_pt: f32,
    max_page_width_pt: f32,
    viewport: (f32, f32),
    mode: ZoomMode,
    scroll_pt: f32,
    pan_x: f32,
}

impl ViewerState {
    /// Creates a viewer at the top of the document in fit-width mode.
    ///
    /// An empty page list falls back to one A4-ish placeholder page so the
    /// state is always usable.
    pub fn new(pages: Vec<PageSize>) -> Self {
        let pages = if pages.is_empty() {
            vec![
                PageSize::new(PLACEHOLDER_PAGE_PT.0, PLACEHOLDER_PAGE_PT.1)
                    .unwrap_or_else(|_| unreachable!("placeholder size is valid")),
            ]
        } else {
            pages
        };

        let mut page_tops_pt = Vec::with_capacity(pages.len());
        let mut cursor = 0.0;
        let mut max_page_width_pt: f32 = 0.0;
        for page in &pages {
            page_tops_pt.push(cursor);
            cursor += page.height_pt() + PAGE_GAP_PT;
            max_page_width_pt = max_page_width_pt.max(page.width_pt());
        }
        let content_height_pt = (cursor - PAGE_GAP_PT).max(0.0);

        Self {
            pages,
            page_tops_pt,
            content_height_pt,
            max_page_width_pt,
            viewport: (1.0, 1.0),
            mode: ZoomMode::FitWidth,
            scroll_pt: 0.0,
            pan_x: 0.0,
        }
    }

    /// Page sizes of the document, in order.
    pub fn pages(&self) -> &[PageSize] {
        &self.pages
    }

    /// Number of pages (always at least 1).
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Size of a page in PDF points, or `None` for an out-of-range index.
    pub fn page_size(&self, page: usize) -> Option<PageSize> {
        self.pages.get(page).copied()
    }

    /// Size of the visible canvas area in logical pixels.
    pub const fn viewport_size(&self) -> (f32, f32) {
        self.viewport
    }

    /// Total height of the page stack in PDF points (including gaps).
    pub const fn content_height_pt(&self) -> f32 {
        self.content_height_pt
    }

    /// Updates the canvas size in logical pixels and re-clamps scroll and pan.
    ///
    /// If the fit-width zoom changes, the content point at the viewport centre
    /// stays at the centre.
    pub fn set_viewport_size(&mut self, width: f32, height: f32) {
        let old_viewport = self.viewport;
        let old_zoom = self.zoom();
        self.viewport = (width.max(1.0), height.max(1.0));
        let new_zoom = self.zoom();
        if (new_zoom - old_zoom).abs() > f32::EPSILON {
            let centre_content = self.scroll_pt + (old_viewport.1 / 2.0) / old_zoom;
            self.scroll_pt = centre_content - (self.viewport.1 / 2.0) / new_zoom;
        }
        self.clamp_scroll();
        self.clamp_pan_x();
    }

    /// Logical pixels per PDF point.
    pub fn zoom(&self) -> f32 {
        match self.mode {
            ZoomMode::FitWidth => {
                (self.viewport.0 / self.max_page_width_pt.max(f32::EPSILON)).max(f32::EPSILON)
            }
            ZoomMode::Manual(zoom) => zoom,
        }
    }

    /// True while the viewer is in fit-width mode.
    pub const fn is_fit_width(&self) -> bool {
        matches!(self.mode, ZoomMode::FitWidth)
    }

    /// Vertical scroll offset in PDF points from the top of the first page.
    pub const fn scroll_pt(&self) -> f32 {
        self.scroll_pt
    }

    /// Scrolls vertically by `delta_px` logical pixels (positive = further down
    /// the document), clamped to the content bounds.
    pub fn scroll_by_px(&mut self, delta_px: f32) {
        if delta_px.is_finite() {
            self.scroll_pt += delta_px / self.zoom();
            self.clamp_scroll();
        }
    }

    /// Current horizontal pan offset in logical pixels.
    pub const fn pan_x(&self) -> f32 {
        self.pan_x
    }

    /// Pans horizontally by `delta_px` logical pixels, clamped to the bounds of
    /// the widest page.
    pub fn pan_x_by(&mut self, delta_px: f32) {
        if delta_px.is_finite() {
            self.pan_x += delta_px;
            self.clamp_pan_x();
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
    /// Non-finite values are ignored. The content point at the viewport centre
    /// stays at the centre.
    pub fn set_zoom(&mut self, zoom: f32) {
        if !zoom.is_finite() {
            return;
        }
        let old_zoom = self.zoom();
        self.mode = ZoomMode::Manual(zoom.clamp(MIN_ZOOM, MAX_ZOOM));
        let new_zoom = self.zoom();
        self.anchor_centre(old_zoom, new_zoom);
        self.clamp_scroll();
        self.clamp_pan_x();
    }

    /// Returns to fit-width mode, re-centres horizontally and keeps the content
    /// point at the viewport centre.
    pub fn fit_width(&mut self) {
        let old_zoom = self.zoom();
        self.mode = ZoomMode::FitWidth;
        let new_zoom = self.zoom();
        self.anchor_centre(old_zoom, new_zoom);
        self.pan_x = 0.0;
        self.clamp_scroll();
    }

    /// Scrolls so that the top of `page` is at the top of the viewport (clamped
    /// at the end of the document). Resets the horizontal pan.
    /// Returns `false` for an out-of-range index.
    pub fn goto_page(&mut self, page: usize) -> bool {
        let Some(&top) = self.page_tops_pt.get(page) else {
            return false;
        };
        self.scroll_pt = top;
        self.pan_x = 0.0;
        self.clamp_scroll();
        true
    }

    /// Scrolls to the next page relative to the current page. Returns the new
    /// page index, or `None` if already on the last page.
    pub fn next_page(&mut self) -> Option<usize> {
        let next = self.current_page() + 1;
        if next < self.page_count() {
            self.goto_page(next);
            Some(next)
        } else {
            None
        }
    }

    /// Scrolls to the previous page relative to the current page. Returns the
    /// new page index, or `None` if already on the first page.
    pub fn prev_page(&mut self) -> Option<usize> {
        let current = self.current_page();
        if current > 0 {
            let previous = current - 1;
            self.goto_page(previous);
            Some(previous)
        } else {
            None
        }
    }

    /// Zero-based index of the page with the largest visible area.
    pub fn current_page(&self) -> usize {
        let mut best = (0usize, f32::NEG_INFINITY);
        for page in self.visible_pages() {
            if let Some((_, top, _, height)) = self.page_rect(page) {
                let visible = (top + height).min(self.viewport.1) - top.max(0.0);
                if visible > best.1 {
                    best = (page, visible);
                }
            }
        }
        best.0
    }

    /// Indices of all pages whose rectangle overlaps the viewport, in order.
    pub fn visible_pages(&self) -> Vec<usize> {
        (0..self.page_count())
            .filter(|&page| {
                self.page_rect(page)
                    .is_some_and(|(_, top, _, height)| top + height > 0.0 && top < self.viewport.1)
            })
            .collect()
    }

    /// Rectangle of a page in viewport-local logical pixels as
    /// `(x, y, width, height)`, or `None` for an out-of-range index.
    pub fn page_rect(&self, page: usize) -> Option<(f32, f32, f32, f32)> {
        let size = *self.pages.get(page)?;
        let zoom = self.zoom();
        let width = size.width_pt() * zoom;
        let height = size.height_pt() * zoom;
        let x = (self.viewport.0 - width) / 2.0 + self.pan_x;
        let y = (self.page_tops_pt[page] - self.scroll_pt) * zoom;
        Some((x, y, width, height))
    }

    /// Maps a viewport-local point (logical pixels) to the page under it and
    /// the point in page coordinates (PDF points, top-left origin).
    ///
    /// Returns `None` if the point is in a gap or outside the page column.
    pub fn page_at(&self, x: f32, y: f32) -> Option<(usize, (f32, f32))> {
        for page in self.visible_pages() {
            let (left, top, width, height) = self.page_rect(page)?;
            if x >= left && x <= left + width && y >= top && y <= top + height {
                let zoom = self.zoom();
                return Some((page, ((x - left) / zoom, (y - top) / zoom)));
            }
        }
        None
    }

    /// Converts page coordinates of `page` (PDF points, top-left origin) to
    /// viewport-local logical pixels.
    pub fn page_to_screen(&self, page: usize, page_x: f32, page_y: f32) -> Option<(f32, f32)> {
        let (left, top, _, _) = self.page_rect(page)?;
        let zoom = self.zoom();
        Some((left + page_x * zoom, top + page_y * zoom))
    }

    /// Converts viewport-local logical pixels to page coordinates of `page`
    /// (PDF points, top-left origin). Not clamped to the page area; returns
    /// `None` only for an out-of-range page index.
    pub fn screen_to_page(&self, page: usize, x: f32, y: f32) -> Option<(f32, f32)> {
        let (left, top, _, _) = self.page_rect(page)?;
        let zoom = self.zoom();
        Some(((x - left) / zoom, (y - top) / zoom))
    }

    fn anchor_centre(&mut self, old_zoom: f32, new_zoom: f32) {
        if (new_zoom - old_zoom).abs() <= f32::EPSILON {
            return;
        }
        let centre_content = self.scroll_pt + (self.viewport.1 / 2.0) / old_zoom;
        self.scroll_pt = centre_content - (self.viewport.1 / 2.0) / new_zoom;
    }

    fn clamp_scroll(&mut self) {
        let max_scroll = (self.content_height_pt - self.viewport.1 / self.zoom()).max(0.0);
        self.scroll_pt = self.scroll_pt.clamp(0.0, max_scroll);
    }

    fn clamp_pan_x(&mut self) {
        let max_pan = ((self.max_page_width_pt * self.zoom()) - self.viewport.0) / 2.0;
        self.pan_x = self.pan_x.clamp(-max_pan.max(0.0), max_pan.max(0.0));
    }
}
