# pdfnotes for iOS

SwiftUI shell around the Rust core (`crates/notes-ffi` + the UniFFI Swift
bindings). The PDF is the only file format; ink annotations live inside the
PDF.

## What is here

- `NotesApp/NotesApp/NotesApp.swift` — `@main` SwiftUI app.
- `NotesApp/NotesApp/NotesScreen.swift` — toolbar, `fileImporter` PDF picker,
  page canvas painting the RGBA raster from `Session.renderPageWithAnnotations`,
  `DragGesture` touches forwarded as `PointerEvent`s.
- `project.yml` — XcodeGen spec (the `.xcodeproj` is generated in CI).

## Build (CI)

`.github/workflows/ios.yml` runs on `macos-15`:

1. builds `libnotes_ffi.a` for `aarch64-apple-ios` + simulator target,
2. generates `notes_ffi.swift` (+ `notes_ffiFFI.h` / modulemap) with
   `uniffi-bindgen`,
3. `xcodegen generate`, then `xcodebuild` for simulator (unsigned check) and a
   device archive → `NotesApp.ipa` (unsigned unless a signing identity is
   configured),
4. uploads the IPA artifact and attaches `pdfnotes-ios.ipa` to the `v0.1.0`
   release on `main`.

The IPA is **unsigned**: install via AltStore / Xcode / sideloading. With an
Apple Developer team, add a signing step (`xcodebuild -allowProvisioningUpdates`
+ `DEVELOPMENT_TEAM`) to get a directly installable IPA.

## Notes

- The Swift bindings use `Session(documentBytes: Data)`, `Viewer(pageSizes: [Float])`,
  `try session.renderPageWithAnnotations(page:dpi:)` etc. — see the generated
  `notes_ffi.swift` (signatures are pinned by `crates/notes-ffi/src/notes_ffi.udl`).
- Touch input uses `DragGesture`; stylus pressure/predicted touches
  (`UITouch`) are a later refinement.
