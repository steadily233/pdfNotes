# Handoff — pdfnotes

> **Starting fresh? Read [`HANDOVER.md`](HANDOVER.md) first** — it is the current state summary.
> This file is the historical changelog (newest entries at the top). The detailed code map lives in
> [`docs/CODEBASE.md`](docs/CODEBASE.md).

## Project in one paragraph

`pdfnotes` is a lightweight GoodNotes-style PDF annotation app written in Rust, targeting Android and iOS.
Hard constraints: **PDF is the only file format** (annotations live in a separate layer *inside* the PDF, no
sidecar files, no database), Rust core with thin native UI shells, pure Rust / no `unsafe` (must build on
macOS, Linux, Windows, Android, iOS — the developer only has a Mac, so everything is testable headlessly on
macOS), and a deliberately minimal feature set. Current state: a **desktop GUI** (eframe/egui) with
working ink tools (pen/highlighter/eraser incl. partial-split/lasso move+scale, colours, sizes,
stabiliser, pressure API), **persistent** — ink is stored inside the PDF as native `/Ink`
annotations (`pdfnotes-pdf`) and autosaved (`pdfnotes-session`), plus a headless PNG preview CLI.

### Latest change: ink ribbon at direction reversals (hairpin kinks)

- `pdfnotes-ink/src/ribbon.rs`: curvature-limited width on the smooth ribbon — the radius of each
  centreline sample is clamped to `0.85 × curvature radius` (circumcircle over samples ±1.5 pt,
  min propagated ±3 samples) so the inner rail of a tight U-turn never folds over the outer rail
  (that fold produced visible kinks/edges when the pen reversed direction while writing). The
  degenerate-tangent case (exact reversal) now falls back to the outgoing direction instead of
  `(1, 0)`.
- Tests (`crates/pdfnotes-ink/tests/outline.rs`): `a_reversing_pen_stroke_does_not_fold_its_rails`
  (strip quad winding never flips along the hairpin), `a_reversing_pen_stroke_stays_inside_its_bounds`.
- Applied to all smooth ribbons (pen, fineliner, highlighter); shapes (sharp) unchanged.
- 480 tests.

### Previous change: split-view zoom flicker fix, sidebar action icons, toolbar separator

- **Split-view flicker fix**: page textures are keyed per `(pane, page)` (were `(page)`), with
  per-pane `pending`/`failed` and a `RenderJob.pane`; retained ink layers are keyed
  `(tab, pane, page)`. Showing the same page in two panes at very different zooms no longer makes
  the panes fight over one shared texture scale (which made the other pane blurry and flicker).
  Pruning (`prune_textures_to_visible_panes`, ink-layer retain) follows the per-pane keys.
- **Sidebar action icons**: `Icon::MoveUp`, `Icon::MoveDown` (with `Icon::DeletePage`) via
  `icons::icon_button_small` in the sidebar rows instead of text arrows.
- **Toolbar separator** between the size dots and the colour swatches.
- 478 tests.

### Previous change: colour picker toggle, page overview overlay, per-page fit-width, per-document settings

- **Colour picker (togglable)**: Settings → Toolbar "Colour picker On/Off" (persisted
  `color_picker`); when on, an `Icon::ColorPicker` button after the swatches opens `Popover::Color`
  (R/G/B sliders, alpha for the highlighter, hex field, preview). `InkCanvas` gained
  `pen_color()/set_pen_color` and `highlighter_color()/set_highlighter_color` (alpha normalised).
- **Page overview overlay**: `Icon::PageOverlay` in the tab bar → scrollable grid of page
  thumbnails over the canvas; click jumps to the page and closes, backdrop click or Esc closes.
- **Per-page fit-width** (`pdfnotes-viewer`): `ViewerState::{fit_width_per_page,
  set_fit_width_per_page, zoom_for_page}` — in fit-width mode each page fills the viewport width
  at its own zoom; scroll is kept in stack px in that mode (`goto_page`/`scroll_by_px` convert).
  Desktop: Settings → Toolbar "Fit width per page On/Off" (persisted `fit_width_per_page`).
  Tests: `crates/pdfnotes-viewer/tests/fit_width_pages.rs`.
- **Per-document settings** (`prefs.rs`): `WorkspacePrefs::documents: Vec<DocumentPrefs>` (tool,
  size, pen/highlighter colour, stabiliser, eraser mode, shape kind, keyed by path) captured on
  close/snapshot and applied on open/restore (`apply_doc_prefs`, with key/hex helpers + tests).
- No text tool (user decision).
- 478 tests.

### Previous change: mobile shells use the new FFI (multi-page, hand scroll, pressure, SAF save)

- **Android** (`apps/pdfnotes-android/.../NotesScreen.kt`): `Viewer` drives the canvas — visible
  pages from `visiblePages()/pageRect()` painted as bitmaps, Hand toggle (or touch outside a page)
  drags through `scrollByPx`, page indicator `n / m` follows `Viewer.currentPage()`, `MotionEvent`
  pressure forwarded as `PointerEvent.pressure`, undo/redo re-render the page, Save writes back to
  the picked SAF URI (persistable read/write permission; fallback: export to the app's files dir).
  Bitmap cache is pruned to visible pages.
- **iOS** (`apps/pdfnotes-ios/.../NotesScreen.swift`): same model with SwiftUI `Canvas` + `Viewer`,
  Hand toggle, page indicator, `fileImporter` + write-back to the security-scoped URL, temp export
  fallback.
- Still not compilable on this Mac (no Android SDK/NDK, no Xcode): first real build happens in the
  CI workflows.

### Previous change: rotated pages (PDF y-flip) + FFI gesture/preview/image APIs

- **Rotated pages** (`pdfnotes-pdf`, tests `crates/pdfnotes-pdf/tests/rotated_pages.rs`): ink lives
  in *displayed* page space; the PDF user space is the unrotated `/MediaBox`. `AnnotatedPdf::page_size`
  now reports the displayed (rotation-swapped) size and `page_rotation(page)` exposes the `/Rotate`
  (inherited, normalised). New `PageSpace` maps ink (x, y) → PDF user space: `0: (x, H−y)`,
  `90: (y, x)`, `180: (W−x, y)`, `270: (W−y, H−x)`; applied to `/InkList`, the annotation `/Rect` and
  the `/AP` form (strokes), to image `/Rect` (corners mapped, bounding box) and the image form's
  orientation, and inverted on read (`read_annotations`, `read_images`). The old y-flip assumed the
  unrotated MediaBox (known limitation, now fixed).
- **notes-ffi** (same commit, tests in `crates/notes-ffi/tests/ffi.rs`):
  `begin_scale/scale_gesture/end_scale/cancel_scale`, `begin_rotate/rotate_gesture/end_rotate/
  cancel_rotate`, `active_preview() -> Vec<PreviewStroke{points (flattened), width_pt, color,
  alpha, sharp}>` (live stroke or snapped highlights), `selection_handles() -> [scale_x, scale_y,
  centre_x, centre_y, rotate_x, rotate_y]?` (scale handle = bottom-right of the bounds, rotate handle
  26 pt above the top edge), `insert_image(bytes, w, h)` (PNG/JPEG centred at 60 % width, lasso tool).
  Bindings regenerate (Kotlin/Swift) with the new API.
- 466 tests.

### Previous change: iOS shell + IPA workflow

- `apps/pdfnotes-ios/NotesApp/NotesApp/{NotesApp.swift,NotesScreen.swift}`: SwiftUI app (toolbar,
  `fileImporter` picker, canvas painting `CGImage` from `Session.renderPageWithAnnotations`,
  `DragGesture` → `PointerEvent`, undo/redo/save). XcodeGen spec `apps/pdfnotes-ios/project.yml`
  (deployment target iOS 16, links the static `libnotes_ffi.a`, imports `notes_ffiFFI`).
- `.github/workflows/ios.yml` (macos-15): builds the staticlib for `aarch64-apple-ios` and the
  simulator, generates the Swift bindings + modulemap with `uniffi-bindgen`, `xcodegen generate`,
  `xcodebuild` simulator build (unsigned check), device archive → `NotesApp.ipa` (unsigned unless
  a signing identity is configured), uploads the artifact and attaches `pdfnotes-ios.ipa` to the
  v0.1.0 release on main.
- Not verifiable on this Mac (no Xcode / iOS SDKs) — CI does the first real build. The IPA is
  unsigned (sideload via AltStore/Xcode); adding a personal team signing step needs Apple
  credentials in CI secrets.

### Previous change: Android APK pipeline + Android shell

- `apps/pdfnotes-android/` (Kotlin/Compose, Gradle 8.10/AGP 8.7/Kotlin 2.0, minSdk 26, JNA):
  `MainActivity` (SAF VIEW intent) + `NotesScreen` (toolbar, `ActivityResultContracts.OpenDocument`
  picker, canvas painting a `Bitmap` from `Session.renderPageWithAnnotations`, touches forwarded as
  `PointerEvent`s, undo/redo, save via `Session.save()`).
- `.github/workflows/android.yml`: installs NDK 27 + cargo-ndk + JDK 17 + Gradle; builds
  `libnotes_ffi.so` for arm64-v8a/armeabi-v7a/x86_64 into `jniLibs`, generates the Kotlin bindings
  from the `.so`, builds the APK (release-signed when `ANDROID_KEYSTORE_BASE64` +
  `ANDROID_KEYSTORE_PASSWORD`/`ANDROID_KEY_ALIAS`/`ANDROID_KEY_PASSWORD` secrets exist, otherwise
  debug-signed), uploads the artifact and attaches `pdfnotes-android.apk` to the v0.1.0 release.
- `scripts/android-apk.sh`: the same pipeline locally (needs `ANDROID_HOME`, `cargo-ndk`, Gradle).
- `cargo check -p notes-ffi --target aarch64-linux-android` passes (target installed locally).
- Not verifiable on this Mac: no Android SDK/NDK and no Gradle → the Kotlin project has never been
  compiled; the workflow does that on CI. The iOS shell is still to do (same FFI, Swift bindings
  generate: `uniffi-bindgen --language swift`).

### Previous change: notes-ffi (UniFFI facade for the mobile shells)

- New crate `crates/notes-ffi` (`notes_ffi` lib + `uniffi-bindgen` bin): UDL `src/notes_ffi.udl` +
  thin `Session` (PDF + ink + renderer + autosave behind a `Mutex`, `&self` methods as UniFFI
  wants) and `Viewer` (scroll/zoom/projection) objects over the cores, `core_version()`, flat
  `NotesError`. 13 integration tests in `crates/notes-ffi/tests/ffi.rs` call exactly what the
  Kotlin/Swift bindings call (open, render RGBA, draw, save/reopen, tools/colours/undo, page
  management/templates, text lines, scale/rotate, export, viewer hit-testing).
- Bindings verified: `cargo run -p notes-ffi --bin uniffi-bindgen -- generate --library
  target/debug/libnotes_ffi.dylib --language kotlin|swift --out-dir ...` produces
  `uniffi/notes_ffi/notes_ffi.kt` and `notes_ffi.swift` + header/modulemap.
- `unsafe_code = "deny"` for this crate (UniFFI scaffolding needs `#[unsafe(no_mangle)]`,
  allowed locally); `uniffi = 0.33`.
- UDL quirks found on the way: multiple attributes on one member must be in a single
  `[...]` list (`[Throws=NotesError, Name=open_file]`), and `[Name=...]` cannot be combined
  with `[Throws=...]` when listed separately (parse error) — use `[...]`; the default
  constructor must be `constructor(...)` (name `new`), others `[Name=...]`.
- Session scale test limit relaxed for debug builds (60 s/90 s instead of 10 s/15 s).

### Previous change: shared document bytes (memory) + leftover tmp cleanup

- **One copy of the document bytes**: `Session::open_shared(Arc<Vec<u8>>)` passes the same `Arc` to
  `PdfDocument::open_shared` (hayro's `PdfData` takes `Arc<T>` directly — no copy) and
  `AnnotatedPdf::open_shared` (`original: Arc<Vec<u8>>`). `Session::bytes` is an `Arc<Vec<u8>>` too.
  `open(Vec<u8>)` remains (wraps the `Arc`); `open_file` uses `open_shared`; the desktop
  `load_session` reads once and calls `open_shared`. Measured on a 744 MB PDF: `Session::open`
  RSS 1.2–2.2 GB before → **743 MB** after (≈ 1× the file); open time 649 ms → 20 ms.
- **Leftover temp files** (`.name.pdfnotes-tmp` from an interrupted atomic save, e.g. the app was
  killed while writing a large PDF): `Session::open_file` and `save_to_file` remove a stale
  `.<name>.pdfnotes-tmp` sibling; `pdfnotes_session::clean_up_temp_file(path)` is public for the
  desktop shell (called in `load_session`). The real target file is never touched by the cleanup.
- Tests: `open_shared_does_not_copy_the_document_bytes` (pointer identity + owner count),
  `a_leftover_temp_file_from_an_interrupted_save_is_removed_on_open`,
  `saving_removes_a_leftover_temp_file_too` (session.rs). 443 tests.

### Page templates (ruled, dotted, isometric, hexagonal)

- `PageTemplate` gained `Ruled`, `Dotted`, `Isometric`, `Hexagonal` (plus `ALL` and `label()`);
  `template_content(template, media_box)` builds the content stream (`ruled_content`,
  `dotted_content`, `isometric_content`, `hexagonal_content`, `grid_content`); constants
  `RULED_STEP_PT` = 22.677167 (8 mm), `DOT_STEP_PT` = 14.173228, `DOT_RADIUS_PT` = 0.45,
  `ISOMETRIC_STEP_PT` = 14.173228, `HEX_STEP_PT` = 19.84252 (7 mm). Insert page and New notebook
  both list all six templates. The hexagonal page is a tiling pattern (`/Pattern /P0`, cell
  `size × 3·size`, two staggered hexagon outlines) painted with one `re f` — ~900 bytes for a page.
- Desktop: per-template icons (`Icon::PageRuled/PageDotted/PageIsometric/PageHexagonal`), the
  Add-page and New-notebook popovers iterate `PageTemplate::ALL`.
- Tests (`crates/pdfnotes-pdf/tests/notebook.rs`): ruled lines render horizontally with white gaps,
  dots are sparse, isometric lines are diagonal, the honeycomb has many edge crossings, all
  templates work for new notebooks and inserted pages.
- Also fixed: `AnnotatedPdf::save` now carries `xref_section_count` into the next revision skeleton
  (`HANDOFF`), keeping repeated incremental saves' `/Prev` chain valid (regression tests in
  `delete_reorder.rs`).

### Page management, lasso rotation, highlighter live preview, CI

- **Lasso rotation**: `InkCanvas::rotate_selection(angle, PageSize)` + interactive
  `begin_rotate/rotate_gesture/end_rotate/cancel_rotate` (rotation around the selection centre,
  page-clamped, one undo step; images rotate in 90° steps so width/height follow). Desktop: a ring
  handle above the selection (offset 26 pt + stem), `DragMode::Rotate`.
- **Page deletion & reordering**: `AnnotatedPdf::delete_page(page)` / `move_page(from, to)` (page-tree
  surgery; annotations follow; deleted page's annotations detached), `Session::delete_page(page, now)`
  / `move_page(from, to, now)` (compact revision, rasters rebuilt, ink remapped via
  `InkCanvas::delete_page_at` / `move_page`), `ViewerState::delete_page` / `move_page` (camera
  follows the content). Desktop: Settings → Delete page (trash-page icon), Move up / Move down;
  sidebar rows show ↑ ↓ ✕ for the hovered/current page; `rebuild_pane_viewers` rebuilds the panes,
  render workers, textures/tiles and thumbnails; actions save immediately.
- **Highlighter live-snap preview**: `InkCanvas::active_preview()` returns the snapped highlight
  strokes a highlighter over text would commit; `paint_ink_overlays` paints them while dragging.
- **CI**: new `.github/workflows/ci.yml` (fmt + clippy `-D warnings` + tests on ubuntu/macos/windows;
  Linux windowing deps for eframe); `windows.yml` runs the tests too and uses checkout@v5 /
  upload-artifact@v5.
- Tests: 429 (new `crates/pdfnotes-ink/tests/lasso_rotate.rs`, `pdfnotes-pdf/tests/delete_reorder.rs`,
  `pdfnotes-session/tests/page_ops.rs`, `pdfnotes-viewer/tests/page_ops.rs`, plus three live-preview
  tests in `highlight_snap.rs`).

### Engine fixes (parallel agent)

Scope: deep-zoom sharpness (ink + page content) and highlighter snapping to text lines. Files touched:
`crates/pdfnotes-core/**`, `crates/pdfnotes-render/**`, `crates/pdfnotes-viewer/**`, `crates/pdfnotes-ink/**`,
`apps/pdfnotes-desktop/src/{app.rs,worker.rs,ink_layer.rs}`, `docs/CODEBASE.md`, this section.

**A1 — Ink sharpness at deep zoom (vector meshes).**
- `apps/pdfnotes-desktop/src/ink_layer.rs`: new `should_use_vector_ink(texture_scale, desired_scale) -> bool`
  (true when `desired_scale > texture_scale * 1.4`; `desired_scale` = zoom × `pixels_per_point`, texture
  scale capped by `MAX_TEXTURE_SIDE=2048` / `MAX_TEXTURE_PIXELS=6M`).
- `app.rs` `draw_pane`: when true for a visible page, the ink layer texture is not painted/synced; instead
  `PreviewApp::paint_vector_ink` draws the committed strokes as `stroke_outline` + `egui::Mesh` (only
  strokes whose bbox reaches the visible page region, dark-mode colours via `dark_ink_color`). Normal zoom
  keeps the retained texture. Active stroke preview, selection overlays, hit tests unchanged.

**A2 — Page sharpness at deep zoom (viewport tiles) — decision documented in CODEBASE.md §6.**
- `pdfnotes-core`: `MAX_DPI` 600 → **1200** (zoom 8 on Retina = 1152 dpi is expressible); `MAX_PIXELS` stays
  32M. A full A4 page at 1200 dpi (~139M px / 531 MB RGBA; measured hayro: ~150 ms, ~950 MB peak with a
  copy) is too heavy → full-page rasters are capped (`render_spec_for_page`), deep zoom renders only the
  visible page region at full dpi instead. Also new `TextLine` value type (`crates/pdfnotes-core/src/text.rs`).
- `pdfnotes-viewer`: `render_spec_for_page(zoom, pp, page_size) -> RenderSpec` (desired dpi clamped down
  to the highest `DPI_STEP` multiple whose `pixel_size(page_size)` fits the 32M px / 16 384 px budget;
  A4 → ~566 dpi). `render_spec_for` unchanged (desired dpi clamped to `MAX_DPI`).
- `pdfnotes-render`: `PageRegion { x_pt, y_pt, width_pt, height_pt }` (+ `new`, `full`, `clamped`,
  `pixel_bounds(page_size, spec)` snapped to the page raster's pixel grid) and
  `PdfDocument::render_page_region(page, spec, region) -> RenderedPage` (page content only, white bg,
  hayro `render_into` with a translated transform) + `PdfDocument::region_pixel_bounds`. A 3200×2000 px
  tile renders in ~8–14 ms (release) vs >500 MB for a full 1200 dpi A4 page.
- `apps/pdfnotes-desktop/src/worker.rs`: `RenderJob { key, region: Option<PageRegion> }` (region = tile),
  `Completed { job, result }`.
- `app.rs`: `DocumentTab::request_renders` uses `render_spec_for_page`; when the desired dpi exceeds the
  full-page cap, `draw_pane` requests a viewport tile (visible page region + 50 % margin, clamped; falls
  back to the visible region if the expanded one exceeds the budget) once `zoom_stable`, cached per
  `(pane, page)` in `DocumentTab::tiles` (pruned with the page textures), painted opaque over the page
  raster at its exact pixel-grid rect. Helpers: `visible_page_region`, `tile_request_region`,
  `region_covers`, `tile_fits` (unit-tested in `app.rs` `tile_region_tests`).

**B — Highlighter snaps to text lines.**
- `pdfnotes-render`: real text extraction via hayro's `Device::draw_glyph_run` (`src/text.rs`): glyph ink
  outline boxes + advance boxes → grouped into line boxes (baseline-sorted; vertical overlap + gap ≤
  2.5× line height; wide gaps start a new box, e.g. table columns). `PdfDocument::text_lines(page) ->
  Result<Vec<TextLine>>` (page points, top-left origin, y down, displayed rotation, top→bottom; cached
  per page in a `Mutex<HashMap>`, returns copies). Scanned pages yield empty.
- `pdfnotes-ink`: new `highlight::snap_highlighter_to_lines(&Stroke, &[TextLine]) -> Vec<Stroke>` +
  `HIGHLIGHT_LINE_PAD_PT = 2.0`. `InkCanvas::set_text_lines(Vec<TextLine>)` / `text_lines()`; `set_page`
  clears them. On `pointer_up` a committed highlighter stroke is replaced by one straight `sharp`
  highlighter stroke per touched line (2 points at `line.center_y()`, x = line extent ± 2 pt, no
  pressures; first keeps the stroke id, extra lines get fresh ids, one undo step). A line is touched
  when a stroke sample (every 1.5 pt) lies within the line box expanded by half line height + half
  highlighter width vertically and 0.75× line height (min 6 pt) horizontally. Pen strokes / strokes
  far from text stay free. This is a line-box snapping heuristic (documented honestly in CODEBASE.md).
- `app.rs` `handle_pointer` press: for `Tool::Highlighter` feeds `PdfDocument::text_lines(page)` (cached)
  into `ink.set_text_lines(...)` before `pointer_down_with_pressure`.

Tests: `core_types.rs` (TextLine, MAX_DPI 1200, A4 at 1200 dpi exceeds MAX_PIXELS),
`render_policy.rs` (render_spec_for_page), `tests/render_region.rs` (9), `tests/text_lines.rs` (8),
`tests/highlight_snap.rs` (9), desktop unit tests `ink_layer::tests::vector_ink_kicks_in_when_the_texture_is_too_coarse`
and `app::tile_region_tests` (5). Workspace: **381 tests**, clippy clean, fmt clean.
Open: live highlighter preview shows the raw stroke until release; rotated/vertical text lines form
odd boxes (horizontal text only); no OCR on scanned pages; tiles re-requested after >5 % zoom or when
the visible region leaves the 50 % margin (coarse raster shown meanwhile).

## Repo

- Location: `<checkout>/pdfnotes` (git repo, branch `main`)
- Toolchain: rustc/cargo 1.94.0 (macOS arm64). `eframe` is pinned to `0.33` (0.34+ needs rustc 1.95 / new API).
- Verification: `cargo test --workspace` → **240 tests**; `cargo clippy --workspace --all-targets` clean;
  `cargo fmt --all` clean.
- Start the app: `cargo run -p pdfnotes-desktop -- path/to/file.pdf` (release: `cargo build --release -p pdfnotes-desktop`,
  binary `target/release/pdfnotes-desktop`).

## Crates & apps

| Path | What it is | Deps | Tests |
|---|---|---|---|
| `crates/pdfnotes-core` | Value types: `PageSize`, `RenderSpec` (dpi 18–600, `pixel_size` truncates, max 16 384 px side / 32M px), `PixelSize`, `RenderedPage` (straight RGBA8), `Error`/`Result` | thiserror | 14 |
| `crates/pdfnotes-render` | `PdfDocument::open(Vec<u8>)`, `page_count()`, `page_size(i0)`, `render_page(i0, RenderSpec) -> RenderedPage`; wraps **hayro 0.10** (pure-Rust CPU PDF rasterizer, white bg, alpha 255, Send+Sync, each render uses own cache) | hayro | 12 |
| `crates/pdfnotes-testkit` | Dev-only fixture builder: `PdfBuilder::new().page(PageSpec::with_content(w,h,stream).rotate(Rotation::..)).build()` | – | 5 |
| `crates/pdfnotes-preview` | Headless CLI `pdfnotes-preview info <pdf>` / `render <pdf> (--page N \| --all) [--dpi] [--out]` + PNG encode/decode (`png_encode::{encode_png, decode_png, write_png}`) + `ops::*` (1-based pages) | core, render, clap, png | 27 |
| `crates/pdfnotes-viewer` | Headless view-model **v2 continuous vertical scrolling**: `ViewerState::new(Vec<PageSize>)`, pages stacked with `PAGE_GAP_PT=12`, `set_viewport_size`, `zoom()` (FitWidth = viewport width / widest page, or Manual 0.1–8), `scroll_by_px/scroll_pt`, `pan_x/pan_x_by`, `zoom_by/zoom_in/zoom_out/set_zoom/fit_width` (anchor = viewport centre), `goto_page/next_page/prev_page/current_page/visible_pages`, `zoom_at/zoom_by_at` (cursor anchor), `set_scroll_pt`, `set_pan_x`, `max_scroll_pt/max_pan_x/max_page_width_pt` (scrollbar ranges), `page_rect(i)->(x,y,w,h)`, `page_at(x,y)->Option<(page,(px,py))>`, `page_to_screen/screen_to_page`. Render policy: `RenderKey{page, spec}`, `dpi_for_zoom(zoom, ppp)` (=zoom·ppp·72, clamped, ceil to `DPI_STEP=4`), `render_spec_for`, `needs_rerender` (page change or >5 % dpi) | core | 33 |
| `crates/pdfnotes-session` | Headless document session (no GUI deps): `Session::open(Vec<u8>)/open_file(&Path)` (loads ink annotations into an `InkCanvas`), `page_count()`, `pdf()/pdf_arc()` (renderer), `ink()/ink_mut()`, `current_bytes()`, `is_dirty()`, `sync(now_ms) -> bool` (edit detection via `InkCanvas::revision()`, records edit time), `autosave_due(now_ms)` (`AUTOSAVE_DEBOUNCE_MS=15_000` = 15 s), `save() -> Result<Vec<u8>>` (empty when clean; incremental PDF write), `save_to_file(&Path)` (atomic temp+rename, same file, no sidecar), `autosave_at(&Path, now_ms)`. | core, render, ink, pdf | 14 |
| `crates/pdfnotes-ink` | Ink model + tool state machine (no GUI deps). `InkPoint{x,y}` (page pts, **top-left origin, y down**), geometry helpers. `Stroke{id, page, style, points, pressures}`, `StrokeStyle::{PEN (2.2 pt), HIGHLIGHTER (12 pt, alpha 120)}`, `StrokeSize::{Small, Medium, Large}` (0.6/1.0/1.8), `StrokeStyle::pen(size)/highlighter(size)`. `smoothing`: `Stabilizer` (exp. filter, default 0.5, max 0.9), `smooth_stroke`/`smooth_scalars` (3 Chaikin passes). `outline`: `pressures_for_stroke` (speed→pressure), `stroke_outline(&Stroke)->Outline{vertices,triangles}` (variable-width ribbon, round caps, taper). `InkCanvas` + `Tool{Pen,Highlighter,Eraser,Lasso}`: `pointer_down/move/up(point, PageSize)`, `cancel`, `replace_strokes(Vec<Stroke>)`, `revision()` (load external strokes, resets selection/undo/redo, ids kept, new ids above loaded), `undo/redo` (whole-canvas snapshots, `MAX_UNDO=100`), `delete_selection/clear_selection`, `set_tool/set_page/set_size/set_stabilizer_strength`, `strokes()/strokes_on_page(page)/selection()/active_stroke()/lasso_path()`, `can_undo/can_redo`. Object eraser (radius 8 pt + width/2, one gesture = one undo), lasso polygon (>=3 pts, inside or crossing; drag selected stroke to move, clamped; delete). On commit: last raw pointer point appended, pressures simulated+smoothed, points Chaikin-smoothed; live preview shows stabilized samples without pressures (outline simulates). | core | 66 |
| `apps/pdfnotes-desktop` | eframe 0.33 GUI (`pdfnotes-desktop [file.pdf]`), **persistent**: opens PDF ink annotations via `Session`, autosaves after gestures, Cmd/Ctrl+S saves, save on quit/close, status pill, Cmd/Ctrl+O open: light GoodNotes-like canvas (`theme.rs`), pages with shadow, **floating rounded toolbar at top centre** (`egui::Area`, `theme::toolbar_frame`), vector icons painted with the painter (`icons.rs`: Open, Pen, Marker, Eraser, Lasso, SizeDot(S/M/L), Undo/Redo corner arrows, Trash, Prev/Next, Minus, Plus, FitWidth, text button 100 %). `RenderWorker` thread renders one `RenderKey` per request; `PreviewApp` keeps `HashMap<page, PageTexture{key, texture}>` for visible pages (current page first, one request in flight, failed key not retried), ink painted as filled mesh per visible page, selection boxes + lasso preview. Input: press on page (`state.page_at`) → `ink.set_page` + ink gesture, else pan/scroll drag; wheel scrolls, pinch/ctrl+scroll zooms; `page_to_screen` via page rect. Shortcuts: P/H/E/L tools, Del/Backspace delete selection, Esc cancel, Cmd/Ctrl+Z undo, Shift+Cmd/Ctrl+Z redo, ←/→/PgUp/PgDn page, Home/End, ↑/↓ scroll, +/− zoom, 0 fit width, 1 100 %, Cmd/Ctrl+O open, Cmd/Ctrl+Q quit; drag&drop PDF opens; failed opens show error pill. | core, render, viewer, ink, pdf, session, eframe 0.33, rfd 0.18 | (compile only) |
| `crates/pdfnotes-pdf` | Native `/Ink` annotation writer/reader on **lopdf 0.48** (default features off): `AnnotatedPdf::open(Vec<u8>)`, `page_count()`, `page_size(i)`, `read_annotations() -> Vec<PdfInk{page,stroke,id}>`, `read_into_canvas(&mut InkCanvas)`, `write_annotations(&[Stroke])` (replaces pdfnotes-owned annotations; keeps foreign ones), `save()` (incremental, `/Prev` chain, chains from last save), `save_compact()` (full rewrite). Per annotation: `/Subtype /Ink`, `/InkList` (y flipped), `/Rect`, `/AP /N` Form XObject (BBox at origin, stroked round-cap polyline), `/PieceInfo /pdfnotes /Private` lossless payload, `/OC` layer (`pdfnotes Ink` OCG), `/C /CA /BS /Contents /NM`. Foreign `/Ink` read best-effort. | core, ink, lopdf | 25 |

## What was done, in order (git log)

1. `ab05e3b` — M0 preview milestone: workspace, core types, hayro render backend, preview CLI, testkit, docs.
2. `1562a7b` — docs fix.
3. `0818d82` — desktop preview GUI (`eframe`/`egui`) + headless `pdfnotes-viewer` view-model (zoom/pan/navigation/render policy), worker thread.
4. `cad304e` — ink tools: `pdfnotes-ink` crate, pen, highlighter, object eraser, lasso (select/move/delete), undo/redo, toolbar buttons + shortcuts, selection boxes/lasso preview.
5. `37d7ea6` — stroke smoothing (Chaikin), stabilizer (input filter), 3 stroke sizes, viewer v2: continuous vertical scrolling of all pages, per-page texture cache in the app.
6. `7d34741` — UI restyle: light GoodNotes-like theme, floating pill toolbar, minimal vector icons, page shadows, floating error pill.
7. `9cc24cf` — toolbar moved to **top**, undo/redo icons redrawn as corner arrows, natural ink rendering (variable-width ribbon outline with round caps + speed-simulated pressure + heavier smoothing + stroke ends at raw pointer position).
8. `3944e10` — M1: `pdfnotes-pdf` crate (native `/Ink` annotations, appearance streams, `/PieceInfo`, `/OC` layer, incremental + compacting save, read back into `InkCanvas`).
9. `11bc1e3` — Persistence: `pdfnotes-session` (`Session` with edit tracking via `InkCanvas::revision`, debounced autosave, atomic save-to-file), desktop app loads annotations on open, autosaves, Cmd/Ctrl+S, saves on quit/close, status pill.
10. `5b1e1e4` — Colours & presets: pen/highlighter palettes (`pdfnotes_ink::palettes`), `InkCanvas::color()/set_color()`, toolbar swatches, stabiliser slider.
11. `5f7ae21` — Viewer/UX polish: cursor-anchored zoom (`zoom_at`/`zoom_by_at`), horizontal + vertical scrollbars, Shift+wheel pan, inline page jump (`G` or click the page indicator), shimmer loading placeholder.
12. `21b3f15` — Ink quality: pressure API (`pointer_down_with_pressure`/`pointer_move_with_pressure`, touch `force` forwarding), partial eraser (`EraserMode::Partial` + "Split" toggle), highlighter multiply via ExtGState `/BM /Multiply`, lasso scale handle (`begin_scale`/`scale_gesture`/`end_scale`).

Doc files: `README.md`, `docs/CODEBASE.md` (kept current; update it + `AGENTS.md` rules with every change), `HANDOFF.md` (this file).

### Workflow fix

- `Windows build` failed in its last step: a leftover `"### What changed" > /dev/null` in the
  PowerShell script wrote to `D:\dev\null` on Windows (`Could not find a part of the path
  'D:\dev\null'`). Removed; the release-attach step only runs on pushes to `main`, checks
  `gh release view v0.1.0` via `$LASTEXITCODE` (not `try/catch`, which cannot catch native command
  failures) and skips quietly when the release does not exist. The build and artifact upload worked
  all along.

### Latest change: single split divider

- The two split panes are now adjacent (no 6 px gap): exactly one 1 px divider line is drawn on the
  seam (3 px accent while hovered/dragged). Removed the focus frame (`theme::Palette::focus_border`
  field gone) and (earlier) moved the vertical scrollbars to the outer edges of the panes, so no
  per-pane border or scrollbar sits next to the centre line.
- Tests: 386 total.

### Latest change: UI details + fineliner (second agent work)

- **Fineliner / constant-width pen** (`Tool::FixedPen`, `StrokeKind::FixedPen`,
  `StrokeStyle::fixed_pen(size)`): fixed width, no taper and no pressure modulation, round caps —
  for tidy notes; toolbar button (pen-with-needle icon), shortcut `F`, its own PDF payload kind
  (`K = 2`) and `/Subj` "FixedPen".
- **Toolbar**: two separators removed (between size and colour swatches, and before Settings);
  the toolbar position can be set in **Settings → Toolbar: Top / Bottom** and is persisted
  (`WorkspacePrefs::toolbar_position`); popovers follow the toolbar position.
- **Split screen**: single crisp divider line (no double line: the focused-pane frame is now a
  thin accent line on the pane's top edge only).
- Engine fixes from the parallel agent (`d28a2fe`) remain: deep-zoom vector ink / viewport tiles,
  highlighter snapping to text lines, `MAX_DPI` 1200, `render_spec_for_page`, `PageRegion`,
  `PdfDocument::text_lines`/`render_page_region`, `highlight::snap_highlighter_to_lines`.
- Tests: 386 total.

### Previous change: Windows exe resources (AV false-positive mitigation)

- Windows builds embed an application **manifest** (asInvoker, PerMonitorV2 DPI awareness, supported
  OS list, Common-Controls v6), a **version resource** (ProductName, FileDescription, FileVersion,
  ...) and an **icon** (`apps/pdfnotes-desktop/resources/{app.rc,app.manifest,app.ico}`) via
  `build.rs` (compiles the .rc with `RC_<target>`/`RC`/`llvm-rc`/`rc`/`windres` and links the .res;
  on macOS: `brew install llvm` and `PATH=/opt/homebrew/opt/llvm/bin:$PATH cargo xwin build ...`).
- Rebuilt `dist/pdfnotes-desktop-windows-x64.exe` with resources embedded. An unsigned exe with
  manifest + version info + icon is far less likely to be flagged by Windows Defender/SmartScreen
  (which flags unknown, unsigned, metadata-less binaries). Still unsigned — full trust on other
  machines needs code signing.

### Latest change: Windows .exe build

- Added Windows GUI subsystem attribute (`#![cfg_attr(all(windows, not(debug_assertions)),
  windows_subsystem = "windows")]`) so the exe starts without a console window, and a release
  profile (thin LTO, one codegen unit, strip) for smaller binaries.
- Cross-compiled the exe on macOS with **cargo-xwin** (`x86_64-pc-windows-msvc`):
  `cargo xwin build --release -p pdfnotes-desktop --target x86_64-pc-windows-msvc` →
  `target/x86_64-pc-windows-msvc/release/pdfnotes-desktop.exe` (13.8 MB, PE32+ GUI x86-64);
  copied to `dist/pdfnotes-desktop-windows-x64.exe`.
- Added `.github/workflows/windows.yml` (windows-latest runner builds and uploads the exe).
- Note: the exe used to link the MSVC C runtime dynamically (VCRUNTIME140.dll); since the static
  CRT flag (`.cargo/config.toml`) it is linked in and no VC++ runtime is needed. Not run-tested on
  Windows here.

### Previous change: insert images (screenshots)

- `pdfnotes_ink::image`: `ImageElement` / `ImageFormat` / `centered_placement` / `image_dimensions`.
  `InkCanvas` holds images next to strokes (`add_image`, `images()`, `images_on_page`, ...), the lasso
  selects/moves/scales/deletes them, the object eraser removes them, undo/redo and page insertion
  cover them.
- `pdfnotes_pdf`: `write_images` / `read_images` — each image is an `/Annot` (`/Subtype /Image`)
  with a Form XObject appearance drawing a Flate RGB image XObject scaled to `/Rect`, and a
  `/PieceInfo` payload holding the original encoded bytes + placement (lossless). `read_into_canvas`
  loads images, `extract_pages` carries them. PNG alpha is composited over white for the appearance.
- `pdfnotes-session`: save/export/insert-page write images too; `Session::open` loads them.
- Desktop: Settings → Document → **Insert image…** (or Cmd/Ctrl+I) picks a PNG/JPEG and places it
  centred on the current page at 60 % width (aspect kept), switching to the lasso so it can be moved
  or scaled right away. Images are rendered as one cached texture quad each (no ink-layer
  re-rasterization, no per-frame decode) and get the same selection highlight frame. Saves to the
  PDF as image annotations.
- Tests: 341 total (image geometry/placement, canvas integration, PDF roundtrip + render, session
  save/reopen/export, JPEG/PNG decoding).

### Previous change: slim toolbar, modern settings screen, offwhite theme

- **Toolbar slimmed**: only frequent actions remain (Pen · Marker · Eraser · Lasso · Shape, S/M/L
  sizes, colour swatches, Undo/Redo/Delete, Add page, page indicator, Settings). Open, New notebook,
  Export and the theme toggle moved into the **settings screen** (gear popover).
- **Settings redesign**: sections with uppercase captions — Theme (segmented Dark/Offwhite/Light),
  Document (New notebook / Open PDF… / Export pages… / Insert page rows with icon + description),
  Drawing (Stabiliser slider, Eraser mode Whole stroke/Split), About.
- **Offwhite theme** (`theme::Mode::Offwhite`): warm cream palette (canvas #ECE7DB, toolbar #F6F1E5,
  border #D8CFBC, text #4A4236, accent #B06A3A, tab bar #E6DFD0); pages are warm-tinted paper
  (`page_color_image` multiplies the white raster by #FAF6EC; transparent pixels take the warm page
  fill). Theme toggle now cycles Light → Offwhite → Dark. Page textures and thumbnails track the
  full `Mode` (re-render on theme change).
- Tests: 326 total (settings helpers, offwhite palette/page look/toggle cycle, page_color_image
  for all three modes).

### Previous change: Tokyo Night dark theme

- Dark mode palette reworked to **Tokyo Night**: bg #1A1B26, tab bar #16161E, toolbar #1F2335,
  borders #292E42, text #C0CAF5, muted #737AA2, accent blue #7AA2F7, selection/cyan #7DCFFF,
  dim hover #283355, error #F7768E; dark pages and the loading shimmer use the same tones
  (#16161E paper, #292E42 shimmer). Active icons use dark text on the blue accent.
- Tests: 323 total.

### Previous change: collapsible page sidebar

- **Left sidebar** (`egui::SidePanel::left("page-sidebar")`, resizable 96..220 px, toggle button in
  the tab bar): vertical scrollable list of page thumbnails of the focused tab (96 px wide,
  numbered, current page outlined in the accent colour). Click a thumbnail to jump to that page in
  the focused pane; the list auto-scrolls to follow the current page (also when scrolling the page).
  Sidebar visibility is persisted in `WorkspacePrefs::sidebar_open`.
- **Thumbnails**: new `apps/pdfnotes-desktop/src/thumbnails.rs` — `ThumbnailWorker` (background
  thread, renders page content at thumbnail resolution, theme-aware), `thumbnail_spec`,
  `thumbnail_request_order` (visible rows first, then nearest to the current page),
  `ThumbnailQueue` (dedupe + bound). Cache lives per tab in `DocumentTab::thumbnails`, invalidated
  on page-count change or theme flip.
- Tests: 320 total (thumbnail spec/order/queue unit tests).

### Previous change: export pages as PDF / PNG

- `pdfnotes_pdf::AnnotatedPdf::{extract_pages, extract_pages_without_ink}`: copies a page selection
  into a fresh, self-contained PDF (content + resources deep-copied, foreign annotations kept, ink
  re-attached as normal `/Ink` annotations on the remapped pages; empty selection -> `InvalidSpec`,
  bad index -> `PageOutOfRange`). Tests in `crates/pdfnotes-pdf/tests/export.rs`.
- `Session::{export_pages, export_pages_as_png}` (second writes `<stem>-page<N>.png` files at a
  given DPI, default 150 in the app). `pdfnotes_preview::ops::export_pages_as_png` for the CLI crate.
- Desktop UI: new Export button in the toolbar (tray/up-arrow icon) → popover with page-range text
  (`1-3, 5`), format choice PDF/PNG and an "Export…" button; PDF asks for a file name, PNG for a
  folder; the document is saved first so the export contains the latest ink. Status pill reports
  the destination.
- Tests: 316 total (`parse_export_range` unit tests, session/PDF export tests).

### Previous change: dark mode renders dark pages

- **Dark pages**: in dark mode the PDF page raster is inverted to black paper with light text
  (`page_color_image` in the app; `theme::page_look` gives the dark page background `#121315`, also
  used for the loading placeholder). Page textures report `dark` and re-render when the theme flips.
- **Ink colour**: neutral (grey-scale) ink is inverted for display in dark mode
  (`ink_layer::dark_ink_color`: black pen -> white; alpha kept); coloured strokes stay unchanged.
  Applied to committed strokes (re-rasterized ink layers track `is_dark()`) and the live
  stroke/shape preview. The stored/PDF ink colour is never changed — only the screen rendering.
- Tests: 304 total (dark_ink_color, theme defaults/page_look).

### Previous change: split-screen page rendering fix

- Two panes showing the same tab no longer fight over textures: `request_renders` no longer evicts
  textures of pages not visible in *that* pane; instead `PreviewApp::prune_textures_to_visible_panes`
  runs once after all panes were drawn and keeps the pages needed by any pane of a tab.
- `ViewerState::visible_pages()` now also requires horizontal overlap with the viewport (a page
  panned sideways out of view is not rendered).
- Tests: 297 total.

### Previous change: crisp shapes, dark by default, eraser back to object mode

- **Sharp shapes**: `Stroke.sharp` (persisted in the PDF payload `/S`, part of the ink-layer
  signature). `ribbon::build_sharp_ribbon` draws sharp polylines with straight segments, constant
  width to the corners, clamped miter joins (max 2.5x radius) and butt caps — no Catmull-Rom
  rounding/taper, so rectangles have clean 90° corners. Shape strokes commit `sharp: true`.
- **Default theme is dark** (`theme::Mode` default = Dark; toggle still via toolbar/Settings/Cmd+Shift+D).
- **Default eraser is whole-object again** (`EraserMode::Object`; the partial "Split eraser"
  remains available in the Settings popover).
- Tests: 296 total (sharp shape outline tests, PDF roundtrip of `sharp`).

### Previous change: toolbar tidy + shape tool

- **Shapes**: new `Tool::Shape` + `pdfnotes_ink::shapes` (`ShapeKind::{Rectangle, Ellipse, Line,
  Arrow}`, `shape_points(kind, start, end)`): drag on the page, live preview while dragging, the
  committed result is an ordinary stroke (pen style/colour, current size, no pressures, one undo
  step, erasable/lasso-able/saved to the PDF). `InkCanvas::shape_kind()/set_shape_kind()`,
  `active_shape()` for the preview. Shortcut `S` activates the shape tool.
- **Toolbar tidy**: tool order is now `Pen · Marker · Eraser · Lasso · Shape` (the shape button
  shows the current shape; clicking it while active opens the Shape popover with the four shapes),
  size presets disabled unless pen/marker is active, popover toggling unified (`toggle_popover`),
  page indicator next to AddPage, ThemeToggle + Settings grouped at the right.
- Icons added: `Icon::Shape(ShapeKind)` delegating to `ShapeRectangle/Ellipse/Line/Arrow`.
- Tests: `crates/pdfnotes-ink/tests/shapes.rs` (12 tests) — 293 total.

### Previous change: drawing engine redesign (GoodNotes feel + retained ink layer)

- **GoodNotes-style ink renderer** (`pdfnotes_ink::ribbon`, replaces the Excalidraw/perfect-freehand
  port): Catmull-Rom smoothed centerline resampled at ~1.25 pt, near-constant ballpoint width with
  a gentle touch-down ramp and pen-lift taper, real stylus pressure modulates pen width, constant
  highlighter width, round caps. `stroke_outline` -> mesh for the live preview,
  `stroke_fill_path` -> closed polygon for nonzero-winding rasterization.
- **Input feel**: stabilizer default 0.35 with adaptive catch-up (snaps on jumps > 14 pt, no lag on
  fast flicks); all `Event::PointerMoved` samples per frame are fed to the canvas.
- **Performance**: committed strokes are rasterized once per `(tab, page)` into an egui texture via
  `vello_cpu` (`apps/pdfnotes-desktop/src/ink_layer.rs`). Each frame paints one textured quad per
  page (+ live vector mesh for the active stroke); edits update only the dirty bbox via
  `TextureHandle::set_partial` (benchmark: region 400x300 = 0.23 ms vs full 2000x2800 = 27 ms).
  Zoom changes are debounced: page textures and ink-layer scales re-raster 150 ms after zooming
  settles (scheduled repaint), old textures shown scaled in between. Non-visible layers evicted.
- **Saving**: incremental saves append only the suffix directly to the file on disk when it still
  matches the previous revision (no full rewrite of large PDFs; same inode, verified by a Unix
  test).
- Tests: 281 total (ribbon/outline rewritten, stabilizer catch-up, ink layer dirty-rect/scale
  tests, append-write test).

### Previous change: eraser & save performance overhaul

- **Eraser**: one single-pass `erase_along(from, to)` per pointer move instead of one
  `erase_partial_at` per interpolated sample. Hit test = capsule swept between the two pointer
  samples (`geometry::polyline_hits_capsule`, squared distances, per-segment + per-stroke bbox
  rejection); only hit strokes are split, and only against eraser circles near their bounding box
  (`circle_range_along`). Benchmark: 400 strokes x 400 pts: 3.3 ms -> 0.24 ms per move; a single
  huge drag jump 103 ms -> 10 ms.
- **Saving**: `AnnotatedPdf::save` appended the *whole* document on every save and `Session::save`
  re-parsed the file afterwards (170-230 ms, +MBs per autosave). Now: genuine incremental updates
  of only changed objects (`changed` tracking + metadata-only `save_state` skeleton, no
  re-parse/clone), `write_annotations` reuses annotation objects for unchanged strokes (content
  hash + equality), `real()` converts f32->f64 directly (no format+parse per number), strokes are
  borrowed instead of cloned, and `Session` compacts only when incremental growth exceeds ~50 % +
  64 KB. Benchmark (500 strokes): steady-state save ~5 ms, file grows ~3 KB per save.
- **App**: autosave is skipped while a drag gesture is active (never blocks mid-stroke/mid-erase).
- Tests: 277 total.

### Previous change: eraser thickness fix + workspace memory

- **Eraser made strokes thicker**: partial erasing called `split_polyline`, which fabricated
  `pressures = [1.0, ...]` for strokes that had no stored pressures (plain pen strokes simulate
  pressure at render time). `stroke_outline` then used the fabricated full-pressure values, so the
  remaining pieces rendered almost twice as thick. Fix: pieces keep "no stored pressures" when the
  original had none (real stylus pressures still stay aligned). Tests:
  `partial_erasing_a_simulated_pressure_stroke_does_not_invent_pressures`,
  `partial_erasing_does_not_make_strokes_thicker`,
  `partial_erasing_keeps_real_stylus_pressures_aligned`.
- **Remember last open document(s)**: new `apps/pdfnotes-desktop/src/prefs.rs` stores the open tabs,
  focused tab and split flag in the per-user config dir
  (`~/Library/Application Support/pdfnotes/workspace.txt` on macOS). The app restores the workspace
  on launch (skipping files that no longer exist); a CLI file argument still takes precedence.
  `prefs::encode/decode/load_from/save_to` are unit-tested.
- Tests: 276 total.

### Previous change: pen-start dot, perf, dark-mode button

- **Big black dot at pen-down**: the degenerate-ribbon fallback computed the disc radius as
  `l.x.hypot(r.x - l.x)` (used the x coordinate as a length!) instead of the distance between the
  two rails -> radius ~ half the page x coordinate for the first frames of a stroke. Fixed to
  `hypot(r.x - l.x, r.y - l.y)`; regression test `a_very_short_stroke_stays_small_and_bounded`.
- **Performance with many fast strokes**: outlines are no longer rebuilt for all strokes on every
  ink revision. `outline_cache` is now per tab, keyed by stroke id + cheap geometry signature
  (counts, first/last point, width, kind); only changed strokes are re-outlined. All strokes of a
  visible page are merged into one `egui::Mesh` per frame. `InkCanvas` no longer clones the whole
  stroke list at `pointer_down` for pen/highlighter (undo snapshot is taken once at commit).
- **Dark-mode button back**: the tab rewrite had dropped the settings checkbox. Toolbar now has a
  `Icon::ThemeToggle` button (half-filled circle, accent-filled while dark), the Settings popover
  has a "Dark mode" checkbox again, and `Cmd/Ctrl+Shift+D` toggles.
- Tests: 270 total.

### Previous change: dark mode

- **Dark mode** (`theme::Mode::{Light, Dark}`, persisted in egui context data): Settings popover
  "Dark mode" checkbox and `Cmd/Ctrl+Shift+D` toggle. Chrome goes dark (canvas #1E1F22, toolbar
  #2A2C30, tab bar #252629, accent #4C8DFF, light scrollbars/shadows) while the page paper stays
  white (rasterized document). `theme.rs` now exposes `theme::c(ctx) -> Palette` and
  `page_shadow(ctx)`/`toolbar_frame(ctx)`/`popup_frame(ctx)`; `theme::apply` re-runs on toggle.

### Previous change: docked tab bar

- Tabs now live in a proper **docked tab bar at the very top of the window**
  (`egui::TopBottomPanel::top("tab-bar")`): tab chips (focused = white with accent title, other split
  pane tab = soft grey, `×` to close, Cmd/Ctrl+W) and the split toggle on the right end; a hairline
  separates it from the canvas. The floating toolbar (and popovers/error pill) float below the tab
  bar via `canvas_top`. Removed the old floating pill strip under the toolbar
  (`theme::tab_strip_frame`).

### Previous change: save fallback + split-screen rework

- **`Autosave failed: … Operation not permitted`**: caused by saving into macOS TCC-protected
  folders (`~/Downloads`, `~/Desktop`, `~/Documents`): the save/open dialog grants the target file
  (`com.apple.macl`) but not the directory, so writing a sibling `.tmp` file + rename failed with
  `EPERM`. `write_atomic` now falls back to overwriting the target in place when temp creation or
  rename fails (atomic path stays primary when available). Failed autosaves are not retried for the
  same ink revision (no error spam; new edits / Cmd+S retry). Stale `.pdfnotes-tmp` files from the
  old version were removed from `~/Downloads`.
- **Split screen reworked**: draggable divider (`split_ratio`, 6 px gap, `ResizeHorizontal` cursor,
  accent highlight); focused pane framed subtly in accent; split works with a single tab (same
  document in both panes, independent cameras); split stays on when tabs are closed as long as one
  remains; tab click swaps only when the pane already had a tab (otherwise both panes may share it).
  Test: session read-only-directory fallback test (267 total).

### Previous change: new notebooks, tabs and split screen

- **New notebook without an existing PDF**: `pdfnotes_pdf::{new_notebook, new_notebook_with_size}`
  (A4, `n` pages, blank or 5 mm grid content stream) + `Session::{create_notebook, create_notebook_at}`
  (atomic write). Desktop: NewNotebook icon → popover "Blank notebook"/"Grid notebook" → save dialog
  → opens in a tab. Tests: `crates/pdfnotes-pdf/tests/notebook.rs`, session tests.
- **Tabs**: `DocumentTab` owns session + worker + textures; tab strip under the toolbar (title + ×,
  Cmd/Ctrl+W closes, dirty tabs are saved first); opening an already open file focuses its tab;
  every tab autosaves independently; Cmd/Ctrl+S and quit save all dirty tabs.
- **Split screen**: tab strip toggle (needs 2 tabs) shows two panes side by side; each `Pane` has its
  own `ViewerState` (independent scroll/zoom), both panes can show the same tab (shared ink).
  Focused pane gets toolbar/shortcuts; clicking a pane focuses it; tab clicks assign to the focused
  pane (the other pane swaps if needed). Closing a tab or dropping below 2 tabs ends split.
- Remaining: page delete/reorder, thumbnails/page overlay, lasso rotation, mobile/FFI.

### Fixes after toolbar cleanup

- **Page insertion position**: `AnnotatedPdf::insert_page_after` now inserts the new page as a
  sibling of the reference page in its own `/Pages` node (and bumps `/Count` up the ancestor chain)
  instead of at the root tree — new pages no longer land after a whole nested subtree. Regression
  test with a nested page tree in `crates/pdfnotes-pdf/tests/pages.rs`.
- **Saved ink looked burned into the page**: hayro rendered annotation `/AP` appearances into the
  app's page textures, so after save/reopen the ink was part of the page background and could not be
  erased. New `pdfnotes_render::PdfDocument::render_page_content` (content only, no annotations);
  the desktop worker uses it; ink is always drawn from the editable canvas. Regression test in
  `crates/pdfnotes-session/tests/session.rs` (draw → save → reopen → erase → save → PDF clean).
  `render_page` still renders annotations (preview CLI, verification).

### Previous change (toolbar cleanup + new pages)

- Toolbar cleaned up: removed page arrows (←/→) and all zoom controls (pinch/Ctrl+scroll + keys
  remain); Stabiliser slider and "Split eraser" moved into a **Settings popover** (gear icon);
  new **Add page** button (page-plus icon) opens a popover with **Blank page** / **Grid page**
  (5 mm squared grid drawn into the page content stream).
- New APIs: `pdfnotes_pdf::{PageTemplate, GRID_STEP_PT, AnnotatedPdf::insert_page_after}`,
  `InkCanvas::insert_page_at`, `Session::insert_page_after` (re-exports `PageTemplate`).
  Tests: `crates/pdfnotes-pdf/tests/pages.rs`, plus ink/session tests (257 total).
- Remaining page management: delete/reorder pages, page rotation handling, thumbnails.

## Known limitations / gotchas

- Annotations on rotated pages (`/Rotate 90/180/270`) are mapped through the page rotation (ink = displayed space → unrotated `/MediaBox` user space); fixed in notes-ffi/PDF round (see top).
- Desktop preview paints highlighters with plain alpha blending (egui has no blend modes); the PDF appearance stream uses `/BM /Multiply` so viewers show the correct multiply look. egui on macOS delivers no stylus pressure for the mouse; touch/pen devices deliver `Event::Touch { force }` which the app forwards.
- Desktop: no page thumbnails / page overlay yet, no lasso rotation handles, no palm rejection/prediction (mobile shells).
- Viewer: fit-width based on widest page (no per-page fit for mixed page sizes).
- Encrypted PDFs → `InvalidPdf`. Sub-pixel pages (<1 px) rejected by `RenderSpec::pixel_size`.
- Mobile toolchains are **not installed** on this machine (no Android SDK/NDK, no Xcode, no `aarch64-apple-ios` / `*-linux-android` rust targets, no UniFFI bindings or mobile app projects). Only the headless/desktop code can be built and tested here.
- `eframe` pinned to 0.33 (rustc 1.94; 0.34+ requires 1.95 and has a different `App`/panel API).
- Conventions: TDD (test first, in `crates/*/tests/`), `unsafe_code = "forbid"`, `missing_docs = "warn"`, errors via `pdfnotes_core::Error`, no `unwrap` in `src/`, update `docs/CODEBASE.md` when adding crates/changing APIs.

## TODOs

### Next up (in order)
- [x] **M1 — PDF write path** (`pdfnotes-pdf`, `lopdf 0.48`): `/Ink` annotations + `/AP` form appearance + `/PieceInfo` payload + `/OC` layer, incremental save (`/Prev` chain) and compacting rewrite, read back into `InkCanvas` (`read_into_canvas` / `replace_strokes`). 25 roundtrip/interop tests; verified with hayro and macOS QuickLook/PDFKit. (Rotated pages: `/Rotate 90/180/270` pages are handled via `PageSpace` — see the top section.)
- [x] Persist ink end-to-end in the desktop app: `pdfnotes-session` crate (`Session`), open loads annotations from the PDF, autosave after gesture end (300 ms debounce) and on window close / Cmd+S, atomic rewrite of the same file, no sidecar. The desktop shell holds `session: Option<Session>` + `path`; Cmd/Ctrl+S saves immediately, Cmd/Ctrl+Q **and** window close flush pending edits, bottom pill shows "Saved"/"Autosaved"/errors.
- [x] **Colours & presets**: `InkCanvas::color()/set_color(Rgba8)` (pen colour and highlighter colour kept separately, alpha normalised for highlighter), `pdfnotes_ink::palettes::{PEN, HIGHLIGHTER, for_tool}` (5 presets each), toolbar swatch buttons (`icons::color_swatch_button`) and a compact stabiliser slider (0..=0.9). Colours are in `StrokeStyle` and roundtrip through `/PieceInfo` already.

### Viewer / UX polish
- [x] Zoom anchored at the cursor position instead of the viewport centre: `ViewerState::zoom_at(zoom, x, y)` / `zoom_by_at(factor, x, y)` (content point under the viewport-local point stays fixed), app uses the hovered pointer for wheel/pinch/ctrl+scroll zoom.
- [x] Horizontal scrollbar (bottom, drag) and thin vertical scrollbar (right) when content overflows (`paint_scrollbar_bars`), Shift+wheel pans horizontally, wheel `scroll.x` still pans; `max_pan_x()/max_scroll_pt()` provide the ranges. Optional per-page FitWidth for mixed page sizes still open.
- [x] "Scroll to page N" input: clicking the toolbar `n / m` indicator or pressing `G` opens an inline page-jump field (Enter jumps, Esc cancels). Page thumbnails / overlay still open.
- [x] Page deletion & reordering (`AnnotatedPdf::delete_page` / `move_page`, `Session::delete_page` /
  `move_page`, `ViewerState::delete_page` / `move_page`, `InkCanvas::delete_page_at` / `move_page`):
  Settings → Delete page / Move up / Move down and sidebar row buttons ↑ ↓ ✕; the ink and the page
  size follow the page.
- [ ] Page thumbnails / page overlay (not done).
- [x] Loading placeholder improved: shimmering band + "Rendering page N…" caption (`paint_loading_placeholder`). Empty state unchanged (caption + folder button).

### Ink quality
- [x] Pressure API in the model: `pointer_down_with_pressure` / `pointer_move_with_pressure(point, Option<f32>, PageSize)` feeding `Stroke.pressures` (clamped, NaN ignored, smoothed; falls back to speed simulation when no real pressure). Desktop forwards `egui::Event::Touch { force }` when present. Palm rejection and prediction (`coalescedTouches`/`predictedTouches`) still open (need mobile shells).
- [x] Highlighter multiply: PDF appearance uses ExtGState `/BM /Multiply` + `/ca alpha` (renders in hayro/PDFKit/Chrome); desktop preview still alpha-blends (egui has no blend modes). Optional roughness / taper tuning still open. `StrokeStyle` per-tool defaults exist via `palettes` + `StrokeSize`. Live-snap preview: `InkCanvas::active_preview()` returns the snapped highlights while dragging (`paint_ink_overlays` paints them).
- [x] Partial-stroke eraser mode (`EraserMode::Partial`, toolbar "Split" toggle) and lasso scale (selection corner handle, `begin_scale/scale_gesture/end_scale`). Lasso rotation handle above the selection (`begin_rotate/rotate_gesture/end_rotate`, `rotate_selection`), images rotate in 90° steps. Multi-select via freehand polygon already exists.

### Mobile / distribution (needs toolchains)
- [ ] `notes-ffi` crate (UniFFI) exposing `PdfDocument`, `ViewerState`, `InkCanvas`, open/save.
- [ ] Android app (Kotlin/Compose shell, SAF import, `MotionEvent` input, Vulkan/GLES canvas via wgpu or egui) with `cargo-ndk`; iOS app (SwiftUI shell, PencilKit/Core Graphics capture, Metal) with Xcode + `aarch64-apple-ios`/`aarch64-apple-ios-sim` targets.
- [x] CI matrix (`.github/workflows/ci.yml`: fmt + clippy + tests on ubuntu/macos/windows; `windows.yml` also runs the tests), release packaging still open, large-PDF performance pass, fuzzing of the PDF parser, golden-image tests.

### Docs / repo hygiene
- [ ] Keep `docs/CODEBASE.md`, `README.md`, `HANDOFF.md` updated on each milestone; refresh test counts.
- [ ] Add screenshots of the desktop GUI to README once a way to capture the window (screen-recording permission) is available.

## Quick commands

```sh
cd pdfnotes
cargo test --workspace
cargo clippy --workspace --all-targets
cargo run -p pdfnotes-desktop -- "path/to/file.pdf"
cargo run -p pdfnotes-preview -- info "path/to/file.pdf"
cargo run -p pdfnotes-preview -- render "path/to/file.pdf" --page 1 --dpi 144 --out page1.png
```
