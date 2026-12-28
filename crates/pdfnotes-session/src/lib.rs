//! Headless document session for pdfnotes.
//!
//! A [`Session`] bundles everything the UI shell needs for one open document:
//! the rasterizer ([`pdfnotes_render::PdfDocument`]), the editable ink state
//! ([`pdfnotes_ink::InkCanvas`]) and the PDF writer
//! ([`pdfnotes_pdf::AnnotatedPdf`]). It loads the ink annotations stored in the
//! PDF on open, tracks whether the user changed them, and writes them back
//! into the same file — the PDF is the only file format, there are no sidecar
//! files.
//!
//! The shell calls [`Session::sync`] once per frame (or after each input
//! event) with a millisecond clock. When the canvas revision changed since the
//! last sync, the session remembers the edit time and reports
//! [`Session::autosave_due`] once the debounce interval has elapsed. Saving is
//! explicit ([`Session::save`], [`Session::save_to_file`], [`Session::autosave_at`])
//! so the shell controls I/O and can show errors.
//!
//! No GUI dependencies, no `unsafe`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pdfnotes_core::Result;
use pdfnotes_ink::InkCanvas;
use pdfnotes_pdf::AnnotatedPdf;
use pdfnotes_render::PdfDocument;

pub use pdfnotes_pdf::PageTemplate;

/// Milliseconds the session waits after the last edit before autosave is due
/// (15 seconds: autosave is a background safety net, not every keystroke).
pub const AUTOSAVE_DEBOUNCE_MS: u64 = 15_000;

/// One open document: renderer, editable ink and PDF writer.
///
/// See the [crate docs](crate) for the lifecycle.
pub struct Session {
    pdf: Arc<PdfDocument>,
    annotated: AnnotatedPdf,
    ink: InkCanvas,
    /// The document bytes of the current revision, shared (`Arc`) with the
    /// renderer and the annotation writer: one copy of a large PDF serves all
    /// three.
    bytes: Arc<Vec<u8>>,
    /// File path the session was opened from (used for export file names).
    path: Option<PathBuf>,
    /// File size at open / after the last compacting save; once incremental
    /// updates have grown the file well past this, the session compacts once.
    compact_baseline_len: usize,
    /// Whether the last [`Session::save`] produced an incremental update (the
    /// previous bytes plus an appended suffix), so it can be written to disk
    /// by appending only the suffix instead of rewriting the whole file.
    last_save_incremental: bool,
    /// Canvas revision at the last [`Session::sync`].
    synced_revision: u64,
    /// Whether the ink changed since the file was opened or last saved.
    dirty: bool,
    /// Time (ms, shell clock) of the last edit, if the canvas is dirty.
    last_edit_ms: Option<u64>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("pages", &self.pdf.page_count())
            .field("strokes", &self.ink.strokes().len())
            .field("dirty", &self.is_dirty())
            .finish()
    }
}

impl Session {
    /// Opens a PDF from its bytes and loads its ink annotations into the
    /// canvas. The document is clean afterwards.
    pub fn open(bytes: Vec<u8>) -> Result<Self> {
        Self::open_shared(Arc::new(bytes))
    }

    /// Like [`Session::open`], from bytes already held in an `Arc` (e.g. read
    /// once and shared with the shell): the renderer, the annotation writer
    /// and the session share one copy.
    pub fn open_shared(bytes: Arc<Vec<u8>>) -> Result<Self> {
        let pdf = Arc::new(PdfDocument::open_shared(Arc::clone(&bytes))?);
        let annotated = AnnotatedPdf::open_shared(Arc::clone(&bytes))?;
        let mut ink = InkCanvas::new(0);
        annotated.read_into_canvas(&mut ink)?;
        let synced_revision = ink.revision();
        let compact_baseline_len = bytes.len();
        Ok(Self {
            pdf,
            annotated,
            ink,
            bytes,
            path: None,
            compact_baseline_len,
            last_save_incremental: false,
            synced_revision,
            dirty: false,
            last_edit_ms: None,
        })
    }

    /// Opens a PDF from disk (reads the file into memory once). A leftover
    /// temporary file from an interrupted earlier save is removed.
    pub fn open_file(path: &Path) -> Result<Self> {
        let _ = remove_stale_temp(path);
        let mut session = Self::open_shared(Arc::new(fs::read(path)?))?;
        session.path = Some(path.to_path_buf());
        Ok(session)
    }

    /// Creates a new empty notebook PDF in memory (A4, `pages` pages with the
    /// given template) as a clean session — no existing PDF required.
    pub fn create_notebook(pages: usize, template: PageTemplate) -> Result<Self> {
        Self::open(pdfnotes_pdf::new_notebook(pages, template)?)
    }

    /// Creates a new notebook PDF and writes it to `path` (atomic), returning
    /// the opened, clean session. `path` is the notebook's PDF file.
    pub fn create_notebook_at(path: &Path, pages: usize, template: PageTemplate) -> Result<Self> {
        let bytes = pdfnotes_pdf::new_notebook(pages, template)?;
        write_atomic(path, &bytes)?;
        Self::open(bytes)
    }

    /// Number of pages in the document.
    pub fn page_count(&self) -> usize {
        self.pdf.page_count()
    }

    /// The rasterizer for this document.
    pub fn pdf(&self) -> &PdfDocument {
        &self.pdf
    }

    /// Shared handle to the rasterizer (for a background render worker).
    pub fn pdf_arc(&self) -> Arc<PdfDocument> {
        Arc::clone(&self.pdf)
    }

    /// The ink canvas, read-only.
    pub fn ink(&self) -> &InkCanvas {
        &self.ink
    }

    /// The ink canvas, mutable (the shell feeds pointer events into it).
    pub fn ink_mut(&mut self) -> &mut InkCanvas {
        &mut self.ink
    }

    /// The PDF bytes of the document as last opened or saved.
    pub fn current_bytes(&self) -> &[u8] {
        self.bytes.as_slice()
    }

    /// Whether the ink changed since the file was opened or last saved.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Detects edits since the previous sync and records their time.
    ///
    /// Call with the current time in milliseconds whenever the shell polls
    /// input (e.g. every frame). Returns `true` when this sync observed a new
    /// edit.
    pub fn sync(&mut self, now_ms: u64) -> bool {
        let revision = self.ink.revision();
        if revision == self.synced_revision {
            return false;
        }
        self.synced_revision = revision;
        self.dirty = true;
        self.last_edit_ms = Some(now_ms);
        true
    }

    /// Whether an autosave should run at `now_ms`: the ink is dirty and the
    /// debounce interval has passed since the last edit.
    pub fn autosave_due(&self, now_ms: u64) -> bool {
        self.is_dirty()
            && self
                .last_edit_ms
                .is_some_and(|edited| now_ms.saturating_sub(edited) >= AUTOSAVE_DEBOUNCE_MS)
    }

    /// Writes the ink annotations into the PDF and returns the new file
    /// bytes; the session's bytes are updated. Returns an empty `Vec` when the
    /// session is clean (nothing to save).
    pub fn save(&mut self) -> Result<Vec<u8>> {
        if !self.is_dirty() {
            return Ok(Vec::new());
        }
        Ok(self.save_arc()?.as_ref().clone())
    }

    /// Saves and returns the new revision as a shared `Arc` (no copy of the
    /// document bytes for the caller that can share it).
    pub fn save_arc(&mut self) -> Result<Arc<Vec<u8>>> {
        if !self.is_dirty() {
            return Ok(Arc::new(Vec::new()));
        }
        // Borrow the strokes instead of cloning them on every save, and do not
        // re-open/re-parse the PDF afterwards: the writer keeps its own state.
        let bytes = {
            let strokes = self.ink.strokes();
            self.annotated.write_annotations(strokes)?;
            let images = self.ink.images();
            self.annotated.write_images(images)?;
            // Incremental saves only append changed objects; once they have
            // grown the file notably, compact once to keep it small.
            let grown_too_much = self.bytes.len()
                > self.compact_baseline_len + self.compact_baseline_len / 2 + 64 * 1024;
            let (bytes, incremental) = if grown_too_much {
                let compacted = self.annotated.save_compact_arc()?;
                self.compact_baseline_len = compacted.len();
                (compacted, false)
            } else {
                (self.annotated.save_arc()?, true)
            };
            self.last_save_incremental = incremental;
            bytes
        };
        // The writer and the session share the new revision: one copy of the
        // (possibly huge) document bytes, no clone per save.
        self.bytes = Arc::clone(&bytes);
        self.synced_revision = self.ink.revision();
        self.dirty = false;
        self.last_edit_ms = None;
        Ok(bytes)
    }

    /// Serializes the session's dirty state into PDF bytes without writing
    /// them, returning the bytes, the previous file length and whether the
    /// result is an incremental append (so a background writer can append
    /// the suffix instead of rewriting the file). `None` when the session is
    /// clean.
    ///
    /// This is the serialization half of [`Session::save_to_file`]: a shell
    /// that wants the disk write off the UI thread calls this, then writes
    /// the bytes itself with [`write_file_atomic`].
    pub fn save_for_worker(&mut self) -> Option<(std::sync::Arc<Vec<u8>>, usize, bool)> {
        if !self.is_dirty() {
            return None;
        }
        let previous_len = self.bytes.len();
        let bytes = self.save_arc().ok()?;
        if bytes.is_empty() {
            return None;
        }
        Some((bytes, previous_len, self.last_save_incremental))
    }

    /// Writes the document to `path` (same file, atomic replace: a temporary
    /// sibling file is renamed over the target, so an interrupted write never
    /// leaves a truncated PDF). No-op when the session is clean.
    ///
    /// If a temporary file from an interrupted earlier write is lying around
    /// next to `path` (e.g. the app was killed while saving a large PDF), it
    /// is removed: the target file itself is the previous revision and the
    /// stale temp copy is never a valid replacement.
    pub fn save_to_file(&mut self, path: &Path) -> Result<bool> {
        let previous_len = self.bytes.len();
        let bytes = self.save_arc()?;
        if bytes.is_empty() {
            return Ok(false);
        }
        let _ = remove_stale_temp(path);
        // Fast path: an incremental save is exactly the previous file bytes plus
        // an appended suffix. If the file on disk is still that previous
        // revision, append only the suffix — cheap even for huge PDFs and no
        // full rewrite on every autosave.
        if self.last_save_incremental && bytes.len() > previous_len {
            let disk_matches =
                fs::metadata(path).is_ok_and(|meta| meta.len() == previous_len as u64);
            if disk_matches {
                use std::io::Write as _;
                let appended = (|| -> std::io::Result<()> {
                    let mut file = fs::OpenOptions::new().append(true).open(path)?;
                    file.write_all(&bytes[previous_len..])?;
                    file.sync_data()
                })();
                if appended.is_ok() {
                    return Ok(true);
                }
            }
        }
        write_atomic(path, &bytes)?;
        Ok(true)
    }

    /// Exports the given zero-based pages as a self-contained PDF (including
    /// the ink annotations of those pages, in the given order).
    pub fn export_pages(&mut self, pages: &[usize]) -> Result<Vec<u8>> {
        // Make sure the writer reflects the current ink (always write the
        // annotation document: `extract_pages` reads the annotations from it).
        let strokes = self.ink.strokes();
        self.annotated.write_annotations(strokes)?;
        let images = self.ink.images();
        self.annotated.write_images(images)?;
        self.annotated.extract_pages(pages)
    }

    /// Exports the given zero-based pages as PNG files into `out_dir`
    /// (`<stem>-page<N>.png`, 1-based N) and returns the written paths.
    pub fn export_pages_as_png(
        &self,
        pages: &[usize],
        spec: pdfnotes_core::RenderSpec,
        out_dir: &Path,
    ) -> Result<Vec<PathBuf>> {
        if pages.is_empty() {
            return Err(pdfnotes_core::Error::InvalidSpec(
                "export needs at least one page".to_string(),
            ));
        }
        let count = self.page_count();
        for &page in pages {
            if page >= count {
                return Err(pdfnotes_core::Error::PageOutOfRange {
                    requested: page,
                    count,
                });
            }
        }
        std::fs::create_dir_all(out_dir)?;
        let stem = self
            .path
            .as_ref()
            .and_then(|path| path.file_stem())
            .map_or_else(
                || "document".to_string(),
                |s| s.to_string_lossy().into_owned(),
            );
        let mut written = Vec::with_capacity(pages.len());
        for &page in pages {
            let rendered = self.pdf.render_page(page, spec)?;
            let path = out_dir.join(format!("{stem}-page{}.png", page + 1));
            pdfnotes_preview::png_encode::write_png(&path, &rendered)?;
            written.push(path);
        }
        Ok(written)
    }

    /// Inserts a new page (blank or grid) directly after page `after`
    /// (zero-based) and returns its index.
    ///
    /// The page is added to the PDF, existing ink annotations on later pages
    /// are shifted along, the rasterizer is rebuilt from the updated bytes and
    /// the session is marked dirty (with `now_ms` as the edit time) so the
    /// shell writes the change to disk.
    pub fn insert_page_after(
        &mut self,
        after: usize,
        template: PageTemplate,
        now_ms: u64,
    ) -> Result<usize> {
        let new_index = self.annotated.insert_page_after(after, template)?;
        self.ink.insert_page_at(new_index);
        self.annotated.write_annotations(self.ink.strokes())?;
        self.annotated.write_images(self.ink.images())?;
        let bytes = Arc::new(self.annotated.save()?);
        // Rebuild only the rasterizer (the page tree changed); the annotation
        // writer keeps its internal state without re-parsing the file.
        self.pdf = Arc::new(PdfDocument::open_shared(Arc::clone(&bytes))?);
        self.bytes = bytes;
        self.synced_revision = self.ink.revision();
        self.dirty = true;
        self.last_edit_ms = Some(now_ms);
        Ok(new_index)
    }

    /// Deletes the page at zero-based `page`.
    ///
    /// The page leaves the PDF page tree; the strokes and images of that page
    /// are removed and the ink of the later pages moves down one page. The
    /// rasterizer is rebuilt from the updated bytes and the session is marked
    /// dirty at `now_ms` so the shell writes the change to disk.
    pub fn delete_page(&mut self, page: usize, now_ms: u64) -> Result<()> {
        self.annotated.delete_page(page)?;
        self.ink.delete_page_at(page);
        self.annotated.write_annotations(self.ink.strokes())?;
        self.annotated.write_images(self.ink.images())?;
        let bytes = Arc::new(self.annotated.save_compact()?);
        self.pdf = Arc::new(PdfDocument::open_shared(Arc::clone(&bytes))?);
        self.bytes = bytes;
        self.compact_baseline_len = self.bytes.len();
        self.last_save_incremental = false;
        self.synced_revision = self.ink.revision();
        self.ink
            .set_page(self.ink.page().min(self.page_count().saturating_sub(1)));
        self.dirty = true;
        self.last_edit_ms = Some(now_ms);
        Ok(())
    }

    /// Moves the page at zero-based index `from` to index `to` (the index it
    /// has after the move). The ink of every page follows its page.
    ///
    /// The rasterizer is rebuilt from the updated bytes and the session is
    /// marked dirty at `now_ms` so the shell writes the change to disk.
    pub fn move_page(&mut self, from: usize, to: usize, now_ms: u64) -> Result<()> {
        self.annotated.move_page(from, to)?;
        self.ink.move_page(from, to);
        self.annotated.write_annotations(self.ink.strokes())?;
        self.annotated.write_images(self.ink.images())?;
        // A reorder restructures the page tree: write a compact revision (one
        // clean revision, no stale page-tree node in the `/Prev` chain).
        let bytes = Arc::new(self.annotated.save_compact()?);
        self.pdf = Arc::new(PdfDocument::open_shared(Arc::clone(&bytes))?);
        self.bytes = bytes;
        self.compact_baseline_len = self.bytes.len();
        self.last_save_incremental = false;
        self.synced_revision = self.ink.revision();
        if self.ink.page() == from {
            self.ink.set_page(to);
        } else if self.ink.page() == to {
            self.ink.set_page(from);
        }
        self.dirty = true;
        self.last_edit_ms = Some(now_ms);
        Ok(())
    }

    /// Runs the autosave check for `now_ms` and writes to `path` if due.
    /// Returns `true` when the file was written.
    pub fn autosave_at(&mut self, path: &Path, now_ms: u64) -> Result<bool> {
        if !self.autosave_due(now_ms) {
            return Ok(false);
        }
        self.save_to_file(path)
    }
}

/// Writes `bytes` to `path`: first via a temporary sibling file and a rename
/// (atomic replace, so an interrupted write never truncates the target).
///
/// Some locations — notably macOS TCC-protected folders like `Downloads`,
/// where the open/save dialog granted access to the target file itself but not
/// to the directory — allow writing the target file but reject creating or
/// renaming a sibling temp file (`EPERM`). In that case the bytes are written
/// directly into the existing target file instead.
/// Path of the temporary sibling file used for the atomic replace of `path`.
fn temp_path(path: &Path) -> PathBuf {
    let file_name = path.file_name().map_or_else(
        || "document.pdf".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    path.with_file_name(format!(".{file_name}.pdfnotes-tmp"))
}

/// Removes a leftover temporary file from an interrupted atomic write. Only
/// the dedicated `.<name>.pdfnotes-tmp` sibling is touched.
fn remove_stale_temp(path: &Path) -> std::io::Result<()> {
    let temp = temp_path(path);
    match fs::remove_file(&temp) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Removes a leftover temporary file next to `path` (a `.<name>.pdfnotes-tmp`
/// sibling from an interrupted save). Called when a document is opened so a
/// crashed save does not leave hundreds of megabytes behind.
pub fn clean_up_temp_file(path: &Path) -> std::io::Result<()> {
    remove_stale_temp(path)
}

/// Writes `bytes` to `path` atomically (temp sibling + rename, in-place
/// fallback where a sibling file cannot be created), like the session's own
/// saves. Public so a shell can write saved bytes from a background thread.
pub fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    write_atomic(path, bytes)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = temp_path(path);

    if fs::write(&temp, bytes).is_ok() {
        if fs::rename(&temp, path).is_ok() {
            return Ok(());
        }
        // Rename over the target was rejected: drop the temp file and fall
        // back to overwriting the target in place.
        let _ = fs::remove_file(&temp);
    }
    fs::write(path, bytes)?;
    Ok(())
}
