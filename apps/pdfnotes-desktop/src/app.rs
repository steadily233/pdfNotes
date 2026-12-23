//! The desktop preview app: toolbar, canvas, ink tools and input handling.
//!
//! All stateful logic lives in `pdfnotes-viewer` (zoom, pan, navigation,
//! render policy) and `pdfnotes-ink` (strokes, tools, selection, undo). This
//! file only translates egui input into calls on those types and paints the
//! result.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use pdfnotes_core::{PageSize, RenderedPage};
use pdfnotes_ink::{InkCanvas, InkPoint, Stroke, Tool};
use pdfnotes_render::PdfDocument;
use pdfnotes_viewer::{RenderKey, ViewerState, needs_rerender, render_spec_for};

use crate::worker::RenderWorker;

/// Fallback page size shown before a document is opened.
const PLACEHOLDER_PAGE: (f32, f32) = (595.276, 841.89);
const CANVAS_BACKGROUND: egui::Color32 = egui::Color32::from_rgb(0x2b, 0x2d, 0x31);
const SELECTION_COLOR: egui::Color32 = egui::Color32::from_rgb(0x4c, 0x8d, 0xff);
const KEYBOARD_PAN_STEP: f32 = 64.0;

struct Document {
    path: PathBuf,
    pdf: Arc<PdfDocument>,
    page_sizes: Vec<PageSize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DragMode {
    #[default]
    None,
    /// The press started on the page: the active ink tool receives the events.
    Ink,
    /// The press started outside the page: drag pans the view.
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
    texture: Option<egui::TextureHandle>,
    /// Key of the raster currently uploaded as `texture`.
    shown: Option<RenderKey>,
    /// Key that the worker is currently rendering (if any).
    pending: Option<RenderKey>,
    last_request_id: u64,
    error: Option<String>,
    initial_path: Option<PathBuf>,
}

impl PreviewApp {
    /// Creates the app and opens `initial_path`, if given.
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        let page = PageSize::new(PLACEHOLDER_PAGE.0, PLACEHOLDER_PAGE.1)
            .unwrap_or_else(|_| unreachable!("placeholder page size is valid"));
        let mut app = Self {
            document: None,
            state: ViewerState::new(1, page),
            ink: InkCanvas::new(0),
            drag_mode: DragMode::None,
            last_pointer: None,
            worker: None,
            texture: None,
            shown: None,
            pending: None,
            last_request_id: 0,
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
                let page_size = document.page_sizes[0];
                let page_count = document.page_sizes.len();
                let pdf = Arc::clone(&document.pdf);

                self.state = ViewerState::new(page_count, page_size);
                self.ink = InkCanvas::new(0);
                self.drag_mode = DragMode::None;
                self.last_pointer = None;
                self.document = Some(document);
                self.texture = None;
                self.shown = None;
                self.pending = None;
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

    /// Applies a page change to the viewer's page size and the ink canvas.
    fn sync_page(&mut self) {
        let page = self.state.page();
        if let Some(document) = &self.document {
            let size = document.page_sizes[page];
            self.state.set_page_size(size);
        }
        self.ink.set_page(page);
        self.drag_mode = DragMode::None;
        self.last_pointer = None;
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
            if done.id != self.last_request_id {
                continue; // stale request; a newer one is in flight
            }
            self.pending = None;
            match done.result {
                Ok(page) => {
                    self.upload_texture(ctx, &page);
                    self.shown = Some(done.key);
                    self.error = None;
                }
                Err(err) => self.error = Some(err.to_string()),
            }
        }
    }

    fn upload_texture(&mut self, ctx: &egui::Context, page: &RenderedPage) {
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [page.width() as usize, page.height() as usize],
            page.rgba(),
        );
        self.texture = Some(ctx.load_texture("pdf-page", image, egui::TextureOptions::LINEAR));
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
            self.sync_page();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::PageUp)) {
            self.state.prev_page();
            self.sync_page();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Home)) {
            self.state.goto_page(0);
            self.sync_page();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::End)) {
            let last = self.state.page_count() - 1;
            self.state.goto_page(last);
            self.sync_page();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
            self.state.pan_by(0.0, KEYBOARD_PAN_STEP);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            self.state.pan_by(0.0, -KEYBOARD_PAN_STEP);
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

    fn toolbar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui
                .button("Open…")
                .on_hover_text("Open a PDF (Cmd/Ctrl+O)")
                .clicked()
            {
                self.open_dialog(ctx);
            }
            ui.separator();

            let has_document = self.document.is_some();
            ui.add_enabled_ui(has_document, |ui| {
                if ui.button("◀").on_hover_text("Previous page (←)").clicked() {
                    self.state.prev_page();
                    self.sync_page();
                }
                ui.label(format!(
                    "Page {} / {}",
                    self.state.page() + 1,
                    self.state.page_count()
                ));
                if ui.button("▶").on_hover_text("Next page (→)").clicked() {
                    self.state.next_page();
                    self.sync_page();
                }
                ui.separator();

                if ui.button("−").on_hover_text("Zoom out (-)").clicked() {
                    self.state.zoom_out();
                }
                ui.label(format!("{:.0}%", self.state.zoom() * 100.0));
                if ui.button("+").on_hover_text("Zoom in (+)").clicked() {
                    self.state.zoom_in();
                }
                if ui
                    .button("Fit width")
                    .on_hover_text("Fit page width (0)")
                    .clicked()
                {
                    self.state.fit_width();
                }
                if ui.button("100%").on_hover_text("Actual size (1)").clicked() {
                    self.state.set_zoom(1.0);
                }
                ui.separator();

                self.tool_buttons(ui);
                ui.separator();

                if ui
                    .add_enabled(self.ink.can_undo(), egui::Button::new("Undo"))
                    .on_hover_text("Undo (Cmd/Ctrl+Z)")
                    .clicked()
                {
                    self.ink.undo();
                }
                if ui
                    .add_enabled(self.ink.can_redo(), egui::Button::new("Redo"))
                    .on_hover_text("Redo (Shift+Cmd/Ctrl+Z)")
                    .clicked()
                {
                    self.ink.redo();
                }
                if ui
                    .add_enabled(
                        !self.ink.selection().is_empty(),
                        egui::Button::new("Delete"),
                    )
                    .on_hover_text("Delete selection (Del)")
                    .clicked()
                {
                    self.ink.delete_selection();
                }
                if !self.ink.selection().is_empty() {
                    ui.label(format!("{} selected", self.ink.selection().len()));
                }
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let name = self.document.as_ref().map_or_else(
                    || "no document".to_string(),
                    |d| {
                        d.path.file_name().map_or_else(
                            || d.path.display().to_string(),
                            |n| n.to_string_lossy().into_owned(),
                        )
                    },
                );
                ui.label(egui::RichText::new(name).weak());
            });
        });
    }

    fn tool_buttons(&mut self, ui: &mut egui::Ui) {
        let current = self.ink.tool();
        let mut chosen = current;
        for (tool, label, hint) in [
            (Tool::Pen, "Pen", "Draw with the pen (P)"),
            (Tool::Highlighter, "Marker", "Highlight with the marker (H)"),
            (Tool::Eraser, "Eraser", "Erase whole strokes (E)"),
            (Tool::Lasso, "Lasso", "Select and move strokes (L)"),
        ] {
            if ui
                .selectable_label(current == tool, label)
                .on_hover_text(hint)
                .clicked()
            {
                chosen = tool;
            }
        }
        if chosen != current {
            self.ink.set_tool(chosen);
        }
    }

    fn canvas(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let (rect, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }

        self.state.set_viewport_size(rect.width(), rect.height());

        // Zoom with pinch / ctrl+scroll, pan with scroll.
        if response.hovered() {
            let (scroll, zoom_delta) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            if (zoom_delta - 1.0).abs() > f32::EPSILON {
                self.state.zoom_by(zoom_delta);
            } else if scroll != egui::Vec2::ZERO {
                self.state.pan_by(scroll.x, scroll.y);
            }
        }

        self.handle_pointer(ui, rect);

        // Decide which raster is needed for the current zoom and device scale.
        if self.document.is_some() {
            let wanted = RenderKey {
                page: self.state.page(),
                spec: render_spec_for(self.state.zoom(), ctx.pixels_per_point()),
            };
            if needs_rerender(self.shown, wanted) && self.pending != Some(wanted) {
                self.last_request_id += 1;
                let submitted = self
                    .worker
                    .as_ref()
                    .is_some_and(|worker| worker.submit(self.last_request_id, wanted));
                if submitted {
                    self.pending = Some(wanted);
                } else {
                    self.error = Some("render worker is not running".to_string());
                }
            }
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, egui::CornerRadius::ZERO, CANVAS_BACKGROUND);

        if self.document.is_none() {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Open a PDF with “Open…” or drop a file here",
                egui::FontId::proportional(18.0),
                egui::Color32::from_gray(180),
            );
            return;
        }

        let (content_width, content_height) = self.state.content_size();
        let (pan_x, pan_y) = self.state.pan();
        let image_rect = egui::Rect::from_center_size(
            rect.center() + egui::vec2(pan_x, pan_y),
            egui::vec2(content_width, content_height),
        );

        let page_shown = self.shown.is_some_and(|key| key.page == self.state.page());
        if let (Some(texture), true) = (&self.texture, page_shown) {
            painter.image(
                texture.id(),
                image_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("Rendering page {}…", self.state.page() + 1),
                egui::FontId::proportional(16.0),
                egui::Color32::from_gray(180),
            );
        }

        self.paint_ink(&painter, image_rect);
    }

    /// Translates pointer input into ink tool calls, or pans when the drag
    /// started outside the page.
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
            && let Some(pos) = pos
            && rect.contains(pos)
        {
            let point = self.screen_to_page(rect, pos);
            if is_on_page(point, self.state.page_size()) {
                self.ink.pointer_down(point, self.state.page_size());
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
                        let point = self.screen_to_page(rect, pos);
                        self.ink.pointer_move(point, self.state.page_size());
                    }
                    DragMode::Pan => {
                        if let Some(last) = self.last_pointer {
                            let delta = pos - last;
                            self.state.pan_by(delta.x, delta.y);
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

    fn screen_to_page(&self, canvas_rect: egui::Rect, pos: egui::Pos2) -> InkPoint {
        let local = pos - canvas_rect.min;
        let (x, y) = self.state.screen_to_page(local.x, local.y);
        InkPoint::new(x, y)
    }

    fn paint_ink(&self, painter: &egui::Painter, image_rect: egui::Rect) {
        let page_width = self.state.page_size().width_pt().max(f32::EPSILON);
        let zoom = image_rect.width() / page_width;
        let to_screen = |point: &InkPoint| -> egui::Pos2 {
            egui::pos2(
                image_rect.min.x + point.x * zoom,
                image_rect.min.y + point.y * zoom,
            )
        };
        let page = self.state.page();

        for stroke in self.ink.strokes_on_page(page) {
            paint_stroke(painter, stroke, &to_screen, zoom);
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
                    egui::Stroke::new(1.5, SELECTION_COLOR),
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
                egui::Stroke::new(1.5, SELECTION_COLOR),
            ));
        }
    }
}

impl eframe::App for PreviewApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_dropped_files(ctx);
        self.handle_shortcuts(ctx);
        self.poll_worker(ctx);

        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.add_space(4.0);
            self.toolbar(ctx, ui);
            ui.add_space(4.0);
        });

        if let Some(error) = self.error.clone() {
            egui::TopBottomPanel::bottom("error").show(ctx, |ui| {
                ui.colored_label(egui::Color32::from_rgb(0xff, 0x6b, 0x6b), error);
            });
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                self.canvas(ctx, ui);
            });
    }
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

fn is_on_page(point: InkPoint, page: PageSize) -> bool {
    point.x >= 0.0 && point.y >= 0.0 && point.x <= page.width_pt() && point.y <= page.height_pt()
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}
