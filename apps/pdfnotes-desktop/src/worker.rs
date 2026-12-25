//! Background rendering thread, so the UI never blocks on rasterization.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use eframe::egui;
use pdfnotes_core::{RenderedPage, Result};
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
}

/// Result of a render request, handed back to the UI thread.
pub struct Completed {
    /// Job the raster was produced for.
    pub job: RenderJob,
    /// Rasterized page (or page region) or the error that occurred.
    pub result: Result<RenderedPage>,
}

/// Handle to the worker thread. Pages are rasterized without annotation
/// appearances: the ink layer is drawn by the app from the editable canvas.
///
/// Submitting never blocks. The UI keeps at most one request in flight; the
/// worker renders it and wakes the UI via `ctx.request_repaint()`. Dropping the
/// handle ends the worker thread.
pub struct RenderWorker {
    jobs: Sender<RenderJob>,
    results: Receiver<Completed>,
}

impl RenderWorker {
    /// Spawns the render thread for the given document. `ctx` is used to wake
    /// the UI whenever a result arrives.
    pub fn spawn(pdf: Arc<PdfDocument>, ctx: egui::Context) -> Self {
        let (job_tx, job_rx) = channel::<RenderJob>();
        let (res_tx, res_rx) = channel::<Completed>();

        let spawned = thread::Builder::new()
            .name("pdfnotes-render".to_string())
            .spawn(move || {
                while let Ok(job) = job_rx.recv() {
                    let result = match job.region {
                        Some(region) => pdf.render_page_region(job.key.page, job.key.spec, region),
                        None => pdf.render_page_content(job.key.page, job.key.spec),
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

        Self {
            jobs: job_tx,
            results: res_rx,
        }
    }

    /// Queues a render job. Returns `false` if the worker has shut down.
    pub fn submit(&self, job: RenderJob) -> bool {
        self.jobs.send(job).is_ok()
    }

    /// Returns the next finished job, if any.
    pub fn try_recv(&self) -> Option<Completed> {
        self.results.try_recv().ok()
    }
}
