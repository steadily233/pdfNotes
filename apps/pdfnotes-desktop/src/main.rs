//! Desktop preview GUI for pdfnotes (`pdfnotes-desktop`).
//!
//! Usage: `pdfnotes-desktop [file.pdf]`
//!
//! Tools: P pen, H marker, E eraser, L lasso. Lasso selects strokes; drag a
//! selected stroke to move it, Delete/Backspace removes the selection, Esc
//! cancels/deselects. Cmd/Ctrl+Z undoes, Shift+Cmd/Ctrl+Z redoes.
//! Navigation: ←/→ or PgUp/PgDn page, ↑/↓ pan when zoomed, +/- zoom, 0 fit
//! width, 1 actual size, Cmd/Ctrl+O open, Cmd/Ctrl+Q quit. Drag a PDF onto the
//! window to open it. Mouse: scroll pans, pinch or Ctrl+scroll zooms, dragging
//! on the page draws/erases/selects, dragging on the grey margin pans.

mod app;
mod worker;

use std::path::PathBuf;

use eframe::egui;

fn main() -> eframe::Result {
    let initial_path = std::env::args_os().nth(1).map(PathBuf::from);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("pdfnotes")
            .with_inner_size([1100.0, 900.0])
            .with_min_inner_size([640.0, 480.0]),
        ..Default::default()
    };

    eframe::run_native(
        "pdfnotes",
        options,
        Box::new(move |cc| Ok(Box::new(app::PreviewApp::new(cc, initial_path.clone())))),
    )
}
