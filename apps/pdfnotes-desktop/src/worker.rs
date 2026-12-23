//! Background rendering thread, so the UI never blocks on rasterization.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use eframe::egui;
use pdfnotes_core::{RenderedPage, Result};
use pdfnotes_render::PdfDocument;
use pdfnotes_viewer::RenderKey;

/// One render job: which page at which resolution, tagged with a request id.
struct Job {
    id: u64,
    key: RenderKey,
}

/// Result of a render job, handed back to the UI thread.
pub struct Completed {
    /// Request id of the job (used to discard stale results).
    pub id: u64,
    /// Key the raster was produced for.
    pub key: RenderKey,
    /// Rasterized page or the error that occurred.
    pub result: Result<RenderedPage>,
}

/// Handle to the worker thread.
///
/// Submitting never blocks. The worker always skips stale queued jobs and only
/// renders the most recent one. Dropping the handle ends the worker thread.
pub struct RenderWorker {
    jobs: Sender<Job>,
    results: Receiver<Completed>,
}

impl RenderWorker {
    /// Spawns the render thread for the given document. `ctx` is used to wake
    /// the UI whenever a result arrives.
    pub fn spawn(pdf: Arc<PdfDocument>, ctx: egui::Context) -> Self {
        let (job_tx, job_rx) = channel::<Job>();
        let (res_tx, res_rx) = channel::<Completed>();

        let spawned = thread::Builder::new()
            .name("pdfnotes-render".to_string())
            .spawn(move || {
                while let Ok(mut job) = job_rx.recv() {
                    // Only the newest queued job matters.
                    while let Ok(newer) = job_rx.try_recv() {
                        job = newer;
                    }
                    let result = pdf.render_page(job.key.page, job.key.spec);
                    let done = Completed {
                        id: job.id,
                        key: job.key,
                        result,
                    };
                    if res_tx.send(done).is_err() {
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
    pub fn submit(&self, id: u64, key: RenderKey) -> bool {
        self.jobs.send(Job { id, key }).is_ok()
    }

    /// Returns the next finished job, if any.
    pub fn try_recv(&self) -> Option<Completed> {
        self.results.try_recv().ok()
    }
}
