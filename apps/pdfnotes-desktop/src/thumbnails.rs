//! Page thumbnails for the left sidebar.
//!
//! Thumbnails are rendered lazily by a background worker (a low-resolution
//! render of the page content, the same `PdfDocument::render_page_content` the
//! page view uses) and cached per document until its page count changes. The
//! UI thread never blocks on thumbnail rendering: it requests the pages that
//! are visible in the sidebar list and receives finished textures via
//! `poll`.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use eframe::egui;
use pdfnotes_core::RenderSpec;
use pdfnotes_render::PdfDocument;

/// Width of a thumbnail in logical pixels (height follows the page aspect).
pub const THUMB_WIDTH_PX: f32 = 96.0;
/// Minimum / maximum thumbnail cell height in logical pixels.
const THUMB_MIN_HEIGHT_PX: f32 = 24.0;
const THUMB_MAX_HEIGHT_PX: f32 = 320.0;

/// Logical size of a thumbnail cell for a page of the given size: width
/// `THUMB_WIDTH_PX`, height following the page's own aspect ratio (landscape
/// pages get a wide, short cell; portrait pages a tall one).
pub fn thumbnail_cell_size(width_pt: f32, height_pt: f32) -> egui::Vec2 {
    let height = THUMB_WIDTH_PX * height_pt / width_pt.max(1.0);
    egui::vec2(
        THUMB_WIDTH_PX,
        height.clamp(THUMB_MIN_HEIGHT_PX, THUMB_MAX_HEIGHT_PX),
    )
}

/// Result of a completed thumbnail render.
pub struct ThumbDone {
    /// Zero-based page index.
    pub page: usize,
    /// `Ok(texture)` on success.
    pub result: Result<egui::TextureHandle, String>,
}

/// A background thumbnail renderer for one document.
///
/// Requests are queued (one page at a time); jobs for pages that are no longer
/// wanted can be skipped by the caller via `is_pending`/`cancel` semantics —
/// the queue is drained in order and each result is delivered to `poll`.
pub struct ThumbnailWorker {
    jobs: Sender<usize>,
    results: Receiver<ThumbDone>,
}

impl ThumbnailWorker {
    /// Spawns the thumbnail thread. `ctx` wakes the UI when a thumbnail is ready.
    pub fn spawn(pdf: Arc<PdfDocument>, ctx: egui::Context) -> Self {
        let (job_tx, job_rx) = channel::<usize>();
        let (res_tx, res_rx) = channel::<ThumbDone>();

        let spawned = thread::Builder::new()
            .name("pdfnotes-thumbs".to_string())
            .spawn(move || {
                while let Ok(page) = job_rx.recv() {
                    let result: Result<egui::TextureHandle, String> = match pdf.page_size(page) {
                        Err(err) => Err(err.to_string()),
                        Ok(size) => {
                            let spec = thumbnail_spec(size, THUMB_WIDTH_PX, ctx.pixels_per_point());
                            match pdf.render_page_content(page, spec) {
                                Err(err) => Err(err.to_string()),
                                Ok(rendered) => {
                                    let mode = crate::theme::current(&ctx);
                                    let image = crate::app::page_color_image(
                                        rendered.width() as usize,
                                        rendered.height() as usize,
                                        rendered.rgba(),
                                        mode,
                                    );
                                    Ok(ctx.load_texture(
                                        "pdf-thumb",
                                        image,
                                        egui::TextureOptions::LINEAR,
                                    ))
                                }
                            }
                        }
                    };
                    if res_tx.send(ThumbDone { page, result }).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });

        if let Err(err) = spawned {
            eprintln!("pdfnotes: could not spawn thumbnail thread: {err}");
        }

        Self {
            jobs: job_tx,
            results: res_rx,
        }
    }

    /// Queues a thumbnail render for `page`.
    pub fn submit(&self, page: usize) -> bool {
        self.jobs.send(page).is_ok()
    }

    /// Returns the next finished thumbnail, if any.
    pub fn try_recv(&self) -> Option<ThumbDone> {
        self.results.try_recv().ok()
    }
}

/// The render spec for a thumbnail of a page of the given size: a resolution
/// whose raster width is `width_px` logical pixels (clamped to the supported
/// DPI range).
pub fn thumbnail_spec(
    size: pdfnotes_core::PageSize,
    width_px: f32,
    pixels_per_point: f32,
) -> RenderSpec {
    let target_px = (width_px * pixels_per_point.max(1.0)).max(1.0);
    let dpi = (target_px / size.width_pt().max(1.0)) * 72.0;
    RenderSpec::new(dpi).unwrap_or_default()
}

/// Order in which missing thumbnails should be requested: the pages around the
/// current page first (so the sidebar fills where the user is looking), then
/// outward.
pub fn thumbnail_request_order(
    page_count: usize,
    current_page: usize,
    visible: &[usize],
) -> Vec<usize> {
    let mut order: Vec<usize> = Vec::with_capacity(page_count);
    let mut seen = vec![false; page_count];
    for &page in visible {
        if page < page_count && !seen[page] {
            seen[page] = true;
            order.push(page);
        }
    }
    // Then nearest to the current page.
    let mut remaining: Vec<usize> = (0..page_count).filter(|page| !seen[*page]).collect();
    remaining.sort_by_key(|page| page.abs_diff(current_page));
    order.extend(remaining);
    order
}

/// A small FIFO queue of page numbers with deduplication, used by the sidebar
/// to keep at most a few pending thumbnail jobs.
#[derive(Debug, Default)]
pub struct ThumbnailQueue {
    items: VecDeque<usize>,
}

impl ThumbnailQueue {
    /// Enqueues `page` unless it is already queued or already rendered.
    pub fn push(&mut self, page: usize, already_rendered: impl Fn(usize) -> bool) {
        if already_rendered(page) || self.items.contains(&page) {
            return;
        }
        self.items.push_back(page);
    }

    /// Removes and returns the next page to render.
    pub fn pop(&mut self) -> Option<usize> {
        self.items.pop_front()
    }

    /// Drops pages from the queue that are no longer wanted.
    #[cfg(test)]
    pub fn retain(&mut self, wanted: impl Fn(usize) -> bool) {
        self.items.retain(|page| wanted(*page));
    }

    /// Number of queued pages.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether nothing is queued.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Clears the queue.
    pub fn clear(&mut self) {
        self.items.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfnotes_core::PageSize;

    #[test]
    fn thumbnail_spec_matches_the_requested_width() {
        let size = PageSize::new(595.0, 842.0).unwrap();
        let spec = thumbnail_spec(size, 96.0, 2.0);
        let px = spec.pixel_size(size).unwrap();
        assert!((px.width() as i32 - 192).abs() <= 2, "{}", px.width());
    }

    #[test]
    fn thumbnail_spec_is_clamped_to_supported_dpi() {
        let tiny = PageSize::new(1.0, 1.0).unwrap();
        let spec = thumbnail_spec(tiny, 96.0, 2.0);
        assert!(spec.dpi() <= pdfnotes_core::MAX_DPI);
        assert!(spec.dpi() >= pdfnotes_core::MIN_DPI);
    }

    #[test]
    fn request_order_puts_visible_pages_first_then_nearest() {
        assert_eq!(thumbnail_request_order(5, 2, &[1, 3]), vec![1, 3, 2, 0, 4]);
        assert_eq!(thumbnail_request_order(4, 0, &[]), vec![0, 1, 2, 3]);
        assert_eq!(thumbnail_request_order(3, 0, &[0, 2]), vec![0, 2, 1]);
    }

    #[test]
    fn queue_deduplicates_and_skips_rendered_pages() {
        let mut queue = ThumbnailQueue::default();
        queue.push(1, |_| false);
        queue.push(2, |_| false);
        queue.push(1, |_| false);
        queue.push(3, |page| page == 3);
        assert_eq!(queue.len(), 2);

        queue.retain(|page| page != 2);
        assert_eq!(queue.pop(), Some(1));
        assert_eq!(queue.pop(), None);
        assert!(queue.is_empty());
    }
}

#[cfg(test)]
mod cell_size_tests {
    use super::*;

    #[test]
    fn portrait_page_cell_is_tall() {
        let cell = thumbnail_cell_size(595.0, 842.0);
        assert_eq!(cell.x, THUMB_WIDTH_PX);
        assert!((cell.y - 96.0 * 842.0 / 595.0).abs() < 0.1);
        assert!(cell.y > cell.x);
    }

    #[test]
    fn landscape_page_cell_is_wide_and_short() {
        let cell = thumbnail_cell_size(842.0, 595.0);
        assert_eq!(cell.x, THUMB_WIDTH_PX);
        assert!((cell.y - 96.0 * 595.0 / 842.0).abs() < 0.1);
        assert!(cell.y < cell.x);
    }

    #[test]
    fn extremely_flat_or_tiny_pages_are_clamped() {
        assert!(thumbnail_cell_size(5000.0, 10.0).y >= THUMB_MIN_HEIGHT_PX);
        assert!(thumbnail_cell_size(1.0, 5000.0).y <= THUMB_MAX_HEIGHT_PX);
        assert!(thumbnail_cell_size(0.0, 0.0).x == THUMB_WIDTH_PX);
    }
}
