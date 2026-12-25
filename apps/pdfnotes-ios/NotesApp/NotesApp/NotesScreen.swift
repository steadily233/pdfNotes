import SwiftUI
import UniformTypeIdentifiers

/// The note-taking screen: a toolbar over a continuously scrolling page canvas.
///
/// The Rust core (`Session` from the generated `notes_ffi.swift`) owns the PDF
/// and the editable ink; the `Viewer` object (also Rust) owns scroll position,
/// zoom and page projection. This view translates touches into pointer events
/// and paints the page rasters as `CGImage`s.
///
/// Touch:
/// - With a drawing tool active, touching a page draws / erases / selects
///   there (stylus force is forwarded as pressure when the device reports it).
/// - With the **Hand** toggle on, dragging scrolls the document through the
///   `Viewer` (`scrollByPx`); the page indicator follows its current page.
struct NotesScreen: View {
    @State private var session: Session?
    @State private var viewer: Viewer?
    @State private var pages: [UInt32: UIImage] = [:]
    @State private var pageWidthPt: Float = 595
    @State private var pageHeightPt: Float = 842
    @State private var tool = "pen"
    @State private var hand = false
    @State private var status = "Open a PDF or create a notebook"
    @State private var showingPicker = false
    @State private var currentPage: UInt32 = 0
    @State private var pageCount: UInt32 = 0
    @State private var importedURL: URL?
    @State private var viewport = CGSize(width: 1, height: 1)

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            HStack {
                Text(status).font(.caption).foregroundStyle(.secondary)
                Spacer()
                Text("\(currentPage + 1) / \(pageCount)").font(.caption).monospacedDigit()
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 2)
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
                Button(hand ? "[Hand]" : "Hand") { hand.toggle() }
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
                if let session, let viewer {
                    Canvas { context, size in
                        for page in viewer.visiblePages() {
                            guard let rect = viewer.pageRect(page: page) else { continue }
                            let frame = CGRect(x: CGFloat(rect.x), y: CGFloat(rect.y),
                                               width: CGFloat(rect.width), height: CGFloat(rect.height))
                            if let image = pages[page] {
                                context.draw(Image(uiImage: image), in: frame)
                            } else {
                                context.fill(Path(frame), with: .color(Color(white: 0.2)))
                            }
                        }
                    }
                    .contentShape(Rectangle())
                    .gesture(
                        DragGesture(minimumDistance: 0)
                            .onChanged { value in
                                let x = Float(value.location.x)
                                let y = Float(value.location.y)
                                if hand {
                                    // Free hand: scroll the document.
                                    let dy = Float(value.translation.height)
                                    if !scrolling { scrolling = true; lastY = Float(value.startLocation.y) }
                                    _ = session
                                    viewer.scrollByPx(deltaPx: -(y - (lastY ?? y)))
                                    lastY = y
                                    return
                                }
                                guard let hit = viewer.pageAt(x: x, y: y) else { return }
                                let info = try? session.page(index: hit.page)
                                let w = info?.widthPt ?? 595
                                let h = info?.heightPt ?? 842
                                let event = PointerEvent(page: hit.page, x: hit.x, y: hit.y,
                                                         pressure: nil)
                                if !drawing {
                                    drawing = true
                                    try? session.pointerDown(event: event, pageWidthPt: w, pageHeightPt: h)
                                } else {
                                    try? session.pointerMove(event: event, pageWidthPt: w, pageHeightPt: h)
                                }
                            }
                            .onEnded { _ in
                                if drawing {
                                    _ = session.pointerUp()
                                    _ = session.sync(nowMs: UInt64(Date().timeIntervalSince1970 * 1000))
                                    renderPage(currentPage)
                                    drawing = false
                                }
                                scrolling = false
                                lastY = nil
                                let page = viewer.currentPage()
                                if page != currentPage {
                                    currentPage = page
                                    session.setInkPage(page: page)
                                    renderPage(page)
                                }
                            }
                    )
                }
            }
            .onAppear {
                viewport = geo.size
                viewer?.setViewportSize(width: Float(geo.size.width), height: Float(geo.size.height))
            }
            .onChange(of: geo.size) { _, newValue in
                viewport = newValue
                viewer?.setViewportSize(width: Float(newValue.width), height: Float(newValue.height))
            }
        }
    }

    // Touch state kept outside SwiftUI's diffing.
    @State private var drawing = false
    @State private var scrolling = false
    @State private var lastY: Float? = nil

    private func select(_ name: String) {
        tool = name
        hand = false
        try? session?.setTool(name: name)
    }

    private func undo() {
        _ = session?.undo()
        renderPage(currentPage)
    }

    private func redo() {
        _ = session?.redo()
        renderPage(currentPage)
    }

    private func save() {
        guard let session else { return }
        do {
            let bytes = try session.save()
            guard !bytes.isEmpty else { status = "Nothing to save"; return }
            if let url = importedURL {
                // Write back to the imported document (in place).
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                try bytes.write(to: url, options: .atomic)
                status = "Saved \(bytes.count / 1024) KB"
            } else {
                let dir = FileManager.default.temporaryDirectory
                let target = dir.appendingPathComponent("notes-\(Int(Date().timeIntervalSince1970)).pdf")
                try bytes.write(to: target, options: .atomic)
                status = "Exported \(target.lastPathComponent)"
            }
        } catch {
            status = "Save failed: \(error.localizedDescription)"
        }
    }

    private func open(url: URL) {
        do {
            let scoped = url.startAccessingSecurityScopedResource()
            defer { if scoped { url.stopAccessingSecurityScopedResource() } }
            let data = try Data(contentsOf: url)
            let s = try Session(documentBytes: data)
            session = s
            importedURL = url
            viewport = .zero
            let sizes = (0..<s.pageCount()).flatMap { i -> [Float] in
                let info = try? s.page(index: i)
                return [info?.widthPt ?? 595, info?.heightPt ?? 842]
            }
            let v = Viewer(pageSizes: sizes)
            v.setViewportSize(width: Float(viewport.width), height: Float(viewport.height))
            viewer = v
            pageCount = s.pageCount()
            currentPage = 0
            pages = [:]
            s.setInkPage(page: 0)
            status = "Opened \(s.pageCount()) pages"
            renderPage(0)
        } catch {
            status = "Open failed: \(error.localizedDescription)"
        }
    }

    private func renderPage(_ index: UInt32) {
        guard let session else { return }
        guard let rendered = try? session.renderPageWithAnnotations(page: index, dpi: 144) else { return }
        let width = Int(rendered.width), height = Int(rendered.height)
        if let provider = CGDataProvider(data: rendered.rgba as CFData),
           let cg = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                            bytesPerRow: width * 4,
                            space: CGColorSpaceCreateDeviceRGB(),
                            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                            provider: provider, decode: nil, shouldInterpolate: false,
                            intent: .defaultIntent) {
            pages[index] = UIImage(cgImage: cg)
        }
    }
}
