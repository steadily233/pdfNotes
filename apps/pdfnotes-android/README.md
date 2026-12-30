# pdfnotes for Android

Kotlin/Compose shell around the Rust core (`crates/notes-ffi` + the UniFFI
Kotlin bindings). The PDF is the only file format; ink annotations live inside
the PDF.

## What is here

- `app/src/main/java/com/pdfnotes/app/` — `MainActivity`, `NotesScreen` (dark
  chrome toolbar like the desktop app, SAF picker, page canvas painting a
  `Bitmap` rendered by the Rust core, touch input forwarded as pointer events,
  start screen when no document is open) and `Theme` (Tokyo Night palette).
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
- Ink is rendered on top by re-rendering the page with annotations
  (`renderPageWithAnnotations`) after each committed gesture — simple and
  exact, at the cost of a full page raster per stroke.
- Touch: one finger draws with the active tool (stylus pressure is forwarded);
  dragging with **Hand** active or outside a page scrolls; two fingers pinch
  zoom (anchored at the midpoint); a double tap jumps to the next page. The
  page rasters of the visible pages and the neighbours are kept cached.
