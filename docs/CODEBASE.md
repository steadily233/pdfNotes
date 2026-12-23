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

Milestone **M0 (preview)** is done: a headless CLI that renders PDF pages to PNG plus a
desktop preview GUI, so the rendering core can be verified before any mobile UI exists.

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
  pdfnotes-viewer/             headless view-model: navigation, zoom, pan, render policy
    src/state.rs               ViewerState
    src/policy.rs              RenderKey, dpi_for_zoom, render_spec_for, needs_rerender
  pdfnotes-testkit/            test-only PDF builder (not published)
    src/pdf_builder.rs         PdfBuilder / PageSpec / Rotation
apps/
  pdfnotes-desktop/            eframe/egui preview GUI (binary `pdfnotes-desktop`)
    src/app.rs                 PreviewApp: toolbar, canvas, input -> ViewerState
    src/worker.rs              background render thread (mpsc, drops stale jobs)
    src/main.rs                window setup, optional `[file.pdf]` argument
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

`pdfnotes-viewer` (no GUI deps):
- `ViewerState::new(page_count, PageSize)` — page (0-based), zoom mode (FitWidth default), pan.
  `set_page_size`, `set_viewport_size`, `zoom()` (logical px per pt), `is_fit_width()`,
  `content_size()`, `pan()`, `next_page()`, `prev_page()`, `goto_page(0)`, `zoom_in()`,
  `zoom_out()`, `zoom_by(factor)`, `set_zoom(zoom)` (clamped to `MIN_ZOOM=0.1..=MAX_ZOOM=8`),
  `fit_width()`, `pan_by(dx, dy)`. Pan = offset of page centre from viewport centre, clamped.
  Changing pages resets pan; manual zoom survives viewport resizes.
- `RenderKey { page, spec }`, `dpi_for_zoom(zoom, pixels_per_point)` (=`zoom*ppp*72`, clamped to
  18..600, raised to next multiple of `DPI_STEP=4`), `render_spec_for(..)`,
  `needs_rerender(current, wanted)` (true on page change or >5 % dpi deviation).

`pdfnotes-desktop` (binary, GUI only — logic lives in `pdfnotes-viewer`):
- `pdfnotes-desktop [file.pdf]`. Open: toolbar / Cmd+O / drag-and-drop. Keys: ←/→/PgUp/PgDn page,
  Home/End first/last, ↑/↓ pan, +/- zoom, 0 fit width, 1 actual size, Cmd+Q quit.
  Mouse: scroll pan, pinch/Ctrl+scroll zoom, drag pan.
- `PreviewApp` owns `ViewerState`, `Arc<PdfDocument>`, one `TextureHandle` (`shown: RenderKey`),
  `pending: Option<RenderKey>` and `last_request_id`. Flow per frame: poll worker results →
  upload texture if id is current → in canvas compute `RenderKey{page, render_spec_for(zoom, ppp)}`
  → if `needs_rerender(shown, wanted)` and not already pending, submit to `RenderWorker`.
  Worker skips stale queued jobs and calls `ctx.request_repaint()` when done.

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
cargo test --workspace                 # all tests (currently 85)
cargo clippy --workspace --all-targets # must be clean
cargo fmt --all
cargo run -p pdfnotes-preview -- info path/to/file.pdf
cargo run -p pdfnotes-preview -- render path/to/file.pdf --page 1 --dpi 144 --out page1.png
cargo run -p pdfnotes-preview -- render path/to/file.pdf --all --dpi 96
cargo run -p pdfnotes-desktop -- path/to/file.pdf   # desktop preview GUI
```

## 6. Decisions & rationale

- **hayro 0.10** as rasterizer: pure Rust (CPU, via `vello_cpu`), MIT/Apache, no native lib, no GPU, builds everywhere -> the Mac-only developer can test the exact code that ships to mobile. Re-exported types (`hayro::kurbo`, `hayro::vello_cpu::peniko`) will also be reused for the ink layer, so page and strokes share one geometry stack.
- `RenderSpec::pixel_size` **truncates** (not rounds) so it matches hayro's `(size * scale) as u16`; a test pins the contract.
- PNG encode/decode lives in `preview`, not `core`/`render`, to keep those dependency-light.
- `RenderedPage` uses straight (non-premultiplied) RGBA; screenshots/goldens compare directly.
- **Desktop GUI**: `eframe = "0.33"` (classic `App::update` + panel API). Newer eframe (0.34+) requires
  rustc 1.95 and changed the App/panel API; the toolchain here is 1.94. `rfd` for the native file dialog.
- The egui app is a thin shell: all viewer logic is unit-tested in `pdfnotes-viewer`, so GUI code
  stays untested-but-trivial. Rendering happens off the UI thread; stale rasters are shown scaled
  until the sharp one arrives.

## 7. Known limits / edge cases

- Sub-pixel pages (e.g. 0.5 pt at 18 dpi) rasterize to 0 px in hayro and are rejected with `InvalidSpec`.
- Encrypted PDFs: `InvalidPdf` (no password API yet).
- `render_page` rebuilds its `RenderCache` each call (fine for CLI; add a cache handle when the mobile canvas needs repeated renders).
- No font fallback assets beyond hayro's built-in standard fonts (`InterpreterSettings::default()`).

## 8. Roadmap (next steps in order)

1. **M0b**: verify real-world PDFs (rendered demo: `logicnotes.pdf` -> 992x1403 at 120 dpi). Possibly golden-image tests + large-file timing.
2. **M1 PDF write path** (`pdfnotes-pdf`, `lopdf`): read/append `/Ink` annotations + `/AP` appearance streams + `/PieceInfo` private stroke data + `/OC` layer; incremental save; compacting rewrite. Roundtrip + interop tests (Preview/Acrobat/Chrome).
3. **M1b**: verify `pdfnotes-desktop` UX on real PDFs (zoom anchor at cursor, continuous scroll, page thumbnails).
4. **M2 Canvas/Ink**: stroke model, wgpu/vello overlay, input pipeline, undo/redo (reuse `ViewerState` + `hayro::kurbo`).
5. **M3 Shells**: `notes-ffi` (UniFFI) + SwiftUI/Compose apps (library = file list, import via Files/SAF, toolbar presets).
6. **M4 Hardening / release**.
