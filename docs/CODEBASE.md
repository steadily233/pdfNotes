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
    src/{lib,error,geometry,render,text}.rs   (text.rs: TextLine box for text lines)
  pdfnotes-render/             PDF backend (wraps `hayro`, pure Rust rasterizer)
    src/{lib,document,region,text}.rs  -> PdfDocument, PageRegion, text line extraction
  pdfnotes-preview/            preview CLI (binary `pdfnotes-preview`)
    src/cli.rs                 clap types (Cli, Command, RenderArgs)
    src/ops.rs                 file-level ops, 1-based page numbers
    src/png_encode.rs          encode/decode/write PNG (png crate)
    src/lib.rs, main.rs        run(Cli) + thin binary
  pdfnotes-viewer/             headless view-model: continuous vertical scroll, zoom, projection, render policy
    src/state.rs               ViewerState (page stack, scroll, zoom anchor, page_at/page_rect)
    src/policy.rs              RenderKey, dpi_for_zoom, render_spec_for, render_spec_for_page, needs_rerender
  pdfnotes-pdf/                PDF annotation writer/reader (lopdf): /Ink annotations, /AP, /PieceInfo, /OC
    src/lib.rs                 AnnotatedPdf, PdfInk
  pdfnotes-session/            headless document session: PDF + renderer + ink canvas + autosave
    src/lib.rs                 Session
  pdfnotes-ink/                ink model + tool state machine (no GUI deps)
    src/geometry.rs            InkPoint, distance/point-in-polygon/segment helpers
    src/highlight.rs           snap_highlighter_to_lines (highlighter snaps to text lines)
    src/image.rs               ImageElement, ImageFormat, dimensions sniffing, placement/scale
    src/stroke.rs              Stroke, StrokeId, StrokeStyle, StrokeKind, StrokeSize, Rgba8
    src/ribbon.rs              GoodNotes-style ribbon geometry (Catmull-Rom centerline, pen taper, round caps)
    src/smoothing.rs           Stabilizer (adaptive EMA input filter, default 0.35), Chaikin helpers
    src/outline.rs             stroke_outline (mesh for live preview) + stroke_fill_path (polygon for raster ink)
    src/shapes.rs              ShapeKind + shape_points (rectangle, ellipse, line, arrow)
    src/canvas.rs              InkCanvas, Tool, constants (eraser radius, undo cap, ...)
  notes-ffi/                   UniFFI facade for the mobile shells (Kotlin/Swift): Session + Viewer
                               objects over the cores, UDL in src/notes_ffi.udl, bindings via
                               `cargo run -p notes-ffi --bin uniffi-bindgen -- generate --library ...`
  pdfnotes-testkit/            test-only PDF builder (not published)
    src/pdf_builder.rs         PdfBuilder / PageSpec / Rotation
apps/
  pdfnotes-desktop/            eframe/egui preview GUI (binary `pdfnotes-desktop`)
    src/app.rs                 PreviewApp: floating toolbar, canvas, input -> ViewerState
    src/icons.rs               minimal vector icons drawn with egui's painter + icon buttons
    src/prefs.rs               workspace preferences (last open tabs/focus/split), unit-tested
    src/thumbnails.rs          sidebar page thumbnails (background ThumbnailWorker, ThumbnailQueue, spec/order helpers)
    src/theme.rs               light + dark theme (Mode, Palette, colors, shadows, frames)
    src/worker.rs              background render pool (2..=4 threads, mpsc): whole-page rasters +
                               viewport tiles; converts the raster to an egui texture on the worker
                               thread (theme pixel treatment + load_texture off the UI thread)
    src/save_worker.rs         background exit writer: writes saved PDF bytes to disk off the UI
                               thread (incremental append when the disk matches, atomic replace
                               otherwise); the window closes when the last write finished
    src/ink_layer.rs           retained raster ink layer per page (vello_cpu, dirty-rect updates);
                               should_use_vector_ink (= deep zoom switches to vector meshes)
    src/main.rs                window setup, optional `[file.pdf]` argument
docs/CODEBASE.md               this file
```

Tests live in `crates/*/tests/` (integration-style, public API only):
`core_types.rs`, `render_document.rs`, `render_region.rs`, `text_lines.rs`, `preview_cli.rs`, `ops.rs`,
`png_encode.rs`, `pdf_builder.rs`, `viewer_scroll.rs`, `render_policy.rs`, `geometry.rs`, `outline.rs`,
`smoothing.rs`, `tools.rs`, `roundtrip.rs`, `pages.rs`, `notebook.rs` (pdfnotes-pdf), `session.rs`, `page_ops.rs`
(pdfnotes-session), `delete_reorder.rs` (pdfnotes-pdf), `page_ops.rs` (pdfnotes-viewer),
`colors.rs`, `pressure.rs`, `partial_eraser.rs`, `lasso_scale.rs`, `lasso_rotate.rs`,
`highlight_snap.rs` (pdfnotes-ink).

## 3. Public API (what to call)

Desktop preferences (`apps/pdfnotes-desktop/src/prefs.rs`): `WorkspacePrefs { tabs, focused, split,
sidebar_open, toolbar_position, color_picker, page_overlay, fit_width_per_page, documents:
Vec<DocumentPrefs> }`; `DocumentPrefs { path, tool, size, pen_color, highlighter_color,
stabilizer, eraser_mode, shape_kind }` (one `doc path|tool|size|pen|highlighter|stabilizer|eraser|shape`
line per document). `color_picker` = free colour picker button in the toolbar (Settings → Toolbar),
`page_overlay` = page overview overlay, `fit_width_per_page` = per-page fit-width.

`pdfnotes-core` — re-exported at crate root:
- `Error`, `Result<T>` (`error.rs`): `InvalidPdf`, `PageOutOfRange{requested,count}`, `InvalidSpec`, `Render`, `Encode`, `Io`.
- `PageSize::new(w_pt, h_pt)` — points, positive+finite, rotated as displayed.
- `RenderSpec::new(dpi)` — 18..=1200 dpi; `.scale()` = dpi/72; `.pixel_size(PageSize)` truncates and clamps to >=1 px, rejects >16 384 px side or >32M px. `DEFAULT_DPI = 144`. (A full A4 page at 1200 dpi would be ~139M px, so full-page rasters are capped to ~566 dpi on A4; see viewport tiles below.)
- `TextLine { x0, y0, x1, y1 }` (`text.rs`) — a text line box in page points (top-left origin, y down): `new`, `width()`, `height()`, `center_x()`, `center_y()`, `expanded(margin)`.
- `PixelSize { width, height }`, `RenderedPage { rgba (straight RGBA8, row-major, top-left), pixel(x,y) }`.

`pdfnotes-render`:
- `PdfDocument::open(Vec<u8>)` / `open_shared(Arc<Vec<u8>>)` (no byte copy — hayro shares the
  `Arc`), `.page_count()`, `.page_size(index0)`, `.render_page(index0, RenderSpec) -> RenderedPage`
  (page content **plus** annotation appearance streams, as a PDF viewer shows it),
  `.render_page_content(index0, RenderSpec)` (page content only, `RenderContent::PAGE`, skips `/AP`
  appearances — used by the editor so saved ink is never baked into the page background).
  Send+Sync; each render allocates its own scratch cache. White background, alpha always 255.
- `.render_page_region(index0, RenderSpec, PageRegion) -> RenderedPage` — **viewport tile**: rasterizes
  only the given rectangular region of the page (page content only, white background) at the full
  resolution of `spec`. The region is clamped to the page and snapped outwards to the pixel grid of a
  full-page raster at `spec` (`PageRegion::pixel_bounds(page_size, spec) -> Option<(x0,y0,x1,y1)>`;
  `PdfDocument::region_pixel_bounds(page, spec, region)`); the returned image has exactly that pixel
  size and its top-left pixel is page point `(x0/scale, y0/scale)`, so it blits sub-pixel-exact onto
  the page raster. Empty/outside region -> `InvalidSpec`. Deep zoom (A4 at 1152 dpi = 139M px > 32M
  budget) is handled this way instead of allocating huge full-page textures.
- `.text_lines(index0) -> Result<Vec<TextLine>>` — real text extraction from the page's text operators
  (hayro's interpreter delivers glyph runs to a `Device`; glyph ink boxes + advance boxes are grouped
  into lines: vertically overlapping glyphs with small horizontal gaps form a line; a gap > 2.5x the
  line height starts a new box, e.g. a table column; the box spans advance + inked extent). Page
  points, top-left origin, y down, in displayed (rotated) orientation, sorted top to bottom / left to
  right. Cached per page (internal `Mutex<HashMap<page, Arc<[TextLine]>>>`). Scanned pages (images,
  no text operators) yield an empty list; vertical/rotated text is returned as boxes but the
  highlighter snapping is tuned for horizontal text.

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
  `next_page()`, `prev_page()`, `current_page()` (largest visible area), `visible_pages()`
  (binary-searches the page stack: O(log n + k) instead of scanning every page),
  `page_rect(i) -> (x, y, w, h)` (viewport-local logical px; `visible_pages()` requires both vertical
  AND horizontal overlap with the viewport, so a page panned sideways out of view is not rendered), `page_at(x, y) -> Option<(page, (px, pt)>`
  (`None` in gaps/outside), `page_to_screen(i, px, py)`, `screen_to_page(i, x, y)`.
- `delete_page(page)` / `move_page(from, to)` update the page list and the camera: deleting the
  page in view scrolls to the following one, deleting above the view keeps the content that was
  at the viewport top there (its page moves up one page height); a move follows the moved page.
  Out-of-range indices are ignored; deleting the only page is ignored.
- `RenderKey { page, spec }`, `dpi_for_zoom(zoom, pixels_per_point)` (=`zoom*ppp*72`, clamped to
  18..1200, raised to next multiple of `DPI_STEP=4`), `render_spec_for(..)`,
  `render_spec_for_page(zoom, pixels_per_point, page_size)` (same, but capped down to the highest dpi
  whose `pixel_size(page_size)` fits the 16 384 px / 32M px budget — for the full-page raster),
  `needs_rerender(current, wanted)` (true on page change or >5 % dpi deviation).

`pdfnotes-pdf` (pure Rust on top of `lopdf`, no `unsafe`):
- **Rotated pages**: ink coordinates are *displayed* page space (rotated as the user sees it), PDF
  user space is the unrotated `/MediaBox`. `AnnotatedPdf::page_size` reports the displayed
  (rotation-swapped) size; `page_rotation(page)` returns the clockwise `/Rotate` (0/90/180/270,
  inherited through the page tree). `PageSpace` maps between the two:
  `0: (x, H−y)`, `90: (y, x)`, `180: (W−x, y)`, `270: (W−y, H−x)` (W/H = unrotated MediaBox). The
  mapping is applied to `/InkList`, `/Rect` and the `/AP` appearance (ink strokes and image
  annotations), and undone on read (`read_annotations`, `read_images`).
- `AnnotatedPdf::open(Vec<u8>) -> Result<Self>` / `open_shared(Arc<Vec<u8>>)` — wraps a parsed `lopdf::Document` plus the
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
- `save() -> Result<Vec<u8>>` / `save_arc() -> Result<Arc<Vec<u8>>>` (shared revision, no copy for
  callers that can keep the `Arc`) / `save_compact_arc()` — **true incremental update**: only the objects added/changed since
  the last save are appended (`changed: BTreeSet<ObjectId>`, maintained by `write_annotations`,
  `ensure_layer` and `insert_page_after`); the previous revision is kept as a metadata-only
  skeleton (`save_state`, no objects), so a save neither re-parses nor clones the whole document.
  `write_annotations` matches provided strokes to existing annotations (content hash + equality)
  and only rebuilds annotations whose stroke changed — unchanged strokes keep their objects.
  `save_compact() -> Result<Vec<u8>>` — full rewrite without stale revisions (`doc.save_to`).
- Export: `extract_pages(&[usize]) -> Result<Vec<u8>>` copies the selected (zero-based) pages into a
  fresh single-level PDF in the given order (page content, resources/fonts and foreign annotations
  are deep-copied; pdfnotes ink of the selected pages is re-attached as editable `/Ink` annotations
  on the remapped pages). `extract_pages_without_ink` skips the ink. Empty selection ->
  `InvalidSpec`, unknown page -> `PageOutOfRange`.
- Page deletion & reordering: `delete_page(page) -> Result<()>` removes the page from its
  page-tree node and decrements the `/Count` of that node and all ancestors (deleting the only
  page -> `InvalidSpec`; out-of-range -> `PageOutOfRange`); the removed page's annotations are
  detached (a compact save drops the unused objects). `move_page(from, to) -> Result<()>` (index
  after the move) rebuilds the page tree as one flat `/Pages` node in the new order — page
  objects, content streams and annotations are kept (no copying). Session-level `delete_page` /
  `move_page` write a compact revision so the document stays one clean revision.
- Page templates: `PageTemplate { Blank, Grid, Ruled, Dotted, Isometric, Hexagonal }` with
  `PageTemplate::ALL` and `label()` (UI names). `Blank` = no content; `Grid` = 5 mm square grid
  (`GRID_STEP_PT = 14.173228`, `GRID_LINE_WIDTH_PT = 0.4`, light grey-blue 0.86/0.87/0.90);
  `Ruled` = horizontal lines every `RULED_STEP_PT = 22.677167` (8 mm); `Dotted` = filled dots of
  `DOT_RADIUS_PT = 0.45` on a `DOT_STEP_PT = 14.173228` (5 mm) lattice; `Isometric` = two line
  families at ±30° on `ISOMETRIC_STEP_PT = 14.173228` (clipped to the page, Liang–Barsky);
  `Hexagonal` = pointy-top honeycomb with circumradius `HEX_STEP_PT = 19.84252` (7 mm), rows
  staggered by half a cell. All templates share the light line/fill colours and only add PDF
  path operators (`m`/`l`/`c`/`f`/`S`) to the page content stream (no fonts);
  the hexagonal template uses a tiling pattern (`/Pattern /P0`, cell `size` × `3·size`
  with two staggered hexagon outlines; the page content is one `re f` inside `/Pattern cs /P0 scn`) so
  the page stream stays tiny. `build_template_page` creates the page dict (content stream + optional
  pattern resource) for both `new_notebook_with_size` and `insert_page_after`.
- Page insertion: `PageTemplate`, `GRID_STEP_PT = 14.173228` (5 mm),
  `GRID_LINE_WIDTH_PT = 0.4`. `insert_page_after(after, template) -> Result<usize>`:
  new page with the reference page's `/MediaBox`, inserted as a **sibling of the reference page in
  its own `/Pages` node**, directly behind it in that node's `/Kids` (works for nested page trees;
  `/Count` is bumped on that node and all ancestors up to the root), content stream empty (`Blank`)
  or a light gray (`0.86 0.87 0.90 RG`) 5 mm square grid (`Grid`). Returns the new index
  (`after + 1`); out-of-range `after` -> `PageOutOfRange`. Existing annotations/objects stay
  untouched (page object ids do not change).
- Images: `write_images(&[ImageElement])` / `read_images() -> Vec<ImageElement>` — one `/Annot` with
  `/Subtype /Image` per image: `/AP /N` Form XObject that draws a Flate RGB image XObject
  (`/Subtype /Image`, from the PNG pixels; alpha composited over white) scaled to `/Rect`, plus
  `/PieceInfo` private payload `{F format, X/Y origin, W/H, PW/PH, D original encoded bytes}` and
  `/OC` layer; `read_into_canvas` loads strokes and images; `extract_pages` carries images.
- `APP_KEY = "pdfnotes"`, `PRIVATE_KEY = "InkData"`, `FORMAT_VERSION = 1`, `LAYER_NAME = "pdfnotes Ink"`.

`pdfnotes-session` (no GUI deps): `Session::open(bytes) -> Result<Self>` / `open_shared(Arc<Vec<u8>>)` /
`open_file(&Path)`
(loads the PDF's ink into the canvas), `page_count()`, `pdf() -> &PdfDocument`,
`pdf_arc() -> Arc<PdfDocument>` (for the render worker), `ink()/ink_mut()`, `current_bytes()`,
`is_dirty()`, `sync(now_ms) -> bool` (detects edits via `InkCanvas::revision()`, records the
edit time), `autosave_due(now_ms)` (`AUTOSAVE_DEBOUNCE_MS = 15_000`, i.e. autosave 15 s after the last edit), `save() -> Result<Vec<u8>>`
(empty `Vec` when clean; writes the ink into the PDF incrementally), `save_arc() -> Result<Arc<Vec<u8>>>`
(shared revision; the session, the writer and this `Arc` are one allocation), `save_for_worker() ->
Option<(Arc<Vec<u8>>, previous_len, incremental)>` (serialization half of `save_to_file`: the shell
may write the bytes on a background thread via [`write_file_atomic`] / incremental append),
`write_file_atomic(path, bytes)`, `save_to_file(&Path)`
(atomic temp-file + rename, no sidecar; incremental saves **append the suffix to the existing file
in place** when the file on disk is still the previous revision, avoiding full rewrites of large
PDFs), `export_pages(&[usize]) -> Result<Vec<u8>>` (PDF export of a page selection incl. ink),
`export_pages_as_png(&[usize], RenderSpec, out_dir) -> Result<Vec<PathBuf>>` (one `<stem>-page<N>.png`
per page), `autosave_at(&Path, now_ms)`, compaction policy (compacts
when incremental updates have grown the file >50 % + 64 KB over the last compact/open size; no
re-parse after save),
`delete_page(page, now_ms) -> Result<()>` (removes the page from the PDF tree, drops its ink and
shifts later pages' ink up; rebuilds the rasterizer; marks the session dirty — note: this writes a
compact revision because the page tree changed), `move_page(from, to, now_ms) -> Result<()>` (reorder
pages, ink follows; also a compact revision), `insert_page_after(after, PageTemplate, now_ms) -> Result<usize>` (inserts a blank/grid page, shifts
ink via `InkCanvas::insert_page_at`, writes annotations + incremental save, rebuilds the rasterizer
bytes, marks the session dirty at `now_ms`), `create_notebook(pages, template) -> Result<Session>`
(in-memory new notebook), `create_notebook_at(path, pages, template) -> Result<Session>` (writes
the new notebook PDF atomically to `path` and opens it clean). Re-exports `PageTemplate`.

`pdfnotes-ink` (no GUI deps; page coordinates = PDF points, **origin top-left, y down**):
- `InkPoint { x, y }` (`new`, `distance_to`, `clamped(PageSize)`); `geometry::{distance_to_segment,
  distance_to_polyline, point_in_polygon (even-odd), segments_intersect}`.
- `Stroke { id: StrokeId, page, style: StrokeStyle, points, pressures, sharp }` (`bounds() -> Option<(min_x,min_y,max_x,max_y)>`; `StrokeId::new(u64)` public);
  `StrokeStyle::{PEN, HIGHLIGHTER}` (= medium), `StrokeStyle::pen(size)`, `StrokeStyle::highlighter(size)`,
  `StrokeSize::{Small, Medium, Large}` with `scale()` 0.6 / 1.0 / 1.8 (`StrokeStyle::PEN_WIDTH_PT=1.9`,
  `HIGHLIGHTER_WIDTH_PT=10.5`). `StrokeKind`.
- `Tool { Pen, Highlighter, Eraser, Lasso, Shape, FixedPen }`; `Tool::stroke_style(size)`, `Tool::stroke_kind()`
  (`FixedPen` — the "fineliner"/focused mode — draws a `StrokeKind::FixedPen` stroke with
  `StrokeStyle::fixed_pen(size)` (base width `FIXED_PEN_WIDTH_PT` 1.6 pt): constant width from start
  to end, no taper, no pressure modulation (pressures are not stored), round caps; good for tidy
  notes). Shortcut `F`.
  (`Shape` draws with the pen style/colour at the current size).
- `shapes` + sharp rendering: shape strokes are committed with `Stroke.sharp = true`; the ribbon
  renderer then draws straight segments with constant width to the corners, clamped miter joins
  (max 2.5× radius) and butt caps (no Catmull-Rom rounding, no taper) — crisp 90° rectangle
  corners. `sharp` is persisted in the PDF private payload (`/S 1`) and part of the ink-layer
  signature. `ShapeKind::{Rectangle, Ellipse, Line, Arrow}` (`ALL`, `label()`), `shape_points(kind, start, end)`
  (drag box defines the shape; rectangle/ellipse are closed polylines, ellipse has 48 segments closed
  with the exact start point, line is `[start, end]`, arrow is shaft + two open barbs at the end;
  drags smaller than `MIN_SHAPE_SIZE_PT` produce nothing). `InkCanvas::shape_kind()/set_shape_kind`,
  `active_shape() -> Option<(ShapeKind, Vec<InkPoint>)>` for live preview; shape drags commit an
  ordinary stroke with `sharp = true` (pen style, pen colour, current size, no pressures) as one
  undo step, and `cancel`/tool switch aborts them. Sharp strokes are drawn by the ribbon renderer
  as straight segments with constant width to the corners, clamped miter joins (max 2.5x radius)
  and butt caps (no Catmull-Rom rounding, no taper) — crisp 90-degree rectangle corners. `sharp`
  is persisted in the PDF private payload (`/S 1`) and part of the ink-layer signature.
`EraserMode { Object (default), Partial }`: `InkCanvas::eraser_mode()/set_eraser_mode`; in
`Partial` mode the eraser cuts only the part of a stroke under the eraser circle (radius
`ERASER_RADIUS_PT + width/2`), splitting the stroke into pieces (crossing points and pressures
are interpolated; the first piece keeps the original `StrokeId`, further pieces get fresh ids;
one undo step per erase gesture).
- `smoothing`: `Stabilizer::new(strength)` (0..=0.9, **default 0.35** — gentle GoodNotes-like
  filter; exponential input filter with adaptive catch-up: when the pointer jumps more than
  `CATCH_UP_DISTANCE_PT` (14 pt) from the smoothed position it snaps to the raw point so fast
  flicks never lag). `smooth_stroke` / `smooth_scalars` (Chaikin) are kept as optional helpers.
- `ribbon` (GoodNotes-style ink renderer): turns the sampled centerline into a smooth ribbon —
  Catmull-Rom spline resampled at ~1.25 pt spacing, nearly constant ballpoint width, gentle
  touch-down ramp at the start (65 % → 100 % over 1.5 pt) and pen-lift taper at the end
  (100 % → 30 % over 6 pt), real stylus pressure modulates pen width (65 %..100 %), highlighter is
  constant-width, both caps are round (8 segments), single taps are discs. **Curvature-limited
  width**: when the pen reverses direction (a hairpin/U-turn tighter than the stroke radius) the
  inner rail of the ribbon would fold over itself and leave kinks; the radius at each sample is
  clamped to 0.85 × the local curvature radius (circumcircle of samples ±1.5 pt, propagated ±3
  samples), so the ribbon narrows smoothly through the turn and never crosses itself
  (`outline.rs` test `a_reversing_pen_stroke_does_not_fold_its_rails`).
- `outline`: `stroke_outline(&Stroke) -> Outline { vertices, triangles }` triangulates that ribbon
  as a strip (used for the live active-stroke preview) and `stroke_fill_path(&Stroke) -> Vec<InkPoint>`
  returns the closed outline polygon for nonzero-winding rasterization (used by the retained ink
  layer; crossings and loops fill correctly).
- Images (screenshots): `ImageElement { id, page, origin, width_pt, height_pt, pixel_width, pixel_height, data, format: ImageFormat::Png|Jpeg }`
  in `image`. `InkCanvas` stores them alongside strokes: `images()`, `images_on_page(page)`, `image(id)`,
  `add_image(element, PageSize)` (clamps to page, one undo step), `replace_images(Vec<ImageElement>)`.
  Images are selectable objects for the lasso (selection/move/scale/delete/bounds include them), the
  object eraser removes them, undo/redo/page insertion shift them. `image::centered_placement(page_size,
  px_w, px_h, fraction)` centres an image in the page keeping aspect (60 % width by default),
  `image_dimensions(bytes)` sniffs format + size (PNG IHDR / JPEG SOF).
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
  **Highlighter snapping to text lines** (`pdfnotes_ink::highlight::snap_highlighter_to_lines`,
  `InkCanvas::set_text_lines(Vec<TextLine>)` / `text_lines()`): the shell feeds the page's text
  lines (from `PdfDocument::text_lines`) to the canvas; when a highlighter stroke is released over
  text, it is replaced by one straight highlight per touched text line — two points at the line's
  vertical centre (`TextLine::center_y`), spanning the line's text extent plus
  `HIGHLIGHT_LINE_PAD_PT` (2 pt) on each side, `sharp = true` (butt caps) and no pressures
  (`pressures` cleared). The stroke is sampled every 1.5 pt along the polyline; every sample is
  assigned to exactly one — the **nearest** — text line (vertical distance to the line box,
  tie-broken horizontally; candidate lines must cover the sample's x within `0.75 * line height`
  (min 6 pt) and be within `0.75 * line height + 4 pt` vertically). A line counts as touched when
  at least 2 samples are assigned to it (1 for very short strokes), so a stroke along one line
  highlights only that line even with tight line spacing, while a stroke wandering across lines
  highlights each line it passes. Several touched lines yield several strokes (top to bottom; one
  undo step for the whole gesture, fresh ids). Strokes that touch no text line stay free, pen
  strokes are never snapped. `set_page` clears the text lines. This is a **line-box snapping
  heuristic** (it follows the line when the stroke is near enough), not semantic text editing —
  the highlight is a normal highlighter stroke in the PDF. The live preview while dragging shows the
  snapped result for the touched lines; the same snapping runs on release.
- Drawing pipeline: raw samples are clamped, run through the `Stabilizer` (default 0.35, adaptive
  catch-up above 14 pt), kept if >= `MIN_POINT_DISTANCE_PT` from the last sample; on `pointer_up`
  the last raw pointer position is appended (stroke ends at the pen). The centerline is stored
  **raw**; smoothing (Catmull-Rom), the ballpoint width profile and the end tapers happen at render
  time in `ribbon`. `Stroke.pressures` is empty unless the gesture carried real stylus pressure
  (aligned to `points`); otherwise the width is constant (with taper). New strokes use
  `Tool::stroke_style(canvas.size())`; existing strokes keep their width.
- Semantics: pen/marker start a stroke on down and sample points >= `MIN_POINT_DISTANCE_PT` (0.75 pt)
  apart; all points clamp to the page. **Eraser default is whole-object** (split mode via the Settings "Split eraser" checkbox; `EraserMode::Partial` splits): it
  erases only the touched part, splitting strokes at the eraser circle (`ERASER_RADIUS_PT` 8 +
  `width_pt/2`, interpolated crossing points). `pointer_move` calls `erase_along(from, to)` once
  per drag step: hit test = capsule swept between the two pointer samples
  (`geometry::polyline_hits_capsule`, squared distances, per-segment bbox rejection, per-stroke
  bbox pre-check); only hit strokes are split, against the few eraser circles near their bounding
  box (`circle_range_along`) — no per-sample rescans, no gaps. Pieces of a stroke that had no stored pressures get none either (simulated at
  render time), so partial erasing never changes a stroke's thickness. `EraserMode::Object` removes
  whole touched strokes. One gesture = one undo step.
  **Lasso**: polygon (>= 3 points) selects current-page strokes with a point inside or a segment
  crossing the polygon; dragging a selected stroke (within `SELECTION_HIT_TOLERANCE_PT` 6 + width/2)
  moves the whole selection (clamped, one undo step); `delete_selection` removes it.
  `cancel` drops drawings/lasso, restores a move, leaves erasing as is. `set_tool`/`set_page`
  cancel gestures; leaving lasso or changing page clears the selection. Undo/redo are whole-canvas
  snapshots, capped at `MAX_UNDO` (100).
  **Lasso rotation**: `rotate_selection(angle_rad, PageSize) -> bool` turns the selected strokes
  (and images, in 90° steps: the box is turned around its centre and the width/height follow the
  rotation) around the centre of the selection bounds, clamped to the page, one undo step; and the
  interactive trio `begin_rotate()`, `rotate_gesture(angle_rad, PageSize)` (live, absolute angle
  relative to the gesture snapshot), `end_rotate()` / `cancel_rotate()` mirror the scale gesture.
  **Page management**: `InkCanvas::delete_page_at(index)` drops the ink of that page, shifts the
  later pages up one (and rewrites undo/redo the same way); `move_page(from, to)` remaps the page
  index of every stroke and image (and the active page) for a reorder.
  **Highlighter live preview**: `active_preview() -> Vec<Stroke>` returns the strokes the current
  gesture would commit — for a highlighter over text that is already the snapped straight
  highlight(s) per touched text line (a free stroke keeps its raw shape); the desktop paints
  these instead of the raw active stroke.

`pdfnotes-desktop` (binary, GUI only — logic lives in `pdfnotes-viewer`/`ink`/`session`/`pdf`):
- `pdfnotes-desktop [file.pdf]`. UI: full-window canvas (pages with soft shadows), floating rounded
  toolbar at the top centre (`egui::Area` + `theme::toolbar_frame`) — the **position is a setting**
  (Settings → Toolbar: Top/Bottom, persisted in `WorkspacePrefs::toolbar_position`) — with
  custom-painted vector icons (`icons::icon_button`): Pen, **Fineliner** (constant-width pen, `F`),
  Marker, Eraser, Lasso, the **shape** tool (button shows the current shape; clicking again while
  active — or pressing `S` — opens the "Shape" popover with Rectangle/Ellipse/Line/Arrow), S/M/L
  size dots, colour swatches (`icons::color_swatch_button`, `pdfnotes_ink::palettes`),
  Undo/Redo/Trash, AddPage, the page indicator (`n / m`, click or `G` to jump) and **Settings**
  (gear). Rarely used actions live in the settings screen: Theme (segmented Dark / Offwhite /
  Light), Toolbar position (Top / Bottom), New notebook, Open PDF…, Export pages…, Insert page,
  **Insert image…** (Cmd/Ctrl+I, PNG/JPEG placed centred at 60 % page width, switches to the lasso
  tool); Drawing (Stabiliser slider with a numeric value + hint, Eraser mode Whole / Split). Images
  are painted as one cached texture quad each (`image_decode.rs`: PNG via `png`, JPEG via
  `jpeg-decoder`; `paint_images`), i.e. outside the ink layer and with no per-frame work. The size
  presets are disabled while a non-drawing tool is active.
- **Themes** (`theme::Mode::{Light, Offwhite, Dark}`, stored in egui context data; **Dark is the
  default**; the toggle cycles Light → Offwhite → Dark; `Cmd/Ctrl+Shift+D`): Dark follows the Tokyo
  Night palette (canvas #1A1B26, tab bar #16161E, toolbar #1F2335, border #292E42, text #C0CAF5,
  accent #7AA2F7, selection #7DCFFF, error #F7768E, dark paper #16161E). Offwhite is a warm
  cream-paper theme (canvas #ECE7DB, toolbar #F6F1E5, border #D8CFBC, text #4A4236, accent #B06A3A,
  tab bar #E6DFD0) with warm-tinted pages. Light is the neutral cool theme. `theme::page_look(ctx)`
  gives the page appearance: Dark inverts pages (black paper, light text) and `ink_layer::dark_ink_color`
  renders near-neutral ink light; Offwhite multiplies the white raster by #FAF6EC and uses the warm
  page fill for transparent pixels; Light keeps plain white. Page textures and thumbnails track the
  full `Mode` and re-render on theme changes. All colours live in `theme::c(ctx) -> Palette`;
  shadows/frames take `ctx`.
- Above the canvas, docked to the very top of the window, is the **tab bar**
  (`egui::TopBottomPanel::top("tab-bar")`, `theme::c(ctx).tab_bar_fill`): sidebar toggle at the left
  end, one tab chip per open document (`×` closes / Cmd/Ctrl+W), **split-screen** toggle pinned to the
  right end.
- Popovers (`Popover { None, Settings, AddPage, NewNotebook, Shape, Export }`, `theme::popup_frame`):
  **AddPage** = one entry per `PageTemplate` (Blank, Grid, Ruled, Dotted, Isometric, Hexagonal)
  → `Session::insert_page_after`; **NewNotebook** = one entry per template → `Session::create_notebook_at`
  → save dialog → `Session::create_notebook_at`; **Shape** = shape picker; **Export** = page range
  text + PDF/PNG + Export…. Popovers close on canvas press, Escape or toggling the button. The file
  name lives in the window title (focused tab).
- **Page sidebar**: collapsible left `SidePanel` (toggle button with the sidebar icon in the tab
  bar; state persisted in `WorkspacePrefs::sidebar_open`), listing every page of the focused tab as
  a vertical, scrollable list of thumbnails (cell size `thumbnails::thumbnail_cell_size(width_pt, height_pt)`:
  96 px wide, height follows the page aspect ratio → landscape pages are wide and short, portrait
  pages tall; numbered, current page outlined
  in the accent colour). Clicking a thumbnail (or its label) scrolls the focused pane to that
  page; the sidebar auto-scrolls to follow the current page. Thumbnails are rendered lazily in a
  background `ThumbnailWorker` (own thread, `render_page_content`, `thumbnail_spec` = resolution
  for the thumbnail width, theme-aware like page textures), requested for the visible rows first
  (`thumbnail_request_order`), deduplicated in a `ThumbnailQueue`, at most 2 in flight. The
  thumbnail cache is invalidated when the page count changes (page inserted) or the theme flips.
- **Tabs & panes**: `tabs: Vec<DocumentTab>` where `DocumentTab { id, title, path, session, worker,
  textures, pending, failed, failed_save_revision }` (one session + renderer per tab) and
  `panes: [Pane; 2]` with `Pane { tab: Option<u64>, state: ViewerState }`. Page textures are keyed
  per `(pane, page)` (`textures: HashMap<(usize, usize), PageTexture>`, `pending`/`failed` are
  per-pane vectors; `RenderJob.pane` routes results) and retained ink layers per
  `(tab, pane, page)`: a split view can show the same page at two zooms, and a shared texture/layer
  made the panes fight over the resolution (the other pane went blurry and flickered). `split: bool`
  shows pane 0 (left) and pane 1 (right) adjacent, separated by a single 1 px draggable divider line on
  the seam (3 px accent while hovered/dragged; `split_ratio`, clamped 0.15..=0.85; the vertical
  scrollbars move to the outer edges while split); each pane has its own camera, and both panes may show the
  same tab (shared ink, independent scroll/zoom). Split can be enabled with a single tab (same
  document in both panes) and stays on across tab closes as long as any tab remains. The focused
  pane receives toolbar actions, shortcuts and ink input; pressing in a pane focuses it. Tab clicks assign the tab to the focused pane (in
  split mode, if the other pane already shows that tab and this pane had one, the tabs swap).
  Closing a tab saves it if dirty and falls back to a neighbouring tab (`×` or Cmd/Ctrl+W). Opening
  a file that is already open focuses its tab. Every tab syncs/autosaves independently (`save_all`,
  `save_on_exit`, `autosave` iterate all tabs); Cmd/Ctrl+S saves all dirty tabs. A failed autosave
  is not retried for the same ink revision (`DocumentTab::failed_save_revision`), so permission
  errors do not spam; new edits or manual save retry.
- Rendering: the worker rasterizes pages with `PdfDocument::render_page_content` (no annotation
  appearances) so ink is always drawn from the editable canvas; `draw_pane` sets the pane viewport,
  handles wheel/pinch zoom at the cursor (Shift+wheel pans horizontally), pointer gestures and
  per-pane scrollbars (ids `("h-scrollbar", pane)`, `("v-scrollbar", pane)`), requests renders for
  the visible pages (`DocumentTab::request_renders`, up to `render_worker_count() + 2` jobs in
  flight) and paints page backgrounds, loading shimmer and ink (`stroke_outline` + `egui::Mesh`)
  clipped to the pane.
- **Scroll performance**: the worker is a pool of `render_worker_count()` threads (2..=4, bounded
  by the CPU count) that renders pages in parallel and converts each raster into its `egui` texture
  (dark/offwhite pixel treatment included) before handing it back, so the UI thread does no
  per-pixel work. `request_renders` submits the visible pages first, then **prefetches** the
  neighbours (current ± 1/± 2, only pages with no cached texture, never while zooming) so one
  scroll step lands on a ready texture. Page textures and ink layers are cached in a window around
  the current page (`TEXTURE_KEEP_BEHIND` = 1, `TEXTURE_KEEP_AHEAD` = 2, plus every visible page;
  `page_kept_in_cache` / `prune_textures_to_visible_panes`) instead of only the visible pages, so
  scrolling back and forth reuses rasters instead of re-rendering from scratch. `[profile.dev.package."*"]
  opt-level = 3` in the workspace `Cargo.toml` keeps the rasterizer fast in debug builds (hayro and
  vello_cpu are ~20× slower unoptimized).
- **Deep zoom sharpness**: (1) *Ink*: the retained ink layer texture is capped at 2048 px side / 6M px
  (`ink_layer::fit_scale`), so at deep zoom its resolution is below the screen's. When the desired
  scale (zoom × pixels_per_point, physical px per pt) exceeds the texture scale by more than 1.4×
  (`ink_layer::should_use_vector_ink`), the ink layer texture is not used/painted; instead
  `paint_vector_ink` draws the committed strokes of the page as vector meshes (`stroke_outline` +
  `egui::Mesh`, dark-mode colours via `dark_ink_color`), only strokes whose bbox reaches the visible
  page region — crisp at any zoom, same code path as the live active stroke. At normal zoom the
  texture stays (one quad). (2) *Page content* (e.g. thin grid lines on squared paper):
  `render_spec_for_page` caps the full-page raster to the pixel budget (~566 dpi on A4), and at
  deep zoom `draw_pane` requests a **viewport tile** via `RenderJob { region: Some(region) }` →
  `PdfDocument::render_page_region` at the full desired dpi (e.g. 1152 dpi for zoom 8 on Retina),
  covering the visible page region plus 50 % margin (clamped to the page; falls back to the visible
  region if the expanded one would exceed the budget), requested once zooming settled (`zoom_stable`) and
  re-requested only when the cached tile does not cover the visible region or the zoom changed >5 %.
  The tile texture (cached per `(pane, page)` in `DocumentTab::tiles`, pruned like page textures) is
  painted opaque over the page raster at its region (sub-pixel exact, snapped to the page pixel grid).
  All page content is handled generically (text, images, vector graphics); no special-casing of grids.
- Pointer handling per pane: press → focus pane, close popover; lasso scale handle → `DragMode::Scale`;
  page hit (`state.page_at`) → `ink.set_page` + `pointer_down_with_pressure` (`DragMode::Ink`); else
  `DragMode::Pan`. For the highlighter tool the press also feeds the page's text lines
  (`PdfDocument::text_lines(page)`, cached) into `ink.set_text_lines` so committed highlighter
  strokes snap to the touched text lines. Gestures track `drag_pane`; one pane owns a drag at a
  time. Ink is committed and `session.sync` runs on release; the session debounces autosave (15 s
  after the last edit).
- **Page management UI**: Settings → Delete page (trash page icon), Move up / Move down
  (disabled at the ends of the document); the page sidebar rows also show ↑ / ↓ / ✕ buttons for the
  page under the pointer (and the current page). Deleting the only page is disabled. Each action
  rebuilds the viewer states (`rebuild_pane_viewers`), clears render textures/tiles and thumbnails,
  respawns the tab's render worker and saves the change immediately ("Page deleted"/"Page moved").
- **Colour picker (togglable)**: Settings → Toolbar → "Colour picker On/Off" (persisted) shows a
  `ColorPicker` icon button after the palette swatches; it opens `Popover::Color` with R/G/B
  sliders, an alpha slider for the highlighter, a hex field and a preview swatch. Writes to the
  active tool's colour (`InkCanvas::set_color`). Off by default (palette swatches only).
  `InkCanvas::pen_color()/set_pen_color(color)` and `highlighter_color()/set_highlighter_color(color)`
  give independent access to both colours (used by per-document settings; highlighter alpha is
  normalised like `set_color`).
- **Toolbar layout**: a separator (`toolbar_separator`) sits between the stroke-size dots and the
  colour swatches; the sidebar row actions (move up, move down, delete) are small icon buttons
  (`icons::icon_button_small` with `Icon::MoveUp/MoveDown/DeletePage`).
- **Page overview overlay**: `Icon::PageOverlay` in the tab bar toggles a scrollable thumbnail
  grid over the canvas (`page_overlay_ui`): every page as a thumbnail (same `thumbnails` cache /
  `thumbnail_request_order`), current page outlined, click → `goto_page` + close; click on the
  backdrop or Esc closes.
- **Fit width per page**: Settings → Toolbar → "Fit width per page On/Off" (persisted) sets
  `ViewerState::set_fit_width_per_page(true)`: in fit-width mode every page fills the viewport
  width at its own zoom (`zoom_for_page(page)`), so mixed page sizes all fit. Scroll offsets are
  kept in stack pixels in that mode (`goto_page`, `scroll_by_px` convert); the default (widest
  page) is unchanged.
- **Per-document settings**: the desktop captures tool, size, pen/highlighter colour, stabiliser,
  eraser mode and shape kind for each open document (on close and in `workspace_snapshot`) into
  `WorkspacePrefs::documents` and re-applies them when the document is opened/restored
  (`apply_doc_prefs`).
- **Lasso rotation**: the selection has two handles — the bottom-right scale handle and a ring
  handle above the top edge (offset `ROTATE_HANDLE_OFFSET_PT` 26 pt, joined to the selection centre
  by a thin stem). Dragging the ring rotates the selection around its centre (`DragMode::Rotate`
  with the pointer's angle at the press as the origin), live via `InkCanvas::rotate_gesture`.
  Threshold 12 px like the scale handle.
- Persistence: each tab's `Session` writes its own PDF (incremental, atomic temp+rename, no sidecar
  files) — Cmd/Ctrl+S, autosave, on quit and on window close (`close_requested` / `on_exit`).
  The exit path serializes dirty tabs on the UI thread and writes the bytes on the background
  `save_worker` thread; the window close is deferred (`CancelClose`, then a fresh `Close` once the
  writes finished) so large PDFs never freeze the window while closing; a failed exit write keeps
  the window open and shows the error. The frame hook coalesces the per-frame workspace snapshot
  with a cheap fingerprint (`workspace_fingerprint`) so unchanged frames do no snapshot/encode.
  Short-lived status pill "Saved"/"Autosaved"/"Page added"/"Page deleted"/"Page moved"/"Notebook created".

`notes-ffi` (UniFFI facade for Android/iOS shells; crate `notes_ffi`, UDL `crates/notes-ffi/src/notes_ffi.udl`):
- `Session` (object, UniFFI `Arc`-based, methods take `&self`; interior `Mutex`): `new(bytes)`
  (default constructor), `open_file(path)`, `create_notebook(pages, template)`, `page_count()`,
  `page(i)`, `pages()`, `render_page(page, dpi)` (content only, straight RGBA8 — the shell draws
  the ink), `render_page_with_annotations(page, dpi)`, `text_lines(page)`, `tool()/set_tool(name)`
  (`pen|fineliner|highlighter|eraser|lasso|shape`), `set_size` (`small|medium|large`),
  `color()/set_color("#rrggbb")`, `set_eraser_mode` (`whole|split`), `set_shape_kind`
  (`rectangle|ellipse|line|arrow`), `set_stabilizer(0..=0.9)`, `ink_page()/set_ink_page(page)`,
  `pointer_down(event, w, h)`, `pointer_move(event, w, h)`, `pointer_up() -> CommitResult{dirty,
  can_undo, can_redo}`, `cancel()`, `undo()/redo()`, `delete_selection()`, `clear_selection()`,
  `selection_bounds()`, `scale_selection(factor, w, h)`, `rotate_selection(angle, w, h)`,
  `begin_scale()/scale_gesture(factor, w, h)/end_scale()/cancel_scale()`,
  `begin_rotate()/rotate_gesture(angle, w, h)/end_rotate()/cancel_rotate()`,
  `can_undo()/can_redo()`,
  `active_preview() -> [PreviewStroke{points, width_pt, color, alpha, sharp}]` (live stroke or the
  snapped highlights a highlighter over text will commit), `ink_revision() -> u64` (monotonic:
  changes on commit/erase/undo/redo/page ops), `strokes_on_page(page) -> [PreviewStroke]` (the
  committed strokes for vector drawing by the shell — no page re-rasterization needed after a
  stroke), `active_shape() -> ShapePreview{kind, points}?` (live shape drag), `lasso_path() ->
  [f32]?` (live lasso polygon), `selection_handles() -> [scale_x, scale_y,
  centre_x, centre_y, rotate_x, rotate_y]?` (rotate handle 26 pt above the top edge),
  `insert_image(bytes, w, h)` (PNG/JPEG centred at 60 % of the page width, switches to the lasso),
  `stroke_count()`, `insert_page(after, template)`, `delete_page(page)`, `move_page(from, to)`,
  `is_dirty()`, `sync(now_ms)`, `autosave_due(now_ms)`, `save() -> bytes`, `save_to_file(path)`,
  `export_pages([..])`, `export_pages_as_png([..], dpi, out_dir)`. `PointerEvent{page, x, y,
  pressure?}` is in page points (top-left origin); `PageInfo{index, width_pt, height_pt}`;
  `PageRect{x, y, width, height}`; errors are a flat `NotesError` enum
  (`InvalidPdf|PageOutOfRange|InvalidSpec|Render|Encode|Io`).
- `Viewer(page_sizes: [w0, h0, w1, h1, ...])`: `set_viewport_size(w, h)`, `zoom()`, `set_zoom(z)`,
  `zoom_in()`, `zoom_out()`, `fit_width()`, `scroll_pt()`,
  `scroll_by_px(dy)`, `pan_x()`, `pan_x_by(dx)`, `zoom_by_at(factor, x, y)`, `goto_page(page)`,
  `current_page()`, `visible_pages()`, `page_rect(page)`, `page_at(x, y) -> PageHit?{page, x, y}`,
  `page_to_screen(page, x, y) -> PageRect?` (x/y of the rect hold the point),
  `screen_to_page(page, x, y) -> PageRect?`.
- `core_version() -> string`. Bindings:
  `cargo run -p notes-ffi --bin uniffi-bindgen -- generate --library target/release/libnotes_ffi.{so,dylib,a} --language kotlin|swift --out-dir <dir>`
  (`uniffi` feature `cli` in the crate; `unsafe_code` is only relaxed for the generated scaffolding —
  `#![allow(unsafe_code)]` at the top of `lib.rs`).

Android shell (`apps/pdfnotes-android/`): Kotlin/Compose project mirroring the desktop look and
behaviour — `Theme.kt` (the same Dark/Offwhite/Light palettes + page filter: dark inverts paper,
offwhite tints it), `Icons.kt` (vector icons drawn with Canvas, same glyphs as the desktop),
`Ink.kt` (vector ink: cached `Path` strokes in page points, `rgbaToImageBitmap`), `NotesScreen.kt`
(single floating pill toolbar in the desktop order and sizes: 40 dp buttons / 24 dp icons for
Open, Save, Hand, Pen, Fineliner, Marker, Eraser, Lasso, Shape, undo/redo/trash, add page,
page indicator, settings, with S/M/L sizes (30 dp) and the pen/highlighter colour swatches
(32 dp); shape picker row; add-page template row; page overview grid with thumbnails and per-row
move/delete actions; settings dialog for theme, eraser mode, new notebook; bottom-left pill with
page indicator + fit/± zoom), `MainActivity`
(edge-to-edge, dark/light system bar icons follow the theme).
- Rendering: page rasters come from `Session.renderPage(page, dpi)` (content only) at a dpi bucket
  derived from the zoom (`zoom*72`, 8-dpi steps) and are cached per page; committed ink is drawn as
  vector paths from `Session.strokesOnPage` (cached per `ink_revision`), the live stroke / snapped
  highlight from `activePreview`, shapes from `activeShape`, the lasso polygon from `lassoPath` and
  the selection handles from `selectionBounds`/`selectionHandles` — drawing or erasing never
  re-rasterizes the page. Page-overview thumbnails (48 dpi) are cached persistently in
  `thumbnails` and also seed `pageBitmaps` as an instant placeholder when jumping to a page whose
  full raster is still loading. A newly visible page renders a quick 72-dpi pass then the screen
  bucket; one semaphore permit covers both passes per page, visible pages come first, neighbours
  ±2 are prefetched only once every visible page is at the bucket (the finishing render calls
  `scheduleRender` to kick the next step), thumbnail renders share the same semaphore, stale
  renders of pages that scrolled away are cancelled, and at most 7 bitmaps are kept.
- Input: strokes are written with an active **stylus only** by default
  (`MotionEvent.getToolType` = `TOOL_TYPE_STYLUS` / `TOOL_TYPE_ERASER`; pressure from
  `getPressure(index)` forwarded, fingers have no pressure). The eraser end or a held stylus side
  button (`buttonState & BUTTON_STYLUS_PRIMARY|SECONDARY`) switches to the eraser for that stroke
  and restores the previous tool on lift. Fingers never draw: a finger drag pans/scrolls (with a
  `VelocityTracker`-driven decelerating fling, cancelled by the next touch) and two fingers
  pinch-zoom anchored at the midpoint and pan. While a stylus gesture is active, finger/palm
  pointers are ignored (including a pen-up that arrives as `ACTION_POINTER_UP` with a resting palm
  still down — the stroke ends and the remaining pointers are ignored until all are lifted); a
  stylus touch during a finger pan switches to drawing. **Hand** makes the stylus pan. Settings →
  Input has an opt-in "Finger drawing" fallback (`SharedPreferences` `finger_draw`, default off;
  off = "Stylus only"). Lasso selection has scale (bottom-right) and rotate (top) handles. Every
  interaction bumps a `tick` state read in the Canvas draw block, so the canvas redraws (earlier
  the Viewer changes never invalidated the Compose draw).
- Persistence: SAF picker with persistable write permission; the picked URI is remembered
  (`SharedPreferences` `last_uri`) and reopened on launch, the theme is persisted (`theme`); manual
  Save writes back to the URI (or `CreateDocument` save-as for documents without a writable URI);
  autosave every 15 s after an edit (`sync`/`autosaveDue`/`save`) and a best-effort save on
  `ON_STOP`. `flushSave`/`saveBytes` are synchronous only in the lifecycle path.
- Build: UniFFI bindings (`uniffi.notes_ffi`, JNA) generated from `crates/notes-ffi`; the Rust
  library is built per ABI into `app/src/main/jniLibs/<abi>/libnotes_ffi.so` by
  `scripts/android-apk.sh` (needs `cargo-ndk` + Android SDK/NDK + Gradle) and by
  `.github/workflows/android.yml`, which attaches the APK to the `v0.1.0` release on `main`
  (`pdfnotes-android.apk`). Generated bindings, `jniLibs/*.so`, `.gradle`, `app/build` and
  `local.properties` are git-ignored.

iOS shell (`apps/pdfnotes-ios/`): SwiftUI app (`NotesApp.swift`, `NotesScreen.swift`) with a
`project.yml` XcodeGen spec. `NotesScreen` mirrors the Android shell: toolbar
(Open/Hand/Pen/Marker/Eraser/Lasso/Undo/Redo/Save), page indicator, `fileImporter` picker, a
`Canvas` painting each visible page (`Viewer.visiblePages()` / `pageRect`) from
`Session.renderPageWithAnnotations`, `DragGesture` touches as `PointerEvent`s, Hand mode scrolling
via `Viewer.scrollByPx`, Save writing back to the imported URL (security-scoped) or exporting to
a temp file. `.github/workflows/ios.yml` builds the static `libnotes_ffi.a` for
device/simulator, generates the Swift bindings (`uniffi.notes_ffi` — `notes_ffi.swift`), generates
the Xcode project and produces an (unsigned) `NotesApp.ipa` attached to `v0.1.0` on `main`.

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

## 4b. Building the Windows .exe (cross-compile from macOS)

The desktop app cross-compiles on macOS without a Windows machine using
[`cargo-xwin`](https://github.com/rust-cross/cargo-xwin) (it downloads the MSVC
headers/libs and links with `lld`):

```sh
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin
cargo xwin build --release -p pdfnotes-desktop --target x86_64-pc-windows-msvc
# -> target/x86_64-pc-windows-msvc/release/pdfnotes-desktop.exe (GUI subsystem, no console)
```

The exe links dynamically against the Microsoft C runtime (`VCRUNTIME140.dll` /
`api-ms-win-crt-*`), which is present on Windows 10/11; a fully static CRT would
need `-C target-feature=+crt-static`.

**Windows resources** (`apps/pdfnotes-desktop/resources/` + `build.rs`): the exe embeds an
application manifest (`asInvoker`, DPI awareness per-monitor v2, supported OS list, common
controls v6), a version resource (`ProductName`/`FileDescription`/`FileVersion`) and an icon. The
build script compiles `resources/app.rc` with `RC_<target>`/`RC`/`llvm-rc`/`rc`/`windres` (whichever
is found; on macOS install LLVM via Homebrew for `llvm-rc`, then `PATH=/opt/homebrew/opt/llvm/bin:$PATH`)
and links the `.res` into the exe. The manifest/version info/icon are important for SmartScreen and
antivirus heuristics: an unsigned exe without them looks much more suspicious. A GitHub Actions workflow
(`.github/workflows/windows.yml`) builds the exe on every push (artifact) and attaches it to the
`v0.1.0` release when present. The prebuilt exe is a **release asset**
(`https://github.com/steadily233/pdfNotes/releases/download/v0.1.0/pdfnotes-desktop-windows-x64.exe`,
SHA-256 `176f0a30…`); `dist/` is git-ignored.
The macOS/Linux binaries use the same command without `xwin`
(`cargo build --release -p pdfnotes-desktop`). The release profile uses
thin LTO + strip to keep the binary smaller.

## 5. Commands

```sh
cargo test --workspace                 # all tests (currently 381)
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
- **Deep zoom: viewport tiles instead of huge full-page textures.** Raising `MAX_DPI` to 1200 would
  allow a full A4 page at 1200 dpi = 9921 x 14031 px = ~139M px (531 MB RGBA, plus a copy in the
  egui `ColorImage` and the GPU texture → >1 GB peak) — measured hayro cost ~150 ms render, ~950 MB
  RSS peak for the raster + copy. That is too heavy for a routine zoom step and might exceed GPU
  texture limits. Keeping `MAX_PIXELS = 32M` (full-page A4 capped at ~566 dpi, `render_spec_for_page`)
  and rasterizing only the visible page region at the full desired dpi (`PdfDocument::render_page_region`,
  ~8 ms for a 3200x2000 px tile in release, <20M px) gives the same sharpness with bounded memory and
  works generically for all page content (grid lines, vector graphics, text, images) rather than
  special-casing grids. `MAX_DPI` stays 1200 so `dpi_for_zoom` can express zoom 8 on Retina (1152 dpi).
- **Ink at deep zoom: vector meshes instead of a larger texture.** The retained ink texture is capped
  at 2048 px per side / 6M px; the same tile trick would be much more work for strokes (they are
  re-drawn on every layer sync). Above 1.4x the texture scale (`should_use_vector_ink`) the committed
  strokes are painted directly as `stroke_outline` triangle meshes for the visible part of the page
  — crisp at any zoom, and fast because only visible strokes are outlined. At normal zoom the
  one-quad texture keeps performance.
- **Highlighter snapping to text lines** uses real text extraction from hayro's interpreter (`Device`
  trait, glyph runs → ink/advance boxes → grouped lines, `PdfDocument::text_lines`, cached per page),
  not a raster/darkness-projection heuristic. It is still a line-box snapping heuristic (tolerance =
  half line height + half highlighter width): the highlight follows a line when drawn near it and
  becomes a straight `sharp` highlighter stroke spanning the line's text extent; non-text areas and
  scanned pages stay free. Snapping happens on release (live preview is the raw stroke).

## 7. Known limits / edge cases

- Sub-pixel pages (e.g. 0.5 pt at 18 dpi) rasterize to 0 px in hayro and are rejected with `InvalidSpec`.
- Encrypted PDFs: `InvalidPdf` (no password API yet).
- Desktop ink is not persisted: closing the app loses annotations. Highlighter is drawn with plain
  alpha blending (no multiply), strokes have no pressure/smoothing, no eraser partial-stroke mode.
- `render_page` rebuilds its `RenderCache` each call (fine for CLI; add a cache handle when the mobile canvas needs repeated renders). hayro's `RenderCache` is `Rc`-based (`!Send`/`!Sync`) and the workspace forbids `unsafe`, so a shared/thread-local cache cannot be built here; consecutive pages re-parse fonts and glyph outlines.
- No font fallback assets beyond hayro's built-in standard fonts (`InterpreterSettings::default()`).
- Highlighter text snapping is horizontal-text oriented (a rotated text line becomes a tall box and is
  not highlighted sensibly); the live stroke preview does not show the snapped result until release;
  text lines of scanned pages (images) are not detected (no OCR).
- Viewport tiles are re-requested when the visible page region leaves the cached tile (50 % margin)
  and after zoom changes >5 %: during fast scrolling at extreme zoom the coarse page raster is shown
  until the tile arrives.

## 8. Roadmap (next steps in order)

1. **M0b**: verify real-world PDFs (rendered demo: `logicnotes.pdf` -> 992x1403 at 120 dpi). Possibly golden-image tests + large-file timing.
2. ~~**M1 PDF write path** (`pdfnotes-pdf`, `lopdf`): read/append `/Ink` annotations + `/AP` appearance streams + `/PieceInfo` private stroke data + `/OC` layer; incremental save; compacting rewrite. Roundtrip + interop tests (Preview/Acrobat/Chrome). Input: the `pdfnotes-ink::Stroke` list.~~ (done)
3. **M1b**: verify `pdfnotes-desktop` UX on real PDFs (zoom anchor at cursor, continuous scroll, page thumbnails).
4. **M2 remaining**: persist ink into the PDF (M1), stroke smoothing/velocity width, eraser modes, colours/width presets.
5. **M3 Shells**: `notes-ffi` (UniFFI) + SwiftUI/Compose apps (library = file list, import via Files/SAF, toolbar presets).
6. **M4 Hardening / release**.
