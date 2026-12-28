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
    /// Whether fit-width mode fits each page to the viewport width on its own
    /// (mixed page sizes) instead of using the widest page's zoom for all.
    fit_width_per_page: bool,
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
            fit_width_per_page: false,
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

    /// Whether fit-width mode fits every page to the viewport width on its
    /// own (mixed page sizes), instead of the widest page's zoom for all.
    pub const fn fit_width_per_page(&self) -> bool {
        self.fit_width_per_page
    }

    /// Switches between per-page fit-width and the default widest-page fit
    /// (only matters while in fit-width mode). Clamps scroll/pan for the new
    /// layout.
    pub fn set_fit_width_per_page(&mut self, per_page: bool) {
        if self.fit_width_per_page == per_page {
            return;
        }
        let was_active = self.per_page_fit_active();
        self.fit_width_per_page = per_page;
        let now_active = self.per_page_fit_active();
        if was_active != now_active {
            // The scroll offset changes unit between "stack points" and
            // "stack pixels": convert so the same page stays at the top.
            if now_active {
                self.scroll_pt *= self.scroll_zoom();
            } else {
                self.scroll_pt /= self.scroll_zoom().max(f32::EPSILON);
            }
        }
        if !per_page && matches!(self.mode, ZoomMode::FitWidth) {
            // Switching back to the single zoom: clear the horizontal pan so
            // the widest page is centred again.
            self.pan_x = 0.0;
        }
        self.clamp_scroll();
        self.clamp_pan_x();
    }

    /// Zoom used for `page`: in per-page fit-width mode that page's own fit
    /// zoom (`viewport_width / page_width`), otherwise the global [`Self::zoom`].
    /// `None` for an out-of-range page index.
    pub fn zoom_for_page(&self, page: usize) -> Option<f32> {
        let size = *self.pages.get(page)?;
        if self.per_page_fit_active() {
            return Some((self.viewport.0 / size.width_pt().max(f32::EPSILON)).max(f32::EPSILON));
        }
        Some(self.zoom())
    }

    /// The zoom of the page that is currently at the top of the viewport (the
    /// reference zoom for scroll deltas and content height in per-page mode).
    ///
    /// Uses the zoom-independent stack positions (`page_tops_pt`) to find
    /// the page at `scroll_pt` — calling `current_page()`/`page_rect()` here
    /// would recurse (they depend on the scroll zoom).
    fn scroll_zoom(&self) -> f32 {
        if self.fit_width_per_page && matches!(self.mode, ZoomMode::FitWidth) {
            let mut top_page = 0usize;
            for (index, &top) in self.page_tops_pt.iter().enumerate() {
                if top <= self.scroll_pt {
                    top_page = index;
                } else {
                    break;
                }
            }
            self.zoom_for_page(top_page).unwrap_or(self.zoom())
        } else {
            self.zoom()
        }
    }

    /// Vertical scroll offset in PDF points from the top of the first page.
    pub fn scroll_pt(&self) -> f32 {
        if self.per_page_fit_active() {
            self.scroll_pt / self.scroll_zoom().max(f32::EPSILON)
        } else {
            self.scroll_pt
        }
    }

    /// Scrolls vertically by `delta_px` logical pixels (positive = further down
    /// the document), clamped to the content bounds.
    pub fn scroll_by_px(&mut self, delta_px: f32) {
        if delta_px.is_finite() {
            if self.per_page_fit_active() {
                // Per-page fit-width: the scroll offset is kept in stack
                // pixels (pages have different zooms, so points would change
                // meaning from page to page).
                self.scroll_pt += delta_px;
            } else {
                self.scroll_pt += delta_px / self.zoom();
            }
            self.clamp_scroll();
        }
    }

    /// Current horizontal pan offset in logical pixels.
    pub const fn pan_x(&self) -> f32 {
        self.pan_x
    }

    /// Sets the horizontal pan offset, clamped to the scrollable range
    /// (non-finite values are ignored).
    pub fn set_pan_x(&mut self, pan_x: f32) {
        if pan_x.is_finite() {
            self.pan_x = pan_x;
            self.clamp_pan_x();
        }
    }

    /// Width of the widest page in PDF points (the width of the scrolling
    /// column).
    pub const fn max_page_width_pt(&self) -> f32 {
        self.max_page_width_pt
    }

    /// Sets the vertical scroll offset in PDF points, clamped to the
    /// scrollable range (non-finite values are ignored).
    pub fn set_scroll_pt(&mut self, scroll_pt: f32) {
        if scroll_pt.is_finite() {
            self.scroll_pt = if self.per_page_fit_active() {
                scroll_pt * self.scroll_zoom()
            } else {
                scroll_pt
            };
            self.clamp_scroll();
        }
    }

    /// Largest valid vertical scroll offset in PDF points (0 when the content
    /// fits the viewport).
    /// Largest valid vertical scroll offset: in PDF points in normal mode; in
    /// per-page fit-width mode the scroll offset is in stack pixels, and this
    /// returns that maximum in pixels too (see [`Self::per_page_fit_active`]).
    pub fn max_scroll_pt(&self) -> f32 {
        if self.per_page_fit_active() {
            return (self.content_height_px() - self.viewport.1).max(0.0);
        }
        (self.content_height_pt - self.viewport.1 / self.zoom()).max(0.0)
    }

    /// Whether per-page fit-width is in effect (fit-width mode + toggle on).
    fn per_page_fit_active(&self) -> bool {
        self.fit_width_per_page && matches!(self.mode, ZoomMode::FitWidth)
    }

    /// Total stack height in pixels in per-page fit-width mode: every page at
    /// its own zoom, gaps at the smaller of the neighbouring zooms.
    fn content_height_px(&self) -> f32 {
        let mut height = 0.0_f32;
        for (index, size) in self.pages.iter().enumerate() {
            let zoom = self.zoom_for_page(index).unwrap_or(1.0);
            height += size.height_pt() * zoom;
            if index + 1 < self.pages.len() {
                let next = self.zoom_for_page(index + 1).unwrap_or(zoom);
                height += zoom.min(next) * PAGE_GAP_PT;
            }
        }
        height
    }

    /// Largest valid horizontal pan offset in logical pixels (0 when the
    /// widest page fits the viewport).
    pub fn max_pan_x(&self) -> f32 {
        if self.fit_width_per_page && matches!(self.mode, ZoomMode::FitWidth) {
            return 0.0;
        }
        ((self.max_page_width_pt * self.zoom()) - self.viewport.0).max(0.0) / 2.0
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

    /// Multiplies the current zoom by `factor`, keeping the content point
    /// under the viewport-local point `(x, y)` (logical pixels, e.g. the
    /// cursor) fixed on screen. Non-finite or non-positive factors and
    /// non-finite points are ignored.
    pub fn zoom_by_at(&mut self, factor: f32, x: f32, y: f32) {
        if factor.is_finite() && factor > 0.0 && x.is_finite() && y.is_finite() {
            self.zoom_at(self.zoom() * factor, x, y);
        }
    }

    /// Sets a manual zoom factor (clamped to `MIN_ZOOM..=MAX_ZOOM`) while
    /// keeping the content point under the viewport-local point `(x, y)`
    /// (logical pixels, e.g. the cursor) fixed on screen.
    ///
    /// Non-finite or non-positive zooms and non-finite points are ignored.
    pub fn zoom_at(&mut self, zoom: f32, x: f32, y: f32) {
        if !zoom.is_finite() || zoom <= 0.0 || !x.is_finite() || !y.is_finite() {
            return;
        }
        let old_zoom = self.zoom();
        self.mode = ZoomMode::Manual(zoom.clamp(MIN_ZOOM, MAX_ZOOM));
        let new_zoom = self.zoom();
        if (new_zoom - old_zoom).abs() <= f32::EPSILON {
            return;
        }
        // Content point (in stack coordinates) under the cursor before the zoom.
        let column_left_old =
            self.viewport.0 / 2.0 - self.max_page_width_pt * old_zoom / 2.0 + self.pan_x;
        let content_x_pt = (x - column_left_old) / old_zoom;
        let content_y_pt = self.scroll_pt + y / old_zoom;

        // Place that content point back under the cursor at the new zoom.
        let column_left_new = x - content_x_pt * new_zoom;
        self.pan_x =
            column_left_new - self.viewport.0 / 2.0 + self.max_page_width_pt * new_zoom / 2.0;
        self.scroll_pt = content_y_pt - y / new_zoom;
        self.clamp_scroll();
        self.clamp_pan_x();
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
    /// stays at the centre (see [`ViewerState::zoom_at`] to anchor elsewhere).
    pub fn set_zoom(&mut self, zoom: f32) {
        if !zoom.is_finite() {
            return;
        }
        let centre = (self.viewport.0 / 2.0, self.viewport.1 / 2.0);
        self.zoom_at(zoom.max(MIN_ZOOM), centre.0, centre.1);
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
        if page >= self.pages.len() {
            return false;
        }
        self.scroll_pt = if self.per_page_fit_active() {
            self.page_top_px(page)
        } else {
            self.page_tops_pt[page]
        };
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

    /// Deletes the page at zero-based `page` from the viewer's page list.
    ///
    /// The scroll offset follows the page that was at the top of the viewport:
    /// after deleting a page above the view, that same content is still at the
    /// viewport top (its page has moved up one page height). Out-of-range
    /// indices are ignored, and so is deleting the only page (a viewer always
    /// has a page). The active zoom mode is kept.
    pub fn delete_page(&mut self, page: usize) {
        if page >= self.pages.len() || self.pages.len() <= 1 {
            return;
        }
        // The page whose content is at the viewport top, and how far into it
        // we are (0 = its top edge is at the viewport top).
        let anchor = self.page_at_top();
        let anchor_top = self.page_tops_pt.get(anchor).copied().unwrap_or(0.0);
        let offset = (self.scroll_pt - anchor_top).max(0.0);
        let anchor_page = if anchor == page {
            // The content in view is deleted: the following page takes its
            // place (or the previous page when the last one was deleted).
            page.min(self.pages.len() - 2)
        } else if anchor > page {
            anchor - 1
        } else {
            anchor
        };
        self.pages.remove(page);
        self.relayout();
        let new_top = self.page_tops_pt.get(anchor_page).copied().unwrap_or(0.0);
        self.scroll_pt = new_top + if anchor == page { 0.0 } else { offset };
        self.clamp_scroll();
        self.clamp_pan_x();
    }

    /// Moves the page at zero-based index `from` to index `to` (the index it
    /// has after the move). Out-of-range indices and no-op moves are ignored.
    ///
    /// The scroll position follows the moved page so the view stays on the
    /// same content.
    pub fn move_page(&mut self, from: usize, to: usize) {
        if from >= self.pages.len() || to >= self.pages.len() || from == to {
            return;
        }
        let current = self.current_page();
        let page = self.pages.remove(from);
        self.pages.insert(to, page);
        self.relayout();
        let target = if current == from {
            to
        } else if from < to && current > from && current <= to {
            current - 1
        } else if to < from && current < from && current >= to {
            current + 1
        } else {
            current
        };
        self.goto_page(target.min(self.page_count() - 1));
    }

    /// The page that contains the viewport top (or the current page when the
    /// scroll offset is in the gap above the current page).
    fn page_at_top(&self) -> usize {
        let mut last = 0usize;
        for (index, &top) in self.page_tops_pt.iter().enumerate() {
            if top <= self.scroll_pt {
                last = index;
            } else {
                break;
            }
        }
        last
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
    ///
    /// Binary-searches the page stack for the first page that can still reach
    /// into the viewport, so only the visible pages (plus a couple of edges)
    /// are projected: O(log n + k) instead of O(n) for large documents.
    pub fn visible_pages(&self) -> Vec<usize> {
        let count = self.page_count();
        if count == 0 || self.viewport.0 <= 0.0 || self.viewport.1 <= 0.0 {
            return Vec::new();
        }
        // Vertical extent of the viewport in content coordinates (points at
        // the zoom-independent stack scale, or pixels in per-page fit mode).
        let (first, last) = self.page_range_in_viewport();
        let mut visible = Vec::new();
        for page in first..=last {
            if self.page_intersects_viewport(page) {
                visible.push(page);
            }
        }
        visible
    }

    /// Smallest and largest page index whose vertical extent can intersect the
    /// viewport, using the monotone `page_tops_pt` stack. The range is
    /// conservative (it may include pages that turn out to be off-screen
    /// horizontally); [`ViewerState::page_intersects_viewport`] filters them.
    fn page_range_in_viewport(&self) -> (usize, usize) {
        let count = self.page_count();
        let per_page = self.per_page_fit_active();
        // Vertical content coordinates of the viewport edges.
        let (view_top, view_bottom) = if per_page {
            // Per-page mode: heights are in pixels at each page's own zoom.
            // Walk the stack to map the viewport into page units is O(n);
            // fall back to the whole range in that rare (mixed page size)
            // mode — the caller still filters with the exact rects.
            return (0, count - 1);
        } else {
            let zoom = self.zoom().max(f32::EPSILON);
            (self.scroll_pt, self.scroll_pt + self.viewport.1 / zoom)
        };
        // `page_tops_pt` is strictly increasing (page heights are positive).
        // A page can intersect the viewport only if its top is above the
        // viewport bottom and its bottom (the next page's top minus the gap)
        // is below the viewport top.
        let first = self
            .page_tops_pt
            .partition_point(|&top| top < view_top)
            .saturating_sub(1);
        let last = self
            .page_tops_pt
            .partition_point(|&top| top < view_bottom)
            .min(count - 1);
        (first.min(last), last)
    }

    /// Whether a page's rectangle intersects the viewport.
    ///
    /// Unlike [`ViewerState::visible_pages`], the horizontal position counts
    /// too: when zoomed in and panned sideways a page can be off-screen to the
    /// left or right and needs no rendering.
    fn page_intersects_viewport(&self, page: usize) -> bool {
        self.page_rect(page)
            .is_some_and(|(left, top, width, height)| {
                top + height > 0.0
                    && top < self.viewport.1
                    && left + width > 0.0
                    && left < self.viewport.0
            })
    }

    /// Rectangle of a page in viewport-local logical pixels as
    /// `(x, y, width, height)`, or `None` for an out-of-range index.
    pub fn page_rect(&self, page: usize) -> Option<(f32, f32, f32, f32)> {
        let size = *self.pages.get(page)?;
        let zoom = self.zoom_for_page(page)?;
        let width = size.width_pt() * zoom;
        let height = size.height_pt() * zoom;
        let x = (self.viewport.0 - width) / 2.0 + self.pan_x;
        let y = if self.per_page_fit_active() {
            // Per-page zoom: position in pixels from the stack top, minus the
            // scroll offset (which is in stack pixels in this mode).
            self.page_top_px(page) - self.scroll_pt
        } else {
            (self.page_tops_pt[page] - self.scroll_pt) * zoom
        };
        Some((x, y, width, height))
    }

    /// Vertical position of `page`'s top edge in pixels from the stack top in
    /// per-page fit-width mode (each page's height at its own zoom, gaps at
    /// the smaller of the neighbouring zooms).
    fn page_top_px(&self, page: usize) -> f32 {
        let mut top = 0.0_f32;
        for index in 0..page.min(self.pages.len()) {
            let zoom = self.zoom_for_page(index).unwrap_or(1.0);
            top += self.pages[index].height_pt() * zoom;
            let next_zoom = self.zoom_for_page(index + 1).unwrap_or(zoom);
            top += zoom.min(next_zoom) * PAGE_GAP_PT;
        }
        top
    }

    /// Maps a viewport-local point (logical pixels) to the page under it and
    /// the point in page coordinates (PDF points, top-left origin).
    ///
    /// Returns `None` if the point is in a gap or outside the page column.
    pub fn page_at(&self, x: f32, y: f32) -> Option<(usize, (f32, f32))> {
        for page in self.visible_pages() {
            let (left, top, width, height) = self.page_rect(page)?;
            if x >= left && x <= left + width && y >= top && y <= top + height {
                let zoom = self.zoom_for_page(page)?;
                return Some((page, ((x - left) / zoom, (y - top) / zoom)));
            }
        }
        None
    }

    /// Converts page coordinates of `page` (PDF points, top-left origin) to
    /// viewport-local logical pixels.
    pub fn page_to_screen(&self, page: usize, page_x: f32, page_y: f32) -> Option<(f32, f32)> {
        let (left, top, _, _) = self.page_rect(page)?;
        let zoom = self.zoom_for_page(page)?;
        Some((left + page_x * zoom, top + page_y * zoom))
    }

    /// Converts viewport-local logical pixels to page coordinates of `page`
    /// (PDF points, top-left origin). Not clamped to the page area; returns
    /// `None` only for an out-of-range page index.
    pub fn screen_to_page(&self, page: usize, x: f32, y: f32) -> Option<(f32, f32)> {
        let (left, top, _, _) = self.page_rect(page)?;
        let zoom = self.zoom_for_page(page)?;
        Some(((x - left) / zoom, (y - top) / zoom))
    }

    fn anchor_centre(&mut self, old_zoom: f32, new_zoom: f32) {
        if (new_zoom - old_zoom).abs() <= f32::EPSILON {
            return;
        }
        let centre_content = self.scroll_pt + (self.viewport.1 / 2.0) / old_zoom;
        self.scroll_pt = centre_content - (self.viewport.1 / 2.0) / new_zoom;
    }

    /// Recomputes the page top offsets / content height / max page width after
    /// the page list changed (delete/move).
    fn relayout(&mut self) {
        self.page_tops_pt.clear();
        let mut cursor = 0.0;
        let mut max_page_width_pt: f32 = 0.0;
        for page in &self.pages {
            self.page_tops_pt.push(cursor);
            cursor += page.height_pt() + PAGE_GAP_PT;
            max_page_width_pt = max_page_width_pt.max(page.width_pt());
        }
        self.content_height_pt = (cursor - PAGE_GAP_PT).max(0.0);
        self.max_page_width_pt = max_page_width_pt;
    }

    fn clamp_scroll(&mut self) {
        let max_scroll = self.max_scroll_pt();
        self.scroll_pt = self.scroll_pt.clamp(0.0, max_scroll);
    }

    fn clamp_pan_x(&mut self) {
        let max_pan = self.max_pan_x();
        self.pan_x = self.pan_x.clamp(-max_pan, max_pan);
    }
}
