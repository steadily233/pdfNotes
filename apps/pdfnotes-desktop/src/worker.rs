//! Background rendering thread, so the UI never blocks on rasterization.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use eframe::egui;
use pdfnotes_core::{RenderedPage, Result};
use pdfnotes_render::PdfDocument;
use pdfnotes_viewer::RenderKey;

/// Result of a render request, handed back to the UI thread.
pub struct Completed {
    /// Key the raster was produced for.
    pub key: RenderKey,
    /// Rasterized page or the error that occurred.
    pub result: Result<RenderedPage>,
}

/// Handle to the worker thread. Pages are rasterized without annotation
/// appearances: the ink layer is drawn by the app from the editable canvas.
///
/// Submitting never blocks. The UI keeps at most one request in flight; the
/// worker renders it and wakes the UI via `ctx.request_repaint()`. Dropping the
/// handle ends the worker thread.
pub struct RenderWorker {
    jobs: Sender<RenderKey>,
    results: Receiver<Completed>,
}

impl RenderWorker {
    /// Spawns the render thread for the given document. `ctx` is used to wake
    /// the UI whenever a result arrives.
    pub fn spawn(pdf: Arc<PdfDocument>, ctx: egui::Context) -> Self {
        let (job_tx, job_rx) = channel::<RenderKey>();
        let (res_tx, res_rx) = channel::<Completed>();

        let spawned = thread::Builder::new()
            .name("pdfnotes-render".to_string())
            .spawn(move || {
                while let Ok(key) = job_rx.recv() {
                    let result = pdf.render_page_content(key.page, key.spec);
                    if res_tx.send(Completed { key, result }).is_err() {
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
    pub fn submit(&self, key: RenderKey) -> bool {
        self.jobs.send(key).is_ok()
    }

    /// Returns the next finished job, if any.
    pub fn try_recv(&self) -> Option<Completed> {
        self.results.try_recv().ok()
    }
}
