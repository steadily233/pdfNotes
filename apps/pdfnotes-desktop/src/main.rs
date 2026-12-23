//! Desktop preview GUI for pdfnotes (`pdfnotes-desktop`).
//!
//! Usage: `pdfnotes-desktop [file.pdf]`
//!
//! The document scrolls continuously (all pages in one vertical column).
//! Tools: P pen, H marker, E eraser, L lasso. Pen/marker come in three sizes
//! (toolbar S/M/L). Strokes are stabilized while drawing and smoothed on
//! commit. Lasso selects strokes; drag a selected stroke to move it,
//! Delete/Backspace removes the selection, Esc cancels/deselects. Cmd/Ctrl+Z
//! undoes, Shift+Cmd/Ctrl+Z redoes.
//! Navigation: ↑/↓ scroll, ←/→ or PgUp/PgDn page, Home/End first/last page,
//! +/- zoom (anchored at the viewport centre), 0 fit width, 1 actual size,
//! Cmd/Ctrl+O open, Cmd/Ctrl+S save, Cmd/Ctrl+Q quit. Drag a PDF onto the
//! window to open it.
//! Persistence: strokes are stored inside the PDF as native `/Ink`
//! annotations (`pdfnotes-pdf`). Opening a PDF loads its ink; after each
//! gesture the session autosaves (300 ms debounce) and Cmd/Ctrl+S saves
//! immediately; closing the window flushes pending edits. No sidecar files.
//! Mouse: wheel scrolls, pinch/Ctrl+scroll zooms, dragging on a page
//! draws/erases/selects, dragging on the grey margin pans.

mod app;
mod icons;
mod theme;
mod worker;

use std::path::PathBuf;

use eframe::egui;

fn main() -> eframe::Result {
    let initial_path = std::env::args_os().nth(1).map(PathBuf::from);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("pdfnotes")
            .with_inner_size([1100.0, 900.0])
            .with_min_inner_size([1000.0, 640.0]),
        ..Default::default()
    };

    eframe::run_native(
        "pdfnotes",
        options,
        Box::new(move |cc| Ok(Box::new(app::PreviewApp::new(cc, initial_path.clone())))),
    )
}
