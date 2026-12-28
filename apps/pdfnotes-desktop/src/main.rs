//! Desktop preview GUI for pdfnotes (`pdfnotes-desktop`).
//!
//! Usage: `pdfnotes-desktop [file.pdf]`
//!
//! Every opened PDF or newly created notebook lives in a tab in the docked tab
//! bar at the very top of the window (the toolbar floats below it; close tabs
//! with × or Cmd/Ctrl+W). The split-screen button shows two
//! documents side by side; each pane has its own scroll/zoom camera, and
//! clicking a pane focuses it for the toolbar and shortcuts. The notebook
//! button creates a new blank or squared (5 mm grid) A4 PDF via a save dialog.
//!
//! The document scrolls continuously (all pages in one vertical column).
//! Tools: P pen, H marker, E eraser, L lasso (toolbar S/M/L sizes and colour
//! swatches). Strokes are stabilized while drawing and smoothed on commit.
//! Lasso selects strokes; drag a selected stroke to move it, drag the corner
//! handle to scale it, Delete/Backspace removes the selection, Esc
//! cancels/deselects. Cmd/Ctrl+Z undoes, Shift+Cmd/Ctrl+Z redoes, Cmd/Ctrl+S
//! saves all tabs (autosave after each edit; nothing is written on close).
//! Navigation: ↑/↓ scroll, ←/→ or PgUp/PgDn page, Home/End first/last page,
//! G or clicking the page indicator jumps to a page, +/- zoom (anchored at the
//! cursor), 0 fit width, 1 actual size, Cmd/Ctrl+O open, Cmd/Ctrl+Q quit.
//! Drag a PDF onto the window to open it. Mouse: wheel scrolls, Shift+wheel
//! pans horizontally, pinch/Ctrl+scroll zooms, dragging on a page
//! draws/erases/selects, dragging on the grey margin pans.

// Windows: build as a GUI app (no console window flashing up when launched
// from Explorer). Ignored on all other platforms.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod icons;
mod image_decode;
mod ink_layer;
mod prefs;
mod save_worker;
mod theme;
mod thumbnails;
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
