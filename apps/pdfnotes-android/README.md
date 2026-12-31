# pdfnotes for Android

Kotlin/Compose shell around the Rust core (`crates/notes-ffi` + the UniFFI
Kotlin bindings). The PDF is the only file format; ink annotations live inside
the PDF.

## What is here

- `app/src/main/java/com/pdfnotes/app/` — `MainActivity`, `NotesScreen`
  (two-row floating toolbar with vector icons, pen/fineliner/marker/eraser/
  lasso/shape tools, S/M/L sizes, colour swatches, undo/redo/delete, add page
  with templates, page indicator → page overview grid, zoom controls, settings
  dialog; SAF picker; start screen), `Theme.kt` (Dark/Offwhite/Light palettes
  like the desktop), `Icons.kt` (vector icons drawn with Compose Canvas) and
  `Ink.kt` (vector ink stroke cache + RGBA page conversion).
- `app/src/main/jniLibs/` — the compiled `libnotes_ffi.so` per ABI (built by
  `scripts/android-apk.sh`, not checked in).

## Build

```sh
# needs: Rust + cargo-ndk, Android SDK/NDK, Gradle 8.x, JDK 17+
export ANDROID_HOME=~/Library/Android/sdk
scripts/android-apk.sh
# -> apps/pdfnotes-android/app/build/outputs/apk/…/*.apk
```

Or let GitHub Actions build it: `.github/workflows/android.yml` runs on every
push to `main` and attaches the APK to the `v0.1.0` release
(`pdfnotes-android.apk`), like the Windows `.exe`.

## Details

- The UniFFI Kotlin bindings are generated from `crates/notes-ffi`:
  `notes_ffi.kt` (package `uniffi.notes_ffi`) + JNA, which must be a dependency
  of the app (already in `app/build.gradle.kts`: `net.java.dev.jna:jna:5.14.0@aar`).
- The Rust library is currently loaded by JNA from the APK's `jniLibs`
  (`libnotes_ffi.so` per ABI: `arm64-v8a`, `armeabi-v7a`, `x86_64`).
- Performance: page rasters come from `renderPage` (content only) at a
  resolution bucket derived from the zoom (`zoom*72` dpi, 8-dpi steps) and
  are cached per page; the committed ink is drawn as vector paths from
  `strokesOnPage` (cached per `inkRevision`), the live stroke / shape / lasso
  / selection handles via `activePreview`, `activeShape`, `lassoPath`,
  `selectionBounds`+`selectionHandles`. Drawing, erasing, undo and zooming
  never re-rasterize the page. A newly visible page renders a fast 72-dpi
  first pass then the screen resolution; neighbours ±2 are prefetched (2
  parallel renders), stale renders of pages that scrolled away are cancelled.
- Input: strokes are written **with a stylus** by default (`TOOL_TYPE_STYLUS`
  / `TOOL_TYPE_ERASER`): pressure is forwarded (fingers have no pressure), the
  pen's eraser end or a held stylus side button (`BUTTON_STYLUS_PRIMARY` /
  `SECONDARY`) erases for that stroke and restores the previous tool, and
  fingers never draw — a finger drag scrolls/pans and two fingers pinch-zoom
  (anchored at the midpoint). Finger pointers are ignored while a stylus
  stroke is in progress (a resting palm does not pan or lift the stroke); a
  stylus touch during a finger pan switches to drawing. **Hand** makes the
  stylus pan instead of drawing. Settings → Input has an opt-in
  "Finger drawing" fallback for tablets/phones without an active pen (off by
  default). The lasso selection has scale (bottom-right) and rotate (top)
  handles.
- Persistence: the picked SAF URI and the theme are remembered
  (`SharedPreferences`) and restored on launch; Save writes back to the URI
  (or asks for a destination), autosave runs 15 s after an edit and a
  best-effort save runs when the app goes to the background.
