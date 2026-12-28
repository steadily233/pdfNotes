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

## Download

Both builds are published as GitHub release assets on
[v0.1.0](https://github.com/steadily233/pdfNotes/releases/tag/v0.1.0).

**Windows** — `pdfnotes-desktop-windows-x64.exe` (x86-64, Windows 10/11, 14416896 bytes,
SHA-256 `740e6f9b1cc750b394bf45235a3793a350df0bec145e0a0106f52a9de72bfb97`). The exe is unsigned;
if SmartScreen/Defender warns, choose "More info → Run anyway". The C runtime is linked statically
(`-C target-feature=+crt-static`), so no Visual C++ Redistributable / `VCRUNTIME140.dll` is
needed.

**Android** — `pdfnotes-android.apk` (Android 8.0+, arm64-v8a / armeabi-v7a / x86_64,
31410732 bytes, SHA-256 `6e3678373b5a6fc59864acb5f76e3ce01791f0d25b94152b26c871d18927013d`).
Debug-signed: allow installing from unknown sources.

**macOS** — there is no prebuilt macOS binary in the release yet; build it locally in a minute
(below).

## Install on macOS

Requirements: macOS 12+, the **Xcode Command Line Tools** and **Rust**.

```sh
# 1. Xcode Command Line Tools (skip if `xcode-select -p` already prints a path)
xcode-select --install

# 2. Rust — skip if `cargo --version` already works
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"

# 3. Clone (HTTPS or SSH: git@github.com:steadily233/pdfNotes.git)
git clone https://github.com/steadily233/pdfNotes.git
cd pdfNotes

# 4. Build and install pdfnotes.app into /Applications
scripts/install-macos.sh
#    (add --run to launch it right away; TARGET_DIR=~/Applications to install
#     elsewhere. If /Applications is not writable the script falls back to
#     ~/Applications.)

# 5. Open it (or drag a PDF onto the window, or pass one on the command line)
open /Applications/pdfnotes.app
```

The script builds the release binary (`cargo build --release -p pdfnotes-desktop`), wraps it in a
small `pdfnotes.app` bundle (Info.plist, PDF document type) and ad-hoc signs it
(`codesign --sign -`) so macOS runs it without a Developer ID.

Alternatively run it straight from the checkout:

```sh
cargo run --release -p pdfnotes-desktop -- path/to/file.pdf
```

The app is only ad-hoc signed (no Apple Developer ID, not notarised). A locally built copy runs
normally; if macOS still blocks a copied `.app`, allow it via *System Settings → Privacy & Security
→ Open Anyway*.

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

File sidebar (`Cmd/Ctrl+Shift+O`, or the folder button in the tab bar): a lightweight
file browser on the left — **Recent** (last 8 opened PDFs, click to reopen, `×` removes an
entry) above the PDFs and subfolders of the current folder. Folders navigate on click,
PDFs open in a new tab (already-open documents are focused). The header has a parent-folder
button, a folder picker and an editable path field (`Cmd/Ctrl+L` focuses it; Enter opens a
typed PDF or navigates to a typed folder). A hovered row offers a delete action with an
inline confirmation. The tab bar's page-sidebar button (and `Cmd/Ctrl+Shift+O`) switches
between the page thumbnails and the file list; the current folder and the recent list are
remembered across launches (`workspace.txt` / `recent.txt` in the pdfnotes config folder).
With no document open, a small start screen offers Open PDF / New notebook / File sidebar
and the recent files.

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
| `pdfnotes-library` | recent-documents list (MRU) and folder listings for the file sidebar |
| `pdfnotes-testkit` | test-only PDF fixture builder |
| `apps/pdfnotes-desktop` | desktop preview GUI (`eframe`/`egui`) |

Start here for the current state and next steps: [`HANDOVER.md`](HANDOVER.md).
Architecture, conventions and API map: [`docs/CODEBASE.md`](docs/CODEBASE.md).
