import SwiftUI
import UniformTypeIdentifiers

/// The note-taking screen: a toolbar over a page canvas.
///
/// The Rust core (`Session` from the generated `notes_ffi.swift`) owns the PDF
/// and the editable ink; this view translates touches into pointer events,
/// asks for page rasters and paints them as a `CGImage`. The PDF is the only
/// file format — ink lives inside it.
struct NotesScreen: View {
    @State private var session: Session?
    @State private var pageImage: UIImage?
    @State private var pageWidthPt: Float = 595
    @State private var pageHeightPt: Float = 842
    @State private var tool = "pen"
    @State private var status = "Open a PDF or create a notebook"
    @State private var showingPicker = false
    @State private var lastPage: UInt32 = 0

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            Text(status).font(.caption).foregroundStyle(.secondary).padding(4)
            canvas
        }
        .fileImporter(isPresented: $showingPicker,
                      allowedContentTypes: [.pdf],
                      allowsMultipleSelection: false) { result in
            if case .success(let urls) = result, let url = urls.first {
                open(url: url)
            }
        }
    }

    private var toolbar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                Button("Open") { showingPicker = true }
                Button("Pen") { select("pen") }
                Button("Marker") { select("highlighter") }
                Button("Eraser") { select("eraser") }
                Button("Lasso") { select("lasso") }
                Button("Undo") { undo() }
                Button("Redo") { redo() }
                Button("Save") { save() }
            }
            .padding(8)
        }
        .background(Color(white: 0.95))
    }

    private var canvas: some View {
        GeometryReader { geo in
            ZStack {
                Color(red: 0.1, green: 0.1, blue: 0.15)
                if let image = pageImage {
                    Image(uiImage: image)
                        .resizable()
                        .scaledToFit()
                        .gesture(
                            DragGesture(minimumDistance: 0)
                                .onChanged { value in
                                    let scale = Float(geo.size.width) / pageWidthPt
                                    let event = PointerEvent(page: lastPage,
                                                             x: Float(value.location.x) / scale,
                                                             y: Float(value.location.y) / scale,
                                                             pressure: nil)
                                    if value.translation == .zero {
                                        try? session?.pointerDown(event: event,
                                                                  pageWidthPt: pageWidthPt,
                                                                  pageHeightPt: pageHeightPt)
                                    } else {
                                        try? session?.pointerMove(event: event,
                                                                  pageWidthPt: pageWidthPt,
                                                                  pageHeightPt: pageHeightPt)
                                    }
                                }
                                .onEnded { _ in
                                    _ = session?.pointerUp()
                                    _ = session?.sync(nowMs: UInt64(Date().timeIntervalSince1970 * 1000))
                                    reloadPage()
                                }
                        )
                }
            }
        }
    }

    private func select(_ name: String) {
        tool = name
        try? session?.setTool(name: name)
    }

    private func undo() {
        _ = session?.undo()
        reloadPage()
    }

    private func redo() {
        _ = session?.redo()
        reloadPage()
    }

    private func save() {
        guard let session else { return }
        let bytes = (try? session.save()) ?? []
        status = bytes.isEmpty ? "Nothing to save" : "Saved \(bytes.count / 1024) KB"
    }

    private func open(url: URL) {
        do {
            let data = try Data(contentsOf: url)
            let s = try Session(documentBytes: data)
            session = s
            lastPage = 0
            try? s.setInkPage(page: 0)
            status = "Opened \(s.pageCount()) pages"
            let info = try? s.page(index: 0)
            pageWidthPt = info?.widthPt ?? 595
            pageHeightPt = info?.heightPt ?? 842
            reloadPage()
        } catch {
            status = "Open failed: \(error)"
        }
    }

    private func reloadPage() {
        guard let session else { return }
        guard let rendered = try? session.renderPageWithAnnotations(page: lastPage, dpi: 144) else { return }
        let width = Int(rendered.width), height = Int(rendered.height)
        let bytes = rendered.rgba
        let provider = CGDataProvider(data: bytes as CFData)
        if let provider,
           let cg = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                            bytesPerRow: width * 4,
                            space: CGColorSpaceCreateDeviceRGB(),
                            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                            provider: provider, decode: nil, shouldInterpolate: false,
                            intent: .defaultIntent) {
            pageImage = UIImage(cgImage: cg)
        }
    }
}
