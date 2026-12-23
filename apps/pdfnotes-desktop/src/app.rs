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
use std::sync::Arc;

use eframe::egui;
use pdfnotes_core::{PageSize, RenderedPage};
use pdfnotes_ink::{InkCanvas, InkPoint, Stroke, StrokeSize, Tool};
use pdfnotes_render::PdfDocument;
use pdfnotes_viewer::{RenderKey, ViewerState, needs_rerender, render_spec_for};

use crate::icons::{self, Icon};
use crate::theme;
use crate::worker::RenderWorker;

const KEYBOARD_SCROLL_STEP_PX: f32 = 64.0;

struct Document {
    path: PathBuf,
    pdf: Arc<PdfDocument>,
    page_sizes: Vec<PageSize>,
}

struct PageTexture {
    key: RenderKey,
    texture: egui::TextureHandle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DragMode {
    #[default]
    None,
    /// The press started on a page: the active ink tool receives the events.
    Ink,
    /// The press started outside a page: dragging scrolls/pans the view.
    Pan,
}

/// The eframe application.
pub struct PreviewApp {
    document: Option<Document>,
    state: ViewerState,
    ink: InkCanvas,
    drag_mode: DragMode,
    last_pointer: Option<egui::Pos2>,
    worker: Option<RenderWorker>,
    textures: HashMap<usize, PageTexture>,
    /// Render request currently being processed by the worker.
    pending: Option<RenderKey>,
    /// Key whose render failed; not retried until the zoom/page changes.
    failed: Option<RenderKey>,
    error: Option<String>,
    initial_path: Option<PathBuf>,
}

impl PreviewApp {
    /// Creates the app and opens `initial_path`, if given.
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        theme::apply(&cc.egui_ctx);
        let mut app = Self {
            document: None,
            state: ViewerState::new(Vec::new()),
            ink: InkCanvas::new(0),
            drag_mode: DragMode::None,
            last_pointer: None,
            worker: None,
            textures: HashMap::new(),
            pending: None,
            failed: None,
            error: None,
            initial_path,
        };
        app.open_initial(&cc.egui_ctx);
        app
    }

    fn open_initial(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.initial_path.take() {
            self.open_path(path, ctx);
        }
    }

    /// Loads a PDF from disk and resets the viewer and ink state.
    pub fn open_path(&mut self, path: PathBuf, ctx: &egui::Context) {
        match self.load_document(&path) {
            Ok(document) => {
                let page_sizes = document.page_sizes.clone();
                let pdf = Arc::clone(&document.pdf);

                self.state = ViewerState::new(page_sizes);
                self.ink = InkCanvas::new(0);
                self.drag_mode = DragMode::None;
                self.last_pointer = None;
                self.document = Some(document);
                self.textures.clear();
                self.pending = None;
                self.failed = None;
                self.error = None;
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

    fn load_document(&self, path: &Path) -> Result<Document, String> {
        let bytes = fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
        let pdf = PdfDocument::open(bytes).map_err(|err| format!("{}: {err}", path.display()))?;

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

        Ok(Document {
            path: path.to_path_buf(),
            pdf: Arc::new(pdf),
            page_sizes,
        })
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
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if command && ctx.input(|i| i.key_pressed(egui::Key::Z)) {
            if shift {
                self.ink.redo();
            } else {
                self.ink.undo();
            }
        }

        if !command {
            if ctx.input(|i| i.key_pressed(egui::Key::P)) {
                self.ink.set_tool(Tool::Pen);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::H)) {
                self.ink.set_tool(Tool::Highlighter);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::E)) {
                self.ink.set_tool(Tool::Eraser);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::L)) {
                self.ink.set_tool(Tool::Lasso);
            }
        }

        if ctx.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)) {
            self.ink.delete_selection();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.ink.cancel();
            self.ink.clear_selection();
            self.drag_mode = DragMode::None;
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

    /// Floating UI layered over the canvas: error pill, title pill, toolbar.
    fn overlay(&mut self, ctx: &egui::Context) {
        if let Some(error) = self.error.clone() {
            egui::Area::new(egui::Id::new("error"))
                .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 58.0))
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

        let name = self.document.as_ref().map_or_else(
            || "pdfnotes".to_string(),
            |d| {
                d.path.file_name().map_or_else(
                    || d.path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                )
            },
        );
        egui::Area::new(egui::Id::new("doc-title"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 14.0))
            .interactable(false)
            .show(ctx, |ui| {
                theme::pill_frame().show(ui, |ui| {
                    ui.label(egui::RichText::new(name).size(13.0).color(theme::TEXT_WEAK));
                });
            });

        egui::Area::new(egui::Id::new("toolbar"))
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -14.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                theme::toolbar_frame().show(ui, |ui| {
                    self.floating_toolbar(ctx, ui);
                });
            });
    }

    fn floating_toolbar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
        ui.horizontal(|ui| {
            if icons::icon_button(ui, Icon::Open, false, true, "Open a PDF (Cmd/Ctrl+O)") {
                self.open_dialog(ctx);
            }
            toolbar_separator(ui);

            let has_document = self.document.is_some();
            for (icon, tool, hint) in [
                (Icon::Pen, Tool::Pen, "Pen (P)"),
                (Icon::Marker, Tool::Highlighter, "Marker (H)"),
                (Icon::Eraser, Tool::Eraser, "Eraser (E)"),
                (Icon::Lasso, Tool::Lasso, "Lasso (L)"),
            ] {
                if icons::icon_button(ui, icon, self.ink.tool() == tool, has_document, hint) {
                    self.ink.set_tool(tool);
                }
            }
            toolbar_separator(ui);

            for (size, hint) in [
                (StrokeSize::Small, "Small stroke"),
                (StrokeSize::Medium, "Medium stroke"),
                (StrokeSize::Large, "Large stroke"),
            ] {
                if icons::icon_button(
                    ui,
                    Icon::SizeDot(size),
                    self.ink.size() == size,
                    has_document,
                    hint,
                ) {
                    self.ink.set_size(size);
                }
            }
            toolbar_separator(ui);

            if icons::icon_button(
                ui,
                Icon::Undo,
                false,
                has_document && self.ink.can_undo(),
                "Undo (Cmd/Ctrl+Z)",
            ) {
                self.ink.undo();
            }
            if icons::icon_button(
                ui,
                Icon::Redo,
                false,
                has_document && self.ink.can_redo(),
                "Redo (Shift+Cmd/Ctrl+Z)",
            ) {
                self.ink.redo();
            }
            if icons::icon_button(
                ui,
                Icon::Trash,
                false,
                has_document && !self.ink.selection().is_empty(),
                "Delete selection (Del)",
            ) {
                self.ink.delete_selection();
            }
            toolbar_separator(ui);

            if icons::icon_button(ui, Icon::PrevPage, false, has_document, "Previous page (←)") {
                self.state.prev_page();
            }
            ui.label(
                egui::RichText::new(format!(
                    "{} / {}",
                    self.state.current_page() + 1,
                    self.state.page_count()
                ))
                .size(13.0)
                .color(theme::TEXT_WEAK),
            );
            if icons::icon_button(ui, Icon::NextPage, false, has_document, "Next page (→)") {
                self.state.next_page();
            }
            toolbar_separator(ui);

            if icons::icon_button(ui, Icon::Minus, false, has_document, "Zoom out (-)") {
                self.state.zoom_out();
            }
            ui.label(
                egui::RichText::new(format!("{:.0}%", self.state.zoom() * 100.0))
                    .size(13.0)
                    .color(theme::TEXT_WEAK),
            );
            if icons::icon_button(ui, Icon::Plus, false, has_document, "Zoom in (+)") {
                self.state.zoom_in();
            }
            if icons::icon_button(
                ui,
                Icon::FitWidth,
                self.state.is_fit_width(),
                has_document,
                "Fit width (0)",
            ) {
                self.state.fit_width();
            }
            if icons::text_button(ui, "100%", false, has_document, "Actual size (1)") {
                self.state.set_zoom(1.0);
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

        // Zoom with pinch / ctrl+scroll, scroll with the wheel.
        if response.hovered() {
            let (scroll, zoom_delta) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            if (zoom_delta - 1.0).abs() > f32::EPSILON {
                self.state.zoom_by(zoom_delta);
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

        if self.document.is_none() {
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
                    painter.text(
                        page_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("Rendering page {}…", page + 1),
                        egui::FontId::proportional(16.0),
                        theme::TEXT_WEAK,
                    );
                }
            }
            self.paint_ink(&painter, page, page_rect);
        }
    }

    /// Keeps textures for visible pages up to date (one render in flight).
    fn request_renders(&mut self, ctx: &egui::Context, visible: &[usize]) {
        self.textures.retain(|page, _| visible.contains(page));
        if self.document.is_none() || self.pending.is_some() {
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
        if self.document.is_none() {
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
            let local = pos - rect.min;
            if let Some((page, (page_x, page_y))) = self.state.page_at(local.x, local.y)
                && let Some(size) = self.state.page_size(page)
            {
                self.ink.set_page(page);
                self.ink.pointer_down(InkPoint::new(page_x, page_y), size);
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
                        let page = self.ink.page();
                        let local = pos - rect.min;
                        if let (Some((page_x, page_y)), Some(size)) = (
                            self.state.screen_to_page(page, local.x, local.y),
                            self.state.page_size(page),
                        ) {
                            self.ink.pointer_move(InkPoint::new(page_x, page_y), size);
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
                    DragMode::None => {}
                }
            }
        } else if self.drag_mode != DragMode::None {
            if self.drag_mode == DragMode::Ink {
                self.ink.pointer_up();
            }
            self.drag_mode = DragMode::None;
            self.last_pointer = None;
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

        for stroke in self.ink.strokes_on_page(page) {
            paint_stroke(painter, stroke, &to_screen, zoom);
        }

        if page != self.ink.page() {
            return;
        }

        if let Some(active) = self.ink.active_stroke() {
            paint_stroke(painter, active, &to_screen, zoom);
        }

        if !self.ink.selection().is_empty() {
            let selection = self.ink.selection();
            for stroke in self.ink.strokes_on_page(page) {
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

        if let Some(points) = self.ink.lasso_path()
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

        self.overlay(ctx);
    }
}

fn toolbar_separator(ui: &mut egui::Ui) {
    ui.add_space(5.0);
    ui.separator();
    ui.add_space(5.0);
}

fn paint_stroke(
    painter: &egui::Painter,
    stroke: &Stroke,
    to_screen: &impl Fn(&InkPoint) -> egui::Pos2,
    zoom: f32,
) {
    let color = egui::Color32::from_rgba_unmultiplied(
        stroke.style.color.r,
        stroke.style.color.g,
        stroke.style.color.b,
        stroke.style.color.a,
    );
    let width = (stroke.style.width_pt * zoom).max(1.0);
    match stroke.points.as_slice() {
        [] => {}
        [only] => {
            painter.circle_filled(to_screen(only), width / 2.0, color);
        }
        points => {
            let screen_points: Vec<egui::Pos2> = points.iter().map(to_screen).collect();
            painter.add(egui::Shape::line(
                screen_points,
                egui::Stroke::new(width, color),
            ));
        }
    }
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}
