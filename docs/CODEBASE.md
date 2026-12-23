# pdfnotes — Codebase Guide

> Read this file first. It is the map; read only the files you actually need.

## 1. What this is

A lightweight GoodNotes-style PDF annotation app (Rust, Android + iOS).

**Hard constraints (do not violate):**

1. **PDF is the only file format.** No sidecar files, no database, no custom container. Annotations live *inside* the PDF (separate annotation layer, see roadmap).
2. **Rust core, thin native shells.** UI is native per platform (SwiftUI / Compose); all logic lives in Rust crates.
3. **Portable pure Rust.** No `unsafe` (workspace lint `unsafe_code = "forbid"`), no native/GPU-only dependencies in core/render. Must build on macOS, Linux, Windows, Android, iOS. The developer only has a Mac, so: everything testable headlessly on the Mac.
4. **Minimal feature set.** No sync, accounts, OCR, audio, stickers, templates, folders. If a feature cannot be expressed in a PDF, it does not exist.

## 2. Current state

Milestone **M0 (preview spike)** is done: a headless CLI that renders PDF pages to PNG,
so the rendering core can be verified before any mobile UI exists.

Workspace layout:

```
Cargo.toml                     workspace: members=crates/*, shared lints + deps
crates/
  pdfnotes-core/               value types, errors (no I/O, no PDF code)
    src/{lib,error,geometry,render}.rs
  pdfnotes-render/             PDF backend (wraps `hayro`, pure Rust rasterizer)
    src/{lib,document}.rs      -> PdfDocument
  pdfnotes-preview/            preview CLI (binary `pdfnotes-preview`)
    src/cli.rs                 clap types (Cli, Command, RenderArgs)
    src/ops.rs                 file-level ops, 1-based page numbers
    src/png_encode.rs          encode/decode/write PNG (png crate)
    src/lib.rs, main.rs        run(Cli) + thin binary
  pdfnotes-testkit/            test-only PDF builder (not published)
    src/pdf_builder.rs         PdfBuilder / PageSpec / Rotation
docs/CODEBASE.md               this file
```

Tests live in `crates/*/tests/` (integration-style, public API only):
`core_types.rs`, `render_document.rs`, `preview_cli.rs`, `ops.rs`, `png_encode.rs`, `pdf_builder.rs`.

## 3. Public API (what to call)

`pdfnotes-core` — re-exported at crate root:
- `Error`, `Result<T>` (`error.rs`): `InvalidPdf`, `PageOutOfRange{requested,count}`, `InvalidSpec`, `Render`, `Encode`, `Io`.
- `PageSize::new(w_pt, h_pt)` — points, positive+finite, rotated as displayed.
- `RenderSpec::new(dpi)` — 18..=600 dpi; `.scale()` = dpi/72; `.pixel_size(PageSize)` truncates and clamps to >=1 px, rejects >16 384 px side or >32M px. `DEFAULT_DPI = 144`.
- `PixelSize { width, height }`, `RenderedPage { rgba (straight RGBA8, row-major, top-left), pixel(x,y) }`.

`pdfnotes-render`:
- `PdfDocument::open(Vec<u8>)`, `.page_count()`, `.page_size(index0)`, `.render_page(index0, RenderSpec) -> RenderedPage`.
  Send+Sync; each render allocates its own scratch cache. White background, alpha always 255.

`pdfnotes-preview`:
- `run(Cli) -> Result<()>` (prints to stdout).
- `ops::{document_info, format_info, render_page, render_all_pages, default_page_output, default_all_output_dir, format_summary}` — **1-based** page numbers, plain paths.
- `png_encode::{encode_png, decode_png, write_png}` — `write_png` creates parent dirs.
- CLI: `pdfnotes-preview info <pdf>` and `pdfnotes-preview render <pdf> (--page N | --all) [--dpi D] [--out PATH]`.
  Default outputs: `<dir>/<stem>-page<N>.png`; `--all` -> `<dir>/<stem>-pages/<stem>-page<N>.png`.

`pdfnotes-testkit` (dev only): `PdfBuilder::new().page(PageSpec::with_content(w_pt, h_pt, stream).rotate(Rotation::Clockwise90)).build() -> Vec<u8>`.
Object numbering: 1 catalog, 2 pages, page i = `3+2i`, its content = `4+2i`. Empty builder yields one blank 595x842 page.

## 4. Conventions

- **TDD**: write the test in `crates/<crate>/tests/` first, see it fail, then implement. Every behaviour in code has a named test.
- **Layers**: value types in `core` (no deps besides `thiserror`), PDF access in `render`, files/CLI in `preview`. Nothing platform-specific anywhere.
- **Page numbers**: `PdfDocument` = 0-based indices; `preview::ops`/CLI = 1-based, validated before calling render.
- **Errors**: always `pdfnotes_core::Error` via `Result<T>`; no `unwrap`/`expect` in `src/` (tests use them freely). "FFI-ready": flat enum, string payloads.
- **Docs**: crate-level `//!` + doc comments on every public item (`missing_docs = "warn"`). Update this file when adding a crate, changing a public API or a convention.
- **Lints**: `cargo clippy --workspace --all-targets` must be warning-free; `unsafe_code` forbidden.
- **Fixture data**: never commit binary PDFs; build them with `pdfnotes-testkit`.

## 5. Commands

```sh
cargo test --workspace                 # all tests (currently 58)
cargo clippy --workspace --all-targets # must be clean
cargo fmt --all
cargo run -p pdfnotes-preview -- info path/to/file.pdf
cargo run -p pdfnotes-preview -- render path/to/file.pdf --page 1 --dpi 144 --out page1.png
cargo run -p pdfnotes-preview -- render path/to/file.pdf --all --dpi 96
```

## 6. Decisions & rationale

- **hayro 0.10** as rasterizer: pure Rust (CPU, via `vello_cpu`), MIT/Apache, no native lib, no GPU, builds everywhere -> the Mac-only developer can test the exact code that ships to mobile. Re-exported types (`hayro::kurbo`, `hayro::vello_cpu::peniko`) will also be reused for the ink layer, so page and strokes share one geometry stack.
- `RenderSpec::pixel_size` **truncates** (not rounds) so it matches hayro's `(size * scale) as u16`; a test pins the contract.
- PNG encode/decode lives in `preview`, not `core`/`render`, to keep those dependency-light.
- `RenderedPage` uses straight (non-premultiplied) RGBA; screenshots/goldens compare directly.

## 7. Known limits / edge cases

- Sub-pixel pages (e.g. 0.5 pt at 18 dpi) rasterize to 0 px in hayro and are rejected with `InvalidSpec`.
- Encrypted PDFs: `InvalidPdf` (no password API yet).
- `render_page` rebuilds its `RenderCache` each call (fine for CLI; add a cache handle when the mobile canvas needs repeated renders).
- No font fallback assets beyond hayro's built-in standard fonts (`InterpreterSettings::default()`).

## 8. Roadmap (next steps in order)

1. **M0b**: verify real-world PDFs (rendered demo: `logicnotes.pdf` -> 992x1403 at 120 dpi). Possibly golden-image tests + large-file timing.
2. **M1 PDF write path** (`pdfnotes-pdf`, `lopdf`): read/append `/Ink` annotations + `/AP` appearance streams + `/PieceInfo` private stroke data + `/OC` layer; incremental save; compacting rewrite. Roundtrip + interop tests (Preview/Acrobat/Chrome).
3. **M2 Canvas**: tile cache, zoom/pan, wgpu overlay for strokes, input pipeline, undo/redo.
4. **M3 Shells**: `notes-ffi` (UniFFI) + SwiftUI/Compose apps (library = file list, import via Files/SAF, toolbar presets).
5. **M4 Hardening / release**.
