//! Background rendering threads, so the UI never blocks on rasterization.
//!
//! A small pool of worker threads (bounded by the CPU count) rasterizes pages
//! in parallel and converts the result to an `egui` texture right there, so
//! the UI thread only inserts the finished texture handle into its cache. That
//! keeps scrolling smooth even while several pages render at once.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;

use eframe::egui;
use pdfnotes_render::{PageRegion, PdfDocument};
use pdfnotes_viewer::RenderKey;

/// One render job: either a whole page (a scaled page texture) or a region of
/// a page (a crisp viewport tile at deep zoom).
#[derive(Debug, Clone, PartialEq)]
pub struct RenderJob {
    /// Page + resolution of the raster.
    pub key: RenderKey,
    /// When set, only this region of the page is rasterized at the full
    /// resolution of `key.spec` (see `PdfDocument::render_page_region`).
    pub region: Option<PageRegion>,
    /// Pane that asked for the raster (0 or 1): a split view can show the same
    /// page at two different zooms, so each pane gets its own texture.
    pub pane: usize,
    /// Theme mode the texture is converted for (dark/offwhite page treatment).
    pub mode: crate::theme::Mode,
}

/// Result of a render request, handed back to the UI thread.
pub struct Completed {
    /// Job the raster was produced for.
    pub job: RenderJob,
    /// Finished `egui` texture, or the error that occurred.
    pub result: Result<egui::TextureHandle, String>,
}

/// Number of render threads: enough to rasterize the visible pages plus the
/// prefetched neighbours in parallel without oversubscribing small machines.
pub fn render_worker_count() -> usize {
    thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(2, 4)
}

/// Handle to the worker pool. Pages are rasterized without annotation
/// appearances: the ink layer is drawn by the app from the editable canvas.
///
/// Submitting never blocks. Workers convert the raster to an `egui` texture
/// (including the dark/offwhite page treatment) before handing it back so the
/// UI thread does no per-pixel work. Dropping the handle ends the workers.
pub struct RenderWorker {
    jobs: Sender<RenderJob>,
    results: Receiver<Completed>,
}

impl RenderWorker {
    /// Spawns the render threads for the given document. `ctx` is used to wake
    /// the UI whenever a result arrives.
    pub fn spawn(pdf: Arc<PdfDocument>, ctx: egui::Context) -> Self {
        let (job_tx, job_rx) = channel::<RenderJob>();
        let (res_tx, res_rx) = channel::<Completed>();
        // One shared receiver: workers serialize on `recv`, render in parallel.
        let job_rx = Arc::new(Mutex::new(job_rx));

        for index in 0..render_worker_count() {
            let job_rx = Arc::clone(&job_rx);
            let res_tx = res_tx.clone();
            let pdf = Arc::clone(&pdf);
            let ctx = ctx.clone();
            let spawned = thread::Builder::new()
                .name(format!("pdfnotes-render-{index}"))
                .spawn(move || {
                    loop {
                        let job = {
                            let guard = match job_rx.lock() {
                                Ok(guard) => guard,
                                Err(poisoned) => poisoned.into_inner(),
                            };
                            match guard.recv() {
                                Ok(job) => job,
                                Err(_) => break,
                            }
                        };
                        let result = match job.region {
                            Some(region) => {
                                pdf.render_page_region(job.key.page, job.key.spec, region)
                            }
                            None => pdf.render_page_content(job.key.page, job.key.spec),
                        };
                        let result = match result {
                            Ok(page) => {
                                // Convert to the final texture on the worker
                                // thread: the per-pixel theme treatment and the
                                // texture allocation stay off the UI thread.
                                let image = crate::app::page_color_image(
                                    page.width() as usize,
                                    page.height() as usize,
                                    page.rgba(),
                                    job.mode,
                                );
                                Ok(ctx.load_texture(
                                    "pdf-page",
                                    image,
                                    egui::TextureOptions::LINEAR,
                                ))
                            }
                            Err(err) => Err(err.to_string()),
                        };
                        if res_tx.send(Completed { job, result }).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                });
            if let Err(err) = spawned {
                eprintln!("pdfnotes: could not spawn render thread: {err}");
            }
        }

        Self {
            jobs: job_tx,
            results: res_rx,
        }
    }

    /// Queues a render job. Returns `false` if the workers have shut down.
    pub fn submit(&self, job: RenderJob) -> bool {
        self.jobs.send(job).is_ok()
    }

    /// Returns the next finished job, if any.
    pub fn try_recv(&self) -> Option<Completed> {
        self.results.try_recv().ok()
    }
}
