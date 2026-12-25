# HANDOVER — pdfnotes (state as of 2025-12-25)

> **Read this first.** It gives the current state, how to verify it, and what to do next.
> Then read [`docs/CODEBASE.md`](docs/CODEBASE.md) for the code map / public APIs / conventions.
> `HANDOFF.md` is the historical changelog (newest entries at the top, older ones below).

## 1. TL;DR

`pdfnotes` is a lightweight GoodNotes-style PDF note-taking app written in Rust. The crate core is
platform-independent pure Rust (no `unsafe`), and there is a desktop GUI (`eframe` 0.33 / egui, glow
renderer) in `apps/pdfnotes-desktop` that is the reference UI. **PDF is the only file format**: ink,
shapes, images and notes are stored *inside* the PDF as native annotations (`/Ink`, `/Image`) with
private lossless payloads (`/PieceInfo`) and appearance streams (`/AP`) so every PDF viewer shows
them, and pdfnotes reads them back losslessly.

Repo: `pdfnotes` (git, branch `main`, remote
`https://github.com/steadily233/pdfNotes.git`, **private repo**). Latest commit: `54dc6a7`
(Windows workflow fix). 62 commits.

State: **438 tests green**, `cargo clippy --workspace --all-targets` warning-free, `cargo fmt --all`
clean. Headless build works on macOS; Windows x64 cross-build works via `cargo-xwin` (see §5).

## 2. What exists (features)

**Documents**
- Open PDF (Cmd+O, drag & drop, Settings → Open PDF…), **multiple tabs** (docked tab bar at the very
  top: sidebar toggle on the left, tab chips with ×, split toggle on the right; Cmd/Ctrl+W closes,
  dirty tabs are saved first).
- **Split screen**: two panes side by side, **adjacent with a single 1 px divider line** on the seam
  (3 px accent while hovered/dragged; drag resizes via `split_ratio`). Each pane has its own camera
  (`ViewerState`: scroll, zoom, pan); both panes may show the same tab (shared ink, independent
  scroll). Focused pane = the one that receives toolbar/shortcuts/ink input (click to focus).
- **New notebook** (Settings → New notebook): blank or 5 mm grid A4 PDF created from scratch via a
  save dialog (`Session::create_notebook_at`).
- **Page templates**: Blank, Grid (5 mm), Ruled (8 mm), Dotted (5 mm lattice), Isometric (±30°
  lines) and Hexagonal (7 mm honeycomb); every template is available for **Insert page** (Settings →
  Insert page or the +page toolbar button; `Session::insert_page_after`) and for **New notebook**
  (`Session::create_notebook_at`). Templates are pure page content streams (no fonts); the
  hexagonal template uses a tiling pattern (`/Pattern /P0`) so its stream stays tiny.
- **Insert image** (Settings → Insert image… or Cmd/Ctrl+I): PNG/JPEG file dialog → placed centred
  at 60 % page width (aspect kept), switches to the lasso tool; stored as an image annotation.
- **Export pages** (Settings → Export pages…): page-range text (`1-3, 5`), format PDF or PNG; PDF
  asks for a file, PNG for a folder (`<stem>-page<N>.png` at 150 dpi).
- **Page management**: Settings → **Delete page** (the current page leaves the PDF page tree, its
  ink goes with it, later pages shift up; the only page cannot be deleted), **Move up / Move down**
  (reorder the current page; the page list is rebuilt as one flat tree, ink and page size follow).
  The sidebar rows also show ↑ / ↓ / ✕ buttons for the page under the pointer (and the current
  page). Page changes are written immediately and rebuild the viewer/render state.
- Continuous vertical scrolling through the whole document; fit-width (widest page) and manual
  zoom (0.1–8×, anchored at the viewport centre); zoom buttons removed from toolbar, keys +/-, 0, 1
  still work; wheel scrolls, Shift+wheel pans horizontally, pinch/Ctrl+scroll zooms at the cursor.
- **Sidebar** (collapsible, left; toggle at the left end of the tab bar; state persisted): vertical
  list of lazy page thumbnails (96 px wide, cell aspect = page aspect), click jumps to the page,
  auto-scrolls to follow the current page.
- **Dark mode is the default** (Tokyo Night palette), **Offwhite** (warm cream paper, tinted pages),
  **Light**; toggle cycles Light → Offwhite → Dark; Settings → Theme (segmented), shortcut
  Cmd/Ctrl+Shift+D.
- **Autosave** 15 s after the last edit (`AUTOSAVE_DEBOUNCE_MS = 15_000`); Cmd/Ctrl+S saves all
  dirty tabs; save on quit/window close; incremental PDF saves append only changed objects (appended
  directly to the file when it still matches the previous revision); compaction when the file grew
  >50 % + 64 KB; atomic temp+rename save with in-place fallback for macOS TCC-protected folders.
- Workspace memory (`prefs.rs`): open tabs, focused tab, split, sidebar open, toolbar position
  (Top/Bottom) in `~/Library/Application Support/pdfnotes/workspace.txt` (Linux `~/.config/pdfnotes`,
  Windows `%APPDATA%\pdfnotes`). Missing files are skipped on restore.
- **Toolbar** floats at the top of the canvas (position changeable in Settings → Toolbar: Top /
  Bottom, persisted). Icons: Pen, **Fineliner** (constant-width pen, `F`), Marker, Eraser, Lasso,
  Shape (picker popover: rectangle, ellipse, line, arrow; `S`), S/M/L size dots (only for pen /
  fineliner / marker), colour swatches, Undo, Redo, Trash (delete selection), +page (Add page
  popover: blank/grid), page indicator `n / m` (click or `G` to jump), Settings (gear).
  Settings screen contains the rarely used actions: Theme, Toolbar position, New notebook, Open
  PDF…, Export pages…, Insert page, Insert image…, Drawing (Stabiliser slider, Eraser mode Whole /
  Split), plus everything else that is not in the toolbar.
- **Tools**: Pen (variable ballpoint profile with gentle touch-down ramp + lift-off taper, real
  stylus pressure modulates width when available), **Fineliner/Focused** (`Tool::FixedPen`,
  `StrokeKind::FixedPen`, `StrokeStyle::fixed_pen(size)` — constant width, no taper, no pressure),
  Highlighter (translucent, **snaps to text lines** on release), Eraser (object mode default: removes
  whole touched strokes/images; Split mode cuts parts of strokes, trajectory-based along the drag),
  Lasso (select strokes and images by polygon: inside or crossing; drag to move; corner handle to
  scale; Del/Backspace delete), Shape (rectangle, ellipse, line, arrow — drawn with crisp miter joins
  via `Stroke.sharp`), Undo/Redo (whole-canvas snapshots incl. images, max `MAX_UNDO` 100),
  keyboard P / F / H / E / L / S, Esc cancels/deselects, Del deletes selection.
- Drawing pipeline: raw pointer samples (all `Event::PointerMoved` samples per frame are fed),
  `Stabilizer` (default 0.35, adaptive catch-up > 14 pt), samples kept if >= 0.75 pt apart, last raw
  point appended; the centerline is stored raw — smoothing (Catmull-Rom in `ribbon.rs`), width
  profile and tapers happen at render time. Committed `Stroke.pressures` is empty unless the gesture
  carried real stylus pressure (not for FixedPen). Highlighter strokes snap on release to the
  text lines of the page (`InkCanvas::set_text_lines` fed from `PdfDocument::text_lines`).
- **Rendering / performance**:
  - PDF pages: rendered by **hayro 0.10** (pure Rust CPU rasterizer) in a background thread
    (`worker.rs`); per-page textures kept for visible pages only (shared across panes showing the
    same tab), page textures re-rendered for theme changes and DPI changes.
  - Deep zoom: full-page raster is capped by the pixel budget (`render_spec_for_page`); a **viewport
    tile** of the visible page region is rendered at the desired dpi (up to 1200) after zooming
    settles (150 ms), cached per (pane, page) (`DocumentTab::tiles`, `PageRegion`,
    `PdfDocument::render_page_region`).
  - Committed ink: rasterized into a per-page **ink layer texture** with vello_cpu (nonzero winding
    fill of `stroke_fill_path` outlines) with incremental dirty-rect updates (`ink_layer.rs`). Deep
    zoom (`should_use_vector_ink`, desired scale > texture scale × 1.4): the visible strokes are
    painted live as vector meshes (`paint_vector_ink`, `stroke_outline` + `egui::Mesh`).
  - Images: one cached texture quad each (`paint_images`, decoded once via `image_decode.rs`:
    PNG with `png`, JPEG with `jpeg-decoder`), outside the ink layer.
  - Active stroke/shape preview and selection overlays are vector meshes (`paint_ink_overlays`).
  - Highlighter in dark mode / ink colours: neutral (grey-scale) ink is inverted to light in dark
    mode (`ink_layer::dark_ink_color`), the stored/PDF colour is never changed.
  - Highlighter live preview: while dragging over text the active stroke already shows the snapped
    straight highlight(s) that releasing will commit (`InkCanvas::active_preview`).
- **PDF format** (`crates/pdfnotes-pdf` on `lopdf` 0.48):
  - Ink: one `/Subtype /Ink` annotation per stroke (`/InkList` y-flipped, `/Rect`, `/AP /N` Form
    XObject with stroked polyline, `/PieceInfo /pdfnotes /InkData` with the lossless payload:
    id, kind 0 pen / 1 highlighter / 2 fixed pen, RGBA, width, `S` sharp flag, points, pressures,
    `/OC` layer "pdfnotes Ink" in `/OCProperties`, `/Contents`, `/NM`, `/T`). Highlighter appearance
    uses `/BM /Multiply` + `/ca`.
  - Images: one `/Subtype /Image` annotation per image: `/AP /N` Form XObject drawing a Flate RGB
    image XObject (`/Subtype /Image`, PNG pixels decoded, alpha composited over white) scaled to
    `/Rect`; `/PieceInfo` stores format, origin, size, pixel dims and the **original encoded bytes**
    (lossless).
  - True incremental save (only changed/new objects appended; metadata-only skeleton instead of a
    re-parse), `write_annotations` / `write_images` reuse annotation objects for unchanged content,
    `extract_pages` (PDF export), `insert_page_after` (blank/grid page, correct for nested page
    trees), `new_notebook` (A4 PDF from scratch).
- Headless CLI: `cargo run -p pdfnotes-preview -- info <pdf>` / `render <pdf> --page N | --all
  [--dpi] [--out]` (PNG output), plus `ops::export_pages_as_png`.

## 3. Workspace layout

```
Cargo.toml                 workspace (crates/*, apps/*), shared lints (unsafe_code forbid,
                           missing_docs warn), release profile (thin LTO, 1 codegen unit, strip)
crates/
  pdfnotes-core/           value types: PageSize, PixelSize, RenderSpec (dpi 18..=1200,
                           MAX_PIXEL_SIDE 16384, MAX_PIXELS 32M), RenderedPage, TextLine, Error
  pdfnotes-render/         PdfDocument: open, page_count, page_size, render_page (incl.
                           annotations), render_page_content (page content only), render_page_region
                           (viewport tile), text_lines (glyph-run text line extraction), PageRegion
  pdfnotes-pdf/            AnnotatedPdf: read/write/clear ink annotations & image annotations,
                           incremental/compact save, insert_page_after, extract_pages,
                           new_notebook / new_notebook_with_size, PageTemplate{Blank,Grid}
  pdfnotes-ink/            ink model + tools: Stroke (kind Pen|Highlighter|FixedPen, sharp flag,
                           pressures), StrokeStyle, StrokeSize, ImageElement/ImageFormat,
                           InkCanvas (tools, selection, move, scale, eraser modes incl. partial,
                           undo/redo incl. images, insert_page_at, text lines for highlighter
                           snap), ribbon (GoodNotes-style ribbon geometry), outline
                           (stroke_outline mesh, stroke_fill_path polygon), highlight
                           (snap_highlighter_to_lines), shapes (ShapeKind + shape_points),
                           smoothing (Stabilizer default 0.35), geometry
  pdfnotes-viewer/         ViewerState (continuous vertical scroll, zoom modes, page_at/page_rect,
                           visible_pages, current_page, zoom_at/zoom_by_at...), render policy
                           (dpi_for_zoom, render_spec_for, render_spec_for_page, needs_rerender,
                           RenderKey, DPI_STEP 4, 5 % tolerance)
  pdfnotes-session/        Session: open/open_file/create_notebook[_at], ink()/ink_mut(),
                           sync/autosave_due/autosave_at, save/save_to_file (append-only +
                           compaction), export_pages / export_pages_as_png, insert_page_after,
                           delete_page, move_page
  pdfnotes-preview/        preview CLI (clap) + PNG encode/decode + ops (+ export_pages_as_png)
  pdfnotes-testkit/        dev-only PdfBuilder / PageSpec / Rotation fixture builder
apps/
  pdfnotes-desktop/        eframe 0.33 GUI (binary `pdfnotes-desktop [file.pdf]`)
    src/app.rs             PreviewApp: tabs, panes, workspace, overlay, toolbar, settings, popovers,
                           pointer/shortcuts, painting (page, ink layer, tiles, vector ink, images,
                           overlays), export/image/notebook/page dialogs, prefs restore/persist
    src/theme.rs           Mode{Light,Offwhite,Dark}, Palette (`c: fn c(ctx)`), PageLook, frames
    src/icons.rs           vector icons drawn with the painter + icon_button / color_swatch_button /
                           menu_item
    src/ink_layer.rs       retained per-page ink texture (vello_cpu), dirty-rect updates,
                           should_use_vector_ink, dark_ink_color
    src/thumbnails.rs      sidebar thumbnails worker/queue/spec/cell size
    src/image_decode.rs    PNG/JPEG decode to egui ColorImage; image_element_from_bytes
    src/worker.rs          background page render thread (RenderKey + optional PageRegion tile)
    src/prefs.rs           WorkspacePrefs (tabs, focused, split, sidebar_open, toolbar_position),
                           encode/decode/load_from/save_to (unit-tested)
    src/main.rs            entry point, windows_subsystem attr
    build.rs + resources/  Windows manifest/icon/version resource embedding (rc/llvm-rc/windres)
docs/CODEBASE.md           code map (read before touching code)
HANDOFF.md                 historical changelog (newest first)
HANDOVER.md                this file
README.md                  quick start, download link, controls
.github/workflows/windows.yml   Windows build (artifact + attach exe to release v0.1.0 on push to main)
```

Tests live in `crates/*/tests/` (public API only) + unit tests in `src` modules (desktop app,
ink_layer, prefs, theme, thumbnails). `docs/CODEBASE.md` lists the public APIs and conventions.

## 4. Verify

```sh
cd pdfnotes
cargo test --workspace                 # 386 tests, all green
cargo clippy --workspace --all-targets # must be warning-free
cargo fmt --all --check
cargo run -p pdfnotes-desktop -- /path/to/file.pdf     # or: cargo build --release -p pdfnotes-desktop
cargo run -p pdfnotes-preview -- info /path/to/file.pdf
```
Sample multi-page PDF for manual tests: `/tmp/pdfnotes-demo/notes-test.pdf` (copied from
`Documents/Notes/Ressources/Assets/Kurvendiskussion.pdf`; can be re-created). A generated
app sample notebook is `/tmp/pdfnotes-demo/`.

## 5. Windows build / release

- Cross-build on macOS with `cargo-xwin` (already installed): `rustup target add
  x86_64-pc-windows-msvc; cargo install cargo-xwin; PATH=/opt/homebrew/opt/llvm/bin:$PATH cargo xwin
  build --release -p pdfnotes-desktop --target x86_64-pc-windows-msvc` → `target/x86_64-pc-windows-msvc/release/pdfnotes-desktop.exe`
  (GUI subsystem, manifest + version info + icon embedded by `build.rs` via `llvm-rc`; on Windows
  host, `rc.exe` is used).
- `dist/` is git-ignored; the exe is published as a **GitHub release asset**:
  `https://github.com/steadily233/pdfNotes/releases/tag/v0.1.0`
  (`pdfnotes-desktop-windows-x64.exe`, **repo is private → sign in to download**).
  The release body still shows the old SHA (`176f0a30…`); the asset was replaced by the workflow
  (latest after commit `54dc6a7`, 13 936 640 bytes) — update the release body via API if you care.
- Workflow `.github/workflows/windows.yml`: on push to `main` (and PR/manual): build x64, upload
  artifact, then attach to release `v0.1.0` with `gh release upload ... --clobber` (only on push to
  main; checks `gh release view` exit code; copies exe to `pdfnotes-desktop-windows-x64.exe` because
  `gh release upload` has no `--name` flag). Workflow runs are green since `54dc6a7`.
- Windows AV/SmartScreen: the exe is **unsigned**; manifest/version/icon were added to reduce false
  positives. If it still blocks on other machines, real code signing (Authenticode certificate) is
  the only fix.
- GitHub access from this machine: `git credential-osxkeychain` has a token with admin rights
  (`git credential-osxkeychain get` for `https://github.com`), `gh` CLI is NOT installed.

## 6. Known limitations / gotchas

- **Desktop app is macOS/Windows/Linux only** — `notes-ffi` (UniFFI facade: Session + Viewer,
  Kotlin/Swift bindings generate), a **minimal Android Compose shell** (`apps/pdfnotes-android`,
  built by `scripts/android-apk.sh` / `.github/workflows/android.yml`) and a **minimal iOS SwiftUI
  shell** (`apps/pdfnotes-ios`, built by `.github/workflows/ios.yml` → unsigned IPA) exist. No
  Android SDK/NDK or Xcode on this machine yet (the workflows install them on CI).
- Highlighter text snap is a **line-box heuristic** for horizontal text; rotated/vertical text gives
  odd boxes; scanned pages have no text lines (no OCR). The live preview shows the snapped result
  while dragging.
- Ink layer texture is capped (2048 px side, 6M px) → deep zoom uses vector meshes for ink and
  viewport tiles for page content; the tile is requested after a 150 ms zoom settle (coarse raster is
  shown meanwhile).
- Pages on `/Rotate 90/180/270`: annotation coordinates are mapped through the page rotation
  (`PageSpace`: ink is displayed space, PDF user space is the unrotated MediaBox); text line
  extraction uses displayed rotation.
- Page insertion is only after the current page; no text tool; no colours beyond the palette; no
  stabilizer per-document persistence; no multi-window (one window, tabs + split). Page
  deletion/reordering rebuilds the viewer and render workers (a jump of the scroll position).
- `pdfnotes-pdf` foreign `/Ink` annotations are read best-effort; foreign image annotations are not
  read back (only pdfnotes' own `/PieceImage` payload images are editable; foreign annotations are
  preserved on write).
- Windows exe links dynamically against `VCRUNTIME140.dll` / `api-ms-win-crt-*` (present on
  Win10/11); the exe was never run on Windows by the developer here (only cross-compiled).
- `cargo test` on the desktop crate compiles eframe; tests for the app are unit tests (no window).
- `HANDOFF.md` is a very long changelog; the top sections are current, old sections are historic.
- Shortcuts: P pen, F fineliner, H highlighter, E eraser, L lasso, S shape, G page jump, Esc,
  Del, Cmd+Z / Shift+Cmd+Z, Cmd+S, Cmd+O, Cmd+I (insert image), Cmd+W (close tab), Cmd+Q,
  Cmd+Shift+D (theme cycle), arrows/PageUp/PageDown/Home/End scroll/pages, +/−/0/1 zoom.

## 7. Next steps (suggested order)

1. **Mobile**: `notes-ffi` (UniFFI facade) is DONE, and the Android shell exists
   (`apps/pdfnotes-android`, APK built by `.github/workflows/android.yml` → release asset). Next:
   polish the Android shell (multi-page scroll via `Viewer`, pressure from `MotionEvent`, page
   indicator, save back to the picked SAF `DocumentFile`), write the iOS SwiftUI shell (same FFI,
   `uniffi-bindgen --language swift`), then per-release APK/IPA assets on GitHub (no stores).
2. **Polish**: per-document settings, colour picker (togglable), page overview overlay and
   per-page fit-width are DONE. No text tool by decision (user opted out). Left: mobile shell
   polish (thumbnails, pinch zoom), iOS first CI build.
3. **Release**: regenerate release notes/SHA; maybe sign the Windows exe; test the exe on a real
   Windows machine; add a macOS/Linux release workflow. CI: `.github/workflows/ci.yml` runs
   fmt + clippy + tests on ubuntu/macos/windows (with the Linux X11/GL packages for eframe);
   `windows.yml` runs the tests, builds the release exe and attaches it to the v0.1.0 release.
4. **Docs**: keep `docs/CODEBASE.md` + this file current; the old long sections of `HANDOFF.md` can
   be trimmed into an archive.

## 8. Quick reference — key API entry points

- `pdfnotes_session::Session::{open, open_file, create_notebook_at, ink, ink_mut, sync,
  autosave_due, autosave_at, save, save_to_file, export_pages, export_pages_as_png,
  insert_page_after}`; `PageTemplate::{Blank, Grid}`.
- `pdfnotes_ink::InkCanvas`: `set_tool(Tool::{Pen, FixedPen, Highlighter, Eraser, Lasso, Shape})`,
  `set_size`, `set_color`, `set_eraser_mode(EraserMode::{Object, Partial})`, `set_shape_kind`,
  `set_stabilizer_strength`, `set_text_lines`, `pointer_down_with_pressure` /
  `pointer_move_with_pressure` / `pointer_up`, `cancel`, `undo`/`redo`, `delete_selection`,
  `begin_scale` / `scale_gesture` / `end_scale`, `add_image(ImageElement, PageSize)`,
  `insert_page_at`, `replace_strokes`/`replace_images`, `set_page`.
- `pdfnotes_ink::{stroke_outline, stroke_fill_path, snap_highlighter_to_lines, shape_points,
  centered_placement}`.
- `pdfnotes_render::PdfDocument::{open, page_size, page_count, render_page, render_page_content,
  render_page_region, text_lines}`; `PageRegion`.
- `pdfnotes_viewer::{ViewerState, render_spec_for, render_spec_for_page, needs_rerender, RenderKey}`.
- `pdfnotes_pdf::AnnotatedPdf::{open, read_annotations, read_images, read_into_canvas,
  write_annotations, write_images, save, save_compact, insert_page_after, extract_pages,
  extract_pages_without_ink}`; `new_notebook`, `new_notebook_with_size`.
- Desktop app internals: `PreviewApp` (tabs `DocumentTab`, `panes: [Pane; 2]`, `split`,
  `toolbar_position`, `sidebar_open`, `ink_layers`, `image_textures`, `popover`), `theme::c(ctx)`,
  `theme::page_look(ctx)`, `icons`, `worker::RenderWorker`, `ink_layer::InkLayer`,
  `prefs::{WorkspacePrefs, ToolbarPosition}`.

**Definition of done for changes**: test first (in `crates/*/tests/` or unit tests), `cargo test
--workspace` green, `cargo clippy --workspace --all-targets` clean, `cargo fmt --all` clean, update
`docs/CODEBASE.md` and append a short entry at the top of `HANDOFF.md` (or this file's state), commit
explicit paths (never `git add -A` if other agents work in parallel), push to `origin main`.
