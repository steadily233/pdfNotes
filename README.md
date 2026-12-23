# pdfnotes

Lightweight GoodNotes-style PDF annotation app in Rust (Android + iOS), without
the feature bloat. PDF is the only file format; annotations live in a separate
layer inside the PDF.

Current milestone: **preview** — a headless PNG renderer plus a desktop GUI
(eframe/egui) to open a PDF, page through it, zoom and pan. Works on macOS, Linux
and Windows; the rendering core is portable Rust and shared with the future
mobile shells.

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

GUI controls: `←/→`/`PgUp`/`PgDn` pages, `Home`/`End` first/last, `↑/↓` pan, `+`/`-` zoom,
`0` fit width, `1` 100 %, `Cmd/Ctrl+O` open, `Cmd/Ctrl+Q` quit; mouse scroll pans,
pinch/`Ctrl`+scroll zooms, dragging pans; PDFs can also be dropped onto the window.

## Layout

| Crate | Purpose |
|---|---|
| `pdfnotes-core` | domain value types (`PageSize`, `RenderSpec`, `RenderedPage`, `Error`) |
| `pdfnotes-render` | pure-Rust PDF rasterizer (`hayro`) behind a small `PdfDocument` API |
| `pdfnotes-preview` | preview CLI + PNG encoding |
| `pdfnotes-viewer` | headless viewer view-model (navigation, zoom, pan, render policy) |
| `pdfnotes-testkit` | test-only PDF fixture builder |
| `apps/pdfnotes-desktop` | desktop preview GUI (`eframe`/`egui`) |

Architecture, conventions and roadmap: [`docs/CODEBASE.md`](docs/CODEBASE.md).
