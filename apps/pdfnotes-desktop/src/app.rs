//! The desktop app: floating toolbar, tab strip, one or two side-by-side
//! document panes, ink tools and input handling.
//!
//! All stateful logic lives in `pdfnotes-viewer` (vertical scrolling through
//! the page stack, zoom, projection, render policy), `pdfnotes-ink` (strokes,
//! tools, smoothing, selection, undo), `pdfnotes-session` (PDF + ink + autosave)
//! and `pdfnotes-pdf` (annotation writer, page insertion, new notebooks). This
//! file only translates egui input into calls on those types and paints the
//! result.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui;
use pdfnotes_core::{PageSize, RenderSpec};
use pdfnotes_ink::{
    ERASER_RADIUS_PT, EraserMode, ImageElement, InkCanvas, InkPoint, Outline, Rgba8, ShapeKind,
    StrokeId, StrokeSize, StrokeStyle, Tool, palettes, stroke_outline,
};
use pdfnotes_render::PageRegion;
use pdfnotes_session::{PageTemplate, Session};
use pdfnotes_viewer::{
    RenderKey, ViewerState, needs_rerender, render_spec_for, render_spec_for_page,
};

use crate::icons::{self, Icon};
use crate::image_decode;
use crate::ink_layer::{InkLayer, dark_ink_color, fit_scale, should_use_vector_ink};
use crate::prefs::{self, DocumentPrefs, ToolbarPosition, WorkspacePrefs};
use crate::theme;
use crate::thumbnails::{self, ThumbnailQueue, ThumbnailWorker};
use crate::worker::{RenderJob, RenderWorker};
use pdfnotes_library::{EntryKind, FolderListing, Recent};

const KEYBOARD_SCROLL_STEP_PX: f32 = 64.0;

/// Distance (page points) of the lasso selection's rotate handle above the
/// top edge of the selection bounds.
const ROTATE_HANDLE_OFFSET_PT: f32 = 26.0;
/// Number of pages a newly created notebook starts with.
const NOTEBOOK_INITIAL_PAGES: usize = 1;

struct PageTexture {
    key: RenderKey,
    texture: egui::TextureHandle,
    /// Rendered for dark mode (inverted page).
    dark: bool,
    /// Theme mode the texture was rendered for (Light/Dark/Offwhite).
    mode: crate::theme::Mode,
}

/// Real pointer pressure for this frame, if the platform reported one (e.g.
/// a stylus/touchscreen `Touch` event with `force`); `None` for mouse/trackpad.
fn pointer_pressure(ctx: &egui::Context) -> Option<f32> {
    ctx.input(|i| {
        let pointer = i
            .pointer
            .interact_pos()
            .or_else(|| i.pointer.latest_pos())?;
        let mut pressure = None;
        for event in &i.events {
            if let egui::Event::Touch {
                phase,
                pos,
                force: Some(force),
                ..
            } = event
                && !matches!(phase, egui::TouchPhase::End | egui::TouchPhase::Cancel)
                && pos.distance(pointer) <= 4.0
            {
                pressure = Some(*force);
            }
        }
        pressure
    })
}

/// Which floating popover (if any) is open below the toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Popover {
    #[default]
    None,
    Settings,
    AddPage,
    NewNotebook,
    Shape,
    Export,
    Color,
}

/// Which list the left sidebar shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SidebarTab {
    /// Thumbnails of the pages of the focused document.
    #[default]
    Pages,
    /// Lightweight file browser: recently opened PDFs and the PDFs of the
    /// current folder (navigate folders, type a path, add a tab).
    Files,
}

/// Output format of the page export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExportFormat {
    Pdf,
    Png,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum DragMode {
    #[default]
    None,
    /// The press started on a page: the active ink tool receives the events.
    Ink,
    /// The press started outside a page: dragging scrolls/pans the view.
    Pan,
    /// The press hit the selection's scale handle: dragging scales the
    /// selection around its centre.
    Scale {
        centre: InkPoint,
        start_distance: f32,
    },
    /// The press hit the selection's rotate handle: dragging turns the
    /// selection around its centre.
    Rotate {
        centre: InkPoint,
        /// Pointer angle around the centre at the press (radians, y down).
        start_angle_to_centre: f32,
    },
}

/// One open document (a tab): the editable session plus its background
/// rasterizer and per-page texture cache.
struct DocumentTab {
    id: u64,
    /// File name shown in the tab strip.
    title: String,
    /// Path the notebook/PDF lives at; autosave writes back to this file.
    path: PathBuf,
    session: Session,
    worker: RenderWorker,
    /// Page rasters per `(pane index, page)`: a split view may show the same
    /// document at two different zooms, so each pane needs its own resolution
    /// (a shared texture would make the two panes fight over the DPI and
    /// flicker).
    textures: HashMap<(usize, usize), PageTexture>,
    /// Render request currently being processed by the worker, per pane.
    pending: [Option<RenderKey>; 2],
    /// Keys whose render failed, per pane; not retried until zoom/page change.
    failed: [Option<RenderKey>; 2],
    /// Ink revision at which the last autosave failed; autosave is not retried
    /// for the same revision (manual save and new edits retry again).
    failed_save_revision: Option<u64>,
    /// Page thumbnail textures (index = page), `None` until rendered; rebuilt
    /// when the page count changes.
    thumbnails: Vec<Option<egui::TextureHandle>>,
    /// Page count the thumbnails were built for.
    thumb_page_count: usize,
    /// Background thumbnail renderer (shares the document's `PdfDocument`).
    thumb_worker: ThumbnailWorker,
    /// Pending thumbnail jobs.
    thumb_queue: ThumbnailQueue,
    /// Pages currently requested from the worker (at most a few at a time).
    thumb_in_flight: usize,
    /// Theme mode the thumbnails were rendered for.
    thumb_theme: crate::theme::Mode,
    /// Crisp viewport tiles per `(pane index, page)` (deep zoom only): the
    /// visible page region rasterized at the full desired resolution.
    tiles: HashMap<(usize, usize), TileTexture>,
    /// In-flight tile render job: `(pane index, key, region)`.
    tile_pending: Option<(usize, RenderKey, PageRegion)>,
    /// Tile job whose render failed; not retried until zoom/scroll changes.
    tile_failed: Option<(RenderKey, PageRegion)>,
}

/// One rendered viewport tile texture (deep zoom).
struct TileTexture {
    key: RenderKey,
    region: PageRegion,
    texture: egui::TextureHandle,
    mode: crate::theme::Mode,
}

impl DocumentTab {
    fn open(id: u64, path: PathBuf, session: Session, ctx: &egui::Context) -> Self {
        let title = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let worker = RenderWorker::spawn(session.pdf_arc(), ctx.clone());
        let thumb_worker = ThumbnailWorker::spawn(session.pdf_arc(), ctx.clone());
        let thumb_page_count = session.page_count();
        Self {
            id,
            title,
            path,
            session,
            worker,
            textures: HashMap::new(),
            pending: [None, None],
            failed: [None, None],
            failed_save_revision: None,
            thumbnails: vec![None; thumb_page_count],
            thumb_page_count,
            thumb_worker,
            thumb_queue: ThumbnailQueue::default(),
            thumb_in_flight: 0,
            thumb_theme: theme::current(ctx),
            tiles: HashMap::new(),
            tile_pending: None,
            tile_failed: None,
        }
    }

    fn page_sizes(&self) -> Vec<PageSize> {
        let pdf = self.session.pdf();
        (0..pdf.page_count())
            .filter_map(|index| pdf.page_size(index).ok())
            .collect()
    }

    /// Drains finished render jobs. Returns `(any_success, first_error)`.
    fn poll_worker(&mut self, ctx: &egui::Context) -> (bool, Option<String>) {
        let mut results = Vec::new();
        while let Some(done) = self.worker.try_recv() {
            results.push(done);
        }
        let mut any_success = false;
        let mut error = None;
        for done in results {
            let mode = theme::current(ctx);
            if let Some(region) = done.job.region {
                // A viewport tile for the pane that requested it.
                let pane = self
                    .tile_pending
                    .filter(|(_, key, pending_region)| {
                        *key == done.job.key && *pending_region == region
                    })
                    .map(|(pane, _, _)| pane);
                self.tile_pending = None;
                match done.result {
                    Ok(page) => {
                        let image = page_color_image(
                            page.width() as usize,
                            page.height() as usize,
                            page.rgba(),
                            mode,
                        );
                        let texture =
                            ctx.load_texture("pdf-tile", image, egui::TextureOptions::LINEAR);
                        if let Some(pane) = pane {
                            self.tiles.insert(
                                (pane, done.job.key.page),
                                TileTexture {
                                    key: done.job.key,
                                    region,
                                    texture,
                                    mode,
                                },
                            );
                        }
                        self.tile_failed = None;
                        any_success = true;
                    }
                    Err(err) => {
                        error = Some(err.to_string());
                        self.tile_failed = Some((done.job.key, region));
                    }
                }
                continue;
            }
            let pane = done.job.pane.min(1);
            self.pending[pane] = None;
            match done.result {
                Ok(page) => {
                    let image = page_color_image(
                        page.width() as usize,
                        page.height() as usize,
                        page.rgba(),
                        mode,
                    );
                    let texture = ctx.load_texture("pdf-page", image, egui::TextureOptions::LINEAR);
                    self.textures.insert(
                        (pane, done.job.key.page),
                        PageTexture {
                            key: done.job.key,
                            texture,
                            dark: mode == theme::Mode::Dark,
                            mode,
                        },
                    );
                    self.failed[pane] = None;
                    any_success = true;
                }
                Err(err) => {
                    error = Some(err.to_string());
                    self.failed[pane] = Some(done.job.key);
                }
            }
        }
        (any_success, error)
    }

    /// Drains finished thumbnail renders and keeps the thumbnail cache in sync
    /// with the page count and theme.
    fn poll_thumbnails(&mut self, ctx: &egui::Context) -> bool {
        let page_count = self.session.page_count();
        let mode = theme::current(ctx);
        let mut any = false;
        if page_count != self.thumb_page_count || mode != self.thumb_theme {
            // Pages were inserted or the theme changed: all thumbnails are stale.
            self.thumbnails = vec![None; page_count];
            self.thumb_page_count = page_count;
            self.thumb_theme = mode;
            self.thumb_queue.clear();
            self.thumb_in_flight = 0;
        }
        while let Some(done) = self.thumb_worker.try_recv() {
            self.thumb_in_flight = self.thumb_in_flight.saturating_sub(1);
            if let Ok(texture) = done.result
                && done.page < self.thumbnails.len()
            {
                self.thumbnails[done.page] = Some(texture);
                any = true;
            }
        }
        // Feed the worker from the queue (bounded parallelism).
        const MAX_IN_FLIGHT: usize = 2;
        while self.thumb_in_flight < MAX_IN_FLIGHT
            && let Some(page) = self.thumb_queue.pop()
        {
            if self.thumb_worker.submit(page) {
                self.thumb_in_flight += 1;
            } else {
                break;
            }
        }
        any
    }

    /// Whether a thumbnail for `page` is already rendered.
    fn has_thumbnail(&self, page: usize) -> bool {
        self.thumbnails.get(page).is_some_and(Option::is_some)
    }
    fn request_renders(
        &mut self,
        pane: usize,
        ctx: &egui::Context,
        zoom: f32,
        current_page: usize,
        visible: &[usize],
        allow_dpi_upgrade: bool,
    ) -> Option<String> {
        // Textures are per (pane, page): a split view may show the same
        // document in both panes at different zooms, and each pane needs its
        // own resolution (sharing one texture made the panes fight over the
        // DPI — the other pane got blurry and flickered).
        if self.pending[pane.min(1)].is_some() {
            return None;
        }
        let ppp = ctx.pixels_per_point();
        let mut candidates = visible.to_vec();
        candidates.sort_by_key(|page| (*page != current_page, page.abs_diff(current_page)));
        let dark = theme::is_dark(ctx);
        let mode = theme::current(ctx);
        for page in candidates {
            // The full-page raster is capped to the pixel budget of the page
            // size; at deep zoom the sharp detail comes from a viewport tile.
            let Some(page_size) = self.session.pdf().page_size(page).ok() else {
                continue;
            };
            let spec = render_spec_for_page(zoom, ppp, page_size);
            let wanted = RenderKey { page, spec };
            let up_to_date = self.textures.get(&(pane, page)).is_some_and(|cached| {
                !needs_rerender(Some(cached.key), wanted)
                    && cached.dark == dark
                    && cached.mode == mode
            });
            if up_to_date || self.failed[pane] == Some(wanted) {
                continue;
            }
            // While a zoom gesture is in progress keep showing the existing
            // texture scaled instead of uploading freshly rasterized pages on
            // every zoom step (pages without any texture are still rendered).
            if !allow_dpi_upgrade && self.textures.contains_key(&(pane, page)) {
                continue;
            }
            let job = RenderJob {
                key: wanted,
                region: None,
                pane,
            };
            if self.worker.submit(job) {
                self.pending[pane.min(1)] = Some(wanted);
            } else {
                return Some("render worker is not running".to_string());
            }
            break;
        }
        None
    }
}

/// One pane of the workspace: a view onto a tab with its own camera
/// (scroll position, zoom, horizontal pan). When the workspace is split, pane
/// 0 is on the left and pane 1 on the right; both can even show the same tab
/// (shared ink, independent scrolling).
struct Pane {
    tab: Option<u64>,
    state: ViewerState,
}

impl Pane {
    fn empty() -> Self {
        Self {
            tab: None,
            state: ViewerState::new(Vec::new()),
        }
    }
}

/// The eframe application.
pub struct PreviewApp {
    tabs: Vec<DocumentTab>,
    next_tab_id: u64,
    panes: [Pane; 2],
    split: bool,
    /// Share of the workspace width given to the left pane while split
    /// (0.15..=0.85, adjusted by dragging the divider).
    split_ratio: f32,
    /// Pane that receives keyboard shortcuts and toolbar actions (0 = left).
    focused_pane: usize,
    drag_mode: DragMode,
    /// Pane in which the current drag gesture started.
    drag_pane: usize,
    last_pointer: Option<egui::Pos2>,
    error: Option<String>,
    /// Short-lived status message (e.g. "Saved") and when it was shown.
    status: Option<(String, f64)>,
    /// Clock of the last frame in seconds (for status message expiry).
    now_secs: f64,
    /// Open popover under the toolbar.
    popover: Popover,
    /// Inline page-jump edit text (open while the page number is being edited).
    page_jump: Option<String>,
    /// Focus the page-jump field on the next frame.
    page_jump_focus: bool,
    /// Whether a close was requested (save before really closing).
    close_requested: bool,
    /// Last title sent to the window manager.
    window_title: String,
    /// Export popover state: page range text ("1-3, 5"), format.
    export_pages_text: String,
    export_format: ExportFormat,
    /// Left page sidebar visible (collapsible). Persisted in the workspace prefs.
    sidebar_open: bool,
    /// Which list the sidebar shows (page thumbnails or the file browser).
    sidebar_tab: SidebarTab,
    /// Recently opened documents, newest first (the file sidebar's top section).
    recent: Recent,
    /// Folder currently listed by the file browser.
    file_folder: PathBuf,
    /// Text of the path field in the file browser (edited, committed with Enter).
    file_path_text: String,
    /// Cached listing of `file_folder` (re-read on navigation).
    file_listing: FolderListing,
    /// Error of the last folder read (shown above the listing).
    file_error: Option<String>,
    /// Focus the file browser's path field on the next frame (Cmd/Ctrl+L).
    file_focus_path: bool,
    /// Files requested for deletion in the previous frame (the page sidebar
    /// shows their rows; the file browser confirms them).
    file_delete_pending: Option<PathBuf>,
    /// Where the floating toolbar is shown (Top/Bottom). Persisted.
    toolbar_position: ToolbarPosition,
    /// Whether the free colour picker button is shown in the toolbar (togglable
    /// in Settings → Toolbar). Persisted in the workspace prefs.
    color_picker: bool,
    /// Whether the page overview overlay (thumbnails grid) is open. Persisted.
    page_overlay: bool,
    /// Whether fit-width uses the per-page zoom (mixed page sizes). Persisted.
    fit_width_per_page: bool,
    /// Per-document drawing settings saved in the workspace prefs, keyed by
    /// the document path; captured on close/exit and applied on open.
    documents: Vec<DocumentPrefs>,
    /// Hex text of the free colour picker popover (kept while it is open).
    color_picker_hex: String,
    /// Scroll the sidebar to the current page on the next frame.
    sidebar_scroll_to_current: bool,
    /// Last observed current page per pane (to detect page changes from
    /// scrolling/shortcuts and scroll the sidebar along).
    last_page: [usize; 2],
    /// Retained rasterized ink layer per `(tab, pane, page)`: committed
    /// strokes are rasterized once and updated incrementally; each frame
    /// draws one quad. Per pane because a split view can show the same page
    /// at two different zooms, and a shared layer would flip its scale.
    ink_layers: HashMap<(u64, usize, usize), InkLayer>,
    /// Cached GPU textures for image elements: `(tab id, image id)` -> (data
    /// pointer-ish signature, texture). Loaded once per image, drawn as a quad.
    image_textures: HashMap<(u64, StrokeId), (u64, egui::TextureHandle)>,
    /// Time (seconds, shell clock) of the last zoom change; page rasters and
    /// ink layer scales are re-rendered once zooming settles.
    zoom_change_at: f64,
    /// Last zoom per pane (to detect zoom changes).
    last_zoom: [f32; 2],
    /// Encoded workspace last written to the preferences file (avoids writing
    /// the file on every frame).
    last_workspace: String,
    /// Encoded recent-documents list last written to `recent.txt`.
    last_recent: String,
    initial_path: Option<PathBuf>,
}

impl PreviewApp {
    /// Creates the app and opens `initial_path`, if given.
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        theme::apply(&cc.egui_ctx);
        let mut app = Self {
            tabs: Vec::new(),
            next_tab_id: 1,
            panes: [Pane::empty(), Pane::empty()],
            split: false,
            split_ratio: 0.5,
            focused_pane: 0,
            drag_mode: DragMode::None,
            drag_pane: 0,
            last_pointer: None,
            error: None,
            status: None,
            now_secs: 0.0,
            popover: Popover::None,
            page_jump: None,
            page_jump_focus: false,
            close_requested: false,
            window_title: String::new(),
            export_pages_text: String::new(),
            export_format: ExportFormat::Pdf,
            sidebar_open: true,
            sidebar_tab: SidebarTab::Pages,
            recent: Recent::default(),
            file_folder: PathBuf::new(),
            file_path_text: String::new(),
            file_listing: FolderListing::default(),
            file_error: None,
            file_focus_path: false,
            file_delete_pending: None,
            toolbar_position: ToolbarPosition::Top,
            color_picker: false,
            page_overlay: false,
            fit_width_per_page: false,
            documents: Vec::new(),
            color_picker_hex: String::new(),
            sidebar_scroll_to_current: false,
            last_page: [usize::MAX; 2],
            ink_layers: HashMap::new(),
            image_textures: HashMap::new(),
            zoom_change_at: 0.0,
            last_zoom: [0.0, 0.0],
            last_workspace: String::new(),
            last_recent: String::new(),
            initial_path,
        };
        if app.initial_path.is_some() {
            app.open_initial(&cc.egui_ctx);
        } else {
            app.restore_workspace(&cc.egui_ctx);
        }
        // The first persist_workspace() must not rewrite the recent list or the
        // workspace: mark what is on disk as already written.
        app.last_recent = app.recent.encode();
        app.last_workspace = prefs::encode(&app.workspace_snapshot());
        app
    }

    /// Reopens the tabs remembered from the last session (missing files are
    /// skipped) and restores the focused tab and the split view.
    fn restore_workspace(&mut self, ctx: &egui::Context) {
        let Some(saved) = prefs::load() else {
            return;
        };
        let mut opened: Vec<u64> = Vec::new();
        for path in &saved.tabs {
            if !path.is_file() {
                continue;
            }
            let before: Vec<u64> = self.tabs.iter().map(|tab| tab.id).collect();
            self.open_path(path.clone(), ctx);
            if let Some(new_id) = self
                .tabs
                .iter()
                .map(|tab| tab.id)
                .find(|id| !before.contains(id))
            {
                opened.push(new_id);
            }
        }
        self.sidebar_open = saved.sidebar_open;
        // The recent list has its own file (recent.txt); fall back to the
        // list embedded in the workspace file of older versions.
        let loaded_recent = prefs::load_recent()
            .or_else(|| Some(Recent::new(saved.recent.clone())))
            .unwrap_or_default();
        self.recent = loaded_recent;
        self.toolbar_position = saved.toolbar_position;
        self.color_picker = saved.color_picker;
        self.page_overlay = saved.page_overlay;
        self.fit_width_per_page = saved.fit_width_per_page;
        for pane in &mut self.panes {
            pane.state.set_fit_width_per_page(self.fit_width_per_page);
        }
        self.documents = saved.documents.clone();
        // The file browser starts in the saved folder (or next to the focused
        // document) and shows the recently opened documents.
        let start = saved
            .folder
            .clone()
            .filter(|folder| folder.is_dir())
            .unwrap_or_else(|| {
                pdfnotes_library::default_folder(self.focused_tab().map(|t| t.path.as_path()))
            });
        self.set_file_folder(start);
        if !self.recent.is_empty() {
            self.recent.prune(|path| path.is_file());
        }
        // Apply the per-document drawing settings to the restored tabs.
        let saved_docs = self.documents.clone();
        for tab in &mut self.tabs {
            let canonical = fs::canonicalize(&tab.path).unwrap_or_else(|_| tab.path.clone());
            if let Some(doc) = saved_docs
                .iter()
                .find(|doc| doc.path == tab.path || doc.path == canonical)
            {
                apply_doc_prefs(doc, tab.session.ink_mut());
            }
        }
        if opened.is_empty() {
            return;
        }
        let focused_id = opened[saved.focused.min(opened.len() - 1)];
        self.set_pane_tab(0, focused_id);
        self.focused_pane = 0;
        if saved.split {
            let secondary = opened[(saved.focused + 1) % opened.len()];
            self.split = true;
            let state = self.viewer_for_tab(Some(secondary));
            self.panes[1].tab = Some(secondary);
            self.panes[1].state = state;
        }
    }

    /// Per-document drawing settings for every open tab (plus any remembered
    /// entries for documents that are not open right now — kept from the
    /// loaded prefs so closing a tab does not lose its settings).
    fn documents_snapshot(&self) -> Vec<DocumentPrefs> {
        let mut documents: Vec<DocumentPrefs> = self.documents.clone();
        for tab in &self.tabs {
            let ink = tab.session.ink();
            let entry = DocumentPrefs {
                path: tab.path.clone(),
                tool: tool_key(ink.tool()).to_string(),
                size: size_key(ink.size()).to_string(),
                pen_color: hex_color(ink.pen_color()),
                highlighter_color: hex_color(ink.highlighter_color()),
                stabilizer: (ink.stabilizer_strength().clamp(0.0, 0.9) * 100.0).round() as u8,
                eraser_mode: match ink.eraser_mode() {
                    EraserMode::Object => "whole",
                    EraserMode::Partial => "split",
                }
                .to_string(),
                shape_kind: shape_key(ink.shape_kind()).to_string(),
            };
            if let Some(existing) = documents.iter_mut().find(|doc| doc.path == tab.path) {
                *existing = entry;
            } else {
                documents.push(entry);
            }
        }
        documents
    }

    /// The stored drawing settings of a document path, if any.
    fn document_prefs(&self, path: &std::path::Path) -> Option<&DocumentPrefs> {
        // Canonical paths differ from what was stored sometimes (symlinks);
        // try the exact path first and fall back to the canonical form.
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        self.documents
            .iter()
            .find(|doc| doc.path == path || doc.path == canonical)
    }

    /// Applies the stored drawing settings of `path` to its ink canvas.
    fn apply_document_prefs(&self, path: &std::path::Path, ink: &mut InkCanvas) {
        if let Some(doc) = self.document_prefs(path) {
            apply_doc_prefs(doc, ink);
        }
    }

    /// The current workspace state (open tabs, focused tab, split flag).
    fn workspace_snapshot(&self) -> WorkspacePrefs {
        let focused_tab = self.panes[self.focused_pane].tab;
        let focused = self
            .tabs
            .iter()
            .position(|tab| Some(tab.id) == focused_tab)
            .unwrap_or(0);
        WorkspacePrefs {
            tabs: self.tabs.iter().map(|tab| tab.path.clone()).collect(),
            focused,
            split: self.split,
            sidebar_open: self.sidebar_open,
            toolbar_position: self.toolbar_position,
            color_picker: self.color_picker,
            page_overlay: self.page_overlay,
            fit_width_per_page: self.fit_width_per_page,
            documents: self.documents_snapshot(),
            // The recent list is persisted separately (recent.txt); the
            // workspace file still round-trips it for compatibility.
            recent: self.recent.entries().to_vec(),
            folder: Some(self.file_folder.clone()),
        }
    }

    /// Writes the workspace preferences if they changed since the last write.
    ///
    /// Called every frame (the snapshot also captures per-document drawing
    /// settings, which change from any input, so there is no cheap event gate);
    /// `encode` keeps it allocation-light and the disk write is skipped while
    /// the text is unchanged.
    fn persist_workspace(&mut self) {
        let snapshot = self.workspace_snapshot();
        let encoded = prefs::encode(&snapshot);
        if encoded != self.last_workspace {
            prefs::save(&snapshot);
            self.last_workspace = encoded;
        }
        let recent = self.recent.encode();
        if recent != self.last_recent {
            prefs::save_recent(&self.recent);
            self.last_recent = recent;
        }
    }

    fn open_initial(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.initial_path.take() {
            self.open_path(path, ctx);
        }
    }

    // --- tab / pane plumbing -------------------------------------------------

    fn tab(&self, id: u64) -> Option<&DocumentTab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    fn tab_mut(&mut self, id: u64) -> Option<&mut DocumentTab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    fn focused_tab(&self) -> Option<&DocumentTab> {
        self.panes[self.focused_pane]
            .tab
            .and_then(|id| self.tab(id))
    }

    /// Read access to the ink canvas of the focused tab.
    fn ink(&self) -> Option<&InkCanvas> {
        self.focused_tab().map(|tab| tab.session.ink())
    }

    /// Mutable access to the ink canvas of the focused tab.
    fn ink_mut(&mut self) -> Option<&mut InkCanvas> {
        let id = self.panes[self.focused_pane].tab?;
        self.tab_mut(id).map(|tab| tab.session.ink_mut())
    }

    fn focused_state(&self) -> &ViewerState {
        &self.panes[self.focused_pane].state
    }

    fn focused_state_mut(&mut self) -> &mut ViewerState {
        &mut self.panes[self.focused_pane].state
    }

    fn viewer_for_tab(&self, tab_id: Option<u64>) -> ViewerState {
        let mut state = match tab_id.and_then(|id| self.tab(id)) {
            Some(tab) => ViewerState::new(tab.page_sizes()),
            None => ViewerState::new(Vec::new()),
        };
        state.set_fit_width_per_page(self.fit_width_per_page);
        state
    }

    /// Shows `tab_id` in `pane`. In split mode the other pane swaps to the
    /// tab that was previously shown here, so both panes keep different tabs
    /// whenever possible.
    fn set_pane_tab(&mut self, pane: usize, tab_id: u64) {
        if self.panes[pane].tab == Some(tab_id) {
            return;
        }
        let new_state = self.viewer_for_tab(Some(tab_id));
        if self.split {
            let other = 1 - pane;
            if self.panes[other].tab == Some(tab_id)
                && let Some(previous) = self.panes[pane].tab
            {
                self.panes[pane].tab = Some(tab_id);
                self.panes[pane].state = new_state;
                self.panes[other].tab = Some(previous);
                self.panes[other].state = self.viewer_for_tab(Some(previous));
                return;
            }
        }
        self.panes[pane].tab = Some(tab_id);
        self.panes[pane].state = new_state;
    }

    fn toggle_split(&mut self) {
        if self.split {
            self.split = false;
            self.focused_pane = 0;
            return;
        }
        if self.tabs.is_empty() {
            return;
        }
        self.split = true;
        if self.panes[0].tab.is_none()
            && let Some(first) = self.tabs.first().map(|tab| tab.id)
        {
            self.panes[0].tab = Some(first);
            self.panes[0].state = self.viewer_for_tab(Some(first));
        }
        let active = self.panes[0].tab;
        if self.panes[1].tab.is_none() || self.panes[1].tab == active {
            // Prefer a second document; with only one tab both panes show it
            // (shared ink, independent scroll/zoom).
            let secondary = self
                .tabs
                .iter()
                .map(|tab| tab.id)
                .find(|id| Some(*id) != active)
                .or(active);
            if let Some(id) = secondary {
                self.panes[1].tab = Some(id);
                self.panes[1].state = self.viewer_for_tab(Some(id));
            }
        }
    }

    // --- opening / creating / closing documents ------------------------------

    /// Opens a PDF from disk as a new tab (or focuses it if already open) and
    /// shows it in the focused pane.
    pub fn open_path(&mut self, path: PathBuf, ctx: &egui::Context) {
        let canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if let Some(existing) = self.tabs.iter().map(|tab| tab.id).find(|id| {
            self.tab(*id).is_some_and(|tab| {
                fs::canonicalize(&tab.path).unwrap_or_else(|_| tab.path.clone()) == canonical
            })
        }) {
            self.set_pane_tab(self.focused_pane, existing);
            return;
        }

        match self.load_session(&path) {
            Ok((session, page_sizes)) => {
                let id = self.next_tab_id;
                self.next_tab_id += 1;
                let mut tab = DocumentTab::open(id, path.clone(), session, ctx);
                self.apply_document_prefs(&path, tab.session.ink_mut());
                self.tabs.push(tab);
                self.panes[self.focused_pane].tab = Some(id);
                let mut state = ViewerState::new(page_sizes);
                state.set_fit_width_per_page(self.fit_width_per_page);
                self.panes[self.focused_pane].state = state;
                self.drag_mode = DragMode::None;
                self.last_pointer = None;
                self.error = None;
                self.popover = Popover::None;
                if let Some(tab) = self.tabs.last() {
                    let canonical =
                        fs::canonicalize(&tab.path).unwrap_or_else(|_| tab.path.clone());
                    self.recent.touch(canonical);
                }
                self.remember_folder_of_opened();
            }
            Err(message) => {
                self.error = Some(message);
            }
        }
    }

    /// Points the file browser at the folder of the document that was just
    /// opened (when it differs from the folder currently shown).
    fn remember_folder_of_opened(&mut self) {
        let Some(path) = self.focused_tab().map(|tab| tab.path.clone()) else {
            return;
        };
        let Some(parent) = path.parent() else {
            return;
        };
        let folder = if parent.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            parent.to_path_buf()
        };
        if self.file_folder != folder {
            self.set_file_folder(folder);
        }
    }

    fn load_session(&self, path: &Path) -> Result<(Session, Vec<PageSize>), String> {
        // Drop a leftover temp file from a save that was interrupted (the
        // app was killed while writing a large PDF): it is never a valid
        // replacement for the target file.
        let _ = pdfnotes_session::clean_up_temp_file(path);
        let bytes = fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
        // One shared copy of the document bytes for the session, the renderer
        // and the annotation writer (large PDFs stay at ~1× their size).
        let session = Session::open_shared(std::sync::Arc::new(bytes))
            .map_err(|err| format!("{}: {err}", path.display()))?;
        let pdf = session.pdf();
        let mut page_sizes = Vec::with_capacity(pdf.page_count());
        for index in 0..pdf.page_count() {
            page_sizes.push(
                pdf.page_size(index)
                    .map_err(|err| format!("{}: {err}", path.display()))?,
            );
        }
        if page_sizes.is_empty() {
            return Err(format!("{}: document has no pages", path.display()));
        }
        Ok((session, page_sizes))
    }

    /// Shows `folder` in the file browser and re-reads its listing.
    fn set_file_folder(&mut self, folder: PathBuf) {
        self.file_folder = folder;
        self.file_path_text = self.file_folder.display().to_string();
        self.reload_file_listing();
    }

    /// Re-reads the listing of `file_folder` (folders and PDFs only).
    fn reload_file_listing(&mut self) {
        match pdfnotes_library::list_pdfs(&self.file_folder) {
            Ok(listing) => {
                self.file_listing = listing;
                self.file_error = None;
            }
            Err(err) => {
                self.file_listing = FolderListing::default();
                self.file_error = Some(format!("{}: {err}", self.file_folder.display()));
            }
        }
    }

    /// The folder above `file_folder`, or `None` at a filesystem root.
    fn parent_folder(&self) -> Option<PathBuf> {
        self.file_folder
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
    }

    /// Opens `path` in a tab and closes the file browser's delete prompt.
    fn open_from_browser(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.file_delete_pending = None;
        self.open_path(path, ctx);
    }

    fn open_dialog(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("PDF", &["pdf"])
            .pick_file()
        {
            self.open_path(path, ctx);
        }
    }

    /// Creates a new notebook PDF (blank or squared) via a save dialog and
    /// opens it in a tab — no existing PDF required.
    fn create_notebook(&mut self, template: PageTemplate, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PDF", &["pdf"])
            .set_file_name("Notebook.pdf")
            .save_file()
        else {
            return;
        };
        let path = if path.is_dir() {
            path.join("Notebook.pdf")
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        {
            path
        } else {
            path.with_extension("pdf")
        };
        match Session::create_notebook_at(&path, NOTEBOOK_INITIAL_PAGES, template) {
            Ok(_) => {
                self.open_path(path, ctx);
                if self.error.is_none() {
                    self.status = Some(("Notebook created".to_string(), self.now_secs));
                }
            }
            Err(err) => self.error = Some(format!("Create notebook failed: {err}")),
        }
    }

    fn close_tab(&mut self, tab_id: u64) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == tab_id) else {
            return;
        };
        if self.tabs[index].session.is_dirty() {
            let path = self.tabs[index].path.clone();
            if let Err(err) = self.tabs[index].session.save_to_file(&path) {
                self.error = Some(format!("Save failed: {err}"));
                return;
            }
        }
        // Remember the document's drawing settings so reopening restores them.
        let closed = self.tabs.remove(index);
        let ink = closed.session.ink();
        let entry = DocumentPrefs {
            path: closed.path.clone(),
            tool: tool_key(ink.tool()).to_string(),
            size: size_key(ink.size()).to_string(),
            pen_color: hex_color(ink.pen_color()),
            highlighter_color: hex_color(ink.highlighter_color()),
            stabilizer: (ink.stabilizer_strength().clamp(0.0, 0.9) * 100.0).round() as u8,
            eraser_mode: match ink.eraser_mode() {
                EraserMode::Object => "whole",
                EraserMode::Partial => "split",
            }
            .to_string(),
            shape_kind: shape_key(ink.shape_kind()).to_string(),
        };
        if let Some(existing) = self.documents.iter_mut().find(|doc| doc.path == entry.path) {
            *existing = entry;
        } else {
            self.documents.push(entry);
        }
        // The per-document settings of closed documents are remembered so they
        // keep their drawing settings when reopened, but the list is bounded:
        // keep the most recent entries (open tabs are re-added by
        // documents_snapshot() and never dropped).
        const MAX_DOCUMENT_PREFS: usize = 64;
        if self.documents.len() > MAX_DOCUMENT_PREFS {
            let live: std::collections::HashSet<PathBuf> = self
                .tabs
                .iter()
                .flat_map(|tab| {
                    let canonical =
                        fs::canonicalize(&tab.path).unwrap_or_else(|_| tab.path.clone());
                    [tab.path.clone(), canonical]
                })
                .collect();
            // Drop the oldest entries for closed documents only.
            let mut drop_budget = self.documents.len() - MAX_DOCUMENT_PREFS;
            self.documents.retain(|doc| {
                if drop_budget > 0 && !live.contains(&doc.path) {
                    drop_budget -= 1;
                    false
                } else {
                    true
                }
            });
        }
        let remaining: Vec<u64> = self.tabs.iter().map(|tab| tab.id).collect();

        if remaining.is_empty() {
            self.panes = [Pane::empty(), Pane::empty()];
            self.split = false;
            self.focused_pane = 0;
            return;
        }
        let fallback = remaining[index.min(remaining.len() - 1)];
        for pane_index in 0..2 {
            if self.panes[pane_index].tab == Some(tab_id) {
                self.panes[pane_index].tab = Some(fallback);
                self.panes[pane_index].state = self.viewer_for_tab(Some(fallback));
            }
        }
        if !self.split {
            self.focused_pane = 0;
        }
    }

    // --- persistence ---------------------------------------------------------

    /// Current time in milliseconds since the first frame (monotonic, shell
    /// clock for the autosave debounce).
    fn now_ms(&self, ctx: &egui::Context) -> u64 {
        ctx.input(|i| i.time.max(0.0) as u64).saturating_mul(1_000)
    }

    /// Saves every dirty tab into its own PDF file (incremental update).
    fn save_all(&mut self, label: &str) {
        let mut saved_any = false;
        let mut error = None;
        for tab in &mut self.tabs {
            if !tab.session.is_dirty() {
                continue;
            }
            match tab.session.save_to_file(&tab.path) {
                Ok(true) => {
                    saved_any = true;
                    tab.failed_save_revision = None;
                }
                Ok(false) => {}
                Err(err) => {
                    error = Some(format!("Save failed: {err}"));
                    tab.failed_save_revision = Some(tab.session.ink().revision());
                    break;
                }
            }
        }
        if let Some(err) = error {
            self.error = Some(err);
        } else if saved_any {
            self.error = None;
            self.status = Some((label.to_string(), self.now_secs));
        }
    }

    /// Saves all dirty tabs before closing the app.
    fn save_on_exit(&mut self) {
        let mut error = None;
        for tab in &mut self.tabs {
            if !tab.session.is_dirty() {
                continue;
            }
            if let Err(err) = tab.session.save_to_file(&tab.path) {
                error = Some(format!("Save failed: {err}"));
                eprintln!("pdfnotes: save on exit failed for {}: {err}", tab.title);
            }
        }
        if let Some(err) = error {
            self.error = Some(err);
        }
    }

    fn autosave(&mut self, ctx: &egui::Context) {
        // Never block the UI with disk I/O in the middle of a gesture (drawing,
        // erasing, panning, scaling): autosave resumes after the release.
        if self.drag_mode != DragMode::None {
            return;
        }
        let now = self.now_ms(ctx);
        let mut autosaved = false;
        let mut error = None;
        for tab in &mut self.tabs {
            tab.session.sync(now);
            let revision = tab.session.ink().revision();
            if tab.session.autosave_due(now) && tab.failed_save_revision != Some(revision) {
                match tab.session.save_to_file(&tab.path) {
                    Ok(true) => {
                        autosaved = true;
                        tab.failed_save_revision = None;
                    }
                    Ok(false) => {}
                    Err(err) => {
                        error = Some(format!("Autosave failed: {err}"));
                        tab.failed_save_revision = Some(revision);
                    }
                }
            }
        }
        if let Some(err) = error {
            self.error = Some(err);
        } else if autosaved {
            self.error = None;
            self.status = Some(("Autosaved".to_string(), self.now_secs));
        }
    }

    // --- keyboard ------------------------------------------------------------

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }

        let (command, shift) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift));
        // The file browser's path field focuses on Cmd/Ctrl+L (browser
        // convention); with no document open the sidebar toggles anyway.
        if command && ctx.input(|i| i.key_pressed(egui::Key::L)) {
            if !self.sidebar_open || self.sidebar_tab != SidebarTab::Files {
                self.sidebar_open = true;
                self.sidebar_tab = SidebarTab::Files;
                if self.file_folder.as_os_str().is_empty() {
                    let start = pdfnotes_library::default_folder(
                        self.focused_tab().map(|tab| tab.path.as_path()),
                    );
                    self.set_file_folder(start);
                }
            }
            self.file_focus_path = true;
            return;
        }
        if command && shift && ctx.input(|i| i.key_pressed(egui::Key::O)) {
            if self.sidebar_open && self.sidebar_tab == SidebarTab::Files {
                self.sidebar_tab = SidebarTab::Pages;
            } else {
                self.sidebar_open = true;
                self.sidebar_tab = SidebarTab::Files;
            }
            return;
        }
        if command && ctx.input(|i| i.key_pressed(egui::Key::O)) {
            self.open_dialog(ctx);
            return;
        }
        if command && ctx.input(|i| i.key_pressed(egui::Key::Q)) {
            self.save_on_exit();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if command && ctx.input(|i| i.key_pressed(egui::Key::S)) {
            self.save_all("Saved");
            return;
        }
        if command && ctx.input(|i| i.key_pressed(egui::Key::I)) {
            self.insert_image_dialog(ctx);
            return;
        }
        if command && ctx.input(|i| i.key_pressed(egui::Key::W)) {
            if let Some(id) = self.panes[self.focused_pane].tab {
                self.close_tab(id);
            }
            return;
        }
        if command && shift && ctx.input(|i| i.key_pressed(egui::Key::D)) {
            theme::toggle(ctx);
            return;
        }
        if command
            && ctx.input(|i| i.key_pressed(egui::Key::Z))
            && let Some(ink) = self.ink_mut()
        {
            if shift {
                ink.redo();
            } else {
                ink.undo();
            }
        }

        if !command {
            if ctx.input(|i| i.key_pressed(egui::Key::P)) {
                if let Some(ink) = self.ink_mut() {
                    ink.set_tool(Tool::Pen);
                }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::H)) {
                if let Some(ink) = self.ink_mut() {
                    ink.set_tool(Tool::Highlighter);
                }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::E)) {
                if let Some(ink) = self.ink_mut() {
                    ink.set_tool(Tool::Eraser);
                }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::L)) {
                if let Some(ink) = self.ink_mut() {
                    ink.set_tool(Tool::Lasso);
                }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::S)) {
                if let Some(ink) = self.ink_mut() {
                    ink.set_tool(Tool::Shape);
                }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::F)) {
                if let Some(ink) = self.ink_mut() {
                    ink.set_tool(Tool::FixedPen);
                }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::G)) && self.focused_tab().is_some() {
                self.page_jump = Some((self.focused_state().current_page() + 1).to_string());
                self.page_jump_focus = true;
            }
        }

        if ctx.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)) {
            if let Some(ink) = self.ink_mut() {
                ink.delete_selection();
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if let Some(ink) = self.ink_mut() {
                ink.cancel();
                ink.clear_selection();
            }
            self.drag_mode = DragMode::None;
            self.popover = Popover::None;
            self.file_delete_pending = None;
        }

        let state = self.focused_state_mut();
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::PageDown))
        {
            state.next_page();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::PageUp)) {
            state.prev_page();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Home)) {
            state.goto_page(0);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::End)) {
            let last = state.page_count() - 1;
            state.goto_page(last);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
            state.scroll_by_px(-KEYBOARD_SCROLL_STEP_PX);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            state.scroll_by_px(KEYBOARD_SCROLL_STEP_PX);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals)) {
            state.zoom_in();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Minus)) {
            state.zoom_out();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Num0)) {
            state.fit_width();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Num1)) {
            state.set_zoom(1.0);
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|file| file.path.clone())
                .collect()
        });
        for path in dropped.into_iter().filter(|path| is_pdf(path)) {
            self.open_path(path, ctx);
        }
    }

    // --- overlay UI ----------------------------------------------------------

    /// Floating UI layered over the canvas: toolbar, popovers, status and
    /// error pills. `canvas_top` is the top edge of the canvas area (below the
    /// docked tab bar, or 0 when no document is open).
    fn overlay(&mut self, ctx: &egui::Context, canvas_top: f32) {
        let p = theme::c(ctx);
        // With no document open, show a small start screen over the empty
        // canvas (open a PDF, create a notebook, or pick from the file
        // sidebar on the left if it is open).
        if self.tabs.is_empty() && self.sidebar_tab != SidebarTab::Files {
            self.empty_state_ui(ctx);
        }
        // The page overview (thumbnails grid) covers the canvas when open.
        if self.page_overlay && self.focused_tab().is_some() {
            self.page_overlay_ui(ctx, canvas_top);
        }
        const STATUS_TTL_SECS: f64 = 1.5;
        if let Some((message, shown_at)) = self.status.clone() {
            if self.now_secs - shown_at < STATUS_TTL_SECS {
                egui::Area::new(egui::Id::new("status"))
                    .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -18.0))
                    .interactable(false)
                    .show(ctx, |ui| {
                        egui::Frame::NONE
                            .fill(p.toolbar_fill)
                            .stroke(egui::Stroke::new(1.0_f32, p.toolbar_border))
                            .corner_radius(egui::CornerRadius::same(10))
                            .inner_margin(egui::Margin::symmetric(12, 6))
                            .show(ui, |ui| {
                                ui.colored_label(p.text_weak, message);
                            });
                    });
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(0.25));
            } else {
                self.status = None;
            }
        }

        let below_top = canvas_top + 76.0;
        let toolbar_bottom = self.toolbar_position == ToolbarPosition::Bottom;

        if let Some(error) = self.error.clone() {
            egui::Area::new(egui::Id::new("error"))
                .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, below_top))
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::NONE
                        .fill(p.error_fill)
                        .corner_radius(egui::CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.colored_label(p.error_text, error);
                        });
                });
        }

        let (toolbar_align, toolbar_offset) = if toolbar_bottom {
            (egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -14.0))
        } else {
            (egui::Align2::CENTER_TOP, egui::vec2(0.0, canvas_top + 14.0))
        };
        egui::Area::new(egui::Id::new("toolbar"))
            .anchor(toolbar_align, toolbar_offset)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                theme::toolbar_frame(ctx).show(ui, |ui| {
                    self.floating_toolbar(ctx, ui);
                });
            });

        if self.popover != Popover::None {
            let (popover_align, popover_offset) = if toolbar_bottom {
                (egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -74.0))
            } else {
                (egui::Align2::CENTER_TOP, egui::vec2(0.0, below_top))
            };
            egui::Area::new(egui::Id::new("popover"))
                .anchor(popover_align, popover_offset)
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    theme::popup_frame(ctx).show(ui, |ui| match self.popover {
                        Popover::None => {}
                        Popover::Settings => self.settings_popover(ctx, ui),
                        Popover::AddPage => self.add_page_popover(ctx, ui),
                        Popover::NewNotebook => self.new_notebook_popover(ctx, ui),
                        Popover::Shape => self.shape_popover(ui),
                        Popover::Export => self.export_popover(ctx, ui),
                        Popover::Color => self.color_popover(ctx, ui),
                    });
                });
        }
    }

    /// Start screen shown when no document is open: open a PDF, create a
    /// notebook, or open the file sidebar (recent + folder list). Clicking one
    /// of the last opened documents reopens it directly without a file dialog.
    fn empty_state_ui(&mut self, ctx: &egui::Context) {
        let p = theme::c(ctx);
        let mut open: Option<PathBuf> = None;
        let mut open_dialog = false;
        let mut new_notebook = false;
        let mut show_files = false;
        egui::Area::new(egui::Id::new("empty-state"))
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(p.toolbar_fill)
                    .stroke(egui::Stroke::new(1.0_f32, p.toolbar_border))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(20, 16))
                    .show(ui, |ui| {
                        ui.set_min_width(300.0);
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                        ui.label(
                            egui::RichText::new("pdfnotes")
                                .size(17.0)
                                .strong()
                                .color(p.text),
                        );
                        ui.label(
                            egui::RichText::new(
                                "Open a PDF, create a notebook, or pick a recent file.",
                            )
                            .size(12.0)
                            .color(p.text_weak),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.button("Open PDF…").clicked() {
                                open_dialog = true;
                            }
                            if ui.button("New notebook").clicked() {
                                new_notebook = true;
                            }
                            if ui.button("File sidebar").clicked() {
                                show_files = true;
                            }
                        });
                        let recent: Vec<PathBuf> = self
                            .recent
                            .entries()
                            .iter()
                            .filter(|path| path.is_file())
                            .take(5)
                            .cloned()
                            .collect();
                        if !recent.is_empty() {
                            ui.add_space(4.0);
                            ui.separator();
                            ui.label(egui::RichText::new("RECENT").size(10.0).color(p.text_weak));
                            for path in recent {
                                let label = path.file_name().map_or_else(
                                    || path.display().to_string(),
                                    |name| name.to_string_lossy().into_owned(),
                                );
                                let response = ui
                                    .add(
                                        egui::Label::new(
                                            egui::RichText::new(&label).size(12.5).color(p.text),
                                        )
                                        .truncate()
                                        .sense(egui::Sense::click()),
                                    )
                                    .on_hover_text(path.display().to_string());
                                if response.clicked() {
                                    open = Some(path.clone());
                                }
                            }
                        }
                    });
            });
        if open_dialog {
            self.open_dialog(ctx);
        }
        if new_notebook {
            self.popover = Popover::NewNotebook;
        }
        if show_files {
            if self.file_folder.as_os_str().is_empty() {
                self.set_file_folder(pdfnotes_library::default_folder(None));
            }
            self.sidebar_open = true;
            self.sidebar_tab = SidebarTab::Files;
        }
        if let Some(path) = open {
            self.open_from_browser(path, ctx);
        }
    }

    /// The page overview overlay: a scrollable grid of page thumbnails over
    /// the whole canvas (`self.page_overlay`). Clicking a page jumps to it and
    /// closes the overlay; a click on the dark backdrop does too.
    fn page_overlay_ui(&mut self, ctx: &egui::Context, canvas_top: f32) {
        let p = theme::c(ctx);
        let Some(tab_id) = self.panes[self.focused_pane].tab else {
            return;
        };
        let current = self.focused_state().current_page();
        let page_count = self.focused_state().page_count();
        let screen = ctx.content_rect();
        let area_rect = egui::Rect::from_min_max(egui::pos2(screen.min.x, canvas_top), screen.max);
        egui::Area::new(egui::Id::new("page-overlay"))
            .order(egui::Order::Middle)
            .fixed_pos(area_rect.min)
            .show(ctx, |ui| {
                // Dark backdrop; a click (not on a cell) closes the overlay.
                let (backdrop, response) =
                    ui.allocate_exact_size(area_rect.size(), egui::Sense::click());
                ui.painter()
                    .rect_filled(backdrop, egui::CornerRadius::ZERO, p.canvas_background);
                let mut jump_to: Option<usize> = None;
                let mut visible: Vec<usize> = Vec::new();
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(backdrop.shrink2(egui::vec2(16.0, 12.0))),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let columns =
                                    ((ui.available_width() / 150.0).floor() as usize).max(2);
                                let cell_w = 128.0_f32;
                                let gap = 14.0_f32;
                                for row_start in (0..page_count).step_by(columns) {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
                                        for page in row_start..(row_start + columns).min(page_count)
                                        {
                                            let page_size =
                                                self.panes[self.focused_pane].state.page_size(page);
                                            let aspect = page_size.map_or(1.414, |size| {
                                                size.height_pt() / size.width_pt().max(1.0)
                                            });
                                            let cell =
                                                egui::vec2(cell_w, (cell_w * aspect).min(180.0));
                                            let (thumb_rect, response) =
                                                ui.allocate_exact_size(cell, egui::Sense::click());
                                            let texture = self
                                                .tab(tab_id)
                                                .and_then(|tab| tab.thumbnails.get(page))
                                                .and_then(|thumb| thumb.clone());
                                            match texture {
                                                Some(texture) => {
                                                    ui.painter().image(
                                                        texture.id(),
                                                        thumb_rect,
                                                        egui::Rect::from_min_max(
                                                            egui::pos2(0.0, 0.0),
                                                            egui::pos2(1.0, 1.0),
                                                        ),
                                                        egui::Color32::WHITE,
                                                    );
                                                }
                                                None => {
                                                    ui.painter().rect_filled(
                                                        thumb_rect,
                                                        egui::CornerRadius::same(2),
                                                        p.toolbar_border,
                                                    );
                                                }
                                            }
                                            let stroke = if page == current {
                                                egui::Stroke::new(2.0_f32, p.accent)
                                            } else if response.hovered() {
                                                egui::Stroke::new(1.5_f32, p.accent_soft)
                                            } else {
                                                egui::Stroke::new(1.0_f32, p.toolbar_border)
                                            };
                                            ui.painter().rect_stroke(
                                                thumb_rect,
                                                egui::CornerRadius::same(2),
                                                stroke,
                                                egui::StrokeKind::Inside,
                                            );
                                            ui.painter().text(
                                                egui::pos2(
                                                    thumb_rect.center().x,
                                                    thumb_rect.max.y + 2.0,
                                                ),
                                                egui::Align2::CENTER_TOP,
                                                format!("{}", page + 1),
                                                egui::FontId::proportional(11.0),
                                                if page == current {
                                                    p.accent
                                                } else {
                                                    p.text_weak
                                                },
                                            );
                                            if response.clicked() {
                                                jump_to = Some(page);
                                            }
                                            if thumb_rect.intersects(ui.clip_rect()) {
                                                visible.push(page);
                                            }
                                        }
                                    });
                                    ui.add_space(12.0);
                                }
                                // Request missing thumbnails of the visible cells.
                                if let Some(tab) = self.tab_mut(tab_id) {
                                    let mut order = thumbnails::thumbnail_request_order(
                                        page_count, current, &visible,
                                    );
                                    let rendered: Vec<bool> =
                                        (0..page_count).map(|p| tab.has_thumbnail(p)).collect();
                                    order.retain(|page| {
                                        !rendered.get(*page).copied().unwrap_or(true)
                                    });
                                    order.truncate(48);
                                    for page in order {
                                        let ready = rendered.get(page).copied().unwrap_or(false);
                                        tab.thumb_queue.push(page, |_| ready);
                                    }
                                }
                            });
                    },
                );
                if let Some(page) = jump_to {
                    self.focused_state_mut().goto_page(page);
                    self.page_overlay = false;
                } else if response.clicked() {
                    self.page_overlay = false;
                }
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.page_overlay = false;
                }
            });
    }

    fn floating_toolbar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
        ui.horizontal(|ui| {
            let has_document = self.focused_tab().is_some();
            let tool = self.ink().map_or(Tool::Pen, InkCanvas::tool);
            let size = self.ink().map_or(StrokeSize::Medium, InkCanvas::size);
            let shape_kind = self
                .ink()
                .map_or(ShapeKind::Rectangle, InkCanvas::shape_kind);
            let can_undo = self.ink().is_some_and(InkCanvas::can_undo);
            let can_redo = self.ink().is_some_and(InkCanvas::can_redo);
            let has_selection = self.ink().is_some_and(|ink| !ink.selection().is_empty());

            for (icon, candidate, hint) in [
                (Icon::Pen, Tool::Pen, "Pen (P)"),
                (
                    Icon::FocusedPen,
                    Tool::FixedPen,
                    "Fineliner — constant width (F)",
                ),
                (Icon::Marker, Tool::Highlighter, "Marker (H)"),
                (Icon::Eraser, Tool::Eraser, "Eraser (E)"),
                (Icon::Lasso, Tool::Lasso, "Lasso (L)"),
            ] {
                if icons::icon_button(ui, icon, tool == candidate, has_document, hint)
                    && let Some(ink) = self.ink_mut()
                {
                    ink.set_tool(candidate);
                }
            }
            // Shape tool: the button shows the current shape. Activating it
            // selects the shape tool; clicking again (while active) opens the
            // picker.
            if icons::icon_button(
                ui,
                Icon::Shape(shape_kind),
                tool == Tool::Shape,
                has_document,
                "Shapes: rectangle, ellipse, line, arrow (S)",
            ) {
                if tool == Tool::Shape {
                    self.popover = toggle_popover(self.popover, Popover::Shape);
                } else {
                    if let Some(ink) = self.ink_mut() {
                        ink.set_tool(Tool::Shape);
                    }
                    self.popover = Popover::Shape;
                }
            }
            toolbar_separator(ui);

            // Size presets only matter for the drawing tools (pen/highlighter).
            let size_relevant = matches!(tool, Tool::Pen | Tool::Highlighter | Tool::FixedPen);
            ui.add_enabled_ui(size_relevant && has_document, |ui| {
                for (candidate, hint) in [
                    (StrokeSize::Small, "Small stroke"),
                    (StrokeSize::Medium, "Medium stroke"),
                    (StrokeSize::Large, "Large stroke"),
                ] {
                    if icons::icon_button(
                        ui,
                        Icon::SizeDot(candidate),
                        size == candidate,
                        true,
                        hint,
                    ) && let Some(ink) = self.ink_mut()
                    {
                        ink.set_size(candidate);
                    }
                }
            });
            // Separator between the stroke-size presets and the colour
            // swatches (they are different groups of controls).
            toolbar_separator(ui);

            let palette = palettes::for_tool(tool);
            let current_color = self.ink().map(InkCanvas::color);
            for (index, swatch) in palette.iter().enumerate() {
                let selected = current_color == Some(*swatch);
                let hint = format!("Colour {}", index + 1);
                let clicked =
                    icons::color_swatch_button(ui, *swatch, selected, has_document, &hint);
                if clicked && let Some(ink) = self.ink_mut() {
                    ink.set_color(*swatch);
                }
            }
            // Free colour picker: only shown when enabled in Settings →
            // Toolbar (off by default).
            if self.color_picker
                && icons::icon_button(
                    ui,
                    Icon::ColorPicker,
                    self.popover == Popover::Color,
                    has_document,
                    "Custom colour…",
                )
            {
                self.popover = toggle_popover(self.popover, Popover::Color);
            }
            toolbar_separator(ui);

            if icons::icon_button(ui, Icon::Undo, false, can_undo, "Undo (Cmd/Ctrl+Z)")
                && let Some(ink) = self.ink_mut()
            {
                ink.undo();
            }
            if icons::icon_button(ui, Icon::Redo, false, can_redo, "Redo (Shift+Cmd/Ctrl+Z)")
                && let Some(ink) = self.ink_mut()
            {
                ink.redo();
            }
            if icons::icon_button(
                ui,
                Icon::Trash,
                false,
                has_selection,
                "Delete selection (Del)",
            ) && let Some(ink) = self.ink_mut()
            {
                ink.delete_selection();
            }
            toolbar_separator(ui);

            if icons::icon_button(
                ui,
                Icon::AddPage,
                self.popover == Popover::AddPage,
                has_document,
                "Insert a blank or grid page after this one",
            ) {
                self.popover = toggle_popover(self.popover, Popover::AddPage);
            }
            let page_count = self.focused_state().page_count();
            if let Some(input) = self.page_jump.as_mut() {
                let field = ui.add(
                    egui::TextEdit::singleline(input)
                        .desired_width(52.0)
                        .font(egui::FontId::proportional(13.0)),
                );
                if self.page_jump_focus {
                    field.request_focus();
                    self.page_jump_focus = false;
                }
                let enter = field.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter));
                let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                let mut jump_to: Option<usize> = None;
                if enter {
                    if let Ok(number) = input.trim().parse::<usize>()
                        && number >= 1
                        && number <= page_count
                    {
                        jump_to = Some(number - 1);
                    }
                    self.page_jump = None;
                } else if escape || (field.lost_focus() && ctx.input(|i| i.pointer.any_click())) {
                    self.page_jump = None;
                }
                if let Some(page) = jump_to {
                    self.focused_state_mut().goto_page(page);
                }
            } else {
                let jump = ui
                    .add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "{} / {}",
                                self.focused_state().current_page() + 1,
                                page_count
                            ))
                            .size(13.0)
                            .color(theme::c(ctx).text_weak),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_text("Click to jump to a page");
                if jump.clicked() && has_document {
                    self.page_jump = Some((self.focused_state().current_page() + 1).to_string());
                    self.page_jump_focus = true;
                }
            }
            ui.add_space(6.0);

            if icons::icon_button(
                ui,
                Icon::Settings,
                self.popover == Popover::Settings,
                true,
                "Settings: theme, export, new notebook, stabiliser, eraser",
            ) {
                self.popover = toggle_popover(self.popover, Popover::Settings);
            }
        });
    }

    /// Content of the shape picker popover: rectangle, ellipse, line, arrow.
    /// Free colour picker popover (toolbar, enabled in Settings → Toolbar):
    /// RGB sliders, an alpha slider for the highlighter, and a hex field.
    /// Writes the chosen colour to the active tool's colour of the focused
    /// document.
    fn color_popover(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let p = theme::c(ctx);
        let has_document = self.focused_tab().is_some();
        ui.set_min_width(240.0);
        ui.label(
            egui::RichText::new("Custom colour")
                .size(12.5)
                .color(p.text_weak),
        );
        ui.add_space(2.0);
        let current = self.ink().map_or(StrokeStyle::PEN.color, InkCanvas::color);
        let mut rgb = [current.r, current.g, current.b];
        let mut alpha = current.a;
        if self.color_picker_hex.is_empty() {
            self.color_picker_hex = hex_color(current);
        }
        ui.add_enabled_ui(has_document, |ui| {
            for (label, channel) in ["R", "G", "B"].iter().zip(rgb.iter_mut()) {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(*label).color(p.text));
                    ui.add(egui::Slider::new(channel, 0..=255).show_value(true));
                });
            }
            let highlighter = self
                .ink()
                .is_some_and(|ink| ink.tool() == Tool::Highlighter);
            if highlighter {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("A").color(p.text));
                    ui.add(egui::Slider::new(&mut alpha, 16..=200).show_value(true));
                });
            }
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Hex").color(p.text));
                let mut hex = self.color_picker_hex.clone();
                let edit = ui.add(egui::TextEdit::singleline(&mut hex).desired_width(80.0));
                if edit.changed() {
                    self.color_picker_hex = hex.trim().to_string();
                }
            });
        });
        // Preview swatch.
        let preview = egui::Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], alpha);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(6), preview);
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::same(6),
            egui::Stroke::new(1.0_f32, p.toolbar_border),
            egui::StrokeKind::Inside,
        );
        ui.add_space(2.0);
        let changed = self.ink().map_or(current, InkCanvas::color)
            != Rgba8::new(rgb[0], rgb[1], rgb[2], alpha);
        // The hex field entry overrides the sliders.
        let parsed = parse_hex_color(&self.color_picker_hex);
        let from_hex = parsed.is_some() && parsed != Some(current);
        if let Some(parsed_color) = parsed
            && (changed || from_hex)
        {
            let color = if from_hex {
                parsed_color
            } else {
                Rgba8::new(rgb[0], rgb[1], rgb[2], alpha)
            };
            if let Some(ink) = self.ink_mut() {
                ink.set_color(color);
            }
            self.color_picker_hex = hex_color(color);
        }
        ui.horizontal(|ui| {
            if ui.button("Apply").clicked()
                && let Some(color) = parsed
                && let Some(ink) = self.ink_mut()
            {
                ink.set_color(color);
                self.color_picker_hex = hex_color(color);
            }
            if ui.button("Close").clicked() {
                self.popover = Popover::None;
            }
        });
    }

    /// The lightweight file browser in the left sidebar: a header with the
    /// current folder (parent button, editable path), the recently opened PDFs
    /// and the PDFs and subfolders of the folder. Clicking a PDF opens or
    /// focuses it in a tab, clicking a folder navigates into it; Enter in the
    /// path field jumps to a typed folder or PDF path.
    fn files_sidebar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let p = theme::c(ctx);
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 3.0);
        let mut open: Option<PathBuf> = None;
        let mut navigate: Option<PathBuf> = None;
        let mut remove_recent: Option<PathBuf> = None;
        let mut toggle_delete: Option<PathBuf> = None;
        let mut confirm_delete = false;
        let mut cancel_delete = false;
        let mut pick_folder = false;
        let mut commit_path = false;

        // --- Header ----------------------------------------------------------
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
            if icons::icon_button_small(
                ui,
                Icon::Up,
                self.parent_folder().is_some(),
                "Parent folder",
            ) && let Some(parent) = self.parent_folder()
            {
                navigate = Some(parent);
            }
            let title = self.file_folder.file_name().map_or_else(
                || self.file_folder.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            ui.add(
                egui::Label::new(egui::RichText::new(title).size(12.5).strong().color(p.text))
                    .truncate(),
            )
            .on_hover_text(self.file_folder.display().to_string());
            ui.take_available_space();
            if icons::icon_button_small(ui, Icon::Open, true, "Pick a folder…") {
                pick_folder = true;
            }
        });
        if pick_folder
            && let Some(folder) = rfd::FileDialog::new()
                .set_directory(&self.file_folder)
                .pick_folder()
        {
            navigate = Some(folder);
        }

        // Editable path field: Enter jumps to the typed folder or PDF.
        let path_response = ui.add(
            egui::TextEdit::singleline(&mut self.file_path_text)
                .hint_text("Path to folder or PDF…")
                .desired_width(f32::INFINITY)
                .font(egui::FontId::proportional(11.5)),
        );
        if self.file_focus_path {
            self.file_focus_path = false;
            path_response.request_focus();
        }
        if path_response.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            commit_path = true;
        }
        ui.add_space(2.0);

        if let Some(error) = self.file_error.clone() {
            ui.add(
                egui::Label::new(egui::RichText::new(error).size(11.0).color(p.error_text)).wrap(),
            );
            ui.add_space(2.0);
        }

        // --- Scrollable lists --------------------------------------------------
        // Canonical paths once per frame: rows below compare against them
        // (no filesystem calls inside the list loop).
        let open_canonical: std::collections::HashSet<PathBuf> = self
            .tabs
            .iter()
            .map(|tab| fs::canonicalize(&tab.path).unwrap_or_else(|_| tab.path.clone()))
            .collect();
        let recent_canonical: Vec<PathBuf> = self
            .recent
            .entries()
            .iter()
            .map(|path| fs::canonicalize(path).unwrap_or_else(|_| path.clone()))
            .collect();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !self.recent.is_empty() {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
                        ui.label(egui::RichText::new("RECENT").size(10.0).color(p.text_weak));
                        ui.take_available_space();
                        if icons::icon_button_small(ui, Icon::Trash, true, "Clear recent files") {
                            self.recent = Recent::default();
                        }
                    });
                    let recent = self.recent.entries().to_vec();
                    for (index, path) in recent.into_iter().enumerate() {
                        let name = path.file_name().map_or_else(
                            || path.display().to_string(),
                            |name| name.to_string_lossy().into_owned(),
                        );
                        // The recent list is deduplicated, so its canonical
                        // paths line up with the entries by index.
                        let is_open = recent_canonical
                            .get(index)
                            .is_some_and(|canonical| open_canonical.contains(canonical));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
                            let color = if is_open { p.accent } else { p.text };
                            icons::draw_icon(
                                ui.painter(),
                                egui::Rect::from_min_size(
                                    ui.cursor().min + egui::vec2(1.0, 3.0),
                                    egui::vec2(14.0, 14.0),
                                ),
                                Icon::File,
                                color,
                            );
                            ui.add_space(18.0);
                            let response = ui
                                .add(
                                    egui::Label::new(
                                        egui::RichText::new(&name).size(12.0).color(color),
                                    )
                                    .truncate()
                                    .sense(egui::Sense::click()),
                                )
                                .on_hover_text(path.display().to_string());
                            if response.clicked() {
                                open = Some(path.clone());
                            }
                            let hovered = response.hovered();
                            if hovered
                                && icons::icon_button_small(
                                    ui,
                                    Icon::Trash,
                                    true,
                                    "Remove from recent",
                                )
                            {
                                remove_recent = Some(path.clone());
                            }
                        });
                    }
                    ui.add_space(4.0);
                    ui.separator();
                }

                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(format!(
                        "THIS FOLDER — {} PDF{}",
                        self.file_listing.pdf_count,
                        if self.file_listing.pdf_count == 1 {
                            ""
                        } else {
                            "s"
                        }
                    ))
                    .size(10.0)
                    .color(p.text_weak),
                );
                if self.file_listing.entries.is_empty() && self.file_error.is_none() {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("No PDFs or subfolders here.")
                            .size(11.5)
                            .color(p.text_weak),
                    );
                }
                for (name, kind) in &self.file_listing.entries {
                    let child = self.file_folder.join(name);
                    match kind {
                        EntryKind::Folder => {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
                                let rect = egui::Rect::from_min_size(
                                    ui.cursor().min + egui::vec2(1.0, 2.0),
                                    egui::vec2(14.0, 14.0),
                                );
                                icons::draw_icon(ui.painter(), rect, Icon::Open, p.text_weak);
                                ui.add_space(18.0);
                                let response = ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(name).size(12.0).color(p.text),
                                    )
                                    .truncate()
                                    .sense(egui::Sense::click()),
                                );
                                if response.clicked() {
                                    navigate = Some(child.clone());
                                }
                            });
                        }
                        EntryKind::Pdf => {
                            let child_canonical =
                                fs::canonicalize(&child).unwrap_or_else(|_| child.clone());
                            let is_open = open_canonical.contains(&child_canonical);
                            let confirming = self
                                .file_delete_pending
                                .as_deref()
                                .is_some_and(|pending| pending == child.as_path());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
                                let color = if is_open { p.accent } else { p.text };
                                let rect = egui::Rect::from_min_size(
                                    ui.cursor().min + egui::vec2(1.0, 2.0),
                                    egui::vec2(14.0, 14.0),
                                );
                                icons::draw_icon(ui.painter(), rect, Icon::File, color);
                                ui.add_space(18.0);
                                let response = ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(name).size(12.0).color(color),
                                    )
                                    .truncate()
                                    .sense(egui::Sense::click()),
                                );
                                if response.clicked() {
                                    open = Some(child.clone());
                                }
                                let hovered = response.hovered();
                                if confirming {
                                    if icons::icon_button_small(
                                        ui,
                                        Icon::Trash,
                                        true,
                                        "Delete file",
                                    ) {
                                        confirm_delete = true;
                                    }
                                } else if hovered
                                    && icons::icon_button_small(
                                        ui,
                                        Icon::Trash,
                                        true,
                                        "Delete file…",
                                    )
                                {
                                    toggle_delete = Some(child.clone());
                                }
                            });
                            if confirming {
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new("Delete this file permanently?")
                                                .size(11.0)
                                                .color(p.error_text),
                                        )
                                        .wrap(),
                                    );
                                    if ui.small_button("Delete").clicked() {
                                        confirm_delete = true;
                                    }
                                    if ui.small_button("Cancel").clicked() {
                                        cancel_delete = true;
                                    }
                                });
                            }
                        }
                        EntryKind::Other => {}
                    }
                }
            });

        // --- Apply actions after the loop --------------------------------------
        if let Some(folder) = navigate {
            self.file_delete_pending = None;
            self.set_file_folder(folder);
        }
        if let Some(path) = open {
            self.open_from_browser(path, ctx);
        }
        if let Some(path) = remove_recent {
            self.recent.remove(&path);
        }
        if let Some(path) = toggle_delete {
            self.file_delete_pending = Some(path);
        }
        if cancel_delete {
            self.file_delete_pending = None;
        }
        if confirm_delete && let Some(path) = self.file_delete_pending.take() {
            // Never delete a document that is open in a tab: the tab's autosave
            // would fail (or silently recreate the file on the next edit).
            let canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if self.tabs.iter().any(|tab| {
                fs::canonicalize(&tab.path).unwrap_or_else(|_| tab.path.clone()) == canonical
            }) {
                self.error = Some(format!("Close the tab first: {} is open.", path.display()));
            } else {
                match fs::remove_file(&path) {
                    Ok(()) => {
                        self.recent.remove(&path);
                        self.status = Some((format!("Deleted {}", path.display()), self.now_secs));
                    }
                    Err(err) => {
                        self.error = Some(format!("Delete failed: {}: {err}", path.display()));
                    }
                }
                self.reload_file_listing();
            }
        }
        if commit_path {
            // Tilde expansion (POSIX shells only) and trimming make typed
            // paths convenient; a file opens, a folder navigates.
            let text = self.file_path_text.trim().to_string();
            let typed = expand_tilde(&text);
            if typed.is_file()
                && typed
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
            {
                self.open_from_browser(typed, ctx);
            } else if typed.is_dir() {
                self.file_delete_pending = None;
                self.set_file_folder(typed);
            } else {
                self.file_error = Some(format!("Not a folder or PDF: {text}"));
            }
        }
    }

    fn shape_popover(&mut self, ui: &mut egui::Ui) {
        let current = self
            .ink()
            .map_or(ShapeKind::Rectangle, InkCanvas::shape_kind);
        ui.label(
            egui::RichText::new("Shape")
                .size(12.5)
                .color(theme::c(ui.ctx()).text_weak),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for kind in ShapeKind::ALL {
                if icons::icon_button(ui, Icon::Shape(kind), current == kind, true, kind.label())
                    && let Some(ink) = self.ink_mut()
                {
                    ink.set_shape_kind(kind);
                    ink.set_tool(Tool::Shape);
                }
            }
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("Drag on the page to draw the shape")
                .size(11.5)
                .color(theme::c(ui.ctx()).text_weak),
        );
    }

    /// Docked tab bar at the very top of the window: one tab per open document
    /// (active tab white with accent title, `×` closes, Cmd/Ctrl+W) and the
    /// split-screen toggle pinned to the right end.
    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let p = theme::c(ui.ctx());
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 2.0);
        let focused_tab = self.panes[self.focused_pane].tab;
        let other_tab = if self.split {
            self.panes[1 - self.focused_pane].tab
        } else {
            None
        };
        let mut select: Option<u64> = None;
        let mut close: Option<u64> = None;
        let mut toggle_split = false;

        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            // Sidebar toggle at the left end of the tab bar (next to the pages
            // it controls).
            if icons::icon_button(
                ui,
                Icon::Sidebar,
                self.sidebar_open && self.sidebar_tab == SidebarTab::Pages,
                !self.tabs.is_empty(),
                "Toggle the page sidebar",
            ) {
                if self.sidebar_open && self.sidebar_tab == SidebarTab::Pages {
                    self.sidebar_open = false;
                } else {
                    self.sidebar_open = true;
                    self.sidebar_tab = SidebarTab::Pages;
                }
            }
            let files_active = self.sidebar_open && self.sidebar_tab == SidebarTab::Files;
            if icons::icon_button(
                ui,
                Icon::Open,
                files_active,
                true,
                "Toggle the file sidebar (PDFs in a folder, recent files)",
            ) {
                if files_active {
                    self.sidebar_open = false;
                } else {
                    self.sidebar_open = true;
                    self.sidebar_tab = SidebarTab::Files;
                    if self.file_folder.as_os_str().is_empty() {
                        let start = pdfnotes_library::default_folder(
                            self.focused_tab().map(|tab| tab.path.as_path()),
                        );
                        self.set_file_folder(start);
                    }
                }
            }
            if icons::icon_button(
                ui,
                Icon::PageOverlay,
                self.page_overlay,
                !self.tabs.is_empty(),
                "Page overview (all pages as thumbnails)",
            ) {
                self.page_overlay = !self.page_overlay;
            }
            ui.add_space(2.0);
            for tab in &self.tabs {
                let is_focused = focused_tab == Some(tab.id);
                let is_other = other_tab == Some(tab.id);
                let fill = if is_focused {
                    p.toolbar_fill
                } else if is_other {
                    p.tab_secondary_fill
                } else {
                    egui::Color32::TRANSPARENT
                };
                let border = if is_focused {
                    p.toolbar_border
                } else {
                    egui::Color32::TRANSPARENT
                };
                let title = truncate_title(&tab.title, 24);
                egui::Frame::NONE
                    .fill(fill)
                    .stroke(egui::Stroke::new(1.0_f32, border))
                    .corner_radius(egui::CornerRadius {
                        nw: 9,
                        ne: 9,
                        sw: 4,
                        se: 4,
                    })
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                        let label = ui
                            .add(
                                egui::Label::new(
                                    egui::RichText::new(title).size(12.5).color(if is_focused {
                                        p.accent
                                    } else {
                                        p.text
                                    }),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_text("Show in this pane");
                        if label.clicked() {
                            select = Some(tab.id);
                        }
                        let close_label = ui
                            .add(
                                egui::Label::new(
                                    egui::RichText::new("×").size(15.0).color(p.text_weak),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_text("Close tab (Cmd/Ctrl+W)");
                        if close_label.clicked() {
                            close = Some(tab.id);
                        }
                    });
            }
            // Split-screen toggle pinned to the right end of the bar.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icons::icon_button(
                    ui,
                    Icon::SplitView,
                    self.split,
                    self.split || !self.tabs.is_empty(),
                    "Split screen: two panes side by side (different or same document)",
                ) {
                    toggle_split = true;
                }
            });
        });
        // Hairline separating the tab bar from the canvas below it.
        ui.painter().hline(
            ui.clip_rect().x_range(),
            ui.clip_rect().bottom() - 0.5,
            egui::Stroke::new(1.0_f32, p.toolbar_border),
        );

        if toggle_split {
            self.toggle_split();
        }
        if let Some(id) = select {
            self.set_pane_tab(self.focused_pane, id);
        }
        if let Some(id) = close {
            self.close_tab(id);
        }
    }

    /// The settings screen (opened from the gear button): theme, actions for
    /// rarely used features (new notebook, open, export, add page), drawing
    /// preferences (stabiliser, eraser mode) and about. Sections with headers
    /// and clear two-column rows instead of a loose checkbox stack.
    fn settings_popover(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let p = theme::c(ctx);
        let has_document = self.focused_tab().is_some();
        ui.set_min_width(320.0);
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);

        ui.label(
            egui::RichText::new("Settings")
                .size(15.0)
                .strong()
                .color(p.text),
        );
        ui.add_space(2.0);

        // --- Theme -----------------------------------------------------------
        settings_section(ui, "Theme", p);
        let mode = theme::current(ctx);
        ui.horizontal(|ui| {
            if settings_choice(ui, "Dark", mode == theme::Mode::Dark, p).clicked() {
                theme::set(ctx, theme::Mode::Dark);
            }
            if settings_choice(ui, "Offwhite", mode == theme::Mode::Offwhite, p).clicked() {
                theme::set(ctx, theme::Mode::Offwhite);
            }
            if settings_choice(ui, "Light", mode == theme::Mode::Light, p).clicked() {
                theme::set(ctx, theme::Mode::Light);
            }
        });

        // --- Document --------------------------------------------------------
        ui.add_space(6.0);
        settings_section(ui, "Document", p);
        if settings_action(
            ui,
            Icon::NewNotebook,
            "New notebook",
            "Blank or grid A4 notebook (PDF)",
            true,
            p,
        ) {
            self.popover = Popover::NewNotebook;
        }
        if settings_action(
            ui,
            Icon::Open,
            "Open PDF…",
            "Open an existing PDF (Cmd/Ctrl+O)",
            true,
            p,
        ) {
            self.popover = Popover::None;
            self.open_dialog(ctx);
        }
        if settings_action(
            ui,
            Icon::File,
            "File sidebar",
            "Recent PDFs and the PDFs of a folder (Cmd/Ctrl+Shift+O)",
            true,
            p,
        ) {
            self.popover = Popover::None;
            self.sidebar_open = true;
            self.sidebar_tab = SidebarTab::Files;
            if self.file_folder.as_os_str().is_empty() {
                let start = pdfnotes_library::default_folder(
                    self.focused_tab().map(|tab| tab.path.as_path()),
                );
                self.set_file_folder(start);
            } else {
                self.reload_file_listing();
            }
        }
        if settings_action(
            ui,
            Icon::Export,
            "Export pages…",
            "Export single pages or a range as PDF or PNG",
            has_document,
            p,
        ) {
            if self.popover != Popover::Export {
                let current = self.focused_state().current_page() + 1;
                if self.export_pages_text.is_empty() {
                    self.export_pages_text = current.to_string();
                }
            }
            self.popover = Popover::Export;
        }
        if settings_action(
            ui,
            Icon::AddPage,
            "Insert page",
            "Insert a blank or grid page after the current one",
            has_document,
            p,
        ) {
            self.popover = Popover::AddPage;
        }
        {
            let page_count = self.focused_state().page_count();
            let current = self.focused_state().current_page();
            let can_delete = has_document && page_count > 1;
            let can_up = has_document && current > 0;
            let can_down = has_document && current + 1 < page_count;
            if settings_action(
                ui,
                Icon::DeletePage,
                "Delete page",
                "Delete the current page (its ink is removed with it)",
                can_delete,
                p,
            ) {
                self.delete_current_page(ctx);
            }
            ui.horizontal(|ui| {
                ui.add_enabled_ui(can_up, |ui| {
                    if ui
                        .button("Move up")
                        .on_hover_text("Move the current page one position earlier")
                        .clicked()
                    {
                        self.move_current_page(-1, ctx);
                    }
                });
                ui.add_enabled_ui(can_down, |ui| {
                    if ui
                        .button("Move down")
                        .on_hover_text("Move the current page one position later")
                        .clicked()
                    {
                        self.move_current_page(1, ctx);
                    }
                });
            });
        }
        if settings_action(
            ui,
            Icon::Image,
            "Insert image…",
            "Place a PNG or JPEG image (screenshot) on the current page (Cmd/Ctrl+I)",
            has_document,
            p,
        ) {
            self.popover = Popover::None;
            self.insert_image_dialog(ctx);
        }

        // --- Toolbar --------------------------------------------------------
        ui.add_space(6.0);
        settings_section(ui, "Toolbar", p);
        ui.horizontal(|ui| {
            if settings_choice(ui, "Top", self.toolbar_position == ToolbarPosition::Top, p)
                .clicked()
            {
                self.toolbar_position = ToolbarPosition::Top;
            }
            if settings_choice(
                ui,
                "Bottom",
                self.toolbar_position == ToolbarPosition::Bottom,
                p,
            )
            .clicked()
            {
                self.toolbar_position = ToolbarPosition::Bottom;
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Colour picker").color(p.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if settings_choice(ui, "On", self.color_picker, p)
                    .on_hover_text("Show the free colour picker button in the toolbar")
                    .clicked()
                {
                    self.color_picker = true;
                } else if settings_choice(ui, "Off", !self.color_picker, p)
                    .on_hover_text("Only the palette swatches, no custom colour button")
                    .clicked()
                {
                    self.color_picker = false;
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Fit width per page").color(p.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if settings_choice(ui, "On", self.fit_width_per_page, p)
                    .on_hover_text(
                        "Every page fills the viewport width on its own (mixed page sizes)",
                    )
                    .clicked()
                {
                    self.fit_width_per_page = true;
                } else if settings_choice(ui, "Off", !self.fit_width_per_page, p)
                    .on_hover_text("Fit width uses the widest page's zoom for all pages")
                    .clicked()
                {
                    self.fit_width_per_page = false;
                }
                for pane in &mut self.panes {
                    pane.state.set_fit_width_per_page(self.fit_width_per_page);
                }
            });
        });

        // --- Drawing --------------------------------------------------------
        ui.add_space(6.0);
        settings_section(ui, "Drawing", p);
        ui.label(egui::RichText::new("Stabiliser").color(p.text));
        ui.horizontal(|ui| {
            let mut strength = self.ink().map_or(
                pdfnotes_ink::DEFAULT_STABILIZER_STRENGTH,
                InkCanvas::stabilizer_strength,
            );
            let slider = ui.add_enabled(
                has_document,
                egui::Slider::new(&mut strength, 0.0..=0.9)
                    .show_value(false)
                    .custom_formatter(|value, _| format!("{value:.2}")),
            );
            ui.label(
                egui::RichText::new(format!("{strength:.2}"))
                    .size(11.5)
                    .color(p.text_weak),
            );
            if slider.changed()
                && let Some(ink) = self.ink_mut()
            {
                ink.set_stabilizer_strength(strength);
            }
        });
        ui.label(
            egui::RichText::new("Higher values steady the pen more; fast flicks catch up.")
                .size(11.0)
                .color(p.text_weak),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Eraser mode").color(p.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let partial = self
                    .ink()
                    .is_some_and(|ink| ink.eraser_mode() == EraserMode::Partial);
                // "Whole" / "Split" are short enough for the fixed-width
                // segmented buttons (no overflow); hover explains.
                if settings_choice(ui, "Split", partial, p)
                    .on_hover_text("Erases only the part under the eraser")
                    .clicked()
                    && has_document
                    && let Some(ink) = self.ink_mut()
                {
                    ink.set_eraser_mode(EraserMode::Partial);
                } else if settings_choice(ui, "Whole", !partial, p)
                    .on_hover_text("Removes the whole stroke")
                    .clicked()
                    && has_document
                    && let Some(ink) = self.ink_mut()
                {
                    ink.set_eraser_mode(EraserMode::Object);
                }
            });
        });
    }

    /// Content of the add-page popover: one entry per page template.
    fn add_page_popover(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let has_document = self.focused_tab().is_some();
        ui.label(
            egui::RichText::new("Insert page after this one")
                .size(12.5)
                .color(theme::c(ctx).text_weak),
        );
        ui.add_space(4.0);
        for template in PageTemplate::ALL {
            let label = format!("{} page", template.label());
            if icons::menu_item(ui, template_icon(template), &label, has_document) {
                self.popover = Popover::None;
                self.insert_page(template, ctx);
            }
        }
    }

    /// Content of the export popover: page range, format and an Export button.
    fn export_popover(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let has_document = self.focused_tab().is_some();
        ui.set_min_width(260.0);
        ui.label(
            egui::RichText::new("Export pages")
                .size(12.5)
                .color(theme::c(ctx).text_weak),
        );
        ui.add_space(4.0);
        ui.label("Pages (e.g. 1-3, 5)");
        ui.add_enabled(
            has_document,
            egui::TextEdit::singleline(&mut self.export_pages_text)
                .desired_width(240.0)
                .hint_text("1-3, 5"),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.export_format, ExportFormat::Pdf, "PDF");
            ui.selectable_value(&mut self.export_format, ExportFormat::Png, "PNG");
        });
        ui.add_space(4.0);
        let clicked = ui
            .add_enabled(has_document, egui::Button::new("Export…"))
            .clicked();
        if clicked {
            self.export_dialog(ctx);
        }
        if let Some(error) = &self.error {
            ui.add_space(4.0);
            ui.colored_label(theme::c(ctx).error_text, error);
        }
    }

    /// Parses the export page range text ("1-3, 5, 8-9") into 1-based page
    /// numbers, or returns an error message.
    fn parse_export_pages(&self, text: &str) -> Result<Vec<usize>, String> {
        parse_export_range(text, self.focused_state().page_count())
    }

    /// Performs the export after asking for a destination via a save dialog.
    fn export_dialog(&mut self, _ctx: &egui::Context) {
        let Some(tab_id) = self.panes[self.focused_pane].tab else {
            return;
        };
        let pages = match self.parse_export_pages(&self.export_pages_text) {
            Ok(pages) => pages,
            Err(message) => {
                self.error = Some(message);
                return;
            }
        };
        // Save the current state first so the export includes the latest ink.
        if let Some(tab) = self.tab_mut(tab_id)
            && tab.session.is_dirty()
        {
            let path = tab.path.clone();
            if let Err(err) = tab.session.save_to_file(&path) {
                self.error = Some(format!("Save before export failed: {err}"));
                return;
            }
        }
        let Some(tab) = self.tab(tab_id) else {
            return;
        };
        let title = tab.title.clone();
        let extension = match self.export_format {
            ExportFormat::Pdf => "pdf",
            ExportFormat::Png => "png",
        };
        let stem = title.trim_end_matches(".pdf");
        let default_name = if pages.len() == 1 {
            format!("{stem}_page{}.{extension}", pages[0])
        } else {
            format!("{stem}.{extension}")
        };
        match self.export_format {
            ExportFormat::Pdf => {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .set_file_name(&default_name)
                    .save_file()
                else {
                    return;
                };
                let path = ensure_extension(path, "pdf");
                let indices: Vec<usize> = pages.iter().map(|p| p - 1).collect();
                let result = self
                    .tab_mut(tab_id)
                    .map(|tab| tab.session.export_pages(&indices))
                    .unwrap_or_else(|| Ok(Vec::new()))
                    .and_then(|bytes| {
                        std::fs::write(&path, bytes)?;
                        Ok(())
                    });
                match result {
                    Ok(()) => {
                        self.popover = Popover::None;
                        self.error = None;
                        self.status = Some((
                            format!("Exported {} page(s) to {}", pages.len(), path.display()),
                            self.now_secs,
                        ));
                    }
                    Err(err) => self.error = Some(format!("Export failed: {err}")),
                }
            }
            ExportFormat::Png => {
                let Some(dir) = rfd::FileDialog::new().pick_folder() else {
                    return;
                };
                let spec = pdfnotes_core::RenderSpec::new(150.0).unwrap_or_default();
                let indices: Vec<usize> = pages.iter().map(|p| p - 1).collect();
                let result = self
                    .tab(tab_id)
                    .map(|tab| tab.session.export_pages_as_png(&indices, spec, &dir))
                    .unwrap_or_else(|| Ok(Vec::new()));
                match result {
                    Ok(paths) => {
                        self.popover = Popover::None;
                        self.error = None;
                        self.status = Some((
                            format!("Exported {} PNG(s) to {}", paths.len(), dir.display()),
                            self.now_secs,
                        ));
                    }
                    Err(err) => self.error = Some(format!("Export failed: {err}")),
                }
            }
        }
    }

    /// Content of the new-notebook popover: create a blank or squared A4
    /// notebook PDF and open it in a tab.
    fn new_notebook_popover(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new("New notebook (A4 PDF)")
                .size(12.5)
                .color(theme::c(ctx).text_weak),
        );
        ui.add_space(4.0);
        for template in PageTemplate::ALL {
            let label = format!("{} notebook", template.label());
            if icons::menu_item(ui, template_icon(template), &label, true) {
                self.popover = Popover::None;
                self.create_notebook(template, ctx);
            }
        }
    }

    /// Inserts a new page (blank or grid) after the focused pane's current
    /// page and refreshes the views, rasterizer and ink state.
    /// Asks for an image file (PNG/JPEG) and places it centred on the current
    /// page (about 60 % of the page width, aspect ratio kept). The image
    /// becomes a selectable element: the lasso can move/scale/delete it, the
    /// object eraser removes it. Saved into the PDF as an image annotation.
    fn insert_image_dialog(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Images", &["png", "jpg", "jpeg"])
            .pick_file()
        else {
            return;
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.error = Some(format!("Could not read {}: {err}", path.display()));
                return;
            }
        };
        let Some((format, pixel_width, pixel_height)) =
            image_decode::image_element_from_bytes(bytes.clone())
        else {
            self.error = Some(format!(
                "Unsupported image: {} (use PNG or JPEG)",
                path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned()
                )
            ));
            return;
        };
        let pane = self.focused_pane;
        let Some(tab_id) = self.panes[pane].tab else {
            return;
        };
        let page = self.panes[pane].state.current_page();
        let Some(page_size) = self.panes[pane].state.page_size(page) else {
            return;
        };
        let (origin, width_pt, height_pt) =
            pdfnotes_ink::image::centered_placement(page_size, pixel_width, pixel_height, 0.6);
        let image = ImageElement {
            id: StrokeId::new(0),
            page,
            origin,
            width_pt,
            height_pt,
            pixel_width,
            pixel_height,
            data: bytes,
            format,
        };
        if let Some(tab) = self.tab_mut(tab_id) {
            let ink = tab.session.ink_mut();
            ink.set_page(page);
            ink.add_image(image, page_size);
            // Keep the lasso tool for moving/scaling the new image right away.
            ink.set_tool(Tool::Lasso);
        }
        self.error = None;
        self.status = Some(("Image inserted".to_string(), self.now_secs));
        let _ = ctx;
    }

    /// Rebuilds the viewer states of every pane showing `tab_id` after the
    /// page list of the document changed (delete/reorder).
    fn rebuild_pane_viewers(
        &mut self,
        tab_id: u64,
        ctx: &egui::Context,
        focus_page: usize,
        keep_page: impl Fn(usize) -> usize,
    ) {
        let pages: Vec<PageSize> = match self.tab(tab_id) {
            Some(tab) => {
                let pdf = tab.session.pdf();
                (0..pdf.page_count())
                    .filter_map(|index| pdf.page_size(index).ok())
                    .collect()
            }
            None => return,
        };
        for pane_index in 0..2 {
            if self.panes[pane_index].tab != Some(tab_id) {
                continue;
            }
            let old_zoom = self.panes[pane_index].state.zoom();
            let was_fit = self.panes[pane_index].state.is_fit_width();
            let (viewport_width, viewport_height) = self.panes[pane_index].state.viewport_size();
            let old_current = self.panes[pane_index].state.current_page();
            let mut state = ViewerState::new(pages.clone());
            state.set_fit_width_per_page(self.fit_width_per_page);
            state.set_viewport_size(viewport_width, viewport_height);
            if !was_fit {
                state.set_zoom(old_zoom);
            }
            let target = if pane_index == self.focused_pane {
                focus_page
            } else {
                keep_page(old_current)
            };
            state.goto_page(target.min(pages.len().saturating_sub(1)));
            self.panes[pane_index].state = state;
        }
        if let Some(tab) = self.tab_mut(tab_id) {
            tab.worker = RenderWorker::spawn(tab.session.pdf_arc(), ctx.clone());
            tab.textures.clear();
            tab.tiles.clear();
            tab.pending = [None, None];
            tab.failed = [None, None];
            tab.tile_pending = None;
            tab.tile_failed = None;
            // Thumbnails: the page list changed, rebuild them lazily.
            tab.thumbnails = vec![None; tab.session.page_count()];
            tab.thumb_page_count = tab.session.page_count();
            tab.thumb_queue.clear();
            tab.thumb_in_flight = 0;
        }
    }

    /// Deletes the page in view of the focused pane and saves immediately.
    fn delete_current_page(&mut self, ctx: &egui::Context) {
        let now = self.now_ms(ctx);
        let pane = self.focused_pane;
        let Some(tab_id) = self.panes[pane].tab else {
            return;
        };
        let page = self.panes[pane].state.current_page();
        let page_count = self.focused_state().page_count();
        if page_count <= 1 {
            return;
        }
        let result = match self.tab_mut(tab_id) {
            Some(tab) => tab.session.delete_page(page, now),
            None => return,
        };
        match result {
            Ok(()) => {
                let focus = page.min(page_count.saturating_sub(2));
                self.rebuild_pane_viewers(tab_id, ctx, focus, |old| {
                    if old >= page {
                        old.saturating_sub(1)
                    } else {
                        old
                    }
                });
                if let Some(tab) = self.tab_mut(tab_id) {
                    tab.session.ink_mut().set_page(focus);
                }
                self.status = Some(("Page deleted".to_string(), self.now_secs));
                self.error = None;
            }
            Err(err) => {
                self.error = Some(format!("Delete page failed: {err}"));
            }
        }
    }

    /// Moves the page in view of the focused pane by `delta` (+1 = later,
    /// -1 = earlier) and saves immediately.
    fn move_current_page(&mut self, delta: isize, ctx: &egui::Context) {
        let now = self.now_ms(ctx);
        let pane = self.focused_pane;
        let Some(tab_id) = self.panes[pane].tab else {
            return;
        };
        let from = self.panes[pane].state.current_page();
        let page_count = self.focused_state().page_count();
        let to = if delta < 0 {
            if from == 0 {
                return;
            }
            from - 1
        } else {
            if from + 1 >= page_count {
                return;
            }
            from + 1
        };
        let result = match self.tab_mut(tab_id) {
            Some(tab) => tab.session.move_page(from, to, now),
            None => return,
        };
        match result {
            Ok(()) => {
                self.rebuild_pane_viewers(tab_id, ctx, to, |old| {
                    if old == from {
                        to
                    } else if old == to {
                        from
                    } else {
                        old
                    }
                });
                if let Some(tab) = self.tab_mut(tab_id) {
                    tab.session.ink_mut().set_page(to);
                }
                self.status = Some(("Page moved".to_string(), self.now_secs));
                self.error = None;
            }
            Err(err) => {
                self.error = Some(format!("Move page failed: {err}"));
            }
        }
    }

    fn insert_page(&mut self, template: PageTemplate, ctx: &egui::Context) {
        let now = self.now_ms(ctx);
        let pane = self.focused_pane;
        let Some(tab_id) = self.panes[pane].tab else {
            return;
        };
        let after = self.panes[pane].state.current_page();
        let inserted = match self.tab_mut(tab_id) {
            Some(tab) => tab.session.insert_page_after(after, template, now),
            None => return,
        };
        match inserted {
            Ok(new_index) => {
                let (pdf, pages) = match self.tab(tab_id) {
                    Some(tab) => {
                        let pdf = tab.session.pdf_arc();
                        let page_count = pdf.page_count();
                        let pages = (0..page_count)
                            .filter_map(|index| pdf.page_size(index).ok())
                            .collect::<Vec<_>>();
                        (pdf, pages)
                    }
                    None => return,
                };
                for pane_index in 0..2 {
                    if self.panes[pane_index].tab != Some(tab_id) {
                        continue;
                    }
                    let old_zoom = self.panes[pane_index].state.zoom();
                    let was_fit = self.panes[pane_index].state.is_fit_width();
                    let (viewport_width, viewport_height) =
                        self.panes[pane_index].state.viewport_size();
                    let old_current = self.panes[pane_index].state.current_page();
                    let mut state = ViewerState::new(pages.clone());
                    state.set_fit_width_per_page(self.fit_width_per_page);
                    state.set_viewport_size(viewport_width, viewport_height);
                    if !was_fit {
                        state.set_zoom(old_zoom);
                    }
                    if pane_index == pane {
                        state.goto_page(new_index);
                    } else {
                        let adjusted = if old_current >= new_index {
                            old_current + 1
                        } else {
                            old_current
                        };
                        state.goto_page(adjusted.min(pages.len().saturating_sub(1)));
                    }
                    self.panes[pane_index].state = state;
                }
                if let Some(tab) = self.tab_mut(tab_id) {
                    tab.worker = RenderWorker::spawn(pdf, ctx.clone());
                    tab.textures.clear();
                    tab.pending = [None, None];
                    tab.failed = [None, None];
                    tab.session.ink_mut().set_page(new_index);
                }
                self.status = Some(("Page added".to_string(), self.now_secs));
                self.error = None;
            }
            Err(err) => {
                self.error = Some(format!("Add page failed: {err}"));
            }
        }
    }

    // --- canvas / panes ------------------------------------------------------

    /// Draws the workspace: one pane, or two panes side by side while split.
    /// The divider can be dragged to resize the panes; the focused pane gets a
    /// subtle accent frame.
    fn workspace(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let p = theme::c(ctx);
        let (rect, _response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        if self.split && rect.width() > 160.0 {
            // The two panes are adjacent (no gap): the single divider line is
            // drawn on top of the seam, and there are no per-pane borders or
            // inner scrollbars, so the middle shows exactly one line.
            let left_width =
                (rect.width() * self.split_ratio).clamp(80.0, (rect.width() - 80.0).max(80.0));
            let left = egui::Rect::from_min_size(rect.min, egui::vec2(left_width, rect.height()));
            let right = egui::Rect::from_min_size(
                egui::pos2(left.max.x, rect.min.y),
                egui::vec2(rect.width() - left_width, rect.height()),
            );

            // Interaction is registered on a narrow strip centred on the seam
            // (drawn above the panes' interaction via `interact` on the parent
            // ui, so a drag anywhere on the seam resizes the panes).
            let seam_x = left.max.x.round();
            let divider_rect = egui::Rect::from_min_size(
                egui::pos2(seam_x - 4.0, rect.min.y),
                egui::vec2(8.0, rect.height()),
            );
            let divider = ui.interact(
                divider_rect,
                egui::Id::new("split-divider"),
                egui::Sense::click_and_drag(),
            );
            let divider_active = divider.hovered() || divider.dragged();
            if divider_active {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if divider.dragged()
                && let Some(pos) = ctx.input(|i| i.pointer.interact_pos())
            {
                self.split_ratio = ((pos.x - rect.min.x) / rect.width()).clamp(0.15, 0.85);
            }

            self.draw_pane(ctx, ui, 0, left);
            self.draw_pane(ctx, ui, 1, right);

            let painter = ui.painter();
            // One single, crisp divider line on the seam (wider when hovered
            // or dragged).
            let thickness = if divider_active { 3.0 } else { 1.0 };
            let line = egui::Rect::from_min_max(
                egui::pos2(seam_x - thickness / 2.0, rect.min.y),
                egui::pos2(seam_x + thickness / 2.0, rect.max.y),
            );
            painter.rect_filled(
                line,
                egui::CornerRadius::ZERO,
                if divider_active {
                    p.accent
                } else {
                    p.toolbar_border
                },
            );
        } else {
            self.draw_pane(ctx, ui, 0, rect);
        }

        // Keep the page textures of the tabs that are shown in ANY pane: when
        // the same document is open in both panes, scrolling one pane must not
        // throw away the pages the other pane still shows (or re-request them).
        self.prune_textures_to_visible_panes();
    }

    /// Drops page textures of tabs/pages that no pane needs right now.
    /// Textures are still only *requested* for pages visible in some pane;
    /// `request_renders` no longer evicts per pane.
    fn prune_textures_to_visible_panes(&mut self) {
        let pane_count = if self.split { 2 } else { 1 };
        let mut needed: HashMap<u64, std::collections::HashSet<usize>> = HashMap::new();
        // Deep-zoom tiles are keyed by (pane, page) and only needed for pages
        // visible in that pane.
        let mut needed_tiles: HashMap<usize, (u64, std::collections::HashSet<usize>)> =
            HashMap::new();
        for (pane_index, pane) in self.panes[..pane_count].iter().enumerate() {
            if let Some(tab_id) = pane.tab {
                needed
                    .entry(tab_id)
                    .or_default()
                    .extend(pane.state.visible_pages());
                needed_tiles.insert(
                    pane_index,
                    (tab_id, pane.state.visible_pages().into_iter().collect()),
                );
            }
        }
        // Page textures are keyed (pane, page): keep the pages each pane shows.
        let mut needed_by_pane: HashMap<(usize, u64), std::collections::HashSet<usize>> =
            HashMap::new();
        for (pane_index, pane) in self.panes[..pane_count].iter().enumerate() {
            if let Some(tab_id) = pane.tab {
                needed_by_pane.insert(
                    (pane_index, tab_id),
                    pane.state.visible_pages().into_iter().collect(),
                );
            }
        }
        for tab in &mut self.tabs {
            tab.textures.retain(|(pane_index, page), _| {
                needed_by_pane
                    .get(&(*pane_index, tab.id))
                    .is_some_and(|pages| pages.contains(page))
            });
            tab.tiles.retain(|(pane_index, page), _| {
                needed_tiles
                    .get(pane_index)
                    .is_some_and(|(tab_id, pages)| *tab_id == tab.id && pages.contains(page))
            });
        }
    }

    /// Left page sidebar: vertical list of page thumbnails. Clicking a
    /// thumbnail scrolls the focused pane to that page. Thumbnails are
    /// requested lazily for the visible part of the list.
    fn sidebar(&mut self, _ctx: &egui::Context, ui: &mut egui::Ui) {
        let Some(tab_id) = self.panes[self.focused_pane].tab else {
            return;
        };
        // If the visible page changed since the last frame (page scroll,
        // shortcuts, sidebar click), bring the current thumbnail into view.
        let pane = self.focused_pane;
        let current_now = self.panes[pane].state.current_page();
        if self.last_page[pane] != current_now {
            self.last_page[pane] = current_now;
            self.sidebar_scroll_to_current = true;
        }
        let page_count = self.focused_state().page_count();
        let current = self.focused_state().current_page();

        // Request thumbnails for the visible list rows (and the current page).
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut jump_to: Option<usize> = None;
                let mut delete_page: Option<usize> = None;
                let mut move_page: Option<(usize, isize)> = None;
                let mut visible: Vec<usize> = Vec::new();
                let mut scroll_to_current = false;

                if self.sidebar_scroll_to_current {
                    self.sidebar_scroll_to_current = false;
                    scroll_to_current = true;
                }

                for page in 0..page_count {
                    let row_id = ui.make_persistent_id(("sidebar-row", tab_id, page));
                    let mut rect = egui::Rect::NOTHING;
                    ui.push_id(row_id, |ui| {
                        ui.vertical_centered(|ui| {
                            // The thumbnail cell uses the page's own aspect
                            // ratio, so landscape pages are wide boxes and
                            // portrait pages are tall ones.
                            let page_size = self.panes[self.focused_pane].state.page_size(page);
                            let cell = match page_size {
                                Some(size) => thumbnails::thumbnail_cell_size(
                                    size.width_pt(),
                                    size.height_pt(),
                                ),
                                None => egui::vec2(
                                    thumbnails::THUMB_WIDTH_PX,
                                    thumbnails::THUMB_WIDTH_PX * 1.414,
                                ),
                            };
                            let (thumb_rect, response) =
                                ui.allocate_exact_size(cell, egui::Sense::click());
                            rect = thumb_rect;
                            let texture = self
                                .tab(tab_id)
                                .and_then(|tab| tab.thumbnails.get(page))
                                .and_then(|thumb| thumb.clone());
                            let chosen = match texture {
                                Some(texture) => {
                                    let selected = page == current;
                                    let stroke = if selected {
                                        egui::Stroke::new(2.0_f32, theme::c(ui.ctx()).accent)
                                    } else {
                                        egui::Stroke::new(
                                            1.0_f32,
                                            theme::c(ui.ctx()).toolbar_border,
                                        )
                                    };
                                    ui.painter().add(
                                        theme::page_shadow(ui.ctx())
                                            .as_shape(thumb_rect, egui::CornerRadius::same(2)),
                                    );
                                    ui.painter().image(
                                        texture.id(),
                                        thumb_rect,
                                        egui::Rect::from_min_max(
                                            egui::pos2(0.0, 0.0),
                                            egui::pos2(1.0, 1.0),
                                        ),
                                        egui::Color32::WHITE,
                                    );
                                    ui.painter().rect_stroke(
                                        thumb_rect,
                                        egui::CornerRadius::same(2),
                                        stroke,
                                        egui::StrokeKind::Inside,
                                    );
                                    response
                                }
                                None => {
                                    // Placeholder while the thumbnail renders.
                                    ui.painter().rect_filled(
                                        thumb_rect,
                                        egui::CornerRadius::same(2),
                                        theme::c(ui.ctx()).toolbar_border,
                                    );
                                    response
                                }
                            };
                            ui.add_space(1.0);
                            let label = ui.label(
                                egui::RichText::new(format!("{}", page + 1))
                                    .size(11.0)
                                    .color(if page == current {
                                        theme::c(ui.ctx()).accent
                                    } else {
                                        theme::c(ui.ctx()).text_weak
                                    }),
                            );
                            if chosen.clicked() || label.clicked() {
                                jump_to = Some(page);
                            }
                            // Row actions for the page under the pointer (or
                            // the current page): delete and move up/down. The
                            // previous row's action line is accounted for so
                            // the list does not jump when it appears.
                            let show_actions =
                                chosen.hovered() || label.hovered() || page == current;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                                // The row always reserves its height (one small
                                // button line) so hover does not shift the list.
                                ui.set_min_height(18.0);
                                if show_actions {
                                    if icons::icon_button_small(
                                        ui,
                                        Icon::MoveUp,
                                        page > 0,
                                        "Move this page up",
                                    ) {
                                        move_page = Some((page, -1));
                                    }
                                    if icons::icon_button_small(
                                        ui,
                                        Icon::MoveDown,
                                        page + 1 < page_count,
                                        "Move this page down",
                                    ) {
                                        move_page = Some((page, 1));
                                    }
                                    if icons::icon_button_small(
                                        ui,
                                        Icon::DeletePage,
                                        page_count > 1,
                                        "Delete this page",
                                    ) {
                                        delete_page = Some(page);
                                    }
                                }
                            });
                            if rect.intersects(ui.clip_rect()) {
                                visible.push(page);
                            }
                            if scroll_to_current && page == current {
                                ui.scroll_to_rect(thumb_rect, Some(egui::Align::Center));
                            }
                        });
                    });
                }

                // Ask for missing thumbnails of the visible rows first.
                if let Some(tab) = self.tab_mut(tab_id) {
                    let mut order =
                        thumbnails::thumbnail_request_order(page_count, current, &visible);
                    // Drop pages that already have a thumbnail, then queue the
                    // rest (nearest first, bounded).
                    let rendered: Vec<bool> =
                        (0..page_count).map(|p| tab.has_thumbnail(p)).collect();
                    order.retain(|page| !rendered.get(*page).copied().unwrap_or(true));
                    order.truncate(24);
                    for page in order {
                        let ready = rendered.get(page).copied().unwrap_or(false);
                        tab.thumb_queue.push(page, |_| ready);
                    }
                }

                if let Some(page) = jump_to {
                    self.focused_state_mut().goto_page(page);
                    self.sidebar_scroll_to_current = true;
                }
                // Page actions are applied after the loop: they change the
                // page list and the number of rows.
                if let Some(page) = delete_page {
                    self.focused_state_mut().goto_page(page);
                    self.delete_current_page(ui.ctx());
                }
                if let Some((page, delta)) = move_page {
                    self.focused_state_mut().goto_page(page);
                    self.move_current_page(delta, ui.ctx());
                }
            });
    }

    fn draw_pane(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pane_index: usize,
        rect: egui::Rect,
    ) {
        let p = theme::c(ctx);
        self.panes[pane_index]
            .state
            .set_viewport_size(rect.width(), rect.height());

        let pointer_pos = ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.latest_pos()));
        let hovered = pointer_pos.is_some_and(|pos| rect.contains(pos))
            && (self.drag_mode == DragMode::None || self.drag_pane == pane_index)
            && !ctx.is_pointer_over_area();

        // Zoom with pinch / ctrl+scroll (anchored at the cursor), scroll with
        // the wheel; Shift+wheel scrolls horizontally.
        if hovered {
            let (scroll, zoom_delta, shift) =
                ctx.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers.shift));
            let state = &mut self.panes[pane_index].state;
            if (zoom_delta - 1.0).abs() > f32::EPSILON {
                let anchor = pointer_pos.unwrap_or(rect.center());
                let local = anchor - rect.min;
                state.zoom_by_at(
                    zoom_delta,
                    local.x.clamp(0.0, rect.width()),
                    local.y.clamp(0.0, rect.height()),
                );
            } else if shift && scroll.y != 0.0 {
                state.pan_x_by(-scroll.y);
            } else {
                if scroll.y != 0.0 {
                    state.scroll_by_px(-scroll.y);
                }
                if scroll.x != 0.0 {
                    state.pan_x_by(scroll.x);
                }
            }
        }

        // Detect zoom changes so that expensive re-rasterizations (page
        // textures and ink layers) wait until zooming settles.
        let now = ctx.input(|i| i.time);
        let zoom_after_input = self.panes[pane_index].state.zoom();
        if (zoom_after_input - self.last_zoom[pane_index]).abs()
            > zoom_after_input.abs() * 1e-3 + 1e-6
        {
            self.zoom_change_at = now;
            self.last_zoom[pane_index] = zoom_after_input;
            // Schedule a frame for after the zoom gesture settles so the
            // deferred sharp re-render actually runs.
            ctx.request_repaint_after(std::time::Duration::from_millis(180));
        }
        let zoom_stable = now - self.zoom_change_at > 0.15;

        self.handle_pointer(ui, pane_index, rect);

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, egui::CornerRadius::ZERO, p.canvas_background);

        let Some(tab_id) = self.panes[pane_index].tab else {
            let hint = if self.split && pane_index == 1 {
                "Open a document for this pane (drop a PDF or use the folder button)"
            } else {
                "Drop a PDF here or open one with the folder button"
            };
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                hint,
                egui::FontId::proportional(if self.split { 14.0 } else { 17.0 }),
                p.text_weak,
            );
            return;
        };

        let visible = self.panes[pane_index].state.visible_pages();
        let zoom = self.panes[pane_index].state.zoom();
        let current_page = self.panes[pane_index].state.current_page();
        let request_error = match self.tab_mut(tab_id) {
            Some(tab) => {
                tab.request_renders(pane_index, ctx, zoom, current_page, &visible, zoom_stable)
            }
            None => None,
        };
        if let Some(err) = request_error {
            self.error = Some(err);
        }

        // Keep the retained ink layers of the visible pages up to date before
        // painting (scale changes only once zooming settled; ink edits update
        // incrementally inside the layer). At deep zoom the texture resolution
        // is far below the screen resolution: those pages skip the texture and
        // paint the visible strokes as vector meshes instead.
        let desired_layer_scale = zoom * ctx.pixels_per_point();
        let dark = theme::is_dark(ctx);
        let mut vector_ink_pages: Vec<usize> = Vec::new();
        for &page in &visible {
            let Some(page_size) = self.panes[pane_index].state.page_size(page) else {
                continue;
            };
            let texture_scale = fit_scale(page_size, desired_layer_scale).0;
            if should_use_vector_ink(texture_scale, desired_layer_scale) {
                // Keep any existing layer (another pane of a split screen may
                // still show this page at normal zoom); it is synced again when
                // this pane zooms back out.
                vector_ink_pages.push(page);
                continue;
            }
            self.ensure_ink_layer(
                ctx,
                tab_id,
                pane_index,
                page,
                page_size,
                desired_layer_scale,
                zoom_stable,
                dark,
            );
        }

        // Deep zoom: the full-page raster (capped to the pixel budget) is
        // blurry, so request a crisp tile of the visible page region at the
        // full desired resolution once zooming settles.
        let ppp = ctx.pixels_per_point();
        let mode = theme::current(ctx);
        let mut tile_pages: Vec<usize> = Vec::new();
        for &page in &visible {
            let Some(page_size) = self.panes[pane_index].state.page_size(page) else {
                continue;
            };
            let desired_spec = render_spec_for(zoom, ppp);
            let full_spec = render_spec_for_page(zoom, ppp, page_size);
            // Only when the full-page raster cannot reach the wanted resolution.
            if desired_spec.dpi() <= full_spec.dpi() + 0.5 {
                continue;
            }
            let Some((x, y, width, height)) = self.panes[pane_index].state.page_rect(page) else {
                continue;
            };
            let page_rect =
                egui::Rect::from_min_size(rect.min + egui::vec2(x, y), egui::vec2(width, height));
            if visible_page_region(page_rect, rect, zoom, page_size).is_none() {
                continue;
            }
            tile_pages.push(page);
            self.request_page_tile(
                pane_index,
                tab_id,
                page,
                page_size,
                page_rect,
                rect,
                zoom,
                zoom_stable,
                desired_spec,
                mode,
            );
        }

        for page in visible {
            let Some((x, y, width, height)) = self.panes[pane_index].state.page_rect(page) else {
                continue;
            };
            let page_rect =
                egui::Rect::from_min_size(rect.min + egui::vec2(x, y), egui::vec2(width, height));
            let look = theme::page_look(ctx);
            painter.add(theme::page_shadow(ctx).as_shape(page_rect, egui::CornerRadius::ZERO));
            painter.rect_filled(page_rect, egui::CornerRadius::ZERO, look.background);
            let texture = self
                .tab(tab_id)
                .and_then(|tab| tab.textures.get(&(pane_index, page)))
                .map(|cached| cached.texture.clone());
            match texture {
                Some(texture) => {
                    painter.image(
                        texture.id(),
                        page_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                }
                None => {
                    paint_loading_placeholder(&painter, page_rect, page, ctx);
                }
            }
            // Deep-zoom viewport tile: replaces the coarse page raster in its
            // region (opaque, white background).
            if tile_pages.contains(&page)
                && let Some(page_size) = self.panes[pane_index].state.page_size(page)
                && let Some(tile) = self
                    .tab(tab_id)
                    .and_then(|tab| tab.tiles.get(&(pane_index, page)))
                && tile.mode == mode
                && let Some((tx0, ty0, tx1, ty1)) =
                    tile.region.pixel_bounds(page_size, tile.key.spec)
            {
                let scale = tile.key.spec.scale();
                let min = egui::pos2(
                    page_rect.min.x + (tx0 as f32 / scale) * zoom,
                    page_rect.min.y + (ty0 as f32 / scale) * zoom,
                );
                let max = egui::pos2(
                    page_rect.min.x + (tx1 as f32 / scale) * zoom,
                    page_rect.min.y + (ty1 as f32 / scale) * zoom,
                );
                painter.image(
                    tile.texture.id(),
                    egui::Rect::from_min_max(min, max),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            if vector_ink_pages.contains(&page) {
                // Deep zoom: crisp vector meshes for the visible strokes.
                self.paint_vector_ink(&painter, tab_id, page, page_rect, zoom, dark);
            } else if let Some(layer) = self.ink_layers.get(&(tab_id, pane_index, page)) {
                // Retained ink layer: one textured quad instead of all strokes.
                painter.image(
                    layer.texture_id(),
                    page_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            self.paint_images(ctx, &painter, tab_id, pane_index, page, page_rect);
            self.paint_ink_overlays(&painter, tab_id, pane_index, page, page_rect);
        }

        self.paint_eraser_cursor(ctx, &painter, pane_index, rect);
        self.paint_scrollbar_bars(ui, pane_index, rect, &painter);
    }

    /// Paints the committed strokes of `page` as vector meshes (triangulated
    /// [`stroke_outline`] ribbons mapped to screen coordinates).
    ///
    /// Used at deep zoom where the retained ink texture is too coarse (see
    /// [`should_use_vector_ink`]): only strokes whose bounding box reaches the
    /// visible part of the page are outlined, so off-screen strokes cost
    /// nothing. Dark-mode colour inversion matches the raster ink layer.
    #[allow(clippy::too_many_arguments)]
    fn paint_vector_ink(
        &self,
        painter: &egui::Painter,
        tab_id: u64,
        page: usize,
        page_rect: egui::Rect,
        zoom: f32,
        dark: bool,
    ) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        let clip = painter.clip_rect();
        let visible = clip.intersect(page_rect);
        if !visible.is_positive() {
            return;
        }
        // Visible page rectangle in page points, padded generously for stroke
        // widths and round caps so strokes ending just off-screen still show
        // their caps.
        const MARGIN_PT: f32 = 24.0;
        let vis_x0 = (visible.min.x - page_rect.min.x) / zoom - MARGIN_PT;
        let vis_y0 = (visible.min.y - page_rect.min.y) / zoom - MARGIN_PT;
        let vis_x1 = (visible.max.x - page_rect.min.x) / zoom + MARGIN_PT;
        let vis_y1 = (visible.max.y - page_rect.min.y) / zoom + MARGIN_PT;
        let to_screen = |point: &InkPoint| -> egui::Pos2 {
            egui::pos2(
                page_rect.min.x + point.x * zoom,
                page_rect.min.y + point.y * zoom,
            )
        };
        let mut mesh = egui::Mesh::default();
        for stroke in tab.session.ink().strokes_on_page(page) {
            let Some((min_x, min_y, max_x, max_y)) = stroke.bounds() else {
                continue;
            };
            let margin = stroke.style.width_pt * 0.5;
            if max_x + margin < vis_x0
                || min_x - margin > vis_x1
                || max_y + margin < vis_y0
                || min_y - margin > vis_y1
            {
                continue;
            }
            let outline = stroke_outline(stroke);
            let color = if dark {
                dark_ink_color(stroke.style.color)
            } else {
                stroke.style.color
            };
            append_outline(&mut mesh, &outline, color, &to_screen);
        }
        if !mesh.is_empty() {
            painter.add(egui::Shape::mesh(mesh));
        }
    }

    /// Subtle circle showing the eraser's radius while the eraser tool is
    /// active and the pointer hovers this pane.
    fn paint_eraser_cursor(
        &self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        pane_index: usize,
        rect: egui::Rect,
    ) {
        if pane_index != self.focused_pane {
            return;
        }
        let Some(tab_id) = self.panes[pane_index].tab else {
            return;
        };
        let Some(tab) = self.tab(tab_id) else {
            return;
        };
        if tab.session.ink().tool() != Tool::Eraser {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.latest_pos()))
        else {
            return;
        };
        if !rect.contains(pos) {
            return;
        }
        let radius = (ERASER_RADIUS_PT * self.panes[pane_index].state.zoom()).max(8.0);
        painter.circle_stroke(
            pos,
            radius,
            egui::Stroke::new(1.5_f32, theme::c(ctx).accent),
        );
        painter.circle_stroke(
            pos,
            radius,
            egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(160)),
        );
    }

    /// Horizontal scrollbar (when zoomed wider than the viewport) and a thin
    /// vertical scrollbar at the right edge of the pane.
    fn paint_scrollbar_bars(
        &mut self,
        ui: &mut egui::Ui,
        pane_index: usize,
        canvas_rect: egui::Rect,
        painter: &egui::Painter,
    ) {
        let p = theme::c(painter.ctx());
        if self.panes[pane_index].tab.is_none() {
            return;
        }
        const BAR_THICKNESS: f32 = 8.0;
        const BAR_MARGIN: f32 = 6.0;
        const MIN_HANDLE: f32 = 28.0;

        // Horizontal bar along the bottom edge.
        let max_pan = self.panes[pane_index].state.max_pan_x();
        if max_pan > 0.0 {
            let track = egui::Rect::from_min_max(
                egui::pos2(
                    canvas_rect.min.x + BAR_MARGIN,
                    canvas_rect.max.y - BAR_MARGIN - BAR_THICKNESS,
                ),
                egui::pos2(
                    canvas_rect.max.x - BAR_MARGIN,
                    canvas_rect.max.y - BAR_MARGIN,
                ),
            );
            let zoom = self.panes[pane_index].state.zoom();
            let content_width = self.panes[pane_index].state.max_page_width_pt() * zoom;
            let width = canvas_rect.width() - 2.0 * BAR_MARGIN;
            let visible = (canvas_rect.width() / content_width.max(f32::EPSILON)).clamp(0.05, 1.0);
            let handle_width = (width * visible).max(MIN_HANDLE).min(width);
            let travel = (width - handle_width).max(0.0);
            let centre = 0.5 + self.panes[pane_index].state.pan_x() / (2.0 * max_pan);
            let handle_x = track.min.x + travel * centre.clamp(0.0, 1.0);
            let handle = egui::Rect::from_min_size(
                egui::pos2(handle_x, track.min.y),
                egui::vec2(handle_width, track.height()),
            );
            painter.rect_filled(track, egui::CornerRadius::same(4), p.scrollbar_track);
            let response = ui.interact(
                handle,
                egui::Id::new(("h-scrollbar", pane_index)),
                egui::Sense::click_and_drag(),
            );
            let colour = if response.dragged() || response.hovered() {
                p.scrollbar_handle_active
            } else {
                p.scrollbar_handle
            };
            painter.rect_filled(handle, egui::CornerRadius::same(4), colour);
            if response.dragged() && travel > 0.0 {
                let delta = response.drag_delta().x;
                // Dragging right moves the content left -> negative pan.
                let state = &mut self.panes[pane_index].state;
                state.pan_x_by(-delta * 2.0 * max_pan / travel * 0.5);
            }
        }

        // Thin vertical bar. In split view the scrollbars move to the outer
        // edges of the workspace (left pane: left edge, right pane: right
        // edge) so they never sit right next to the centre divider (which
        // looked like two vertical lines in the middle).
        let bar_on_left = self.split && pane_index == 0;
        let max_scroll = self.panes[pane_index].state.max_scroll_pt();
        if max_scroll > 0.0 {
            let bar_x = if bar_on_left {
                canvas_rect.min.x + BAR_MARGIN
            } else {
                canvas_rect.max.x - BAR_MARGIN - BAR_THICKNESS
            };
            let track = egui::Rect::from_min_max(
                egui::pos2(bar_x, canvas_rect.min.y + BAR_MARGIN),
                egui::pos2(bar_x + BAR_THICKNESS, canvas_rect.max.y - BAR_MARGIN),
            );
            let zoom = self.panes[pane_index].state.zoom();
            let content_height_px = self.panes[pane_index].state.content_height_pt() * zoom;
            let height = canvas_rect.height() - 2.0 * BAR_MARGIN;
            let visible =
                (canvas_rect.height() / content_height_px.max(f32::EPSILON)).clamp(0.05, 1.0);
            let handle_height = (height * visible).max(MIN_HANDLE).min(height);
            let travel = (height - handle_height).max(0.0);
            let fraction = self.panes[pane_index].state.scroll_pt() / max_scroll;
            let handle_y = track.min.y + travel * fraction.clamp(0.0, 1.0);
            let handle = egui::Rect::from_min_size(
                egui::pos2(track.min.x, handle_y),
                egui::vec2(track.width(), handle_height),
            );
            painter.rect_filled(track, egui::CornerRadius::same(4), p.scrollbar_track);
            let response = ui.interact(
                handle,
                egui::Id::new(("v-scrollbar", pane_index)),
                egui::Sense::click_and_drag(),
            );
            let colour = if response.dragged() || response.hovered() {
                p.scrollbar_handle_active
            } else {
                p.scrollbar_handle
            };
            painter.rect_filled(handle, egui::CornerRadius::same(4), colour);
            if response.dragged() && travel > 0.0 {
                let delta = response.drag_delta().y;
                let state = &mut self.panes[pane_index].state;
                state.set_scroll_pt(state.scroll_pt() + delta * max_scroll / travel);
            }
        }
    }

    /// Translates pointer input into ink tool calls, or scrolls/pans when the
    /// drag started outside a page.
    fn handle_pointer(&mut self, ui: &egui::Ui, pane_index: usize, rect: egui::Rect) {
        let ctx = ui.ctx();
        let (pressed, down, pos) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()),
            )
        });
        // All pointer-move samples of this frame, in order: feeding every
        // sample (instead of only the latest position) keeps strokes smooth
        // with high-rate mice / trackpads and digitisers.
        let moved_samples: Vec<egui::Pos2> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::PointerMoved(sample) => Some(*sample),
                    _ => None,
                })
                .collect()
        });

        if pressed
            && !ctx.is_pointer_over_area()
            && let Some(pos) = pos
            && rect.contains(pos)
        {
            self.focused_pane = pane_index;
            self.popover = Popover::None;
            let Some(tab_id) = self.panes[pane_index].tab else {
                return;
            };
            let local = pos - rect.min;
            // Scale handle of the lasso selection (bottom-right corner).
            if let Some((_page, centre, start_distance)) =
                self.scale_handle_hit(pane_index, egui::pos2(local.x, local.y))
            {
                if let Some(tab) = self.tab_mut(tab_id) {
                    tab.session.ink_mut().begin_scale();
                }
                self.drag_mode = DragMode::Scale {
                    centre,
                    start_distance,
                };
                self.drag_pane = pane_index;
                self.last_pointer = Some(pos);
                return;
            }
            // Rotate handle of the lasso selection (above the top edge).
            if let Some((_page, centre, start_angle_to_centre)) =
                self.rotate_handle_hit(pane_index, egui::pos2(local.x, local.y))
            {
                if let Some(tab) = self.tab_mut(tab_id) {
                    tab.session.ink_mut().begin_rotate();
                }
                self.drag_mode = DragMode::Rotate {
                    centre,
                    start_angle_to_centre,
                };
                self.drag_pane = pane_index;
                self.last_pointer = Some(pos);
                return;
            }
            let page_hit = self.panes[pane_index].state.page_at(local.x, local.y);
            if let Some((page, (page_x, page_y))) = page_hit
                && let Some(size) = self.panes[pane_index].state.page_size(page)
                && let Some(tab) = self.tab_mut(tab_id)
            {
                // Highlighter over text: feed the page's text lines so the
                // committed stroke snaps to the touched text line(s)
                // (cached per page in the PDF document).
                let text_lines = if tab.session.ink().tool() == Tool::Highlighter {
                    tab.session.pdf().text_lines(page).unwrap_or_default()
                } else {
                    Vec::new()
                };
                let ink = tab.session.ink_mut();
                ink.set_page(page);
                if !text_lines.is_empty() {
                    ink.set_text_lines(text_lines);
                }
                ink.pointer_down_with_pressure(
                    InkPoint::new(page_x, page_y),
                    pointer_pressure(ctx),
                    size,
                );
                self.drag_mode = DragMode::Ink;
                self.drag_pane = pane_index;
            } else {
                self.drag_mode = DragMode::Pan;
                self.drag_pane = pane_index;
                self.last_pointer = Some(pos);
            }
        }

        if down {
            if let Some(pos) = pos
                && (self.drag_mode == DragMode::None || self.drag_pane == pane_index)
            {
                match self.drag_mode {
                    DragMode::Ink => {
                        let pane = self.drag_pane;
                        let Some(tab_id) = self.panes[pane].tab else {
                            return;
                        };
                        let Some(page) = self.tab(tab_id).map(|tab| tab.session.ink().page())
                        else {
                            return;
                        };
                        let size = self.panes[pane].state.page_size(page);
                        let pressure = pointer_pressure(ctx);
                        let mut fed_last = false;
                        for sample in &moved_samples {
                            let local = *sample - rect.min;
                            let mapped = self.panes[pane]
                                .state
                                .screen_to_page(page, local.x, local.y);
                            if let (Some((page_x, page_y)), Some(size), Some(tab)) =
                                (mapped, size, self.tab_mut(tab_id))
                            {
                                tab.session.ink_mut().pointer_move_with_pressure(
                                    InkPoint::new(page_x, page_y),
                                    pressure,
                                    size,
                                );
                            }
                            fed_last |= *sample == pos;
                        }
                        if !fed_last {
                            let local = pos - rect.min;
                            let mapped = self.panes[pane]
                                .state
                                .screen_to_page(page, local.x, local.y);
                            if let (Some((page_x, page_y)), Some(size), Some(tab)) =
                                (mapped, size, self.tab_mut(tab_id))
                            {
                                tab.session.ink_mut().pointer_move_with_pressure(
                                    InkPoint::new(page_x, page_y),
                                    pressure,
                                    size,
                                );
                            }
                        }
                    }
                    DragMode::Pan => {
                        let pane = self.drag_pane;
                        if let Some(last) = self.last_pointer {
                            let delta = pos - last;
                            self.panes[pane].state.scroll_by_px(-delta.y);
                            self.panes[pane].state.pan_x_by(delta.x);
                        }
                        self.last_pointer = Some(pos);
                    }
                    DragMode::Scale {
                        centre,
                        start_distance,
                    } => {
                        let pane = self.drag_pane;
                        let Some(tab_id) = self.panes[pane].tab else {
                            return;
                        };
                        let Some(page) = self.tab(tab_id).map(|tab| tab.session.ink().page())
                        else {
                            return;
                        };
                        let local = pos - rect.min;
                        let mapped = self.panes[pane]
                            .state
                            .screen_to_page(page, local.x, local.y);
                        let size = self.panes[pane].state.page_size(page);
                        if let (Some((page_x, page_y)), Some(size), Some(tab)) =
                            (mapped, size, self.tab_mut(tab_id))
                            && start_distance > 1.0
                        {
                            let distance = InkPoint::new(page_x, page_y).distance_to(centre);
                            let factor = (distance / start_distance).clamp(0.05, 20.0);
                            tab.session.ink_mut().scale_gesture(factor, size);
                        }
                    }
                    DragMode::Rotate {
                        centre,
                        start_angle_to_centre,
                    } => {
                        let pane = self.drag_pane;
                        let Some(tab_id) = self.panes[pane].tab else {
                            return;
                        };
                        let Some(page) = self.tab(tab_id).map(|tab| tab.session.ink().page())
                        else {
                            return;
                        };
                        let local = pos - rect.min;
                        let mapped = self.panes[pane]
                            .state
                            .screen_to_page(page, local.x, local.y);
                        let size = self.panes[pane].state.page_size(page);
                        if let (Some((page_x, page_y)), Some(size), Some(tab)) =
                            (mapped, size, self.tab_mut(tab_id))
                        {
                            // Absolute angle relative to the press: the
                            // pointer's angle around the selection centre now
                            // minus the pointer's angle at the press.
                            let angle = (page_y - centre.y).atan2(page_x - centre.x)
                                - start_angle_to_centre;
                            tab.session.ink_mut().rotate_gesture(angle, size);
                        }
                    }
                    DragMode::None => {}
                }
            }
        } else if self.drag_mode != DragMode::None && self.drag_pane == pane_index {
            let pane = self.drag_pane;
            let mode = self.drag_mode;
            let now = self.now_ms(ctx);
            if let Some(tab_id) = self.panes[pane].tab
                && let Some(tab) = self.tab_mut(tab_id)
            {
                match mode {
                    DragMode::Ink => tab.session.ink_mut().pointer_up(),
                    DragMode::Scale { .. } => tab.session.ink_mut().end_scale(),
                    DragMode::Rotate { .. } => tab.session.ink_mut().end_rotate(),
                    _ => {}
                }
                if matches!(
                    mode,
                    DragMode::Ink | DragMode::Scale { .. } | DragMode::Rotate { .. }
                ) {
                    // Gesture ended: let the session decide when to autosave.
                    tab.session.sync(now);
                }
            }
            self.drag_mode = DragMode::None;
            self.last_pointer = None;
        }
    }

    /// Screen position of the selection scale handle (bottom-right corner of
    /// the selection bounds) in page coordinates together with the selection
    /// centre, if the lasso tool has a selection on the current page.
    fn selection_handle(&self, tab_id: u64) -> Option<(usize, InkPoint, InkPoint, f32)> {
        let ink = self.tab(tab_id)?.session.ink();
        if ink.tool() != Tool::Lasso {
            return None;
        }
        let (min_x, min_y, max_x, max_y) = ink.selection_bounds()?;
        Some((
            ink.page(),
            InkPoint::new(max_x, max_y),
            InkPoint::new((min_x + max_x) / 2.0, (min_y + max_y) / 2.0),
            (max_x - min_x).hypot(max_y - min_y) / 2.0,
        ))
    }

    /// Tests whether a viewport-local point hits the selection scale handle
    /// (within 12 px). Returns the page, selection centre and the start
    /// distance for the scale factor.
    fn scale_handle_hit(
        &self,
        pane_index: usize,
        local: egui::Pos2,
    ) -> Option<(usize, InkPoint, f32)> {
        let tab_id = self.panes[pane_index].tab?;
        let (page, handle, centre, radius) = self.selection_handle(tab_id)?;
        let state = &self.panes[pane_index].state;
        let (hx, hy) = state.page_to_screen(page, handle.x, handle.y)?;
        let distance = (local.x - hx).hypot(local.y - hy);
        let zoom = state.zoom();
        if distance <= 12.0 && radius * zoom > 1.0 {
            Some((page, centre, radius))
        } else {
            None
        }
    }

    /// Position of the selection rotate handle in page coordinates: `ROTATE_HANDLE_OFFSET_PT`
    /// above the top edge of the selection bounds, horizontally centred.
    fn selection_rotate_handle(&self, tab_id: u64) -> Option<(usize, InkPoint, InkPoint)> {
        let ink = self.tab(tab_id)?.session.ink();
        if ink.tool() != Tool::Lasso {
            return None;
        }
        let (min_x, min_y, max_x, max_y) = ink.selection_bounds()?;
        Some((
            ink.page(),
            InkPoint::new((min_x + max_x) / 2.0, min_y - ROTATE_HANDLE_OFFSET_PT),
            InkPoint::new((min_x + max_x) / 2.0, (min_y + max_y) / 2.0),
        ))
    }

    /// Tests whether a viewport-local point hits the selection rotate handle
    /// (within 12 px). Returns the page, selection centre and the pointer's
    /// angle around the centre at the press.
    fn rotate_handle_hit(
        &self,
        pane_index: usize,
        local: egui::Pos2,
    ) -> Option<(usize, InkPoint, f32)> {
        let tab_id = self.panes[pane_index].tab?;
        let (page, handle, centre) = self.selection_rotate_handle(tab_id)?;
        let state = &self.panes[pane_index].state;
        let (hx, hy) = state.page_to_screen(page, handle.x, handle.y)?;
        let distance = (local.x - hx).hypot(local.y - hy);
        if distance > 12.0 {
            return None;
        }
        let (px, py) = state.screen_to_page(page, local.x, local.y)?;
        let pointer_angle = (py - centre.y).atan2(px - centre.x);
        Some((page, centre, pointer_angle))
    }

    /// Keeps the retained ink layer of one page in sync with the ink canvas.
    ///
    /// A layer is created when the page becomes visible; when the zoom scale
    /// differs clearly from the layer's scale it is rebuilt once zooming has
    /// settled (an extreme mismatch rebuilds immediately so the ink does not
    /// stay blurry). Ink edits are applied incrementally by `InkLayer::sync`.
    #[allow(clippy::too_many_arguments)]
    fn ensure_ink_layer(
        &mut self,
        ctx: &egui::Context,
        tab_id: u64,
        pane_index: usize,
        page: usize,
        page_size: PageSize,
        desired_scale: f32,
        zoom_stable: bool,
        dark: bool,
    ) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        let strokes = tab.session.ink().strokes();
        let key = (tab_id, pane_index, page);
        let recreate = match self.ink_layers.get(&key) {
            None => true,
            Some(layer) => {
                let current = layer.scale();
                let extreme = desired_scale > current * 3.0 || desired_scale < current / 3.0;
                let mismatch = desired_scale > current * 1.25 || desired_scale < current * 0.6;
                layer.is_dark() != dark
                    || layer.page_size() != page_size
                    || extreme
                    || (mismatch && zoom_stable)
            }
        };
        if recreate {
            self.ink_layers.insert(
                key,
                InkLayer::new(ctx, page, page_size, desired_scale, strokes, dark),
            );
        } else if let Some(layer) = self.ink_layers.get_mut(&key) {
            layer.sync(strokes);
        }
    }

    /// Requests a crisp viewport tile for `page` in `pane_index` when deep zoom
    /// makes the full-page raster too blurry.
    ///
    /// A tile is requested once zooming has settled when the cached tile (if
    /// any) does not cover the visible page region at the wanted resolution.
    /// The region is the visible part of the page expanded by half its size on
    /// every side (clamped to the page), so small scrolls reuse the cached tile.
    #[allow(clippy::too_many_arguments)]
    fn request_page_tile(
        &mut self,
        pane_index: usize,
        tab_id: u64,
        page: usize,
        page_size: PageSize,
        page_rect: egui::Rect,
        pane_rect: egui::Rect,
        zoom: f32,
        zoom_stable: bool,
        desired_spec: RenderSpec,
        mode: theme::Mode,
    ) {
        if !zoom_stable {
            return;
        }
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == tab_id) else {
            return;
        };
        if tab.tile_pending.is_some() {
            return;
        }
        let Some(visible) = visible_page_region(page_rect, pane_rect, zoom, page_size) else {
            return;
        };
        let wanted = RenderKey {
            page,
            spec: desired_spec,
        };
        let up_to_date = tab.tiles.get(&(pane_index, page)).is_some_and(|tile| {
            !needs_rerender(Some(tile.key), wanted)
                && tile.mode == mode
                && region_covers(tile.region, visible)
        });
        if up_to_date {
            return;
        }
        let Some(region) = tile_request_region(page_rect, pane_rect, zoom, page_size) else {
            return;
        };
        // A very large window at extreme zoom can make the expanded region
        // exceed the rasterizer's pixel budget: fall back to the visible region
        // only (which always fits: it is the viewport at screen resolution).
        let region = if tile_fits(page_size, desired_spec, region) {
            region
        } else if tile_fits(page_size, desired_spec, visible) {
            visible
        } else {
            return;
        };
        if tab.tile_failed.as_ref() == Some(&(wanted, region)) {
            return;
        }
        let job = RenderJob {
            key: wanted,
            region: Some(region),
            pane: pane_index,
        };
        if tab.worker.submit(job) {
            tab.tile_pending = Some((pane_index, wanted, region));
        }
    }

    /// Paints the raster images placed on one page, each as one textured quad
    /// (the texture is loaded once per image and cached).
    #[allow(clippy::too_many_arguments)]
    fn paint_images(
        &mut self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        tab_id: u64,
        pane_index: usize,
        page: usize,
        page_rect: egui::Rect,
    ) {
        let Some(page_size) = self.panes[pane_index].state.page_size(page) else {
            return;
        };
        let scale = page_rect.width() / page_size.width_pt().max(1.0);
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        // Snapshot the image list to avoid holding a borrow on `tab` while
        // inserting into the texture cache.
        let images: Vec<ImageElement> = tab.session.ink().images_on_page(page).cloned().collect();
        for image in images {
            let signature = image_signature(&image);
            let key = (tab_id, image.id);
            let needs_load = self
                .image_textures
                .get(&key)
                .is_none_or(|(cached, _)| *cached != signature);
            if needs_load {
                if let Some(texture) = load_image_texture(ctx, &image) {
                    self.image_textures.insert(key, (signature, texture));
                }
            }
            if let Some((_, texture)) = self.image_textures.get(&key) {
                let min = egui::pos2(
                    page_rect.min.x + image.origin.x * scale,
                    page_rect.min.y + image.origin.y * scale,
                );
                let rect = egui::Rect::from_min_size(
                    min,
                    egui::vec2(image.width_pt * scale, image.height_pt * scale),
                );
                painter.image(
                    texture.id(),
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
        }
    }

    /// Paints the vector ink preview (active stroke) and selection overlays
    /// for one page. Committed strokes live in the retained ink layer texture.
    fn paint_ink_overlays(
        &self,
        painter: &egui::Painter,
        tab_id: u64,
        pane_index: usize,
        page: usize,
        page_rect: egui::Rect,
    ) {
        let p = theme::c(painter.ctx());
        let zoom = self.panes[pane_index].state.zoom();
        let to_screen = |point: &InkPoint| -> egui::Pos2 {
            egui::pos2(
                page_rect.min.x + point.x * zoom,
                page_rect.min.y + point.y * zoom,
            )
        };

        let Some(tab) = self.tabs.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        let ink = tab.session.ink();
        if page != ink.page() {
            return;
        }

        let dark_mode = theme::is_dark(painter.ctx());
        let preview_color = |color: pdfnotes_ink::Rgba8| -> pdfnotes_ink::Rgba8 {
            if dark_mode {
                dark_ink_color(color)
            } else {
                color
            }
        };
        // Live preview of the active stroke: a highlighter over text already
        // shows the snapped highlight(s) that releasing will commit.
        for active in ink.active_preview() {
            let outline = stroke_outline(&active);
            let mut mesh = egui::Mesh::default();
            append_outline(
                &mut mesh,
                &outline,
                preview_color(active.style.color),
                &to_screen,
            );
            if !mesh.is_empty() {
                painter.add(egui::Shape::mesh(mesh));
            }
        }

        // Live preview of a shape being dragged.
        if let Some((_kind, points)) = ink.active_shape()
            && points.len() >= 2
        {
            let preview = pdfnotes_ink::Stroke {
                id: pdfnotes_ink::StrokeId::new(0),
                page,
                style: pdfnotes_ink::StrokeStyle::pen(
                    self.ink().map_or(StrokeSize::Medium, InkCanvas::size),
                ),
                points,
                pressures: Vec::new(),
                sharp: false,
            };
            let outline = stroke_outline(&preview);
            let mut mesh = egui::Mesh::default();
            append_outline(
                &mut mesh,
                &outline,
                preview_color(preview.style.color),
                &to_screen,
            );
            if !mesh.is_empty() {
                painter.add(egui::Shape::mesh(mesh));
            }
        }

        if !ink.selection().is_empty() {
            let selection = ink.selection();
            for stroke in ink.strokes_on_page(page) {
                if !selection.contains(&stroke.id) {
                    continue;
                }
                let Some((min_x, min_y, max_x, max_y)) = stroke.bounds() else {
                    continue;
                };
                let pad_pt = stroke.style.width_pt / 2.0 + 2.0 / zoom.max(f32::EPSILON);
                let bounds = egui::Rect::from_min_max(
                    to_screen(&InkPoint::new(min_x - pad_pt, min_y - pad_pt)),
                    to_screen(&InkPoint::new(max_x + pad_pt, max_y + pad_pt)),
                );
                painter.rect_stroke(
                    bounds,
                    egui::CornerRadius::ZERO,
                    egui::Stroke::new(1.5_f32, p.selection),
                    egui::StrokeKind::Outside,
                );
            }
            // Selected images get the same highlight frame.
            for image in ink.images_on_page(page) {
                if !selection.contains(&image.id) {
                    continue;
                }
                let (min_x, min_y, max_x, max_y) = image.bounds();
                let pad_pt = 2.0 / zoom.max(f32::EPSILON);
                let bounds = egui::Rect::from_min_max(
                    to_screen(&InkPoint::new(min_x - pad_pt, min_y - pad_pt)),
                    to_screen(&InkPoint::new(max_x + pad_pt, max_y + pad_pt)),
                );
                painter.rect_stroke(
                    bounds,
                    egui::CornerRadius::ZERO,
                    egui::Stroke::new(1.5_f32, p.selection),
                    egui::StrokeKind::Outside,
                );
            }
        }

        if let Some((handle_page, handle, _, _)) = self.selection_handle(tab_id)
            && handle_page == page
        {
            let centre = to_screen(&handle);
            painter.rect_filled(
                egui::Rect::from_center_size(centre, egui::vec2(10.0, 10.0)),
                egui::CornerRadius::same(2),
                p.accent,
            );
            painter.rect_stroke(
                egui::Rect::from_center_size(centre, egui::vec2(10.0, 10.0)),
                egui::CornerRadius::same(2),
                egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
                egui::StrokeKind::Inside,
            );
        }

        // Rotate handle: a small ring above the selection's top edge, joined
        // to the selection centre by a thin stem.
        if let Some((handle_page, handle, centre)) = self.selection_rotate_handle(tab_id)
            && handle_page == page
        {
            let centre_pos = to_screen(&centre);
            let handle_pos = to_screen(&handle);
            painter.line_segment(
                [centre_pos, handle_pos],
                egui::Stroke::new(1.0_f32, p.selection),
            );
            painter.circle_filled(handle_pos, 6.0, p.accent);
            painter.circle_stroke(
                handle_pos,
                6.0,
                egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
            );
        }

        if let Some(points) = ink.lasso_path()
            && points.len() >= 2
        {
            let screen_points: Vec<egui::Pos2> = points.iter().map(to_screen).collect();
            painter.add(egui::Shape::closed_line(
                screen_points,
                egui::Stroke::new(1.5_f32, p.selection),
            ));
        }
    }
}

impl eframe::App for PreviewApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_dropped_files(ctx);
        self.handle_shortcuts(ctx);

        // Drain render results for every tab (page rasters and thumbnails).
        let mut any_render_ok = false;
        let mut render_error = None;
        for tab in &mut self.tabs {
            let (success, error) = tab.poll_worker(ctx);
            tab.poll_thumbnails(ctx);
            any_render_ok |= success;
            if render_error.is_none() {
                render_error = error;
            }
        }
        if let Some(err) = render_error {
            self.error = Some(err);
        } else if any_render_ok {
            self.error = None;
        }

        // Docked tab bar at the very top of the window; the canvas (and the
        // floating toolbar) live below it.
        let mut canvas_top = 0.0;
        if !self.tabs.is_empty() {
            let response = egui::TopBottomPanel::top("tab-bar")
                .frame(
                    egui::Frame::NONE
                        .fill(theme::c(ctx).tab_bar_fill)
                        .inner_margin(egui::Margin::symmetric(10, 5)),
                )
                .show_separator_line(false)
                .show(ctx, |ui| {
                    self.tab_bar(ui);
                });
            canvas_top = response.response.rect.bottom();
        }

        // Collapsible left sidebar. Pages tab: one thumbnail per page,
        // scrollable, click to jump (needs a focused document). Files tab: a
        // lightweight file browser (recent PDFs + the current folder's PDFs
        // and subfolders); it is available even without an open document.
        let show_files = self.sidebar_open && self.sidebar_tab == SidebarTab::Files;
        let show_pages = self.sidebar_open
            && self.sidebar_tab == SidebarTab::Pages
            && self.focused_tab().is_some();
        if show_files || show_pages {
            let (default_width, width_range) = if show_files {
                (230.0, 170.0..=340.0)
            } else {
                (128.0, 96.0..=220.0)
            };
            egui::SidePanel::left("page-sidebar")
                .resizable(true)
                .default_width(default_width)
                .width_range(width_range)
                .frame(
                    egui::Frame::NONE
                        .fill(theme::c(ctx).tab_bar_fill)
                        .inner_margin(egui::Margin::symmetric(8, 8)),
                )
                .show_separator_line(false)
                .show(ctx, |ui| {
                    let ctx = ui.ctx().clone();
                    if show_files {
                        self.files_sidebar(&ctx, ui);
                    } else {
                        self.sidebar(&ctx, ui);
                    }
                });
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                self.workspace(ctx, ui);
            });

        // Drop ink layers of pages that are no longer visible in any pane
        // (layers are per (tab, pane, page): a split view has its own layers).
        let pane_count = if self.split { 2 } else { 1 };
        let mut needed_layers: std::collections::HashSet<(u64, usize, usize)> =
            std::collections::HashSet::new();
        for (pane_index, pane) in self.panes[..pane_count].iter().enumerate() {
            if let Some(tab_id) = pane.tab {
                for page in pane.state.visible_pages() {
                    needed_layers.insert((tab_id, pane_index, page));
                }
            }
        }
        self.ink_layers.retain(|key, _| needed_layers.contains(key));
        // Image textures are small and belong to the document; keep them for
        // all open tabs and drop only those of closed tabs.
        let live_tabs: std::collections::HashSet<u64> =
            self.tabs.iter().map(|tab| tab.id).collect();
        self.image_textures
            .retain(|(tab_id, _), _| live_tabs.contains(tab_id));

        self.now_secs = ctx.input(|i| i.time);
        self.autosave(ctx);

        // Keep the window title in sync with the focused tab.
        let title = self.panes[self.focused_pane]
            .tab
            .and_then(|id| self.tab(id))
            .map_or_else(
                || "pdfnotes".to_string(),
                |tab| format!("pdfnotes — {}", tab.title),
            );
        if title != self.window_title {
            self.window_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }

        // Remember the open documents for the next launch.
        self.persist_workspace();

        // The window manager asked to close: flush pending ink first.
        if ctx.input(|i| i.viewport().close_requested()) && !self.close_requested {
            self.save_on_exit();
            self.close_requested = true;
        }

        self.overlay(ctx, canvas_top);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_on_exit();
        self.persist_workspace();
    }
}

fn truncate_title(title: &str, max_chars: usize) -> String {
    if title.chars().count() <= max_chars {
        title.to_string()
    } else {
        let mut truncated: String = title.chars().take(max_chars.saturating_sub(1)).collect();
        truncated.push('…');
        truncated
    }
}

/// Placeholder painted in a page rectangle while its raster is still being
/// rendered: a soft shimmer band plus a caption.
fn paint_loading_placeholder(
    painter: &egui::Painter,
    page_rect: egui::Rect,
    page: usize,
    ctx: &egui::Context,
) {
    let time = ctx.input(|i| i.time) as f32;
    let phase = (time * 0.8).fract();
    let band_height = page_rect.height() * 0.22;
    let band_top = page_rect.min.y + (page_rect.height() - band_height) * phase;
    let band = egui::Rect::from_min_max(
        egui::pos2(page_rect.min.x, band_top),
        egui::pos2(page_rect.max.x, band_top + band_height),
    );
    let look = theme::page_look(ctx);
    let base = look.background;
    let shimmer = if look.invert {
        egui::Color32::from_rgb(0x29, 0x2E, 0x42)
    } else {
        theme::c(ctx).loading_shimmer
    };
    let _ = &look.tint;
    painter.rect_filled(page_rect, egui::CornerRadius::ZERO, base);
    let clipped_band = band.intersect(page_rect);
    if clipped_band.height() > 0.0 {
        painter.rect_filled(clipped_band, egui::CornerRadius::ZERO, shimmer);
    }
    painter.text(
        page_rect.center(),
        egui::Align2::CENTER_CENTER,
        format!("Rendering page {}…", page + 1),
        egui::FontId::proportional(15.0),
        theme::c(ctx).text_weak,
    );
    ctx.request_repaint_after(std::time::Duration::from_millis(40));
}

/// A small section header for the settings screen.
fn settings_section(ui: &mut egui::Ui, title: &str, p: theme::Palette) {
    ui.label(
        egui::RichText::new(title.to_uppercase())
            .size(10.5)
            .color(p.text_weak),
    );
}

/// A settings action row (icon + label + optional description), full width.
/// Returns `true` when clicked.
fn settings_action(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    description: &str,
    enabled: bool,
    p: theme::Palette,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), egui::Sense::click());
    let hovered = enabled && response.hovered();
    let color = if enabled { p.text } else { p.icon_disabled };
    {
        let painter = ui.painter();
        if hovered {
            painter.rect_filled(rect, egui::CornerRadius::same(8), p.accent_soft);
        }
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.min.x + 18.0, rect.center().y),
            egui::vec2(18.0, 18.0),
        );
        icons::draw_icon(painter, icon_rect, icon, color);
        painter.text(
            egui::pos2(rect.min.x + 38.0, rect.center().y - 7.0),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(13.5),
            color,
        );
        painter.text(
            egui::pos2(rect.min.x + 38.0, rect.center().y + 8.0),
            egui::Align2::LEFT_CENTER,
            description,
            egui::FontId::proportional(11.0),
            p.text_weak,
        );
    }
    enabled && response.clicked()
}

/// A compact segmented choice button (e.g. "Dark" / "Light"). Returns `true`
/// when clicked.
fn settings_choice(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    p: theme::Palette,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(64.0, 26.0), egui::Sense::click());
    let hovered = response.hovered();
    let fill = if selected {
        p.accent
    } else if hovered {
        p.accent_soft
    } else {
        p.toolbar_fill
    };
    let border = if selected { p.accent } else { p.toolbar_border };
    let color = if selected { p.icon_active } else { p.text };
    {
        let painter = ui.painter();
        painter.rect_filled(rect, egui::CornerRadius::same(7), fill);
        painter.rect_stroke(
            rect,
            egui::CornerRadius::same(7),
            egui::Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(12.0),
            color,
        );
    }
    response
}

/// Toggles `next` in the popover state: opens it, or closes it if it is
/// already open.
fn toggle_popover(current: Popover, next: Popover) -> Popover {
    if current == next { Popover::None } else { next }
}

fn toolbar_separator(ui: &mut egui::Ui) {
    ui.add_space(5.0);
    ui.separator();
    ui.add_space(5.0);
}

/// Paints a stroke as a filled variable-width ribbon (round caps, pressure
/// modulated width) built from [`stroke_outline`].
/// Cheap content signature of an image (for the texture cache): data pointer
/// address + length + placement; changes whenever the image changes.
fn image_signature(image: &ImageElement) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut write = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for value in [
        image.origin.x,
        image.origin.y,
        image.width_pt,
        image.height_pt,
    ] {
        write(&value.to_bits().to_le_bytes());
    }
    write(&(image.data.len() as u64).to_le_bytes());
    // Sample a few bytes of the data + its first address byte.
    write(&[image.data.as_ptr() as usize as u8]);
    write(&image.data[..image.data.len().min(64)]);
    write(&image.data[image.data.len().saturating_sub(64)..]);
    hash
}

/// Decodes an image element (PNG or JPEG) into an egui texture.
fn load_image_texture(ctx: &egui::Context, image: &ImageElement) -> Option<egui::TextureHandle> {
    let color_image = match image.format {
        pdfnotes_ink::ImageFormat::Png => {
            let decoded = crate::image_decode::decode_png(&image.data)?;
            if (decoded.width() as u32) != image.pixel_width
                || (decoded.height() as u32) != image.pixel_height
            {
                // Size metadata may be approximate; trust the decoded pixels.
            }
            decoded
        }
        pdfnotes_ink::ImageFormat::Jpeg => crate::image_decode::decode_jpeg(&image.data)?,
    };
    Some(ctx.load_texture("pdf-image", color_image, egui::TextureOptions::LINEAR))
}

/// Converts a rendered page (straight RGBA, white background) into an egui
/// image; in dark mode the page is inverted (black paper, light text) and
/// transparent pixels take the dark page background.
pub(crate) fn page_color_image(
    width: usize,
    height: usize,
    rgba: &[u8],
    mode: crate::theme::Mode,
) -> egui::ColorImage {
    use crate::theme::Mode;
    match mode {
        Mode::Light => egui::ColorImage::from_rgba_unmultiplied([width, height], rgba),
        Mode::Dark => {
            let pixels: Vec<egui::Color32> = rgba
                .chunks_exact(4)
                .map(|px| {
                    let alpha = px[3];
                    if alpha == 0 {
                        return egui::Color32::from_rgb(0x16, 0x16, 0x1E);
                    }
                    let r = 255 - px[0];
                    let g = 255 - px[1];
                    let b = 255 - px[2];
                    egui::Color32::from_rgba_unmultiplied(r, g, b, alpha)
                })
                .collect();
            egui::ColorImage::new([width, height], pixels)
        }
        Mode::Offwhite => {
            // Warm paper: tint the white page raster cream (multiply by the
            // warm off-white), transparent pixels get the warm page fill.
            let (tr, tg, tb) = (0xFAu32, 0xF6, 0xEC);
            let pixels: Vec<egui::Color32> = rgba
                .chunks_exact(4)
                .map(|px| {
                    let alpha = px[3];
                    if alpha == 0 {
                        return egui::Color32::from_rgb(0xFA, 0xF6, 0xEC);
                    }
                    let r = ((px[0] as u32 * tr) / 255) as u8;
                    let g = ((px[1] as u32 * tg) / 255) as u8;
                    let b = ((px[2] as u32 * tb) / 255) as u8;
                    egui::Color32::from_rgba_unmultiplied(r, g, b, alpha)
                })
                .collect();
            egui::ColorImage::new([width, height], pixels)
        }
    }
}

/// Appends one outline to `mesh`, mapping page points to screen coordinates.
fn append_outline(
    mesh: &mut egui::Mesh,
    outline: &Outline,
    color: pdfnotes_ink::Rgba8,
    to_screen: &impl Fn(&InkPoint) -> egui::Pos2,
) {
    if outline.triangles.is_empty() {
        return;
    }
    let color = egui::Color32::from_rgba_unmultiplied(color.r, color.g, color.b, color.a);
    let base = mesh.vertices.len() as u32;
    for vertex in &outline.vertices {
        mesh.colored_vertex(to_screen(vertex), color);
    }
    for [a, b, c] in &outline.triangles {
        mesh.add_triangle(base + *a, base + *b, base + *c);
    }
}

/// Visible part of a page as a [`PageRegion`] in page points.
///
/// `page_rect` is the page's rectangle in screen coordinates and `pane_rect`
/// the viewport of the pane; `zoom` is logical pixels per page point. Returns
/// `None` when nothing of the page is visible.
fn visible_page_region(
    page_rect: egui::Rect,
    pane_rect: egui::Rect,
    zoom: f32,
    page_size: PageSize,
) -> Option<PageRegion> {
    if zoom <= 0.0 || !zoom.is_finite() {
        return None;
    }
    let visible = page_rect.intersect(pane_rect);
    if !visible.is_positive() {
        return None;
    }
    let x0 = (visible.min.x - page_rect.min.x) / zoom;
    let y0 = (visible.min.y - page_rect.min.y) / zoom;
    let x1 = (visible.max.x - page_rect.min.x) / zoom;
    let y1 = (visible.max.y - page_rect.min.y) / zoom;
    PageRegion::new(x0, y0, x1 - x0, y1 - y0).clamped(page_size)
}

/// Region to rasterize for a viewport tile: the visible part of the page
/// expanded by half of its size on every side (so small scrolls reuse the
/// same tile), clamped to the page.
fn tile_request_region(
    page_rect: egui::Rect,
    pane_rect: egui::Rect,
    zoom: f32,
    page_size: PageSize,
) -> Option<PageRegion> {
    let visible = visible_page_region(page_rect, pane_rect, zoom, page_size)?;
    let margin_x = visible.width_pt * 0.5;
    let margin_y = visible.height_pt * 0.5;
    PageRegion::new(
        visible.x_pt - margin_x,
        visible.y_pt - margin_y,
        visible.width_pt + 2.0 * margin_x,
        visible.height_pt + 2.0 * margin_y,
    )
    .clamped(page_size)
}

/// Whether a tile of `region` at `spec` fits within the rasterizer's pixel
/// limits (`PixelSize::new` accepts the size).
fn tile_fits(page_size: PageSize, spec: RenderSpec, region: PageRegion) -> bool {
    region
        .pixel_bounds(page_size, spec)
        .and_then(|(x0, y0, x1, y1)| pdfnotes_core::PixelSize::new(x1 - x0, y1 - y0).ok())
        .is_some()
}

/// Whether `outer` completely contains `inner` (with a tiny tolerance for
/// rounding).
fn region_covers(outer: PageRegion, inner: PageRegion) -> bool {
    const EPS: f32 = 0.5;
    outer.x_pt <= inner.x_pt + EPS
        && outer.y_pt <= inner.y_pt + EPS
        && outer.x_pt + outer.width_pt >= inner.x_pt + inner.width_pt - EPS
        && outer.y_pt + outer.height_pt >= inner.y_pt + inner.height_pt - EPS
}

/// Parses an export page range ("1-3, 5, 8-9") into 1-based page numbers,
/// validated against `page_count`.
fn template_icon(template: PageTemplate) -> Icon {
    match template {
        PageTemplate::Blank => Icon::PageBlank,
        PageTemplate::Grid => Icon::PageGrid,
        PageTemplate::Ruled => Icon::PageRuled,
        PageTemplate::Dotted => Icon::PageDotted,
        PageTemplate::Isometric => Icon::PageIsometric,
        PageTemplate::Hexagonal => Icon::PageHexagonal,
    }
}

fn parse_export_range(text: &str, page_count: usize) -> Result<Vec<usize>, String> {
    let mut pages = Vec::new();
    for part in text.split([',', ';', ' ']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((from, to)) = part.split_once('-') {
            let from: usize = from
                .trim()
                .parse()
                .map_err(|_| format!("invalid page range: {part}"))?;
            let to: usize = to
                .trim()
                .parse()
                .map_err(|_| format!("invalid page range: {part}"))?;
            if from == 0 || to < from {
                return Err(format!("invalid page range: {part}"));
            }
            for page in from..=to {
                pages.push(page);
            }
        } else {
            let page: usize = part.parse().map_err(|_| format!("invalid page: {part}"))?;
            if page == 0 {
                return Err(format!("invalid page: {part}"));
            }
            pages.push(page);
        }
    }
    if pages.is_empty() {
        return Err("enter at least one page".to_string());
    }
    if let Some(&bad) = pages.iter().find(|&&page| page > page_count) {
        return Err(format!("page {bad} is out of range (1..{page_count})"));
    }
    Ok(pages)
}

/// Ensures `path` has the given extension (appending it if missing).
/// Expands a leading `~` or `~/…` to the user's home directory (a no-op
/// elsewhere; non-UTF-8 text is kept as is).
fn expand_tilde(text: &str) -> PathBuf {
    if let Some(rest) = text.strip_prefix("~/")
        && let Some(home) = pdfnotes_library::home_dir()
    {
        return home.join(rest);
    }
    if text == "~"
        && let Some(home) = pdfnotes_library::home_dir()
    {
        return home;
    }
    PathBuf::from(text)
}

fn ensure_extension(path: PathBuf, extension: &str) -> PathBuf {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
    {
        path
    } else {
        path.with_extension(extension)
    }
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

#[cfg(test)]
mod export_range_tests {
    use super::*;

    /// Parses a range against a document with 10 pages.
    fn parse(text: &str) -> Result<Vec<usize>, String> {
        // `parse_export_pages` only needs the focused state's page count.
        let state = ViewerState::new(vec![PageSize::new(100.0, 100.0).unwrap(); 10]);
        parse_export_range(text, state.page_count())
    }

    #[test]
    fn parses_single_pages_ranges_and_lists() {
        assert_eq!(parse("1").unwrap(), vec![1]);
        assert_eq!(parse("1-3").unwrap(), vec![1, 2, 3]);
        assert_eq!(parse("2, 4-6, 9").unwrap(), vec![2, 4, 5, 6, 9]);
        assert_eq!(parse(" 3 ; 5 ").unwrap(), vec![3, 5]);
    }

    #[test]
    fn rejects_empty_invalid_and_out_of_range_input() {
        assert!(parse("").is_err());
        assert!(parse("0").is_err());
        assert!(parse("5-3").is_err());
        assert!(parse("abc").is_err());
        assert!(parse("11").is_err());
        assert!(parse("1-11").is_err());
    }
}

#[cfg(test)]
mod page_image_tests {
    use super::*;

    #[test]
    fn offwhite_page_image_is_warm_and_not_inverted() {
        // A white pixel stays a warm off-white; a black pixel stays dark.
        let rgba = [255u8, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 0];
        let image = page_color_image(3, 1, &rgba, theme::Mode::Offwhite);
        assert!(
            image.pixels[0].r() > image.pixels[0].b(),
            "paper tinted warm"
        );
        assert_eq!(
            image.pixels[1],
            egui::Color32::from_rgba_unmultiplied(0, 0, 0, 255)
        );
        assert_eq!(image.pixels[2], egui::Color32::from_rgb(0xFA, 0xF6, 0xEC));
    }

    #[test]
    fn dark_page_image_inverts_and_light_keeps_white() {
        let rgba = [255u8, 255, 255, 255, 0, 0, 0, 255];
        let dark = page_color_image(2, 1, &rgba, theme::Mode::Dark);
        assert_eq!(
            dark.pixels[0],
            egui::Color32::from_rgba_unmultiplied(0, 0, 0, 255)
        );
        let light = page_color_image(2, 1, &rgba, theme::Mode::Light);
        assert_eq!(
            light.pixels[0],
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 255)
        );
    }
}

// --- per-document prefs key helpers ------------------------------------------

fn tool_key(tool: Tool) -> &'static str {
    match tool {
        Tool::Pen => "pen",
        Tool::FixedPen => "fineliner",
        Tool::Highlighter => "highlighter",
        Tool::Eraser => "eraser",
        Tool::Lasso => "lasso",
        Tool::Shape => "shape",
    }
}

fn parse_tool_key(key: &str) -> Option<Tool> {
    Some(match key {
        "pen" => Tool::Pen,
        "fineliner" => Tool::FixedPen,
        "highlighter" => Tool::Highlighter,
        "eraser" => Tool::Eraser,
        "lasso" => Tool::Lasso,
        "shape" => Tool::Shape,
        _ => return None,
    })
}

fn size_key(size: StrokeSize) -> &'static str {
    match size {
        StrokeSize::Small => "small",
        StrokeSize::Medium => "medium",
        StrokeSize::Large => "large",
    }
}

fn parse_size_key(key: &str) -> Option<StrokeSize> {
    Some(match key {
        "small" => StrokeSize::Small,
        "medium" => StrokeSize::Medium,
        "large" => StrokeSize::Large,
        _ => return None,
    })
}

fn shape_key(kind: ShapeKind) -> &'static str {
    match kind {
        ShapeKind::Rectangle => "rectangle",
        ShapeKind::Ellipse => "ellipse",
        ShapeKind::Line => "line",
        ShapeKind::Arrow => "arrow",
    }
}

fn parse_shape_key(key: &str) -> Option<ShapeKind> {
    Some(match key {
        "rectangle" => ShapeKind::Rectangle,
        "ellipse" => ShapeKind::Ellipse,
        "line" => ShapeKind::Line,
        "arrow" => ShapeKind::Arrow,
        _ => return None,
    })
}

fn hex_color(color: Rgba8) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

fn parse_hex_color(hex: &str) -> Option<Rgba8> {
    let hex = hex.trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Rgba8::new(r, g, b, 255))
}

/// Applies one stored document's drawing settings to an ink canvas.
fn apply_doc_prefs(doc: &DocumentPrefs, ink: &mut InkCanvas) {
    if let Some(tool) = parse_tool_key(&doc.tool) {
        ink.set_tool(tool);
    }
    if let Some(size) = parse_size_key(&doc.size) {
        ink.set_size(size);
    }
    if let Some(color) = parse_hex_color(&doc.pen_color) {
        ink.set_pen_color(color);
    }
    if let Some(color) = parse_hex_color(&doc.highlighter_color) {
        ink.set_highlighter_color(color);
    }
    ink.set_stabilizer_strength(doc.stabilizer as f32 / 100.0);
    ink.set_eraser_mode(match doc.eraser_mode.as_str() {
        "split" | "partial" => EraserMode::Partial,
        _ => EraserMode::Object,
    });
    if let Some(kind) = parse_shape_key(&doc.shape_kind) {
        ink.set_shape_kind(kind);
    }
}

#[cfg(test)]
mod tile_region_tests {
    use super::*;

    fn a4() -> PageSize {
        PageSize::new(595.276, 841.89).unwrap()
    }

    #[test]
    fn visible_region_maps_the_visible_page_part_to_page_points() {
        // Page at x=100..695, y=50..892 (screen), pane from 0..800 x 0..600,
        // zoom 2 logical px per pt.
        let page_rect = egui::Rect::from_min_size(
            egui::pos2(100.0, 50.0),
            egui::vec2(595.276 * 2.0, 841.89 * 2.0),
        );
        let pane_rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let region = visible_page_region(page_rect, pane_rect, 2.0, a4()).unwrap();
        // Visible x: screen 100..800 -> page 0..350 pt.
        assert!((region.x_pt - 0.0).abs() < 1e-3, "{region:?}");
        assert!((region.width_pt - 350.0).abs() < 1e-3, "{region:?}");
        // Visible y: screen 50..600 -> page 0..275 pt.
        assert!((region.y_pt - 0.0).abs() < 1e-3, "{region:?}");
        assert!((region.height_pt - 275.0).abs() < 1e-3, "{region:?}");
    }

    #[test]
    fn visible_region_is_none_when_the_page_is_offscreen() {
        let page_rect = egui::Rect::from_min_size(egui::pos2(900.0, 0.0), egui::vec2(200.0, 200.0));
        let pane_rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        assert!(visible_page_region(page_rect, pane_rect, 1.0, a4()).is_none());
    }

    #[test]
    fn tile_region_expands_the_visible_part_and_is_clamped_to_the_page() {
        // Deep zoom 16 px/pt with a 1600x1000 logical... use px = pt * 8.
        let zoom = 8.0;
        let page_rect = egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(595.276 * zoom, 841.89 * zoom),
        );
        let pane_rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 1000.0));
        let visible = visible_page_region(page_rect, pane_rect, zoom, a4()).unwrap();
        let tile = tile_request_region(page_rect, pane_rect, zoom, a4()).unwrap();
        // The tile covers the visible region plus a margin on every side...
        assert!(region_covers(tile, visible), "{tile:?} vs {visible:?}");
        assert!(tile.width_pt > visible.width_pt, "{tile:?}");
        assert!(tile.height_pt > visible.height_pt, "{tile:?}");
        // ...and never leaves the page.
        assert!(tile.x_pt >= 0.0 && tile.y_pt >= 0.0, "{tile:?}");
        assert!(tile.x_pt + tile.width_pt <= 595.276 + 1e-3, "{tile:?}");
        assert!(tile.y_pt + tile.height_pt <= 841.89 + 1e-3, "{tile:?}");
    }

    #[test]
    fn a_tile_around_the_centre_covers_scrolling_offsets() {
        let zoom = 8.0;
        // Page panned so that its centre is in view; visible part is middle.
        let page_rect = egui::Rect::from_min_size(
            egui::pos2(-200.0, 0.0),
            egui::vec2(595.276 * zoom, 841.89 * zoom),
        );
        let pane_rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 1000.0));
        let visible = visible_page_region(page_rect, pane_rect, zoom, a4()).unwrap();
        let tile = tile_request_region(page_rect, pane_rect, zoom, a4()).unwrap();
        assert!(region_covers(tile, visible));
        // Scrolling up/left by 20 % of the visible size is still covered
        // (clamped to the page like the app does).
        let shifted = PageRegion::new(
            visible.x_pt - visible.width_pt * 0.2,
            visible.y_pt - visible.height_pt * 0.2,
            visible.width_pt,
            visible.height_pt,
        )
        .clamped(a4())
        .unwrap();
        assert!(region_covers(tile, shifted), "{tile:?} vs {shifted:?}");
        // Scrolling right (into the page) by 20 % is covered as well.
        let shifted = PageRegion::new(
            visible.x_pt + visible.width_pt * 0.2,
            visible.y_pt + visible.height_pt * 0.2,
            visible.width_pt,
            visible.height_pt,
        )
        .clamped(a4())
        .unwrap();
        assert!(region_covers(tile, shifted), "{tile:?} vs {shifted:?}");
    }

    #[test]
    fn tile_fits_checks_the_pixel_budget() {
        let spec = RenderSpec::new(1152.0).unwrap(); // 16 px per pt
        // A 300 x 250 pt tile is 4800 x 4000 px = 19.2M px (fits).
        assert!(tile_fits(
            a4(),
            spec,
            PageRegion::new(100.0, 200.0, 300.0, 250.0)
        ));
        // The whole A4 page at 1152 dpi is 139M px (does not fit).
        assert!(!tile_fits(a4(), spec, PageRegion::full(a4())));
    }
}

#[cfg(test)]
mod document_prefs_tests {
    use super::*;

    #[test]
    fn document_pref_keys_roundtrip() {
        for tool in [
            Tool::Pen,
            Tool::FixedPen,
            Tool::Highlighter,
            Tool::Eraser,
            Tool::Lasso,
            Tool::Shape,
        ] {
            assert_eq!(parse_tool_key(tool_key(tool)), Some(tool));
        }
        for size in [StrokeSize::Small, StrokeSize::Medium, StrokeSize::Large] {
            assert_eq!(parse_size_key(size_key(size)), Some(size));
        }
        for kind in [
            ShapeKind::Rectangle,
            ShapeKind::Ellipse,
            ShapeKind::Line,
            ShapeKind::Arrow,
        ] {
            assert_eq!(parse_shape_key(shape_key(kind)), Some(kind));
        }
    }

    #[test]
    fn tilde_expands_only_at_the_start() {
        let expanded = expand_tilde("~/notes/a.pdf");
        let home = pdfnotes_library::home_dir().unwrap_or_default();
        if !home.as_os_str().is_empty() {
            assert_eq!(expanded, home.join("notes/a.pdf"));
        }
        assert_eq!(expand_tilde("/tmp/~/a.pdf"), PathBuf::from("/tmp/~/a.pdf"));
        assert_eq!(expand_tilde("notes/a.pdf"), PathBuf::from("notes/a.pdf"));
    }

    #[test]
    fn hex_colours_roundtrip_and_reject_garbage() {
        let color = Rgba8::new(0x12, 0x34, 0xab, 255);
        assert_eq!(hex_color(color), "#1234ab");
        assert_eq!(parse_hex_color("#1234ab"), Some(color));
        assert_eq!(parse_hex_color("1234ab"), Some(color));
        assert_eq!(parse_hex_color("#1234"), None);
        assert_eq!(parse_hex_color("zzzzzz"), None);
        assert_eq!(parse_hex_color(""), None);
    }

    #[test]
    fn apply_doc_prefs_restores_the_drawing_settings() {
        let doc = DocumentPrefs {
            path: PathBuf::from("/tmp/a.pdf"),
            tool: "highlighter".to_string(),
            size: "large".to_string(),
            pen_color: "#102030".to_string(),
            highlighter_color: "#ffe84d".to_string(),
            stabilizer: 35,
            eraser_mode: "split".to_string(),
            shape_kind: "arrow".to_string(),
        };
        let mut ink = InkCanvas::new(0);
        apply_doc_prefs(&doc, &mut ink);
        assert_eq!(ink.tool(), Tool::Highlighter);
        assert_eq!(ink.size(), StrokeSize::Large);
        assert_eq!(ink.pen_color(), Rgba8::new(0x10, 0x20, 0x30, 255));
        // Highlighter colour gets the translucent alpha normalisation.
        let marker = ink.highlighter_color();
        assert_eq!((marker.r, marker.g, marker.b), (0xff, 0xe8, 0x4d));
        assert!(marker.a > 0 && marker.a < 255);
        assert!((ink.stabilizer_strength() - 0.35).abs() < 1e-4);
        assert_eq!(ink.eraser_mode(), EraserMode::Partial);
        assert_eq!(ink.shape_kind(), ShapeKind::Arrow);
    }

    #[test]
    fn apply_doc_prefs_ignores_unknown_values() {
        let doc = DocumentPrefs {
            path: PathBuf::from("/tmp/b.pdf"),
            tool: "laser".to_string(),
            size: "huge".to_string(),
            pen_color: "nope".to_string(),
            highlighter_color: "nope".to_string(),
            stabilizer: 200,
            eraser_mode: "melt".to_string(),
            shape_kind: "blob".to_string(),
        };
        let mut ink = InkCanvas::new(0);
        apply_doc_prefs(&doc, &mut ink);
        assert_eq!(ink.tool(), Tool::Pen);
        assert_eq!(ink.size(), StrokeSize::Medium);
        assert_eq!(ink.pen_color(), StrokeStyle::PEN.color);
        assert_eq!(ink.eraser_mode(), EraserMode::Object);
        assert_eq!(ink.shape_kind(), ShapeKind::Rectangle);
    }
}
