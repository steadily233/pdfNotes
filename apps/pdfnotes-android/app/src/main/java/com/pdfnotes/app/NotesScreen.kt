package com.pdfnotes.app

import android.app.Activity
import android.net.Uri
import android.view.MotionEvent
import android.view.VelocityTracker
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.input.pointer.pointerInteropFilter
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.withContext
import uniffi.notes_ffi.PointerEvent
import uniffi.notes_ffi.Session
import uniffi.notes_ffi.Viewer
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.roundToInt

/** Drawing tools in toolbar order (the names match the FFI `set_tool`). */
private val TOOL_BUTTONS: List<Pair<String, AppIcon>> = listOf(
    "pen" to AppIcon.Pen,
    "fineliner" to AppIcon.Fineliner,
    "highlighter" to AppIcon.Marker,
    "eraser" to AppIcon.Eraser,
    "lasso" to AppIcon.Lasso,
)

/** Pen colour palette (same swatches as the desktop app). */
private val PEN_PALETTE = listOf("#1a1a1a", "#1f5ed6", "#ce2e2e", "#26964a", "#7e40be")

/** Highlighter colour palette (translucent in the core regardless of the hex). */
private val HIGHLIGHTER_PALETTE = listOf("#ffe04d", "#78e884", "#ff7ab2", "#78c4ff", "#ffaa46")

/** Shape kinds in picker order. */
private val SHAPE_KINDS = listOf("rectangle", "ellipse", "line", "arrow")

/** Page templates offered by "add page" (same as the desktop templates). */
private val TEMPLATES = listOf(
    "blank" to "Blank",
    "grid" to "Grid",
    "ruled" to "Ruled",
    "dotted" to "Dotted",
    "isometric" to "Iso",
    "hexagonal" to "Hex",
)

private data class PageBitmap(val dpi: Int, val image: ImageBitmap)

/** Non-composable gesture state (fling animation job + velocity tracker). */
private class GestureHolder {
    var flingJob: kotlinx.coroutines.Job? = null
    var velocityTracker: VelocityTracker? = null
}

private enum class TouchMode { None, Draw, Pan, Pinch, Scale, Rotate }

private class TouchState {
    var mode = TouchMode.None
    var lastX = 0f
    var lastY = 0f
    var lastDist = 0f
    var lastMidX = 0f
    var lastMidY = 0f
    var activePage = 0u
    var pageW = 595f
    var pageH = 842f
    var centreX = 0f
    var centreY = 0f
    var startDist = 1f
    var startAngle = 0f
    var lastRenderAt = 0L
    var lastInkRefreshAt = 0L
    /** Whether the current Draw/Scale/Rotate gesture belongs to a stylus. */
    var stylusGesture = false
    /** Tool before a stylus eraser-button stroke switched to the eraser. */
    var restoreTool: String? = null
    /** After a stylus gesture ended while a palm/finger is still down, ignore
     *  the remaining finger pointers until every pointer is lifted. */
    var ignoreUntilUp = false

    fun reset() {
        mode = TouchMode.None
        lastDist = 0f
        stylusGesture = false
        ignoreUntilUp = false
    }
}

/** Whether an Android tool type is an active stylus (or its eraser end). */
private fun isStylusTool(type: Int): Boolean =
    type == MotionEvent.TOOL_TYPE_STYLUS || type == MotionEvent.TOOL_TYPE_ERASER

/** Index of the stylus pointer in `event`, if any pointer is a stylus. */
private fun stylusPointerIndex(event: MotionEvent): Int? {
    for (index in 0 until event.pointerCount) {
        if (isStylusTool(event.getToolType(index))) return index
    }
    return null
}

/** Whether a stylus pointer wants to erase (eraser end or side button held). */
private fun stylusWantsEraser(event: MotionEvent, index: Int): Boolean {
    if (event.getToolType(index) == MotionEvent.TOOL_TYPE_ERASER) return true
    val buttons = event.buttonState
    return (buttons and (MotionEvent.BUTTON_STYLUS_PRIMARY or MotionEvent.BUTTON_STYLUS_SECONDARY)) != 0
}

/** Resolution of the page-overview thumbnails (also used as instant placeholder). */
private const val THUMB_DPI = 48f

/** Resolution step (dpi) for page rasters; avoids re-rendering while zooming. */
private fun dpiBucket(zoom: Float): Int {
    val raw = zoom * 72f
    return ((raw / 8f).roundToInt() * 8).coerceIn(24, 320)
}

/** Pen width (pt) for the stabilizer shape preview (same base as the core). */
private fun penWidthPt(sizeName: String): Float {
    val scale = when (sizeName) {
        "small" -> 0.6f
        "large" -> 1.8f
        else -> 1.0f
    }
    return 1.9f * scale
}

private fun writeToUri(activity: ComponentActivity, uri: Uri, bytes: ByteArray): Boolean = runCatching {
    activity.contentResolver.openOutputStream(uri, "wt")?.use { it.write(bytes) } ?: return@runCatching false
    true
}.getOrDefault(false)

/**
 * The note-taking screen, matching the desktop app's look and behaviour: a
 * floating dark toolbar with vector icons, size presets and colour swatches
 * above a continuously scrolling page canvas.
 *
 * The Rust core (`Session`) owns the PDF and the ink; `Viewer` (also Rust)
 * owns scroll position, zoom and page projection. Page rasters are rendered
 * *without* annotations (`renderPage`) and the committed ink strokes are drawn
 * as vector paths on top, so drawing a stroke never re-rasterizes the page and
 * zooming keeps the ink crisp.
 *
 * Touch: one finger draws / erases / selects with the active tool (stylus
 * pressure is forwarded); dragging outside a page or with **Hand** active
 * scrolls; two fingers pinch-zoom and pan; the lasso selection has scale /
 * rotate handles.
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun NotesScreen(activity: ComponentActivity, initialUri: Uri?) {
    val scope = rememberCoroutineScope()
    val density = activity.resources.displayMetrics.density

    val prefs = remember { activity.getSharedPreferences("pdfnotes", android.content.Context.MODE_PRIVATE) }
    var session by remember { mutableStateOf<Session?>(null) }
    var viewer by remember { mutableStateOf<Viewer?>(null) }
    var pageCount by remember { mutableStateOf(0u) }
    var currentPage by remember { mutableStateOf(0u) }
    var pageSizes by remember { mutableStateOf<List<Pair<Float, Float>>>(emptyList()) }
    var zoom by remember { mutableStateOf(1f) }
    var status by remember { mutableStateOf("Open a PDF to start") }
    var documentUri by remember { mutableStateOf<Uri?>(null) }
    var themeMode by remember {
        mutableStateOf(ThemeMode.entries.getOrNull(prefs.getInt("theme", 0)) ?: ThemeMode.Dark)
    }
    var tool by remember { mutableStateOf("pen") }
    var hand by remember { mutableStateOf(false) }
    var sizeName by remember { mutableStateOf("medium") }
    var penColor by remember { mutableStateOf(PEN_PALETTE[0]) }
    var highlighterColor by remember { mutableStateOf(HIGHLIGHTER_PALETTE[0]) }
    var eraserMode by remember { mutableStateOf("whole") }
    // Strokes are written with a stylus. Finger drawing is an opt-in fallback
    // for devices without an active pen (off by default).
    var fingerDraw by remember { mutableStateOf(prefs.getBoolean("finger_draw", false)) }
    var shapeKind by remember { mutableStateOf("rectangle") }
    var canUndo by remember { mutableStateOf(false) }
    var canRedo by remember { mutableStateOf(false) }
    var hasSelection by remember { mutableStateOf(false) }
    var showOverview by remember { mutableStateOf(false) }
    var showSettings by remember { mutableStateOf(false) }
    var showShapePicker by remember { mutableStateOf(false) }
    var showAddPage by remember { mutableStateOf(false) }
    var inkRevision by remember { mutableStateOf(-1L) }
    var viewportWidth by remember { mutableStateOf(1f) }
    var viewportHeight by remember { mutableStateOf(1f) }
    var tick by remember { mutableIntStateOf(0) }
    var pendingExport by remember { mutableStateOf<ByteArray?>(null) }

    val pageBitmaps = remember { mutableStateMapOf<UInt, PageBitmap>() }
    // Persistent low-res thumbnails (page overview): they also serve as an
    // instant placeholder after jumping to a page while its full raster loads.
    val thumbnails = remember { mutableStateMapOf<UInt, ImageBitmap>() }
    val gesture = remember { GestureHolder() }
    val strokeCache = remember { mutableMapOf<UInt, List<CachedStroke>>() }
    val renderJobs = remember { mutableMapOf<UInt, kotlinx.coroutines.Job>() }
    val renderSemaphore = remember { Semaphore(2) }
    val touch = remember { TouchState() }
    val palette = palette(themeMode)

    // Status/navigation bar icons follow the theme: light icons on the dark
    // chrome, dark icons on the light/offwhite chrome.
    val view = LocalView.current
    SideEffect {
        val window = (view.context as? Activity)?.window
        if (window != null) {
            WindowCompat.getInsetsController(window, view).apply {
                val light = themeMode != ThemeMode.Dark
                isAppearanceLightStatusBars = light
                isAppearanceLightNavigationBars = light
            }
        }
    }

    /** Refreshes the undo/redo/selection flags from the core. */
    fun updateToolState(s: Session) {
        canUndo = runCatching { s.canUndo() }.getOrDefault(false)
        canRedo = runCatching { s.canRedo() }.getOrDefault(false)
        hasSelection = runCatching { s.selectionBounds() != null }.getOrDefault(false)
    }

    /** Rebuilds the cached vector strokes for the given pages if the ink changed. */
    fun refreshStrokes(s: Session, pages: Collection<UInt>) {
        val rev = runCatching { s.inkRevision().toLong() }.getOrDefault(inkRevision)
        if (rev != inkRevision) {
            strokeCache.clear()
            inkRevision = rev
        }
        var changed = false
        for (page in pages) {
            if (!strokeCache.containsKey(page)) {
                strokeCache[page] = buildStrokes(
                    runCatching { s.strokesOnPage(page) }.getOrDefault(emptyList())
                )
                changed = true
            }
        }
        if (changed) tick += 1
    }

    /** Re-reads the ink after an edit and rebuilds the visible vector caches. */
    fun refreshInkAfterEdit(s: Session) {
        strokeCache.clear()
        inkRevision = runCatching { s.inkRevision().toLong() }.getOrDefault(-1L)
        val v = viewer
        if (v != null) {
            val pages = runCatching { v.visiblePages() + s.inkPage() }.getOrDefault(listOf(s.inkPage()))
            for (page in pages) {
                strokeCache[page] = buildStrokes(
                    runCatching { s.strokesOnPage(page) }.getOrDefault(emptyList())
                )
            }
        }
        updateToolState(s)
        tick += 1
    }

    /**
     * Requests page rasters for the visible pages (nearest/current first) and
     * prefetches the neighbours. Textures at a higher dpi than needed are
     * kept (zoom out reuses them); lower-dpi ones are re-rendered.
     */
    fun scheduleRender(s: Session, v: Viewer) {
        val zoomNow = runCatching { v.zoom() }.getOrDefault(1f)
        val bucket = dpiBucket(zoomNow)
        val visible = runCatching { v.visiblePages() }.getOrDefault(emptyList())
        val current = runCatching { v.currentPage() }.getOrDefault(0u).toInt()
        val count = pageCount.toInt()

        // Instant placeholder: a page that came from the page overview already
        // has a thumbnail — show it while the full raster renders.
        for (page in visible) {
            if (pageBitmaps[page] == null) {
                val thumb = thumbnails[page]
                if (thumb != null) {
                    pageBitmaps[page] = PageBitmap(THUMB_DPI.toInt(), thumb)
                    tick += 1
                }
            }
        }

        val visibleReady = visible.all { page ->
            (pageBitmaps[page]?.dpi ?: 0) >= bucket
        }
        val wanted = LinkedHashSet<UInt>()
        visible.forEach { wanted.add(it) }
        wanted.add(current.toUInt())
        if (visibleReady) {
            for (delta in 1..2) {
                if (current + delta < count) wanted.add((current + delta).toUInt())
                if (current - delta >= 0) wanted.add((current - delta).toUInt())
            }
        }
        val ordered = wanted.toList().sortedBy { if (it in visible) 0 else 1 }
        // Cancel renders of pages that scrolled away: the workers should
        // spend their time on the pages the user is looking at.
        val wantedSet = wanted.toSet()
        for (page in renderJobs.keys.toList()) {
            if (page !in wantedSet) {
                renderJobs.remove(page)?.cancel()
            }
        }
        for (page in ordered) {
            val existing = pageBitmaps[page]
            if (existing != null && existing.dpi >= bucket) continue
            if (renderJobs[page]?.isActive == true) continue
            val job = scope.launch {
                renderSemaphore.acquire()
                try {
                    // Fast first pass: when a page has no raster yet (a page
                    // that just scrolled into view), render it at a low
                    // resolution first so something is visible immediately,
                    // then refine to the screen resolution.
                    if (bucket > 96 && pageBitmaps[page] == null) {
                        if (!isActive) return@launch
                        val quick = withContext(Dispatchers.Default) {
                            runCatching {
                                val rendered = s.renderPage(page, 72f)
                                rgbaToImageBitmap(rendered)
                            }.getOrNull()
                        }
                        if (quick != null && pageBitmaps[page] == null) {
                            pageBitmaps[page] = PageBitmap(72, quick)
                            tick += 1
                        }
                    }
                    if (!isActive) return@launch
                    val image = withContext(Dispatchers.Default) {
                        runCatching {
                            val rendered = s.renderPage(page, bucket.toFloat())
                            rgbaToImageBitmap(rendered)
                        }.getOrNull()
                    }
                    if (image != null) {
                        val prev = pageBitmaps[page]
                        if (prev == null || prev.dpi <= bucket) {
                            pageBitmaps[page] = PageBitmap(bucket, image)
                        }
                    }
                    tick += 1
                } finally {
                    renderSemaphore.release()
                }
                // Kick the next step (prefetch once the visible pages are
                // ready, or remaining visible pages).
                if (isActive) scheduleRender(s, v)
            }
            renderJobs[page] = job
        }
        refreshStrokes(s, visible + current.toUInt())
        // Drop bitmaps far from the viewport to keep memory bounded.
        val keep = wanted.toSet()
        val stale = pageBitmaps.keys.filter { it !in keep }
        for (page in stale) pageBitmaps.remove(page)
    }

    fun applyPageSizes(s: Session): List<Pair<Float, Float>> {
        val count = s.pageCount().toInt()
        val result = ArrayList<Pair<Float, Float>>(count)
        for (i in 0 until count) {
            val info = runCatching { s.page(i.toUInt()) }.getOrNull()
            result.add((info?.widthPt ?: 595f) to (info?.heightPt ?: 842f))
        }
        return result
    }

    fun open(bytes: ByteArray, uri: Uri?) {
        scope.launch {
            try {
                val s = withContext(Dispatchers.Default) { Session(bytes) }
                val sizes = withContext(Dispatchers.Default) { applyPageSizes(s) }
                val v = withContext(Dispatchers.Default) {
                    Viewer(sizes.flatMap { listOf(it.first, it.second) })
                }
                v.setViewportSize(viewportWidth, viewportHeight)
                s.setInkPage(0u)
                session = s
                viewer = v
                documentUri = uri
                if (uri != null) {
                    prefs.edit().putString("last_uri", uri.toString()).apply()
                }
                pageSizes = sizes
                pageCount = s.pageCount()
                currentPage = 0u
                pageBitmaps.clear()
                thumbnails.clear()
                strokeCache.clear()
                inkRevision = -1L
                touch.reset()
                zoom = v.zoom()
                tool = runCatching { s.tool() }.getOrDefault("pen")
                updateToolState(s)
                status = "Opened ${s.pageCount()} pages"
                tick += 1
                scheduleRender(s, v)
            } catch (e: Exception) {
                status = "Open failed: ${e.message}"
            }
        }
    }

    /** Replaces the viewer after a page operation (the page list changed). */
    /** Creates a fresh single-page notebook (blank or grid A4) in memory. */
    fun newNotebook(template: String) {
        scope.launch {
            try {
                val s = withContext(Dispatchers.Default) { Session.createNotebook(1u, template) }
                val sizes = withContext(Dispatchers.Default) { applyPageSizes(s) }
                val v = Viewer(sizes.flatMap { listOf(it.first, it.second) })
                v.setViewportSize(viewportWidth, viewportHeight)
                s.setInkPage(0u)
                session = s
                viewer = v
                documentUri = null
                pageSizes = sizes
                pageCount = s.pageCount()
                currentPage = 0u
                pageBitmaps.clear()
                thumbnails.clear()
                strokeCache.clear()
                inkRevision = -1L
                touch.reset()
                zoom = v.zoom()
                tool = runCatching { s.tool() }.getOrDefault("pen")
                updateToolState(s)
                status = "New notebook"
                tick += 1
                scheduleRender(s, v)
            } catch (e: Exception) {
                status = "New notebook failed: ${e.message}"
            }
        }
    }

    fun rebuildViewer(s: Session, targetPage: UInt) {
        val sizes = applyPageSizes(s)
        val v = Viewer(sizes.flatMap { listOf(it.first, it.second) })
        v.setViewportSize(viewportWidth, viewportHeight)
        pageSizes = sizes
        pageCount = s.pageCount()
        val page = targetPage.coerceAtMost((pageCount - 1u).coerceAtLeast(0u))
        v.gotoPage(page)
        viewer = v
        currentPage = page
        s.setInkPage(page)
        pageBitmaps.clear()
        thumbnails.clear()
        strokeCache.clear()
        inkRevision = -1L
        touch.reset()
        zoom = v.zoom()
        updateToolState(s)
        tick += 1
        scheduleRender(s, v)
    }

    fun insertPage(template: String) {
        val s = session ?: return
        val after = currentPage
        scope.launch {
            val index = withContext(Dispatchers.Default) {
                runCatching { s.insertPage(after, template) }.getOrNull()
            }
            if (index != null) {
                showAddPage = false
                showOverview = false
                rebuildViewer(s, index)
                status = "Page added"
            } else {
                status = "Add page failed"
            }
        }
    }

    fun deletePage(page: UInt) {
        val s = session ?: return
        if (pageCount <= 1u) {
            status = "The only page cannot be deleted"
            return
        }
        scope.launch {
            val ok = withContext(Dispatchers.Default) {
                runCatching { s.deletePage(page) }.isSuccess
            }
            if (ok) {
                val target = if (page + 1u >= pageCount) page - 1u else page
                rebuildViewer(s, target)
                status = "Page deleted"
            } else {
                status = "Delete failed"
            }
        }
    }

    fun movePage(from: UInt, to: UInt) {
        val s = session ?: return
        if (to >= pageCount) return
        scope.launch {
            val ok = withContext(Dispatchers.Default) {
                runCatching { s.movePage(from, to) }.isSuccess
            }
            if (ok) {
                rebuildViewer(s, to)
                status = "Page moved"
            }
        }
    }

    val saveAsLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.CreateDocument("application/pdf")
    ) { uri: Uri? ->
        val bytes = pendingExport
        if (uri != null && bytes != null) {
            pendingExport = null
            scope.launch {
                val ok = withContext(Dispatchers.IO) { writeToUri(activity, uri, bytes) }
                if (ok) {
                    documentUri = uri
                    prefs.edit().putString("last_uri", uri.toString()).apply()
                    status = "Saved ${bytes.size / 1024} KB"
                } else {
                    status = "Save failed"
                }
            }
        }
    }

    fun saveBytes(s: Session, bytes: ByteArray, uri: Uri) {
        scope.launch {
            val ok = withContext(Dispatchers.IO) { writeToUri(activity, uri, bytes) }
            status = if (ok) "Saved ${bytes.size / 1024} KB" else "Save failed (no write access)"
            if (!ok) {
                pendingExport = bytes
                saveAsLauncher.launch("notes.pdf")
            }
            tick += 1
        }
    }

    fun saveNow() {
        val s = session ?: return
        scope.launch {
            val bytes = withContext(Dispatchers.IO) { runCatching { s.save() }.getOrNull() }
            if (bytes == null) {
                status = "Save failed"
                return@launch
            }
            if (bytes.isEmpty()) {
                status = "Nothing to save"
                return@launch
            }
            val uri = documentUri
            if (uri != null) {
                saveBytes(s, bytes, uri)
            } else {
                pendingExport = bytes
                saveAsLauncher.launch("notes.pdf")
            }
        }
    }

    /** Synchronous best-effort save when the app goes to the background. */
    fun flushSave() {
        val s = session ?: return
        val uri = documentUri ?: return
        if (runCatching { s.isDirty() }.getOrDefault(false)) {
            val bytes = runCatching { s.save() }.getOrNull()
            if (bytes != null && bytes.isNotEmpty()) {
                writeToUri(activity, uri, bytes)
            }
        }
    }

    // Save when the app leaves the foreground (home button / task switch).
    val lifecycleOwner = androidx.compose.ui.platform.LocalLifecycleOwner.current
    androidx.compose.runtime.DisposableEffect(lifecycleOwner) {
        val observer = androidx.lifecycle.LifecycleEventObserver { _, event ->
            if (event == androidx.lifecycle.Lifecycle.Event.ON_STOP) {
                flushSave()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    // SAF picker: reads the PDF on a background thread and opens it.
    val pickPdf = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri: Uri? ->
        if (uri != null) {
            runCatching {
                activity.contentResolver.takePersistableUriPermission(
                    uri,
                    android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION or
                        android.content.Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
                )
            }
            scope.launch {
                val bytes = withContext(Dispatchers.IO) {
                    runCatching {
                        activity.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                    }.getOrNull()
                }
                if (bytes != null) open(bytes, uri) else status = "Could not read the PDF"
            }
        }
    }

    // Opened through a VIEW intent: read the bytes off the UI thread.
    if (session == null && initialUri != null) {
        LaunchedEffect(initialUri) {
            val bytes = withContext(Dispatchers.IO) {
                runCatching {
                    activity.contentResolver.openInputStream(initialUri)?.use { it.readBytes() }
                }.getOrNull()
            }
            if (bytes != null) open(bytes, initialUri) else status = "Could not read the PDF"
        }
    }

    LaunchedEffect(themeMode) {
        prefs.edit().putInt("theme", themeMode.ordinal).apply()
    }
    LaunchedEffect(fingerDraw) {
        prefs.edit().putBoolean("finger_draw", fingerDraw).apply()
    }

    // Reopen the last document on launch (if its URI is still readable).
    if (session == null && initialUri == null) {
        LaunchedEffect(Unit) {
            val saved = prefs.getString("last_uri", null) ?: return@LaunchedEffect
            val uri = runCatching { Uri.parse(saved) }.getOrNull() ?: return@LaunchedEffect
            val bytes = withContext(Dispatchers.IO) {
                runCatching {
                    activity.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                }.getOrNull()
            }
            if (bytes != null) open(bytes, uri)
        }
    }

    // Autosave: syncs the edit clock and saves 15 s after the last edit (to
    // the opened document URI; documents without a writable URI are exported
    // manually with Save).
    LaunchedEffect(session) {
        val s = session ?: return@LaunchedEffect
        while (isActive) {
            kotlinx.coroutines.delay(2000)
            val now = System.currentTimeMillis().toULong()
            runCatching { s.sync(now) }
            if (runCatching { s.autosaveDue(now) }.getOrDefault(false)) {
                val uri = documentUri
                if (uri != null) {
                    val bytes = withContext(Dispatchers.IO) {
                        runCatching { s.save() }.getOrNull()
                    }
                    if (bytes != null && bytes.isNotEmpty()) {
                        val ok = withContext(Dispatchers.IO) { writeToUri(activity, uri, bytes) }
                        status = if (ok) "Autosaved" else "Autosave failed"
                        tick += 1
                    }
                }
            }
        }
    }

    fun selectTool(name: String) {
        val s = session ?: return
        runCatching { s.setTool(name) }
        tool = name
        if (name != "shape") showShapePicker = false
        val colour = runCatching { s.color() }.getOrNull()
        if (colour != null) {
            if (name == "highlighter") highlighterColor = colour else penColor = colour
        }
        tick += 1
    }

    fun selectColor(hex: String) {
        val s = session ?: return
        runCatching { s.setColor(hex) }
        if (tool == "highlighter") highlighterColor = hex else penColor = hex
        tick += 1
    }

    fun selectSize(name: String) {
        val s = session ?: return
        runCatching { s.setSize(name) }
        sizeName = name
        tick += 1
    }

    fun selectShape(kind: String) {
        val s = session ?: return
        runCatching { s.setShapeKind(kind) }
        shapeKind = kind
        showShapePicker = false
        tick += 1
    }

    fun gotoPage(page: UInt) {
        val s = session ?: return
        val v = viewer ?: return
        val target = page.coerceAtMost((pageCount - 1u).coerceAtLeast(0u))
        v.gotoPage(target)
        s.setInkPage(target)
        currentPage = target
        tick += 1
        scheduleRender(s, v)
    }

    // --- touch handling -----------------------------------------------------

    /** Decelerating scroll after a fast pan gesture (fling inertia). */
    fun startFling(initialVy: Float, initialVx: Float) {
        val s = session ?: return
        val v = viewer ?: return
        gesture.flingJob?.cancel()
        gesture.flingJob = scope.launch {
            var vy = initialVy
            var vx = initialVx
            var last = System.nanoTime()
            var lastRender = 0L
            while (isActive && (abs(vy) > 60f || abs(vx) > 60f)) {
                kotlinx.coroutines.delay(16)
                val now = System.nanoTime()
                val dt = ((now - last) / 1_000_000_000f).coerceIn(0f, 0.05f)
                last = now
                if (dt > 0f) {
                    v.scrollByPx(-vy * dt)
                    v.panXBy(vx * dt)
                    val decay = Math.pow(0.90, (dt * 60f).toDouble()).toFloat()
                    vy *= decay
                    vx *= decay
                    val cp = v.currentPage()
                    if (cp != currentPage) {
                        currentPage = cp
                        runCatching { s.setInkPage(cp) }
                    }
                    val nowMs = System.currentTimeMillis()
                    if (nowMs - lastRender > 80) {
                        lastRender = nowMs
                        scheduleRender(s, v)
                    }
                    tick += 1
                }
            }
            gesture.flingJob = null
        }
    }

    fun onTouchEvent(event: MotionEvent): Boolean {
        val s = session ?: return false
        val v = viewer ?: return false
        val touchRadius = 22f * density
        val action = event.actionMasked

        if (action == MotionEvent.ACTION_DOWN) {
            // A touch stops any fling and starts a fresh velocity sample.
            gesture.flingJob?.cancel()
            gesture.flingJob = null
            gesture.velocityTracker?.recycle()
            gesture.velocityTracker = VelocityTracker.obtain()
            touch.ignoreUntilUp = false
        }
        gesture.velocityTracker?.addMovement(event)

        /** Ends a stroke / selection gesture and restores a temporary eraser. */
        fun endPointerGesture(cancelled: Boolean) {
            when (touch.mode) {
                TouchMode.Draw -> {
                    if (cancelled) {
                        runCatching { s.cancel() }
                    } else {
                        runCatching { s.pointerUp() }
                        runCatching { s.sync(System.currentTimeMillis().toULong()) }
                    }
                    refreshInkAfterEdit(s)
                }
                TouchMode.Scale -> {
                    if (cancelled) s.cancelScale() else s.endScale()
                    refreshInkAfterEdit(s)
                }
                TouchMode.Rotate -> {
                    if (cancelled) s.cancelRotate() else s.endRotate()
                    refreshInkAfterEdit(s)
                }
                else -> {}
            }
            val restore = touch.restoreTool
            if (restore != null) {
                touch.restoreTool = null
                selectTool(restore)
            }
            touch.mode = TouchMode.None
            touch.lastDist = 0f
            touch.stylusGesture = false
        }

        /**
         * Starts a stylus (or opt-in finger) gesture at pointer `index`, or a
         * pan when drawing is not allowed for this pointer / Hand is active.
         */
        fun startPointerGesture(event: MotionEvent, index: Int, allowDrawing: Boolean) {
            val x = event.getX(index)
            val y = event.getY(index)
            val type = event.getToolType(index)
            val stylus = isStylusTool(type)
            if (!allowDrawing || hand) {
                touch.mode = TouchMode.Pan
                touch.lastX = x
                touch.lastY = y
                touch.stylusGesture = stylus
                return
            }
            // The eraser end of a pen (or a held stylus side button) erases for
            // this stroke, then the previous tool is restored.
            if (stylus && stylusWantsEraser(event, index)) {
                val current = runCatching { s.tool() }.getOrDefault("pen")
                if (current != "eraser") {
                    touch.restoreTool = current
                    selectTool("eraser")
                }
            }
            var handled = false
            val currentTool = runCatching { s.tool() }.getOrDefault("pen")
            if (currentTool == "lasso") {
                val handles = runCatching { s.selectionHandles() }.getOrNull()
                val inkPage = s.inkPage()
                if (handles != null && handles.size >= 6) {
                    val pageRect = v.pageRect(inkPage)
                    val zoomNow = v.zoom()
                    if (pageRect != null) {
                        fun handleScreen(px: Float, py: Float) =
                            Offset(pageRect.x + px * zoomNow, pageRect.y + py * zoomNow)
                        val scalePos = handleScreen(handles[0], handles[1])
                        val centrePos = handleScreen(handles[2], handles[3])
                        val rotatePos = handleScreen(handles[4], handles[5])
                        val pos = Offset(x, y)
                        val info = runCatching { s.page(inkPage) }.getOrNull()
                        if (info != null && (pos - scalePos).getDistance() <= touchRadius) {
                            s.beginScale()
                            touch.mode = TouchMode.Scale
                            touch.stylusGesture = stylus
                            touch.centreX = centrePos.x
                            touch.centreY = centrePos.y
                            touch.startDist = max(1f, (pos - centrePos).getDistance())
                            touch.activePage = inkPage
                            touch.pageW = info.widthPt
                            touch.pageH = info.heightPt
                            handled = true
                        } else if (info != null && (pos - rotatePos).getDistance() <= touchRadius) {
                            s.beginRotate()
                            touch.mode = TouchMode.Rotate
                            touch.stylusGesture = stylus
                            touch.centreX = centrePos.x
                            touch.centreY = centrePos.y
                            touch.startAngle = atan2(y - centrePos.y, x - centrePos.x)
                            touch.activePage = inkPage
                            touch.pageW = info.widthPt
                            touch.pageH = info.heightPt
                            handled = true
                        }
                    }
                }
            }
            if (!handled) {
                val hit = v.pageAt(x, y)
                if (hit != null) {
                    val info = runCatching { s.page(hit.page) }.getOrNull()
                    if (info != null) {
                        s.setInkPage(hit.page)
                        val pressure = if (stylus) {
                            event.getPressure(index).takeIf { it in 0.01f..1f }
                        } else {
                            null
                        }
                        runCatching {
                            s.pointerDown(
                                PointerEvent(hit.page, hit.x, hit.y, pressure),
                                info.widthPt,
                                info.heightPt,
                            )
                        }
                        touch.mode = TouchMode.Draw
                        touch.stylusGesture = stylus
                        touch.activePage = hit.page
                        touch.pageW = info.widthPt
                        touch.pageH = info.heightPt
                    }
                } else {
                    touch.mode = TouchMode.Pan
                    touch.lastX = x
                    touch.lastY = y
                    touch.stylusGesture = stylus
                }
            }
        }

        when (action) {
            MotionEvent.ACTION_DOWN -> {
                val stylus = isStylusTool(event.getToolType(0))
                // Strokes only with a stylus by default; a finger pans/scrolls.
                val allowDrawing = stylus || (fingerDraw && !stylus)
                startPointerGesture(event, 0, allowDrawing)
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                val stylusIdx = stylusPointerIndex(event)
                val stylusMode = touch.mode == TouchMode.Draw ||
                    touch.mode == TouchMode.Scale ||
                    touch.mode == TouchMode.Rotate
                if (stylusMode && touch.stylusGesture) {
                    // Palm/finger touched while the stylus is drawing: ignore.
                } else if (stylusIdx != null) {
                    // Stylus touched while fingers were panning/pinching: stop
                    // the finger gesture and start the stylus gesture.
                    if (touch.mode == TouchMode.Draw) runCatching { s.cancel() }
                    if (touch.mode == TouchMode.Scale) s.cancelScale()
                    if (touch.mode == TouchMode.Rotate) s.cancelRotate()
                    touch.mode = TouchMode.None
                    startPointerGesture(event, stylusIdx, allowDrawing = true)
                } else {
                    // Second finger: pinch zoom / pan.
                    if (touch.mode == TouchMode.Draw && !touch.stylusGesture) {
                        runCatching { s.cancel() }
                    }
                    if (touch.mode == TouchMode.Scale && !touch.stylusGesture) s.cancelScale()
                    if (touch.mode == TouchMode.Rotate && !touch.stylusGesture) s.cancelRotate()
                    touch.mode = TouchMode.Pinch
                    touch.stylusGesture = false
                    touch.lastDist = 0f
                    touch.lastMidX = event.x
                    touch.lastMidY = event.y
                }
            }
            MotionEvent.ACTION_MOVE -> {
                if (touch.ignoreUntilUp) {
                    // Resting palm after a stylus stroke: wait for all pointers up.
                } else if (touch.mode == TouchMode.Draw ||
                    touch.mode == TouchMode.Scale ||
                    touch.mode == TouchMode.Rotate
                ) {
                    val index = if (touch.stylusGesture) {
                        stylusPointerIndex(event) ?: 0
                    } else {
                        0
                    }
                    val x = event.getX(index)
                    val y = event.getY(index)
                    when (touch.mode) {
                        TouchMode.Draw -> {
                            val mapped = v.screenToPage(touch.activePage, x, y)
                            if (mapped != null) {
                                val pressure = if (touch.stylusGesture) {
                                    event.getPressure(index).takeIf { it in 0.01f..1f }
                                } else {
                                    null
                                }
                                runCatching {
                                    s.pointerMove(
                                        PointerEvent(touch.activePage, mapped.x, mapped.y, pressure),
                                        touch.pageW,
                                        touch.pageH,
                                    )
                                }
                            }
                            // The eraser removes strokes during the drag: refresh
                            // the vector cache (throttled) so erasing is visible live.
                            if (tool == "eraser") {
                                val now = System.currentTimeMillis()
                                if (now - touch.lastInkRefreshAt > 60) {
                                    touch.lastInkRefreshAt = now
                                    refreshInkAfterEdit(s)
                                }
                            }
                        }
                        TouchMode.Scale -> {
                            val dist = hypot(x - touch.centreX, y - touch.centreY)
                            runCatching {
                                s.scaleGesture(max(0.01f, dist / touch.startDist), touch.pageW, touch.pageH)
                            }
                        }
                        TouchMode.Rotate -> {
                            val angle = atan2(y - touch.centreY, x - touch.centreX) - touch.startAngle
                            runCatching { s.rotateGesture(angle, touch.pageW, touch.pageH) }
                        }
                        else -> {}
                    }
                } else if (touch.mode == TouchMode.Pinch) {
                    // Pick two finger pointers (skip any stylus pointer).
                    val indices = (0 until event.pointerCount)
                        .filter { !isStylusTool(event.getToolType(it)) }
                    if (indices.size >= 2) {
                        val i0 = indices[0]
                        val i1 = indices[1]
                        val x0 = event.getX(i0)
                        val y0 = event.getY(i0)
                        val x1 = event.getX(i1)
                        val y1 = event.getY(i1)
                        val dist = hypot(x1 - x0, y1 - y0)
                        val midX = (x0 + x1) / 2f
                        val midY = (y0 + y1) / 2f
                        if (touch.lastDist > 0f) {
                            // Pan first (content follows the fingers), then zoom
                            // anchored at the new midpoint. Zooming before the
                            // pan double-moves the content and makes the page
                            // wobble/jitter during a pinch.
                            v.panXBy(midX - touch.lastMidX)
                            v.scrollByPx(-(midY - touch.lastMidY))
                            val factor = (dist / touch.lastDist).coerceIn(0.5f, 2f)
                            v.zoomByAt(factor, midX, midY)
                        }
                        touch.lastDist = dist
                        touch.lastMidX = midX
                        touch.lastMidY = midY
                    }
                } else if (touch.mode == TouchMode.Pan) {
                    val x = if (touch.stylusGesture) {
                        val index = stylusPointerIndex(event) ?: 0
                        event.getX(index)
                    } else {
                        event.getX(0)
                    }
                    val y = if (touch.stylusGesture) {
                        val index = stylusPointerIndex(event) ?: 0
                        event.getY(index)
                    } else {
                        event.getY(0)
                    }
                    v.scrollByPx(-(y - touch.lastY))
                    v.panXBy(x - touch.lastX)
                    touch.lastX = x
                    touch.lastY = y
                    val now = System.currentTimeMillis()
                    if (now - touch.lastRenderAt > 100) {
                        touch.lastRenderAt = now
                        scheduleRender(s, v)
                    }
                }
            }
            MotionEvent.ACTION_POINTER_UP -> {
                val liftedIsStylus = isStylusTool(event.getToolType(event.actionIndex))
                val stylusMode = touch.mode == TouchMode.Draw ||
                    touch.mode == TouchMode.Scale ||
                    touch.mode == TouchMode.Rotate
                if (stylusMode && touch.stylusGesture && liftedIsStylus) {
                    // Pen lifted while the palm/fingers are still on the glass:
                    // finish the stroke and wait until every pointer is up.
                    endPointerGesture(cancelled = false)
                    touch.ignoreUntilUp = event.pointerCount > 1
                } else if (touch.mode == TouchMode.Pinch) {
                    val remaining = event.pointerCount - 1
                    if (remaining >= 2) {
                        touch.lastDist = 0f
                    } else {
                        val index = if (event.actionIndex == 0) 1 else 0
                        touch.mode = TouchMode.Pan
                        touch.stylusGesture = false
                        touch.lastX = event.getX(index)
                        touch.lastY = event.getY(index)
                        touch.lastDist = 0f
                    }
                }
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                val cancelled = action == MotionEvent.ACTION_CANCEL
                val endingMode = touch.mode
                if (touch.ignoreUntilUp) {
                    touch.ignoreUntilUp = false
                    touch.mode = TouchMode.None
                } else if (endingMode == TouchMode.Draw ||
                    endingMode == TouchMode.Scale ||
                    endingMode == TouchMode.Rotate
                ) {
                    endPointerGesture(cancelled)
                } else {
                    touch.mode = TouchMode.None
                    touch.lastDist = 0f
                    if (endingMode == TouchMode.Pan && !cancelled) {
                        val tracker = gesture.velocityTracker
                        if (tracker != null) {
                            tracker.computeCurrentVelocity(1000)
                            val vy = tracker.yVelocity
                            val vx = tracker.xVelocity
                            if (abs(vy) > 150f || abs(vx) > 150f) {
                                startFling(vy, vx)
                            }
                        }
                    }
                }
                gesture.velocityTracker?.recycle()
                gesture.velocityTracker = null
                val z = v.zoom()
                if (z != zoom) zoom = z
                scheduleRender(s, v)
            }
        }
        // Keep the ink page / page indicator in sync with the viewer.
        val cp = v.currentPage()
        if (cp != currentPage) {
            currentPage = cp
            runCatching { s.setInkPage(cp) }
            scheduleRender(s, v)
        }
        tick += 1
        return true
    }

    // --- UI ------------------------------------------------------------------

    Box(modifier = Modifier.fillMaxSize().background(palette.canvas).systemBarsPadding()) {
        val s = session
        val v = viewer
        if (s == null || v == null) {
            EmptyState(
                palette = palette,
                status = status,
                onOpen = { pickPdf.launch(arrayOf("application/pdf")) },
                onNewNotebook = { newNotebook("blank") },
            )
        } else {
            Canvas(
                modifier = Modifier
                    .fillMaxSize()
                    .onSizeChanged { size ->
                        viewportWidth = size.width.toFloat().coerceAtLeast(1f)
                        viewportHeight = size.height.toFloat().coerceAtLeast(1f)
                        v.setViewportSize(viewportWidth, viewportHeight)
                        zoom = v.zoom()
                        scheduleRender(s, v)
                        tick += 1
                    }
                    .pointerInteropFilter { event -> onTouchEvent(event) }
            ) {
                // Reading `tick` makes every interaction invalidate this draw.
                val frameTick = tick
                val mode = themeMode
                val pal = palette
                val filter = pageColorFilter(pal)
                val zoomNow = v.zoom()
                val visible = v.visiblePages()
                val inkP = s.inkPage()
                val penWidth = penWidthPt(sizeName)
                val penColorValue = parseHexColor(penColor)
                for (page in visible) {
                    val rect = v.pageRect(page) ?: continue
                    val left = rect.x
                    val top = rect.y
                    val pw = rect.width
                    val ph = rect.height
                    drawRect(pal.pageBackground, topLeft = Offset(left, top), size = Size(pw, ph))
                    val bmp = pageBitmaps[page]
                    if (bmp != null) {
                        drawImage(
                            image = bmp.image,
                            dstOffset = IntOffset(left.roundToInt(), top.roundToInt()),
                            dstSize = IntSize(
                                pw.roundToInt().coerceAtLeast(1),
                                ph.roundToInt().coerceAtLeast(1),
                            ),
                            colorFilter = filter,
                            filterQuality = FilterQuality.Low,
                        )
                    }
                    withTransform({
                        translate(left, top)
                        scale(zoomNow, zoomNow, pivot = Offset.Zero)
                    }) {
                        val strokes = strokeCache[page]
                        if (strokes != null) {
                            for (stroke in strokes) drawInkStroke(stroke, mode)
                        }
                        if (page == inkP) {
                            for (preview in runCatching { s.activePreview() }.getOrDefault(emptyList())) {
                                drawPreviewStroke(preview, mode)
                            }
                            val shape = runCatching { s.activeShape() }.getOrNull()
                            if (shape != null && shape.points.size >= 4) {
                                drawPolyline(
                                    shape.points,
                                    darkInkColor(penColorValue, mode),
                                    penWidth,
                                )
                            }
                            val lasso = runCatching { s.lassoPath() }.getOrNull()
                            if (lasso != null && lasso.size >= 4) {
                                drawPolyline(lasso, pal.accent, 1.5f / zoomNow, close = true)
                            }
                            val bounds = runCatching { s.selectionBounds() }.getOrNull()
                            if (bounds != null) {
                                drawRect(
                                    color = pal.selection,
                                    topLeft = Offset(bounds.x, bounds.y),
                                    size = Size(bounds.width, bounds.height),
                                    style = Stroke(width = 1.5f / zoomNow),
                                )
                                val handles = runCatching { s.selectionHandles() }.getOrNull()
                                if (handles != null && handles.size >= 6) {
                                    val hs = 5f / zoomNow
                                    drawRect(
                                        pal.accent,
                                        topLeft = Offset(handles[0] - hs, handles[1] - hs),
                                        size = Size(hs * 2f, hs * 2f),
                                    )
                                    drawLine(
                                        pal.selection,
                                        Offset(handles[2], handles[3]),
                                        Offset(handles[4], handles[5]),
                                        strokeWidth = 1f / zoomNow,
                                    )
                                    drawCircle(
                                        pal.accent,
                                        radius = hs,
                                        center = Offset(handles[4], handles[5]),
                                    )
                                }
                            }
                        }
                    }
                }
                if (frameTick == Int.MIN_VALUE) return@Canvas
            }

            // --- floating toolbar (single pill, desktop order) --------------
            Column(
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .fillMaxWidth()
                    .padding(horizontal = 8.dp, vertical = 8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Row(
                    modifier = Modifier
                        .clip(RoundedCornerShape(16.dp))
                        .background(palette.toolbar)
                        .border(1.dp, palette.border, RoundedCornerShape(16.dp))
                        .horizontalScroll(rememberScrollState())
                        .padding(horizontal = 5.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    ToolIcon(AppIcon.Open, false, true, palette) {
                        pickPdf.launch(arrayOf("application/pdf"))
                    }
                    ToolIcon(AppIcon.Save, false, true, palette) { saveNow() }
                    ToolIcon(AppIcon.Hand, hand, true, palette) { hand = !hand }
                    ToolbarSeparator(palette)
                    for ((name, icon) in TOOL_BUTTONS) {
                        ToolIcon(icon, tool == name, true, palette) { selectTool(name) }
                    }
                    ToolIcon(shapeIcon(shapeKind), tool == "shape", true, palette) {
                        if (tool == "shape") {
                            showShapePicker = !showShapePicker
                        } else {
                            selectTool("shape")
                            showShapePicker = true
                        }
                    }
                    ToolbarSeparator(palette)
                    val sizeEnabled = tool == "pen" || tool == "fineliner" || tool == "highlighter"
                    for (name in listOf("small", "medium", "large")) {
                        SizeDotButton(name, sizeName == name, sizeEnabled, palette) { selectSize(name) }
                    }
                    ToolbarSeparator(palette)
                    val paletteColors = if (tool == "highlighter") HIGHLIGHTER_PALETTE else PEN_PALETTE
                    val activeColor = if (tool == "highlighter") highlighterColor else penColor
                    val swatchEnabled = tool == "pen" || tool == "fineliner" ||
                        tool == "highlighter" || tool == "shape"
                    for (hex in paletteColors) {
                        ColorSwatchButton(
                            hex = hex,
                            selected = activeColor == hex,
                            enabled = swatchEnabled,
                            highlighter = tool == "highlighter",
                            palette = palette,
                        ) { selectColor(hex) }
                    }
                    ToolbarSeparator(palette)
                    ToolIcon(AppIcon.Undo, false, canUndo, palette) {
                        runCatching { s.undo() }
                        refreshInkAfterEdit(s)
                    }
                    ToolIcon(AppIcon.Redo, false, canRedo, palette) {
                        runCatching { s.redo() }
                        refreshInkAfterEdit(s)
                    }
                    ToolIcon(AppIcon.Trash, false, hasSelection, palette) {
                        runCatching { s.deleteSelection() }
                        refreshInkAfterEdit(s)
                    }
                    ToolbarSeparator(palette)
                    ToolIcon(AppIcon.AddPage, showAddPage, true, palette) {
                        showAddPage = !showAddPage
                        showShapePicker = false
                    }
                    PageIndicator(currentPage, pageCount, palette) { showOverview = true }
                    Spacer(Modifier.width(2.dp))
                    ToolIcon(AppIcon.Settings, showSettings, true, palette) {
                        showSettings = !showSettings
                    }
                }
                if (showShapePicker && tool == "shape") {
                    Spacer(Modifier.height(6.dp))
                    PopupRow(palette) {
                        for (kind in SHAPE_KINDS) {
                            ToolIcon(shapeIcon(kind), shapeKind == kind, true, palette) {
                                selectShape(kind)
                            }
                        }
                    }
                }
                if (showAddPage) {
                    Spacer(Modifier.height(6.dp))
                    Row(
                        modifier = Modifier.horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        for ((template, label) in TEMPLATES) {
                            TextButtonPill(label, false, palette) { insertPage(template) }
                        }
                    }
                }
            }

            // --- zoom controls (bottom left) --------------------------------
            Row(
                modifier = Modifier
                    .align(Alignment.BottomStart)
                    .padding(10.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(palette.toolbar)
                    .border(1.dp, palette.border, RoundedCornerShape(12.dp))
                    .padding(horizontal = 2.dp, vertical = 2.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                PageIndicator(currentPage, pageCount, palette) { showOverview = true }
                ToolbarSeparator(palette)
                ToolIcon(AppIcon.FitWidth, false, true, palette, buttonSize = 34, iconSize = 20) {
                    v.fitWidth()
                    zoom = v.zoom()
                    scheduleRender(s, v)
                    tick += 1
                }
                ToolIcon(AppIcon.ZoomOut, false, true, palette, buttonSize = 34, iconSize = 20) {
                    v.zoomOut()
                    zoom = v.zoom()
                    scheduleRender(s, v)
                    tick += 1
                }
                Text(
                    "${(zoom * 100).roundToInt()}%",
                    color = palette.textWeak,
                    fontSize = 11.sp,
                    modifier = Modifier.padding(horizontal = 2.dp),
                )
                ToolIcon(AppIcon.ZoomIn, false, true, palette, buttonSize = 34, iconSize = 20) {
                    v.zoomIn()
                    zoom = v.zoom()
                    scheduleRender(s, v)
                    tick += 1
                }
            }

            // --- status message (bottom right) ------------------------------
            if (status.isNotEmpty()) {
                Text(
                    status,
                    color = palette.textWeak,
                    fontSize = 11.sp,
                    modifier = Modifier
                        .align(Alignment.BottomEnd)
                        .padding(12.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .background(palette.toolbar)
                        .padding(horizontal = 8.dp, vertical = 4.dp),
                )
            }

            if (showOverview) {
                PageOverview(
                    session = s,
                    pageCount = pageCount,
                    currentPage = currentPage,
                    pageSizes = pageSizes,
                    inkRevision = inkRevision,
                    themeMode = themeMode,
                    palette = palette,
                    thumbs = thumbnails,
                    renderSemaphore = renderSemaphore,
                    onClose = { showOverview = false },
                    onSelect = { page ->
                        showOverview = false
                        gotoPage(page)
                    },
                    onInsert = { template -> insertPage(template) },
                    onDelete = { page -> deletePage(page) },
                    onMove = { from, to -> movePage(from, to) },
                )
            }

            if (showSettings) {
                SettingsOverlay(
                    mode = themeMode,
                    onMode = { themeMode = it },
                    eraserMode = eraserMode,
                    onEraserMode = {
                        eraserMode = it
                        runCatching { s.setEraserMode(it) }
                    },
                    fingerDraw = fingerDraw,
                    onFingerDraw = { fingerDraw = it },
                    palette = palette,
                    onNewNotebook = { template ->
                        showSettings = false
                        newNotebook(template)
                    },
                    onClose = { showSettings = false },
                )
            }
        }
    }
}

/** A toolbar icon button (accent-filled while active, faded while disabled). */
@Composable
private fun ToolIcon(
    icon: AppIcon,
    active: Boolean,
    enabled: Boolean,
    palette: Palette,
    buttonSize: Int = 40,
    iconSize: Int = 24,
    onClick: () -> Unit,
) {
    val background = if (active && enabled) palette.accent else Color.Transparent
    val tint = when {
        !enabled -> palette.iconDisabled
        active -> palette.iconActive
        else -> palette.text
    }
    Box(
        modifier = Modifier
            .size(buttonSize.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(background)
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        AppIconView(icon, tint, size = iconSize)
    }
}

@Composable
private fun ToolbarSeparator(palette: Palette) {
    Box(
        modifier = Modifier
            .padding(horizontal = 4.dp)
            .width(1.dp)
            .height(26.dp)
            .background(palette.border)
    )
}

@Composable
private fun SizeDotButton(
    sizeName: String,
    selected: Boolean,
    enabled: Boolean,
    palette: Palette,
    onClick: () -> Unit,
) {
    val radius = when (sizeName) {
        "small" -> 3f
        "large" -> 8f
        else -> 5.5f
    }
    val color = when {
        !enabled -> palette.iconDisabled
        selected -> palette.accent
        else -> palette.text
    }
    Box(
        modifier = Modifier
            .size(30.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(if (selected && enabled) palette.accentSoft else Color.Transparent)
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Canvas(Modifier.size(20.dp)) {
            drawCircle(color = color, radius = radius.dp.toPx())
        }
    }
}

@Composable
private fun ColorSwatchButton(
    hex: String,
    selected: Boolean,
    enabled: Boolean,
    highlighter: Boolean,
    palette: Palette,
    onClick: () -> Unit,
) {
    val base = parseHexColor(hex)
    val fill = if (highlighter) base.copy(alpha = 0.7f) else base
    val alpha = if (enabled) 1f else 0.35f
    Box(
        modifier = Modifier
            .size(32.dp)
            .clip(RoundedCornerShape(16.dp))
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Canvas(Modifier.size(24.dp)) {
            drawCircle(color = fill.copy(alpha = fill.alpha * alpha))
            drawCircle(
                color = palette.textWeak.copy(alpha = 0.6f * alpha),
                radius = 11.5.dp.toPx(),
                style = Stroke(width = 1.dp.toPx()),
            )
            if (selected) {
                drawCircle(
                    color = palette.accent.copy(alpha = alpha),
                    radius = 11.5.dp.toPx(),
                    style = Stroke(width = 2.dp.toPx()),
                )
            }
        }
    }
}

@Composable
private fun PageIndicator(current: UInt, count: UInt, palette: Palette, onClick: () -> Unit) {
    Text(
        "${current + 1u} / $count",
        color = palette.text,
        fontSize = 14.sp,
        modifier = Modifier
            .clip(RoundedCornerShape(10.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 10.dp),
    )
}

@Composable
private fun PopupRow(palette: Palette, content: @Composable () -> Unit) {
    Row(
        modifier = Modifier
            .clip(RoundedCornerShape(12.dp))
            .background(palette.toolbar)
            .border(1.dp, palette.border, RoundedCornerShape(12.dp))
            .padding(horizontal = 4.dp, vertical = 3.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        content()
    }
}

@Composable
private fun TextButtonPill(label: String, active: Boolean, palette: Palette, onClick: () -> Unit) {
    val shape = RoundedCornerShape(8.dp)
    Box(
        modifier = Modifier
            .clip(shape)
            .background(if (active) palette.accent else palette.toolbar)
            .border(1.dp, if (active) palette.accent else palette.border, shape)
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 6.dp),
    ) {
        BasicText(
            text = label,
            style = androidx.compose.ui.text.TextStyle(
                color = palette.text,
                fontSize = 12.sp,
                fontWeight = FontWeight.Medium,
            ),
        )
    }
}

@Composable
private fun EmptyState(
    palette: Palette,
    status: String,
    onOpen: () -> Unit,
    onNewNotebook: () -> Unit,
) {
    Column(
        modifier = Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text("pdfnotes", color = palette.text, fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
        Spacer(Modifier.height(8.dp))
        Text("Open a PDF or create a notebook.", color = palette.textWeak, fontSize = 13.sp)
        Spacer(Modifier.height(16.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TextButtonPill("Open PDF…", true, palette) { onOpen() }
            TextButtonPill("New notebook", false, palette) { onNewNotebook() }
        }
        Spacer(Modifier.height(12.dp))
        Text(status, color = palette.textWeak, fontSize = 11.sp)
    }
}

/** Full-screen page overview: thumbnails grid with row actions + add page. */
@Composable
private fun PageOverview(
    session: Session,
    pageCount: UInt,
    currentPage: UInt,
    pageSizes: List<Pair<Float, Float>>,
    inkRevision: Long,
    themeMode: ThemeMode,
    palette: Palette,
    thumbs: MutableMap<UInt, ImageBitmap>,
    renderSemaphore: Semaphore,
    onClose: () -> Unit,
    onSelect: (UInt) -> Unit,
    onInsert: (String) -> Unit,
    onDelete: (UInt) -> Unit,
    onMove: (UInt, UInt) -> Unit,
) {
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black.copy(alpha = 0.82f))
            .clickable(onClick = onClose),
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(12.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    "Pages  ${currentPage + 1u} / $pageCount",
                    color = Color.White,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Spacer(Modifier.weight(1f))
                TextButtonPill("+ Blank", false, palette) { onInsert("blank") }
                Spacer(Modifier.width(4.dp))
                TextButtonPill("+ Grid", false, palette) { onInsert("grid") }
                Spacer(Modifier.width(4.dp))
                ToolIcon(AppIcon.Close, false, true, palette) { onClose() }
            }
            Spacer(Modifier.height(8.dp))
            LazyVerticalGrid(
                columns = GridCells.Fixed(3),
                modifier = Modifier.fillMaxSize(),
                verticalArrangement = Arrangement.spacedBy(10.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                items(pageCount.toInt()) { index ->
                    val page = index.toUInt()
                    val pageSize = pageSizes.getOrNull(index) ?: (595f to 842f)
                    val aspect = (pageSize.second / pageSize.first).coerceIn(0.4f, 2.5f)
                    val selected = page == currentPage
                    Column(
                        modifier = Modifier
                            .clip(RoundedCornerShape(6.dp))
                            .background(palette.toolbar)
                            .padding(4.dp),
                    ) {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .aspectRatio(1f / aspect)
                                .clip(RoundedCornerShape(4.dp))
                                .background(palette.pageBackground)
                                .clickable { onSelect(page) },
                        ) {
                            val thumb = thumbs[page]
                            if (thumb != null) {
                                Image(
                                    bitmap = thumb,
                                    contentDescription = "Page ${index + 1}",
                                    modifier = Modifier.fillMaxSize(),
                                    contentScale = ContentScale.Fit,
                                    colorFilter = pageColorFilter(palette),
                                )
                            }
                            // Committed ink strokes drawn over the content raster.
                            val strokes = remember(page, inkRevision, pageSizes) {
                                buildStrokes(
                                    runCatching { session.strokesOnPage(page) }
                                        .getOrDefault(emptyList())
                                )
                            }
                            Canvas(modifier = Modifier.fillMaxSize()) {
                                val scaleX = this.size.width / pageSize.first
                                val scaleY = this.size.height / pageSize.second
                                withTransform({ scale(scaleX, scaleY, pivot = Offset.Zero) }) {
                                    for (stroke in strokes) drawInkStroke(stroke, themeMode)
                                }
                            }
                            if (selected) {
                                Box(
                                    modifier = Modifier
                                        .fillMaxSize()
                                        .border(2.dp, palette.accent, RoundedCornerShape(4.dp)),
                                )
                            }
                            LaunchedEffect(page, pageSizes, pageCount) {
                                if (!thumbs.containsKey(page)) {
                                    val bmp = withContext(Dispatchers.Default) {
                                        renderSemaphore.acquire()
                                        try {
                                            runCatching {
                                                rgbaToImageBitmap(session.renderPage(page, THUMB_DPI))
                                            }.getOrNull()
                                        } finally {
                                            renderSemaphore.release()
                                        }
                                    }
                                    if (bmp != null) thumbs[page] = bmp
                                }
                            }
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                "${index + 1}",
                                color = if (selected) palette.accent else palette.textWeak,
                                fontSize = 10.sp,
                                modifier = Modifier.padding(start = 2.dp),
                            )
                            Spacer(Modifier.weight(1f))
                            SmallIconButton(AppIcon.MoveUp, page > 0u, palette) {
                                onMove(page, page - 1u)
                            }
                            SmallIconButton(AppIcon.MoveDown, page + 1u < pageCount, palette) {
                                onMove(page, page + 1u)
                            }
                            SmallIconButton(AppIcon.DeletePage, pageCount > 1u, palette) {
                                onDelete(page)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SmallIconButton(
    icon: AppIcon,
    enabled: Boolean,
    palette: Palette,
    onClick: () -> Unit,
) {
    Box(
        modifier = Modifier
            .size(26.dp)
            .clip(RoundedCornerShape(6.dp))
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        AppIconView(icon, if (enabled) palette.text else palette.iconDisabled, size = 16)
    }
}

/** Theme + eraser mode settings dialog. */
@Composable
private fun SettingsOverlay(
    mode: ThemeMode,
    onMode: (ThemeMode) -> Unit,
    eraserMode: String,
    onEraserMode: (String) -> Unit,
    fingerDraw: Boolean,
    onFingerDraw: (Boolean) -> Unit,
    palette: Palette,
    onNewNotebook: (String) -> Unit,
    onClose: () -> Unit,
) {
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black.copy(alpha = 0.55f))
            .clickable(onClick = onClose),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier
                .padding(24.dp)
                .clip(RoundedCornerShape(14.dp))
                .background(palette.toolbar)
                .border(1.dp, palette.border, RoundedCornerShape(14.dp))
                .padding(16.dp),
        ) {
            Text("Settings", color = palette.text, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
            Spacer(Modifier.height(12.dp))
            Text("Theme", color = palette.textWeak, fontSize = 12.sp)
            Spacer(Modifier.height(4.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                for (candidate in listOf(ThemeMode.Dark, ThemeMode.Light, ThemeMode.Offwhite)) {
                    val label = when (candidate) {
                        ThemeMode.Dark -> "Dark"
                        ThemeMode.Light -> "Light"
                        ThemeMode.Offwhite -> "Offwhite"
                    }
                    TextButtonPill(label, mode == candidate, palette) { onMode(candidate) }
                }
            }
            Spacer(Modifier.height(12.dp))
            Text("Eraser mode", color = palette.textWeak, fontSize = 12.sp)
            Spacer(Modifier.height(4.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                TextButtonPill("Whole stroke", eraserMode == "whole", palette) {
                    onEraserMode("whole")
                }
                TextButtonPill("Split", eraserMode == "split", palette) {
                    onEraserMode("split")
                }
            }
            Spacer(Modifier.height(12.dp))
            Text("Input", color = palette.textWeak, fontSize = 12.sp)
            Spacer(Modifier.height(4.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                TextButtonPill("Stylus only", !fingerDraw, palette) { onFingerDraw(false) }
                TextButtonPill("Finger drawing", fingerDraw, palette) { onFingerDraw(true) }
            }
            Spacer(Modifier.height(12.dp))
            Text("New notebook", color = palette.textWeak, fontSize = 12.sp)
            Spacer(Modifier.height(4.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                TextButtonPill("Blank", false, palette) { onNewNotebook("blank") }
                TextButtonPill("Grid", false, palette) { onNewNotebook("grid") }
            }
            Spacer(Modifier.height(16.dp))
            TextButtonPill("Close", true, palette) { onClose() }
        }
    }
}
