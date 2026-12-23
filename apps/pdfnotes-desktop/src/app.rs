//! The desktop preview app: toolbar, continuously scrolling canvas, ink tools
//! and input handling.
//!
//! All stateful logic lives in `pdfnotes-viewer` (vertical scrolling through
//! the page stack, zoom, projection, render policy) and `pdfnotes-ink`
//! (strokes, tools, smoothing, selection, undo). This file only translates
//! egui input into calls on those types and paints the result.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui;
use pdfnotes_core::{PageSize, RenderedPage};
use pdfnotes_ink::{
    EraserMode, InkCanvas, InkPoint, Stroke, StrokeSize, Tool, palettes, stroke_outline,
};
use pdfnotes_session::{PageTemplate, Session};
use pdfnotes_viewer::{RenderKey, ViewerState, needs_rerender, render_spec_for};

use crate::icons::{self, Icon};
use crate::theme;
use crate::worker::RenderWorker;

const KEYBOARD_SCROLL_STEP_PX: f32 = 64.0;

struct PageTexture {
    key: RenderKey,
    texture: egui::TextureHandle,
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
}

/// The eframe application.
pub struct PreviewApp {
    /// The open document (rasterizer + ink canvas + PDF writer).
    session: Option<Session>,
    /// Path of the open document: autosave writes back to this same file.
    path: Option<PathBuf>,
    state: ViewerState,
    drag_mode: DragMode,
    last_pointer: Option<egui::Pos2>,
    worker: Option<RenderWorker>,
    textures: HashMap<usize, PageTexture>,
    /// Render request currently being processed by the worker.
    pending: Option<RenderKey>,
    /// Key whose render failed; not retried until the zoom/page changes.
    failed: Option<RenderKey>,
    error: Option<String>,
    /// Short-lived status message (e.g. "Saved") and when it was shown.
    status: Option<(String, f64)>,
    initial_path: Option<PathBuf>,
    /// Whether a close was requested (save before really closing).
    close_requested: bool,
    /// Inline page-jump edit text (open while the page number is being edited).
    page_jump: Option<String>,
    /// Focus the page-jump field on the next frame.
    page_jump_focus: bool,
    /// Clock of the last frame in seconds (for status message expiry).
    now_secs: f64,
    /// Open popover under the toolbar.
    popover: Popover,
}

impl PreviewApp {
    /// Creates the app and opens `initial_path`, if given.
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        theme::apply(&cc.egui_ctx);
        let mut app = Self {
            session: None,
            path: None,
            state: ViewerState::new(Vec::new()),
            drag_mode: DragMode::None,
            last_pointer: None,
            worker: None,
            textures: HashMap::new(),
            pending: None,
            failed: None,
            error: None,
            status: None,
            initial_path,
            close_requested: false,
            page_jump: None,
            page_jump_focus: false,
            now_secs: 0.0,
            popover: Popover::None,
        };
        app.open_initial(&cc.egui_ctx);
        app
    }

    fn open_initial(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.initial_path.take() {
            self.open_path(path, ctx);
        }
    }

    /// Loads a PDF from disk, resets the viewer and reads the ink annotations
    /// stored in the file.
    pub fn open_path(&mut self, path: PathBuf, ctx: &egui::Context) {
        match self.load_session(&path) {
            Ok((session, page_sizes)) => {
                let pdf = session.pdf_arc();
                self.state = ViewerState::new(page_sizes);
                self.drag_mode = DragMode::None;
                self.last_pointer = None;
                self.session = Some(session);
                self.path = Some(path.clone());
                self.textures.clear();
                self.pending = None;
                self.failed = None;
                self.error = None;
                self.status = None;
                self.popover = Popover::None;
                self.worker = Some(RenderWorker::spawn(pdf, ctx.clone()));

                let title = format!(
                    "pdfnotes — {}",
                    path.file_name().map_or_else(
                        || path.display().to_string(),
                        |n| n.to_string_lossy().into_owned()
                    )
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
            }
            Err(message) => {
                self.error = Some(message);
            }
        }
    }

    fn load_session(&self, path: &Path) -> Result<(Session, Vec<PageSize>), String> {
        let bytes = fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
        let session = Session::open(bytes).map_err(|err| format!("{}: {err}", path.display()))?;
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

    /// Read access to the ink canvas of the open document.
    fn ink(&self) -> Option<&InkCanvas> {
        self.session.as_ref().map(Session::ink)
    }

    /// Mutable access to the ink canvas of the open document.
    fn ink_mut(&mut self) -> Option<&mut InkCanvas> {
        self.session.as_mut().map(Session::ink_mut)
    }

    fn open_dialog(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("PDF", &["pdf"])
            .pick_file()
        {
            self.open_path(path, ctx);
        }
    }

    fn poll_worker(&mut self, ctx: &egui::Context) {
        let mut results = Vec::new();
        if let Some(worker) = &self.worker {
            while let Some(done) = worker.try_recv() {
                results.push(done);
            }
        }
        for done in results {
            self.pending = None;
            match done.result {
                Ok(page) => {
                    self.upload_texture(ctx, &done.key, &page);
                    self.failed = None;
                    self.error = None;
                }
                Err(err) => {
                    self.error = Some(err.to_string());
                    self.failed = Some(done.key);
                }
            }
        }
    }

    fn upload_texture(&mut self, ctx: &egui::Context, key: &RenderKey, page: &RenderedPage) {
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [page.width() as usize, page.height() as usize],
            page.rgba(),
        );
        let texture = ctx.load_texture("pdf-page", image, egui::TextureOptions::LINEAR);
        self.textures
            .insert(key.page, PageTexture { key: *key, texture });
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }

        let (command, shift) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift));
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
            self.save_now();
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
            if ctx.input(|i| i.key_pressed(egui::Key::G)) && self.session.is_some() {
                self.page_jump = Some((self.state.current_page() + 1).to_string());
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
        }

        if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::PageDown))
        {
            self.state.next_page();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::PageUp)) {
            self.state.prev_page();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Home)) {
            self.state.goto_page(0);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::End)) {
            let last = self.state.page_count() - 1;
            self.state.goto_page(last);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
            self.state.scroll_by_px(-KEYBOARD_SCROLL_STEP_PX);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            self.state.scroll_by_px(KEYBOARD_SCROLL_STEP_PX);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals)) {
            self.state.zoom_in();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Minus)) {
            self.state.zoom_out();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Num0)) {
            self.state.fit_width();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Num1)) {
            self.state.set_zoom(1.0);
        }
    }

    /// Current time in milliseconds since the first frame (monotonic, shell
    /// clock for the autosave debounce).
    fn now_ms(&self, ctx: &egui::Context) -> u64 {
        ctx.input(|i| i.time.max(0.0) as u64).saturating_mul(1_000)
    }

    /// Saves the open document into its own PDF file (incremental update) and
    /// reports the outcome.
    fn save_now(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let Some(session) = self.session.as_mut() else {
            return;
        };
        match session.save_to_file(&path) {
            Ok(true) => {
                self.status = Some(("Saved".to_string(), self.now_secs));
                self.error = None;
            }
            Ok(false) => {}
            Err(err) => {
                self.error = Some(format!("Save failed: {err}"));
            }
        }
    }

    /// Autosave check, called every frame: writes the PDF when the session has
    /// unsaved edits and the debounce interval passed.
    fn autosave(&mut self, ctx: &egui::Context) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let now = self.now_ms(ctx);
        let Some(session) = self.session.as_mut() else {
            return;
        };
        match session.autosave_at(&path, now) {
            Ok(true) => {
                self.status = Some(("Autosaved".to_string(), self.now_secs));
                self.error = None;
            }
            Ok(false) => {}
            Err(err) => {
                self.error = Some(format!("Autosave failed: {err}"));
            }
        }
    }

    /// Saves before closing: flushes any dirty state (e.g. app quit).
    fn save_on_exit(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if session.is_dirty() {
            if let Err(err) = session.save_to_file(&path) {
                self.error = Some(format!("Save failed: {err}"));
                eprintln!("pdfnotes: save on exit failed: {err}");
            }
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
        if let Some(path) = dropped.into_iter().find(|path| is_pdf(path)) {
            self.open_path(path, ctx);
        }
    }

    /// Floating UI layered over the canvas: the top toolbar and the error pill.
    fn overlay(&mut self, ctx: &egui::Context) {
        const STATUS_TTL_SECS: f64 = 1.5;
        if let Some((message, shown_at)) = self.status.clone() {
            if self.now_secs - shown_at < STATUS_TTL_SECS {
                egui::Area::new(egui::Id::new("status"))
                    .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -18.0))
                    .interactable(false)
                    .show(ctx, |ui| {
                        egui::Frame::NONE
                            .fill(theme::TOOLBAR_FILL)
                            .stroke(egui::Stroke::new(1.0, theme::TOOLBAR_BORDER))
                            .corner_radius(egui::CornerRadius::same(10))
                            .inner_margin(egui::Margin::symmetric(12, 6))
                            .show(ui, |ui| {
                                ui.colored_label(theme::TEXT_WEAK, message);
                            });
                    });
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(0.25));
            } else {
                self.status = None;
            }
        }

        if let Some(error) = self.error.clone() {
            egui::Area::new(egui::Id::new("error"))
                .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 76.0))
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::NONE
                        .fill(theme::ERROR_FILL)
                        .corner_radius(egui::CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.colored_label(theme::ERROR_TEXT, error);
                        });
                });
        }

        egui::Area::new(egui::Id::new("toolbar"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 14.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                theme::toolbar_frame().show(ui, |ui| {
                    self.floating_toolbar(ctx, ui);
                });
            });

        if self.popover != Popover::None {
            egui::Area::new(egui::Id::new("popover"))
                .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 78.0))
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    theme::popup_frame().show(ui, |ui| match self.popover {
                        Popover::None => {}
                        Popover::Settings => self.settings_popover(ui),
                        Popover::AddPage => self.add_page_popover(ctx, ui),
                    });
                });
        }
    }

    /// Content of the settings popover: stabiliser strength and eraser mode.
    fn settings_popover(&mut self, ui: &mut egui::Ui) {
        let has_document = self.session.is_some();
        ui.set_min_width(240.0);
        ui.label(
            egui::RichText::new("Settings")
                .size(13.0)
                .color(theme::TEXT_WEAK),
        );
        ui.add_space(6.0);

        ui.label("Stabiliser");
        let mut strength = self.ink().map_or(
            pdfnotes_ink::DEFAULT_STABILIZER_STRENGTH,
            InkCanvas::stabilizer_strength,
        );
        let slider = ui.add_enabled(
            has_document,
            egui::Slider::new(&mut strength, 0.0..=0.9)
                .show_value(true)
                .fixed_decimals(2),
        );
        if slider.changed()
            && let Some(ink) = self.ink_mut()
        {
            ink.set_stabilizer_strength(strength);
        }
        ui.add_space(6.0);

        let mut partial = self
            .ink()
            .is_some_and(|ink| ink.eraser_mode() == EraserMode::Partial);
        if ui
            .add_enabled(
                has_document,
                egui::Checkbox::new(&mut partial, "Split eraser"),
            )
            .on_hover_text(
                "Eraser mode: Split cuts only the part under the eraser; off removes whole strokes",
            )
            .changed()
            && let Some(ink) = self.ink_mut()
        {
            ink.set_eraser_mode(if partial {
                EraserMode::Partial
            } else {
                EraserMode::Object
            });
        }
    }

    /// Content of the add-page popover: blank or squared grid page.
    fn add_page_popover(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let has_document = self.session.is_some();
        ui.label(
            egui::RichText::new("Insert page after this one")
                .size(12.5)
                .color(theme::TEXT_WEAK),
        );
        ui.add_space(4.0);
        if icons::menu_item(ui, Icon::PageBlank, "Blank page", has_document) {
            self.popover = Popover::None;
            self.insert_page(PageTemplate::Blank, ctx);
        }
        if icons::menu_item(ui, Icon::PageGrid, "Grid page", has_document) {
            self.popover = Popover::None;
            self.insert_page(PageTemplate::Grid, ctx);
        }
    }

    /// Inserts a new page (blank or grid) after the current page and refreshes
    /// viewer, rasterizer and ink state for the new document.
    fn insert_page(&mut self, template: PageTemplate, ctx: &egui::Context) {
        let now = self.now_ms(ctx);
        let after = self.state.current_page();
        let Some(session) = self.session.as_mut() else {
            return;
        };
        match session.insert_page_after(after, template, now) {
            Ok(new_index) => {
                let pdf = session.pdf_arc();
                let page_count = pdf.page_count();
                let mut pages = Vec::with_capacity(page_count);
                for index in 0..page_count {
                    if let Ok(size) = pdf.page_size(index) {
                        pages.push(size);
                    }
                }
                let old_zoom = self.state.zoom();
                let was_fit = self.state.is_fit_width();
                let (viewport_width, viewport_height) = self.state.viewport_size();
                let mut state = ViewerState::new(pages);
                state.set_viewport_size(viewport_width, viewport_height);
                if !was_fit {
                    state.set_zoom(old_zoom);
                }
                state.goto_page(new_index);
                self.state = state;
                self.textures.clear();
                self.pending = None;
                self.failed = None;
                self.drag_mode = DragMode::None;
                self.worker = Some(RenderWorker::spawn(pdf, ctx.clone()));
                if let Some(ink) = self.session.as_mut().map(Session::ink_mut) {
                    ink.set_page(new_index);
                }
                self.status = Some(("Page added".to_string(), self.now_secs));
                self.error = None;
            }
            Err(err) => {
                self.error = Some(format!("Add page failed: {err}"));
            }
        }
    }

    fn floating_toolbar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
        ui.horizontal(|ui| {
            if icons::icon_button(ui, Icon::Open, false, true, "Open a PDF (Cmd/Ctrl+O)") {
                self.open_dialog(ctx);
            }
            toolbar_separator(ui);

            let has_document = self.session.is_some();
            let tool = self.ink().map_or(Tool::Pen, InkCanvas::tool);
            let size = self.ink().map_or(StrokeSize::Medium, InkCanvas::size);
            let can_undo = self.ink().is_some_and(InkCanvas::can_undo);
            let can_redo = self.ink().is_some_and(InkCanvas::can_redo);
            let has_selection = self.ink().is_some_and(|ink| !ink.selection().is_empty());

            for (icon, candidate, hint) in [
                (Icon::Pen, Tool::Pen, "Pen (P)"),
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
            toolbar_separator(ui);

            for (candidate, hint) in [
                (StrokeSize::Small, "Small stroke"),
                (StrokeSize::Medium, "Medium stroke"),
                (StrokeSize::Large, "Large stroke"),
            ] {
                if icons::icon_button(
                    ui,
                    Icon::SizeDot(candidate),
                    size == candidate,
                    has_document,
                    hint,
                ) && let Some(ink) = self.ink_mut()
                {
                    ink.set_size(candidate);
                }
            }
            toolbar_separator(ui);

            // Colour swatches for the active drawing tool (the eraser and
            // lasso show the pen palette).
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
                self.popover = if self.popover == Popover::AddPage {
                    Popover::None
                } else {
                    Popover::AddPage
                };
            }
            if icons::icon_button(
                ui,
                Icon::Settings,
                self.popover == Popover::Settings,
                true,
                "Settings: stabiliser and eraser mode",
            ) {
                self.popover = if self.popover == Popover::Settings {
                    Popover::None
                } else {
                    Popover::Settings
                };
            }
            toolbar_separator(ui);

            if let Some(input) = self.page_jump.as_mut() {
                // Inline page-jump edit: type a page number, Enter jumps,
                // Escape or losing focus closes the field.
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
                if enter {
                    if let Ok(number) = input.trim().parse::<usize>()
                        && number >= 1
                        && number <= self.state.page_count()
                    {
                        self.state.goto_page(number - 1);
                    }
                    self.page_jump = None;
                } else if escape || (field.lost_focus() && ctx.input(|i| i.pointer.any_click())) {
                    self.page_jump = None;
                }
            } else {
                let jump = ui
                    .add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "{} / {}",
                                self.state.current_page() + 1,
                                self.state.page_count()
                            ))
                            .size(13.0)
                            .color(theme::TEXT_WEAK),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_text("Click to jump to a page");
                if jump.clicked() && has_document {
                    self.page_jump = Some((self.state.current_page() + 1).to_string());
                    self.page_jump_focus = true;
                }
            }
        });
    }

    fn canvas(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let (rect, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }

        self.state.set_viewport_size(rect.width(), rect.height());

        // Zoom with pinch / ctrl+scroll (anchored at the cursor), scroll with
        // the wheel; Shift+wheel scrolls horizontally.
        if response.hovered() {
            let (scroll, zoom_delta, shift) =
                ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers.shift));
            if (zoom_delta - 1.0).abs() > f32::EPSILON {
                let anchor = ui
                    .input(|i| i.pointer.hover_pos())
                    .map_or(rect.center(), |pos| pos);
                let local = anchor - rect.min;
                self.state.zoom_by_at(
                    zoom_delta,
                    local.x.clamp(0.0, rect.width()),
                    local.y.clamp(0.0, rect.height()),
                );
            } else if shift && scroll.y != 0.0 {
                self.state.pan_x_by(-scroll.y);
            } else {
                if scroll.y != 0.0 {
                    self.state.scroll_by_px(-scroll.y);
                }
                if scroll.x != 0.0 {
                    self.state.pan_x_by(scroll.x);
                }
            }
        }

        self.handle_pointer(ui, rect);

        let visible = self.state.visible_pages();
        self.request_renders(ctx, &visible);

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, egui::CornerRadius::ZERO, theme::CANVAS_BACKGROUND);

        if self.session.is_none() {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Drop a PDF here or open one with the folder button",
                egui::FontId::proportional(17.0),
                theme::TEXT_WEAK,
            );
            return;
        }

        for page in visible {
            let Some((x, y, width, height)) = self.state.page_rect(page) else {
                continue;
            };
            let page_rect =
                egui::Rect::from_min_size(rect.min + egui::vec2(x, y), egui::vec2(width, height));
            painter.add(theme::page_shadow().as_shape(page_rect, egui::CornerRadius::ZERO));
            painter.rect_filled(page_rect, egui::CornerRadius::ZERO, theme::PAGE_FILL);
            match self.textures.get(&page) {
                Some(cached) => {
                    painter.image(
                        cached.texture.id(),
                        page_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                }
                None => {
                    paint_loading_placeholder(&painter, page_rect, page, ctx);
                }
            }
            self.paint_ink(&painter, page, page_rect);
        }

        self.paint_scrollbar_bars(ui, rect, &painter);
    }

    /// Horizontal scrollbar (when zoomed wider than the viewport) and a thin
    /// vertical scrollbar at the right edge of the canvas.
    fn paint_scrollbar_bars(
        &mut self,
        ui: &mut egui::Ui,
        canvas_rect: egui::Rect,
        painter: &egui::Painter,
    ) {
        if self.session.is_none() {
            return;
        }
        const BAR_THICKNESS: f32 = 8.0;
        const BAR_MARGIN: f32 = 6.0;
        const MIN_HANDLE: f32 = 28.0;

        // Horizontal bar along the bottom edge.
        let max_pan = self.state.max_pan_x();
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
            let content_width = self.state.max_page_width_pt() * self.state.zoom();
            let width = canvas_rect.width() - 2.0 * BAR_MARGIN;
            let visible = (canvas_rect.width() / content_width.max(f32::EPSILON)).clamp(0.05, 1.0);
            let handle_width = (width * visible).max(MIN_HANDLE).min(width);
            let travel = (width - handle_width).max(0.0);
            let centre = 0.5 + self.state.pan_x() / (2.0 * max_pan);
            let handle_x = track.min.x + travel * centre.clamp(0.0, 1.0);
            let handle = egui::Rect::from_min_size(
                egui::pos2(handle_x, track.min.y),
                egui::vec2(handle_width, track.height()),
            );
            painter.rect_filled(track, egui::CornerRadius::same(4), theme::SCROLLBAR_TRACK);
            let response = ui.interact(
                handle,
                egui::Id::new("h-scrollbar"),
                egui::Sense::click_and_drag(),
            );
            let colour = if response.dragged() || response.hovered() {
                theme::SCROLLBAR_HANDLE_ACTIVE
            } else {
                theme::SCROLLBAR_HANDLE
            };
            painter.rect_filled(handle, egui::CornerRadius::same(4), colour);
            if response.dragged() && travel > 0.0 {
                let delta = response.drag_delta().x;
                // Dragging right moves the content left -> negative pan.
                self.state.pan_x_by(-delta * 2.0 * max_pan / travel * 0.5);
            }
        }

        // Thin vertical bar at the right edge.
        let max_scroll = self.state.max_scroll_pt();
        if max_scroll > 0.0 {
            let track = egui::Rect::from_min_max(
                egui::pos2(
                    canvas_rect.max.x - BAR_MARGIN - BAR_THICKNESS,
                    canvas_rect.min.y + BAR_MARGIN,
                ),
                egui::pos2(
                    canvas_rect.max.x - BAR_MARGIN,
                    canvas_rect.max.y - BAR_MARGIN,
                ),
            );
            let content_height_px = self.state.content_height_pt() * self.state.zoom();
            let height = canvas_rect.height() - 2.0 * BAR_MARGIN;
            let visible =
                (canvas_rect.height() / content_height_px.max(f32::EPSILON)).clamp(0.05, 1.0);
            let handle_height = (height * visible).max(MIN_HANDLE).min(height);
            let travel = (height - handle_height).max(0.0);
            let fraction = self.state.scroll_pt() / max_scroll;
            let handle_y = track.min.y + travel * fraction.clamp(0.0, 1.0);
            let handle = egui::Rect::from_min_size(
                egui::pos2(track.min.x, handle_y),
                egui::vec2(track.width(), handle_height),
            );
            painter.rect_filled(track, egui::CornerRadius::same(4), theme::SCROLLBAR_TRACK);
            let response = ui.interact(
                handle,
                egui::Id::new("v-scrollbar"),
                egui::Sense::click_and_drag(),
            );
            let colour = if response.dragged() || response.hovered() {
                theme::SCROLLBAR_HANDLE_ACTIVE
            } else {
                theme::SCROLLBAR_HANDLE
            };
            painter.rect_filled(handle, egui::CornerRadius::same(4), colour);
            if response.dragged() && travel > 0.0 {
                let delta = response.drag_delta().y;
                self.state
                    .set_scroll_pt(self.state.scroll_pt() + delta * max_scroll / travel);
            }
        }
    }

    /// Keeps textures for visible pages up to date (one render in flight).
    fn request_renders(&mut self, ctx: &egui::Context, visible: &[usize]) {
        self.textures.retain(|page, _| visible.contains(page));
        if self.session.is_none() || self.pending.is_some() {
            return;
        }

        let spec = render_spec_for(self.state.zoom(), ctx.pixels_per_point());
        let current = self.state.current_page();
        let mut candidates = visible.to_vec();
        candidates.sort_by_key(|page| (*page != current, page.abs_diff(current)));

        for page in candidates {
            let wanted = RenderKey { page, spec };
            let up_to_date = self
                .textures
                .get(&page)
                .is_some_and(|cached| !needs_rerender(Some(cached.key), wanted));
            if up_to_date || self.failed == Some(wanted) {
                continue;
            }
            let submitted = self
                .worker
                .as_ref()
                .is_some_and(|worker| worker.submit(wanted));
            if submitted {
                self.pending = Some(wanted);
            } else {
                self.error = Some("render worker is not running".to_string());
            }
            break;
        }
    }

    /// Translates pointer input into ink tool calls, or scrolls/pans when the
    /// drag started outside a page.
    fn handle_pointer(&mut self, ui: &egui::Ui, rect: egui::Rect) {
        if self.session.is_none() {
            return;
        }
        let (pressed, down, pos) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()),
            )
        });

        if pressed
            && !ui.ctx().is_pointer_over_area()
            && let Some(pos) = pos
            && rect.contains(pos)
        {
            self.popover = Popover::None;
            let local = pos - rect.min;
            // Scale handle of the lasso selection (bottom-right corner).
            if let Some((page, centre, start_distance)) =
                self.scale_handle_hit(egui::pos2(local.x, local.y))
            {
                if let Some(ink) = self.ink_mut() {
                    ink.begin_scale();
                }
                self.drag_mode = DragMode::Scale {
                    centre,
                    start_distance,
                };
                self.last_pointer = Some(pos);
                let _ = page;
                return;
            }
            if let Some((page, (page_x, page_y))) = self.state.page_at(local.x, local.y)
                && let Some(size) = self.state.page_size(page)
                && let Some(ink) = self.ink_mut()
            {
                ink.set_page(page);
                ink.pointer_down_with_pressure(
                    InkPoint::new(page_x, page_y),
                    pointer_pressure(ui.ctx()),
                    size,
                );
                self.drag_mode = DragMode::Ink;
            } else {
                self.drag_mode = DragMode::Pan;
                self.last_pointer = Some(pos);
            }
        }

        if down {
            if let Some(pos) = pos {
                match self.drag_mode {
                    DragMode::Ink => {
                        let Some(page) = self.ink().map(InkCanvas::page) else {
                            return;
                        };
                        let local = pos - rect.min;
                        if let (Some((page_x, page_y)), Some(size), Some(ink)) = (
                            self.state.screen_to_page(page, local.x, local.y),
                            self.state.page_size(page),
                            self.ink_mut(),
                        ) {
                            ink.pointer_move_with_pressure(
                                InkPoint::new(page_x, page_y),
                                pointer_pressure(ui.ctx()),
                                size,
                            );
                        }
                    }
                    DragMode::Pan => {
                        if let Some(last) = self.last_pointer {
                            let delta = pos - last;
                            self.state.scroll_by_px(-delta.y);
                            self.state.pan_x_by(delta.x);
                        }
                        self.last_pointer = Some(pos);
                    }
                    DragMode::Scale {
                        centre,
                        start_distance,
                    } => {
                        let Some(page) = self.ink().map(InkCanvas::page) else {
                            return;
                        };
                        let local = pos - rect.min;
                        if let (Some((page_x, page_y)), Some(size), Some(ink)) = (
                            self.state.screen_to_page(page, local.x, local.y),
                            self.state.page_size(page),
                            self.ink_mut(),
                        ) {
                            let distance = InkPoint::new(page_x, page_y).distance_to(centre);
                            if start_distance > 1.0 {
                                let factor = (distance / start_distance).clamp(0.05, 20.0);
                                ink.scale_gesture(factor, size);
                            }
                        }
                    }
                    DragMode::None => {}
                }
            }
        } else if self.drag_mode != DragMode::None {
            let was_ink = self.drag_mode == DragMode::Ink;
            let was_scale = matches!(self.drag_mode, DragMode::Scale { .. });
            if was_ink && let Some(ink) = self.ink_mut() {
                ink.pointer_up();
            }
            if was_scale && let Some(ink) = self.ink_mut() {
                ink.end_scale();
            }
            if was_ink || was_scale {
                // Gesture ended: let the session decide when to autosave.
                let now = self.now_ms(ui.ctx());
                if let Some(session) = self.session.as_mut() {
                    session.sync(now);
                }
            }
            self.drag_mode = DragMode::None;
            self.last_pointer = None;
        }
    }

    /// Screen position of the selection scale handle (bottom-right corner of
    /// the selection bounds) in page coordinates together with the selection
    /// centre, if the lasso tool has a selection on the current page.
    fn selection_handle(&self) -> Option<(usize, InkPoint, InkPoint, f32)> {
        let ink = self.ink()?;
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
    /// (within 10 px). Returns the page, selection centre and the start
    /// distance for the scale factor.
    fn scale_handle_hit(&self, local: egui::Pos2) -> Option<(usize, InkPoint, f32)> {
        let (page, handle, centre, radius) = self.selection_handle()?;
        let (hx, hy) = self.state.page_to_screen(page, handle.x, handle.y)?;
        let distance = (local.x - hx).hypot(local.y - hy);
        let zoom = self.state.zoom();
        if distance <= 12.0 && radius * zoom > 1.0 {
            Some((page, centre, radius))
        } else {
            None
        }
    }

    fn paint_ink(&self, painter: &egui::Painter, page: usize, page_rect: egui::Rect) {
        let zoom = self.state.zoom();
        let to_screen = |point: &InkPoint| -> egui::Pos2 {
            egui::pos2(
                page_rect.min.x + point.x * zoom,
                page_rect.min.y + point.y * zoom,
            )
        };

        let Some(ink) = self.ink() else {
            return;
        };

        for stroke in ink.strokes_on_page(page) {
            paint_stroke(painter, stroke, &to_screen);
        }

        if page != ink.page() {
            return;
        }

        if let Some(active) = ink.active_stroke() {
            paint_stroke(painter, active, &to_screen);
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
                    egui::Stroke::new(1.5, theme::SELECTION),
                    egui::StrokeKind::Outside,
                );
            }
        }

        if let Some((handle_page, handle, _, _)) = self.selection_handle()
            && handle_page == page
        {
            let centre = to_screen(&handle);
            painter.rect_filled(
                egui::Rect::from_center_size(centre, egui::vec2(10.0, 10.0)),
                egui::CornerRadius::same(2),
                theme::ACCENT,
            );
            painter.rect_stroke(
                egui::Rect::from_center_size(centre, egui::vec2(10.0, 10.0)),
                egui::CornerRadius::same(2),
                egui::Stroke::new(1.5, egui::Color32::WHITE),
                egui::StrokeKind::Inside,
            );
        }

        if let Some(points) = ink.lasso_path()
            && points.len() >= 2
        {
            let screen_points: Vec<egui::Pos2> = points.iter().map(to_screen).collect();
            painter.add(egui::Shape::closed_line(
                screen_points,
                egui::Stroke::new(1.5, theme::SELECTION),
            ));
        }
    }
}

impl eframe::App for PreviewApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_dropped_files(ctx);
        self.handle_shortcuts(ctx);
        self.poll_worker(ctx);

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                self.canvas(ctx, ui);
            });

        self.now_secs = ctx.input(|i| i.time);
        // Pick up edits made by the toolbar / shortcuts and run the debounced
        // autosave.
        let now = self.now_ms(ctx);
        if let Some(session) = self.session.as_mut() {
            session.sync(now);
        }
        self.autosave(ctx);

        // The window manager asked to close: flush pending ink first.
        if ctx.input(|i| i.viewport().close_requested()) && !self.close_requested {
            self.save_on_exit();
            self.close_requested = true;
        }

        self.overlay(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_on_exit();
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
    let base = theme::PAGE_FILL;
    let shimmer = egui::Color32::from_rgb(0xF1, 0xF3, 0xF7);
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
        theme::TEXT_WEAK,
    );
    ctx.request_repaint_after(std::time::Duration::from_millis(40));
}

fn toolbar_separator(ui: &mut egui::Ui) {
    ui.add_space(5.0);
    ui.separator();
    ui.add_space(5.0);
}

/// Paints a stroke as a filled variable-width ribbon (round caps, pressure
/// modulated width) built from [`stroke_outline`].
fn paint_stroke(
    painter: &egui::Painter,
    stroke: &Stroke,
    to_screen: &impl Fn(&InkPoint) -> egui::Pos2,
) {
    let outline = stroke_outline(stroke);
    if outline.triangles.is_empty() {
        return;
    }
    let color = egui::Color32::from_rgba_unmultiplied(
        stroke.style.color.r,
        stroke.style.color.g,
        stroke.style.color.b,
        stroke.style.color.a,
    );
    let mut mesh = egui::Mesh::default();
    for vertex in &outline.vertices {
        mesh.colored_vertex(to_screen(vertex), color);
    }
    for [a, b, c] in &outline.triangles {
        mesh.add_triangle(*a, *b, *c);
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}
