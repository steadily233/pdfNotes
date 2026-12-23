# pdfnotes

Lightweight GoodNotes-style PDF annotation app in Rust (Android + iOS), without
the feature bloat. PDF is the only file format; annotations live in a separate
layer inside the PDF.

Current milestone: **headless preview** — render PDF pages to PNG so the
rendering core can be tested on any desktop OS before the mobile UI exists.

## Quick start

```sh
cargo test --workspace

# inspect a PDF
cargo run -p pdfnotes-preview -- info path/to/file.pdf

# render one page
cargo run -p pdfnotes-preview -- render path/to/file.pdf --page 1 --dpi 144 --out page1.png

# render all pages into ./file-pages/
cargo run -p pdfnotes-preview -- render path/to/file.pdf --all --dpi 96
```

## Layout

| Crate | Purpose |
|---|---|
| `pdfnotes-core` | domain value types (`PageSize`, `RenderSpec`, `RenderedPage`, `Error`) |
| `pdfnotes-render` | pure-Rust PDF rasterizer (`hayro`) behind a small `PdfDocument` API |
| `pdfnotes-preview` | preview CLI + PNG encoding |
| `pdfnotes-testkit` | test-only PDF fixture builder |

Architecture, conventions and roadmap: [`docs/CODEBASE.md`](docs/CODEBASE.md).
