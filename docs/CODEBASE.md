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
desktop preview GUI. **M2 (ink tools)** is partly done: pen, highlighter, object eraser and
lasso (select/move/delete) with undo/redo work in the desktop app. **M1 (PDF write path)**
is done in the `pdfnotes-pdf` crate: strokes are written into the PDF as native `/Ink`
annotations (with `/AP` appearance stream, `/PieceInfo` private payload, `/OC` layer) and
read back; desktop persistence is the next step.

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
  pdfnotes-viewer/             headless view-model: continuous vertical scroll, zoom, projection, render policy
    src/state.rs               ViewerState (page stack, scroll, zoom anchor, page_at/page_rect)
    src/policy.rs              RenderKey, dpi_for_zoom, render_spec_for, needs_rerender
  pdfnotes-pdf/                PDF annotation writer/reader (lopdf): /Ink annotations, /AP, /PieceInfo, /OC
    src/lib.rs                 AnnotatedPdf, PdfInk
  pdfnotes-session/            headless document session: PDF + renderer + ink canvas + autosave
    src/lib.rs                 Session
  pdfnotes-ink/                ink model + tool state machine (no GUI deps)
    src/geometry.rs            InkPoint, distance/point-in-polygon/segment helpers
    src/stroke.rs              Stroke, StrokeId, StrokeStyle, StrokeKind, StrokeSize, Rgba8
    src/smoothing.rs           Stabilizer (input filter), smooth_stroke/smooth_scalars (Chaikin)
    src/outline.rs             pressures_for_stroke (simulated pressure), stroke_outline (filled ribbon mesh)
    src/canvas.rs              InkCanvas, Tool, constants (eraser radius, undo cap, ...)
  pdfnotes-testkit/            test-only PDF builder (not published)
    src/pdf_builder.rs         PdfBuilder / PageSpec / Rotation
apps/
  pdfnotes-desktop/            eframe/egui preview GUI (binary `pdfnotes-desktop`)
    src/app.rs                 PreviewApp: floating toolbar, canvas, input -> ViewerState
    src/icons.rs               minimal vector icons drawn with egui's painter + icon buttons
    src/theme.rs               light GoodNotes-like theme (colors, shadows, frames)
    src/worker.rs              background render thread (mpsc)
    src/main.rs                window setup, optional `[file.pdf]` argument
docs/CODEBASE.md               this file
```

Tests live in `crates/*/tests/` (integration-style, public API only):
`core_types.rs`, `render_document.rs`, `preview_cli.rs`, `ops.rs`, `png_encode.rs`, `pdf_builder.rs`,
`viewer_scroll.rs`, `render_policy.rs`, `geometry.rs`, `outline.rs`, `smoothing.rs`, `tools.rs`,
`roundtrip.rs`, `pages.rs` (pdfnotes-pdf), `session.rs` (pdfnotes-session), `colors.rs`,
`pressure.rs`, `partial_eraser.rs`, `lasso_scale.rs` (pdfnotes-ink).

## 3. Public API (what to call)

`pdfnotes-core` — re-exported at crate root:
- `Error`, `Result<T>` (`error.rs`): `InvalidPdf`, `PageOutOfRange{requested,count}`, `InvalidSpec`, `Render`, `Encode`, `Io`.
- `PageSize::new(w_pt, h_pt)` — points, positive+finite, rotated as displayed.
- `RenderSpec::new(dpi)` — 18..=600 dpi; `.scale()` = dpi/72; `.pixel_size(PageSize)` truncates and clamps to >=1 px, rejects >16 384 px side or >32M px. `DEFAULT_DPI = 144`.
- `PixelSize { width, height }`, `RenderedPage { rgba (straight RGBA8, row-major, top-left), pixel(x,y) }`.

`pdfnotes-render`:
- `PdfDocument::open(Vec<u8>)`, `.page_count()`, `.page_size(index0)`, `.render_page(index0, RenderSpec) -> RenderedPage`
  (page content **plus** annotation appearance streams, as a PDF viewer shows it),
  `.render_page_content(index0, RenderSpec)` (page content only, `RenderContent::PAGE`, skips `/AP`
  appearances — used by the editor so saved ink is never baked into the page background).
  Send+Sync; each render allocates its own scratch cache. White background, alpha always 255.

`pdfnotes-preview`:
- `run(Cli) -> Result<()>` (prints to stdout).
- `ops::{document_info, format_info, render_page, render_all_pages, default_page_output, default_all_output_dir, format_summary}` — **1-based** page numbers, plain paths.
- `png_encode::{encode_png, decode_png, write_png}` — `write_png` creates parent dirs.
- CLI: `pdfnotes-preview info <pdf>` and `pdfnotes-preview render <pdf> (--page N | --all) [--dpi D] [--out PATH]`.
  Default outputs: `<dir>/<stem>-page<N>.png`; `--all` -> `<dir>/<stem>-pages/<stem>-page<N>.png`.

`pdfnotes-viewer` (no GUI deps) — **v2: continuous vertical scrolling**:
- `ViewerState::new(Vec<PageSize>)` (empty list -> one A4-ish placeholder page). Pages are stacked
  vertically with `PAGE_GAP_PT = 12` pt between them; `content_height_pt()` is the stack height.
  State = zoom mode (`FitWidth` default: `viewport_width / widest page width`, or `Manual`,
  `MIN_ZOOM=0.1..=MAX_ZOOM=8`), `scroll_pt` (vertical scroll offset in pt from the stack top) and
  `pan_x` (horizontal offset in logical px, clamped to the widest page).
- `pages()`, `page_count()`, `page_size(i)`, `viewport_size()`, `set_viewport_size(w, h)`
  (recomputes fit zoom, keeps centre content point, clamps), `zoom()`, `is_fit_width()`,
  `scroll_pt()`, `scroll_by_px(dy)` (positive = down the document), `pan_x()`, `pan_x_by(dx)`,
  `zoom_by(f)`, `zoom_in()`, `zoom_out()`, `set_zoom(z)`, `fit_width()` (zoom changes keep the
  content point at the viewport centre), `goto_page(i)` (page top -> viewport top, resets pan_x),
  `next_page()`, `prev_page()`, `current_page()` (largest visible area), `visible_pages()`,
  `page_rect(i) -> (x, y, w, h)` (viewport-local logical px), `page_at(x, y) -> Option<(page, (px, pt)>`
  (`None` in gaps/outside), `page_to_screen(i, px, py)`, `screen_to_page(i, x, y)`.
- `RenderKey { page, spec }`, `dpi_for_zoom(zoom, pixels_per_point)` (=`zoom*ppp*72`, clamped to
  18..600, raised to next multiple of `DPI_STEP=4`), `render_spec_for(..)`,
  `needs_rerender(current, wanted)` (true on page change or >5 % dpi deviation).

`pdfnotes-pdf` (pure Rust on top of `lopdf`, no `unsafe`):
- `AnnotatedPdf::open(Vec<u8>) -> Result<Self>` — wraps a parsed `lopdf::Document` plus the
  original bytes (`InvalidPdf` for unparsable input). `page_count()`, `page_size(i) -> Option<PageSize>`
  (from `/MediaBox`, inheriting through the page tree).
- `read_annotations() -> Result<Vec<PdfInk>>` — all `/Ink` annotations page by page, in order.
  `PdfInk { page, stroke: Stroke, id: Option<StrokeId> }`. Annotations written by pdfnotes are
  decoded from `/PieceInfo /pdfnotes /Private` (layout: `/V 1 /Id .. /K 0|1 /C [r g b] /A alpha
  /W width /P [x y ...] /R [p ...]`); foreign `/Ink` annotations (no `/PieceInfo`) are converted
  best-effort from `/InkList` (y flipped, `/[[[x y]..]]` or `[[x y]..]`), `/C` and `/BS /W`.
  Malformed payloads are skipped, not fatal.
- `read_into_canvas(&mut InkCanvas) -> Result<()>` — loads the strokes via
  `InkCanvas::replace_strokes`.
- `write_annotations(&[Stroke]) -> Result<()>` — replaces every pdfnotes-owned annotation with
  one native annotation per stroke: `/Subtype /Ink`, `/Rect` (ink bbox padded by `width/2 + 1`),
  `/InkList` (bottom-left PDF coordinates, `y = height_pt - y`), `/Contents` (`pdfnotes pen
  #rrggbb alpha aa 2.2pt`), `/C`, `/CA`, `/BS /W`, `/NM` (`pdfnotes-<index>-<id>`), `/T`
  (`pdfnotes`), `/AP /N` Form XObject (BBox at the origin, content in form space: colored,
  round-capped/joined stroked polyline using PDF operators `x y m`, `x y l`, `S`), `/PieceInfo`
  private payload, `/OC` reference to the `pdfnotes Ink` OCG (`/OCProperties` `/OCGs` + `/D
  /Order` created once). Foreign annotations on the page are preserved; empty list removes all
  pdfnotes ink. Unknown page -> `PageOutOfRange`.
- `save() -> Result<Vec<u8>>` — incremental update: original bytes + appended objects + xref
  with `/Prev` (`lopdf::IncrementalDocument`); subsequent saves chain from the new bytes.
  `save_compact() -> Result<Vec<u8>>` — full rewrite without stale revisions (`doc.save_to`).
- Page insertion: `PageTemplate { Blank, Grid }`, `GRID_STEP_PT = 14.173228` (5 mm),
  `GRID_LINE_WIDTH_PT = 0.4`. `insert_page_after(after, template) -> Result<usize>`:
  new page with the reference page's `/MediaBox`, inserted as a **sibling of the reference page in
  its own `/Pages` node**, directly behind it in that node's `/Kids` (works for nested page trees;
  `/Count` is bumped on that node and all ancestors up to the root), content stream empty (`Blank`)
  or a light gray (`0.86 0.87 0.90 RG`) 5 mm square grid (`Grid`). Returns the new index
  (`after + 1`); out-of-range `after` -> `PageOutOfRange`. Existing annotations/objects stay
  untouched (page object ids do not change).
- `APP_KEY = "pdfnotes"`, `PRIVATE_KEY = "InkData"`, `FORMAT_VERSION = 1`, `LAYER_NAME = "pdfnotes Ink"`.

`pdfnotes-session` (no GUI deps): `Session::open(bytes) -> Result<Self>` / `open_file(&Path)`
(loads the PDF's ink into the canvas), `page_count()`, `pdf() -> &PdfDocument`,
`pdf_arc() -> Arc<PdfDocument>` (for the render worker), `ink()/ink_mut()`, `current_bytes()`,
`is_dirty()`, `sync(now_ms) -> bool` (detects edits via `InkCanvas::revision()`, records the
edit time), `autosave_due(now_ms)` (`AUTOSAVE_DEBOUNCE_MS = 300`), `save() -> Result<Vec<u8>>`
(empty `Vec` when clean; writes the ink into the PDF incrementally), `save_to_file(&Path)`
(atomic temp-file + rename, no sidecar), `autosave_at(&Path, now_ms)`,
`insert_page_after(after, PageTemplate, now_ms) -> Result<usize>` (inserts a blank/grid page, shifts
ink via `InkCanvas::insert_page_at`, writes annotations + incremental save, rebuilds the rasterizer
bytes, marks the session dirty at `now_ms`). Re-exports `PageTemplate`.

`pdfnotes-ink` (no GUI deps; page coordinates = PDF points, **origin top-left, y down**):
- `InkPoint { x, y }` (`new`, `distance_to`, `clamped(PageSize)`); `geometry::{distance_to_segment,
  distance_to_polyline, point_in_polygon (even-odd), segments_intersect}`.
- `Stroke { id: StrokeId, page, style: StrokeStyle, points, pressures }` (`bounds() -> Option<(min_x,min_y,max_x,max_y)>`; `StrokeId::new(u64)` public);
  `StrokeStyle::{PEN, HIGHLIGHTER}` (= medium), `StrokeStyle::pen(size)`, `StrokeStyle::highlighter(size)`,
  `StrokeSize::{Small, Medium, Large}` with `scale()` 0.6 / 1.0 / 1.8 (`StrokeStyle::PEN_WIDTH_PT=2.2`,
  `HIGHLIGHTER_WIDTH_PT=12.0`). `StrokeKind`.
- `Tool { Pen, Highlighter, Eraser, Lasso }`; `Tool::stroke_style(size)`, `Tool::stroke_kind()`.
`EraserMode { Object (default), Partial }`: `InkCanvas::eraser_mode()/set_eraser_mode`; in
`Partial` mode the eraser cuts only the part of a stroke under the eraser circle (radius
`ERASER_RADIUS_PT + width/2`), splitting the stroke into pieces (crossing points and pressures
are interpolated; the first piece keeps the original `StrokeId`, further pieces get fresh ids;
one undo step per erase gesture).
- `smoothing`: `Stabilizer::new(strength)` (0..=0.9, default 0.5; exponential input filter: `push(raw)`
  returns smoothed point, first point passes through), `smooth_stroke(&points)` and
  `smooth_scalars(&values)` (3 Chaikin passes, keep endpoints, <3 values unchanged, length doubles per
  pass so points and pressures stay aligned).
- `outline` (Excalidraw/perfect-freehand-inspired ink rendering): `pressures_for_stroke(points,
  width_pt)` simulates pressure (0.25..=1) from sample spacing (fast = thin), smoothed and tapered
  at both ends; `stroke_outline(&Stroke) -> Outline { vertices: Vec<InkPoint>, triangles: Vec<[u32;3]> }`
  builds a filled variable-width ribbon with round caps (pen thinning 0.5, highlighter 0.15;
  stored pressures, or simulated on the fly for live strokes; 1-point strokes become a disc).
  The desktop app paints the mesh with `egui::Mesh` (concave-safe, unlike `PathShape`).
- `InkCanvas::new(page)`: `page()`, `set_page`, `tool()`, `set_tool`, `size()`, `set_size`,
  `stabilizer_strength()`, `set_stabilizer_strength` (0..=0.9, default 0.5), `strokes()`,
  `strokes_on_page(page)`, `selection()`, `active_stroke()`, `lasso_path()`,
  `pointer_down(point, PageSize)`, `pointer_move(point, PageSize)`, `pointer_up()`, `cancel()`,
  `pointer_down_with_pressure(point, Option<f32>, PageSize)` /
  `pointer_move_with_pressure(point, Option<f32>, PageSize)` (real stylus pressure 0..=1;
  clamped, NaN ignored; if any sample of a gesture carries pressure the committed stroke stores
  the smoothed real pressures, otherwise speed-simulated ones),
  `delete_selection()`, `clear_selection()`, `undo()`, `redo()`, `can_undo()`, `can_redo()`,
  `selection_bounds() -> Option<(f32, f32, f32, f32)>`,
  `scale_selection(factor, PageSize) -> bool` (uniform scale around the selection bounds centre,
  page-clamped, one undo step) and the interactive gesture trio `begin_scale()`,
  `scale_gesture(factor, PageSize)` (live, absolute factor relative to the gesture snapshot),
  `end_scale()` (one undo step), `cancel_scale()`,
  `insert_page_at(index)` (insert a blank page slot: strokes on `index` or later shift one page down,
  same for the active page and undo/redo history; cancels the gesture, clears selection, bumps
  revision),
  `replace_strokes(Vec<Stroke>)` (load external strokes, e.g. from a PDF: aborts the active
  gesture, clears selection/undo/redo, keeps ids and avoids reusing them), `revision()` (monotonic
  counter bumped on every stroke-list mutation — committed stroke, erase, move, delete,
  undo/redo, replace; selecting or changing tool/page does not bump it).
  Colours: `color() -> Rgba8` (highlighter colour while the highlighter is active, pen colour
  otherwise) and `set_color(Rgba8)` (affects new strokes of the active tool only; highlighter
  alpha 255 -> default 120, otherwise clamped to `MIN_HIGHLIGHTER_ALPHA=16..=MAX_HIGHLIGHTER_ALPHA=200`).
  `palettes::{PEN, HIGHLIGHTER, for_tool(Tool)}`: 5 presets each (pen: black, blue, red, green,
  purple; highlighter: yellow, green, pink, blue, orange), first entry = default.
- Drawing pipeline: raw samples are clamped, run through the `Stabilizer` (reset at pointer_down),
  kept if >= `MIN_POINT_DISTANCE_PT` from the last sample (the live preview shows these stabilized
  points); on `pointer_up` the last raw pointer position is appended (so the stroke ends at the pen
  despite stabilizer lag), pressures are simulated + smoothed (`pressures_for_stroke`,
  `smooth_scalars`) and `smooth_stroke` refines the polyline; committed `Stroke.pressures` has the
  same length as `points`. New strokes use `Tool::stroke_style(canvas.size())`; existing strokes keep
  their width.
- Semantics: pen/marker start a stroke on down and sample points >= `MIN_POINT_DISTANCE_PT` (0.75 pt)
  apart; all points clamp to the page. **Eraser is object-based**: removes whole strokes whose
  polyline is within `ERASER_RADIUS_PT` (8) + `width_pt/2`; one gesture = one undo step.
  **Lasso**: polygon (>= 3 points) selects current-page strokes with a point inside or a segment
  crossing the polygon; dragging a selected stroke (within `SELECTION_HIT_TOLERANCE_PT` 6 + width/2)
  moves the whole selection (clamped, one undo step); `delete_selection` removes it.
  `cancel` drops drawings/lasso, restores a move, leaves erasing as is. `set_tool`/`set_page`
  cancel gestures; leaving lasso or changing page clears the selection. Undo/redo are whole-canvas
  snapshots, capped at `MAX_UNDO` (100).

`pdfnotes-desktop` (binary, GUI only — logic lives in `pdfnotes-viewer`):
- `pdfnotes-desktop [file.pdf]`. UI: full-window light canvas (pages with soft shadows), floating
  floating rounded toolbar at the top centre (`egui::Area` + `theme::toolbar_frame`) with custom-painted
  vector icons (`icons::icon_button`): Open, Pen/Marker/Eraser/Lasso, S/M/L dots, colour swatches
  for the active tool (`icons::color_swatch_button`, palette from `pdfnotes_ink::palettes`),
  Undo/Redo/Trash (undo/redo = corner arrows), AddPage and Settings, plus the page indicator
  (`n / m`, click or `G` to jump). Two popovers (`Popover { None, Settings, AddPage }`, floating
  `theme::popup_frame` area below the toolbar): **Settings** holds the Stabiliser slider (0..=0.9,
  `InkCanvas::set_stabilizer_strength`) and the "Split eraser" checkbox (`EraserMode::Partial`);
  **AddPage** offers "Blank page" / "Grid page" (`icons::menu_item`) → `insert_page` calls
  `Session::insert_page_after(current, template, now)`, rebuilds `ViewerState` (keeps zoom mode,
  viewport size and jumps to the new page), clears textures and respawns the render worker; the new
  page is saved via autosave. Popovers close on canvas press, Escape or toggling the button. Zoom
  has no toolbar controls anymore (pinch/Ctrl+scroll at the cursor, +/-/0/1 keys still work) and
  there are no page arrow buttons (scroll or ←/→/PgUp/PgDn/Home/End still work). The file name lives
  in the window title. Lasso selection shows a blue scale handle at its bottom-right corner: dragging it
  scales the selection (`begin_scale`/`scale_gesture`/`end_scale`). Touch/stylus events with
  `force` (`egui::Event::Touch`) are forwarded as pressure (`pointer_down_with_pressure`). No panels — the canvas owns the whole window;
  the toolbar is an overlay (`Area`, `Order::Foreground`), pointer presses over it are ignored by the
  canvas (`ctx.is_pointer_over_area()`). Keys: ←/→/PgUp/PgDn page, Home/End first/last, ↑/↓ scroll,
  +/- zoom, 0 fit width, 1 actual size, Cmd+O open, Cmd+Q quit. Mouse: wheel scrolls, pinch/Ctrl+scroll
  zooms, drag on a page draws, drag on margins scrolls/pans, drag a PDF onto the window to open.
- The render worker rasterizes pages with `PdfDocument::render_page_content` (no annotation
  appearances): the ink layer is drawn by the app from the editable `InkCanvas`, so saving or
  reopening a file never "bakes" ink into the page texture and erased strokes vanish immediately.
- `PreviewApp` owns `session: Option<Session>` + `path`, `ViewerState`, `InkCanvas` (via session),
  `textures: HashMap<page,
  PageTexture{key, texture}>`, `pending: Option<RenderKey>`, `failed: Option<RenderKey>`,
  `drag_mode`, `last_pointer`. Flow per frame: poll worker results (upload texture by result key) →
  in canvas `state.set_viewport_size` → wheel scroll/zoom → pointer handling → `request_renders`
  (evicts textures of non-visible pages, picks the first visible page whose cached key is missing or
  stale per `needs_rerender`, current page first, at most one request in flight) → paint each
  visible page rect (placeholder gray while loading) + its ink via `paint_ink(page, page_rect)`.
  Worker renders one key per request and calls `ctx.request_repaint()`.
- UX polish: wheel/pinch/ctrl+scroll zoom is anchored at the cursor (`zoom_by_at` with the
  hovered pointer), Shift+wheel pans horizontally (also wheel `scroll.x`), a horizontal
  scrollbar (bottom) and a thin vertical one (right) appear while content overflows
  (`paint_scrollbar_bars`), the toolbar page indicator (`n / m`) and the `G` key open an inline
  page-jump text field (Enter jumps, Esc cancels), and loading pages show a shimmering
  placeholder (`paint_loading_placeholder`).
- Pointer handling in `canvas`: `primary_pressed` inside the canvas → `state.page_at(local)`:
  if on a page, `ink.set_page(page)` + `ink.pointer_down` with `DragMode::Ink`; otherwise
  `DragMode::Pan` (`state.scroll_by_px(-delta.y)`, `state.pan_x_by(delta.x)`). While dragging ink,
  points come from `state.screen_to_page(ink.page(), local)` (unclamped; ink clamps).
  Wheel scrolls (`-scroll.y`, `scroll.x` pans horizontally), pinch/ctrl+scroll zooms.
  Ink is painted per visible page as filled variable-width ribbon meshes (`stroke_outline` +
  `egui::Mesh`); selection boxes and lasso preview are drawn on `ink.page()`.
- Persistence: `PreviewApp` owns `session: Option<Session>` + `path: Option<PathBuf>` (plus a
  short-lived bottom status pill "Saved"/"Autosaved"). `open_path` reads the PDF, loads its ink
  annotations, and starts the worker from `session.pdf_arc()`. After each ink gesture ends and
  on every frame `session.sync(now_ms)` detects edits; `session.autosave_at(path, now_ms)`
  writes the PDF back (incremental update, 300 ms debounce). Cmd/Ctrl+S saves immediately,
  Cmd/Ctrl+Q and window close (`close_requested` / `on_exit`) flush pending edits. No sidecar
  files are ever created (the temp file of an atomic save is renamed over the same PDF).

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
cargo test --workspace                 # all tests (currently 257)
cargo clippy --workspace --all-targets # must be clean
cargo fmt --all
cargo run -p pdfnotes-preview -- info path/to/file.pdf
cargo run -p pdfnotes-preview -- render path/to/file.pdf --page 1 --dpi 144 --out page1.png
cargo run -p pdfnotes-preview -- render path/to/file.pdf --all --dpi 96
cargo run -p pdfnotes-desktop -- path/to/file.pdf   # desktop preview GUI
```

## 6. Decisions & rationale

- **hayro 0.10** as rasterizer: pure Rust (CPU, via `vello_cpu`), MIT/Apache, no native lib, no GPU, builds everywhere -> the Mac-only developer can test the exact code that ships to mobile. Re-exported types (`hayro::kurbo`, `hayro::vello_cpu::peniko`) will also be reused for the ink layer, so page and strokes share one geometry stack.
- **Highlighter appearance** uses an ExtGState with `/BM /Multiply` and `/ca <alpha>` so
  viewers (hayro, PDFKit, Chrome, Acrobat) multiply-blend the marker over the page content;
  the desktop preview paints highlighters with plain alpha blending (egui has no blend modes).
- **PDF write path** uses `lopdf 0.48` (default features off, pure Rust). Appearance streams
  are real Form XObjects with a bottom-left-origin `/BBox` (starting at 0,0) and stroked
  polylines (`x y m` / `x y l` / `S`, round caps and joins) — a stroked path is smaller and
  smoother than a triangle mesh, and hayro only paints annotation appearances when the form
  box has a non-zero origin is avoided (it mis-transforms offset BBoxes). Tested interop:
  hayro (`pdfnotes-render`) and macOS QuickLook/PDFKit render the annotations; roundtrip
  through pdfnotes itself is lossless via `/PieceInfo`.
- `RenderSpec::pixel_size` **truncates** (not rounds) so it matches hayro's `(size * scale) as u16`; a test pins the contract.
- PNG encode/decode lives in `preview`, not `core`/`render`, to keep those dependency-light.
- `RenderedPage` uses straight (non-premultiplied) RGBA; screenshots/goldens compare directly.
- **Ink model**: own crate (`pdfnotes-ink`) instead of putting strokes in the viewer, because the
  future PDF writer (`/Ink` annotations) consumes the same `Stroke` list. Coordinates are top-left
  y-down; PDF serialization must flip y (`y_pdf = height_pt - y`).
- **Desktop GUI**: `eframe = "0.33"` (classic `App::update` + panel API). Newer eframe (0.34+) requires
  rustc 1.95 and changed the App/panel API; the toolchain here is 1.94. `rfd` for the native file dialog.
- The egui app is a thin shell: all viewer logic is unit-tested in `pdfnotes-viewer`, so GUI code
  stays untested-but-trivial. Rendering happens off the UI thread; stale rasters are shown scaled
  until the sharp one arrives.

## 7. Known limits / edge cases

- Sub-pixel pages (e.g. 0.5 pt at 18 dpi) rasterize to 0 px in hayro and are rejected with `InvalidSpec`.
- Encrypted PDFs: `InvalidPdf` (no password API yet).
- Desktop ink is not persisted: closing the app loses annotations. Highlighter is drawn with plain
  alpha blending (no multiply), strokes have no pressure/smoothing, no eraser partial-stroke mode.
- `render_page` rebuilds its `RenderCache` each call (fine for CLI; add a cache handle when the mobile canvas needs repeated renders).
- No font fallback assets beyond hayro's built-in standard fonts (`InterpreterSettings::default()`).

## 8. Roadmap (next steps in order)

1. **M0b**: verify real-world PDFs (rendered demo: `logicnotes.pdf` -> 992x1403 at 120 dpi). Possibly golden-image tests + large-file timing.
2. ~~**M1 PDF write path** (`pdfnotes-pdf`, `lopdf`): read/append `/Ink` annotations + `/AP` appearance streams + `/PieceInfo` private stroke data + `/OC` layer; incremental save; compacting rewrite. Roundtrip + interop tests (Preview/Acrobat/Chrome). Input: the `pdfnotes-ink::Stroke` list.~~ (done)
3. **M1b**: verify `pdfnotes-desktop` UX on real PDFs (zoom anchor at cursor, continuous scroll, page thumbnails).
4. **M2 remaining**: persist ink into the PDF (M1), stroke smoothing/velocity width, eraser modes, colours/width presets.
5. **M3 Shells**: `notes-ffi` (UniFFI) + SwiftUI/Compose apps (library = file list, import via Files/SAF, toolbar presets).
6. **M4 Hardening / release**.
