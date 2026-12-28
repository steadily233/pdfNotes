//! Background file writer for the exit path.
//!
//! Serializing a session into PDF bytes is already incremental (only the
//! changed objects are appended) and stays on the UI thread; writing the
//! result to disk — the slow part for large documents, especially the full
//! rewrite when an incremental append is not possible — runs on a worker
//! thread so closing the window never freezes for seconds. The window closes
//! as soon as the writes are done.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use pdfnotes_session::{clean_up_temp_file, write_file_atomic};

/// One file write handed to the worker.
pub struct WriteJob {
    /// Target document path.
    pub path: PathBuf,
    /// New document bytes (shared with the session — no copy).
    pub bytes: Arc<Vec<u8>>,
    /// Previous length of the file; `Some` with `incremental == true` allows
    /// appending just the suffix instead of rewriting the file.
    pub previous_len: Option<usize>,
}

/// Completion of one write job.
pub struct WriteDone {
    /// Target document path.
    pub path: PathBuf,
    /// `Ok(())` when the file was written.
    pub result: Result<(), String>,
}

/// A background file writer: submit jobs, poll completions.
pub struct SaveWorker {
    jobs: Sender<WriteJob>,
    results: Receiver<WriteDone>,
}

impl SaveWorker {
    /// Spawns the writer thread. `ctx` wakes the UI when a write finishes.
    pub fn spawn(ctx: eframe::egui::Context) -> Self {
        let (job_tx, job_rx) = channel::<WriteJob>();
        let (res_tx, res_rx) = channel::<WriteDone>();
        let spawned = thread::Builder::new()
            .name("pdfnotes-save".to_string())
            .spawn(move || {
                while let Ok(job) = job_rx.recv() {
                    let result = write_job(&job);
                    if res_tx
                        .send(WriteDone {
                            path: job.path,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        if let Err(err) = spawned {
            eprintln!("pdfnotes: could not spawn save thread: {err}");
        }
        Self {
            jobs: job_tx,
            results: res_rx,
        }
    }

    /// Queues a write job. Returns `false` if the worker has shut down.
    pub fn submit(&self, job: WriteJob) -> bool {
        self.jobs.send(job).is_ok()
    }

    /// Returns the next finished write, if any.
    pub fn try_recv(&self) -> Option<WriteDone> {
        self.results.try_recv().ok()
    }
}

/// Writes one job: append the incremental suffix when the file on disk is
/// still the previous revision, otherwise replace the file atomically.
fn write_job(job: &WriteJob) -> Result<(), String> {
    let _ = clean_up_temp_file(&job.path);
    if let Some(previous_len) = job.previous_len
        && job.bytes.len() > previous_len
    {
        let disk_matches =
            std::fs::metadata(&job.path).is_ok_and(|meta| meta.len() == previous_len as u64);
        if disk_matches {
            use std::io::Write as _;
            let appended = (|| -> std::io::Result<()> {
                let mut file = std::fs::OpenOptions::new().append(true).open(&job.path)?;
                file.write_all(&job.bytes[previous_len..])?;
                file.sync_data()
            })();
            if appended.is_ok() {
                return Ok(());
            }
        }
    }
    write_file_atomic(&job.path, job.bytes.as_slice()).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pdfnotes-save-worker-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn write_job_rewrites_the_file_when_it_is_not_the_previous_revision() {
        let dir = temp_dir("rewrite");
        let path = dir.join("doc.pdf");
        std::fs::write(&path, b"old").unwrap();
        let job = WriteJob {
            path: path.clone(),
            bytes: Arc::new(b"%PDF-1.4 new".to_vec()),
            previous_len: None,
        };

        write_job(&job).unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.4 new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_job_appends_the_incremental_suffix_when_the_disk_matches() {
        let dir = temp_dir("append");
        let path = dir.join("doc.pdf");
        std::fs::write(&path, b"%PDF-1.4 old").unwrap();
        let job = WriteJob {
            path: path.clone(),
            bytes: Arc::new(b"%PDF-1.4 oldUPDATE".to_vec()),
            previous_len: Some(b"%PDF-1.4 old".len()),
        };

        write_job(&job).unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.4 oldUPDATE");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_job_rewrites_when_the_disk_changed_and_cleans_the_temp_file() {
        let dir = temp_dir("changed");
        let path = dir.join("doc.pdf");
        std::fs::write(&path, b"%PDF-1.4 something else").unwrap();
        let temp = dir.join(".doc.pdf.pdfnotes-tmp");
        std::fs::write(&temp, b"stale").unwrap();
        let job = WriteJob {
            path: path.clone(),
            bytes: Arc::new(b"%PDF-1.4 oldUPDATE".to_vec()),
            previous_len: Some(b"%PDF-1.4 old".len()),
        };

        write_job(&job).unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.4 oldUPDATE");
        assert!(!temp.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
