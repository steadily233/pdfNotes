# pdfnotes

Lightweight GoodNotes-style PDF annotation app in Rust (Android + iOS), without
the feature bloat. PDF is the only file format; annotations live in a separate
layer inside the PDF.

Current milestone: **preview + ink tools + PDF persistence** — a headless PNG renderer
plus a desktop GUI (eframe/egui) to open a PDF, page through it, zoom and pan, and
annotate it with pen, highlighter, eraser and lasso. Strokes are saved back into the
same PDF as native `/Ink` annotations (with `/AP` appearance streams so other viewers
show them; no sidecar files). Works on macOS, Linux and Windows; the core crates are
portable Rust shared with the future mobile shells.

## Download (Windows)

The Windows build is published as a GitHub release asset:
**[pdfnotes-desktop-windows-x64.exe (v0.1.0)](https://github.com/steadily233/pdfNotes/releases/download/v0.1.0/pdfnotes-desktop-windows-x64.exe)**
(SHA-256 `a5c20c95ddcd8aabdf106ca0c1742ff5e75eeb4718fe01c4551d5d2ec7646803`). The repository is
private, so sign in to GitHub to download. The exe is unsigned; if SmartScreen/Defender warns,
choose "More info → Run anyway".

## Quick start

```sh
cargo test --workspace

# inspect a PDF
cargo run -p pdfnotes-preview -- info path/to/file.pdf

# render one page
cargo run -p pdfnotes-preview -- render path/to/file.pdf --page 1 --dpi 144 --out page1.png

# render all pages into ./file-pages/
cargo run -p pdfnotes-preview -- render path/to/file.pdf --all --dpi 96

# desktop preview GUI
cargo run -p pdfnotes-desktop -- path/to/file.pdf
```

The desktop GUI follows a clean GoodNotes-like look: a light canvas with floating pages
and one rounded floating toolbar at the top with minimalist icons (open, pen, marker,
eraser, lasso, three sizes, colour swatches, undo/redo/delete, add page, settings, page
indicator). Settings (stabiliser strength, split eraser) and "add page" (blank or 5 mm grid)
live in small popovers under the toolbar; zooming works with pinch/Ctrl+scroll at the cursor.
Every document opens in a **tab** (tab strip under the toolbar), and the **split-screen**
toggle shows two documents side by side. The notebook button creates a new A4 PDF in one of the page templates
(Blank, Grid, Ruled, Dotted, Isometric, Hexagonal) via a save dialog — no existing PDF needed. Strokes are rendered with a
GoodNotes-style ink engine: Catmull-Rom smoothed centerlines, near-constant ballpoint width
with gentle touch-down/lift-off taper, real stylus pressure when available, constant-width
highlighter, round caps. Committed ink is rasterized into a per-page texture (vello_cpu)
with incremental dirty-region updates so drawing stays smooth regardless of stroke count.

GUI controls: the document scrolls continuously through all pages. Tools `P` pen,
`F` fineliner, `H` marker, `E` eraser, `L` lasso, `S` shape; pen/marker have three sizes
(toolbar S/M/L dots); strokes are stabilized while drawing and smoothed on commit.
Lasso selects strokes, drag a selected stroke to move it, the corner handle scales it,
the ring handle above the selection rotates it, `Del`/`Backspace` deletes the selection,
`Esc` cancels/deselects, `Cmd/Ctrl+Z` undo, `Shift+Cmd/Ctrl+Z` redo. Page management:
Settings → Delete page, Move up / Move down (also ↑ ↓ ✕ on the sidebar rows).
Navigation: `↑/↓` scroll, `←/→`/`PgUp`/`PgDn` pages, `Home`/`End` first/last, `G` page
jump, `+`/`-` zoom, `0` fit width, `1` 100 %, `Cmd/Ctrl+O` open, `Cmd/Ctrl+Q` quit.
Mouse: wheel scrolls, pinch/`Ctrl`+scroll zooms, dragging on a page draws/erases/selects,
dragging on the grey margin pans; PDFs can also be dropped onto the window. Annotations
are saved inside the PDF (Cmd/Ctrl+S, autosave 15 s after the last edit, on quit/close).

## Layout

| Crate | Purpose |
|---|---|
| `pdfnotes-core` | domain value types (`PageSize`, `RenderSpec`, `RenderedPage`, `Error`) |
| `pdfnotes-render` | pure-Rust PDF rasterizer (`hayro`) behind a small `PdfDocument` API |
| `pdfnotes-preview` | preview CLI + PNG encoding |
| `pdfnotes-viewer` | headless viewer view-model (navigation, zoom, pan, projection, render policy) |
| `pdfnotes-ink` | ink model + tool state machine (pen, highlighter, eraser, lasso, undo) |
| `pdfnotes-pdf` | native `/Ink` annotation writer/reader (`lopdf`): appearances, `/PieceInfo`, `/OC` layer, incremental + compacting save |
| `pdfnotes-session` | headless document session: load annotations, dirty tracking, debounced autosave, atomic save to the same PDF |
| `pdfnotes-testkit` | test-only PDF fixture builder |
| `apps/pdfnotes-desktop` | desktop preview GUI (`eframe`/`egui`) |

Start here for the current state and next steps: [`HANDOVER.md`](HANDOVER.md).
Architecture, conventions and API map: [`docs/CODEBASE.md`](docs/CODEBASE.md).
