package com.pdfnotes.app

import android.graphics.Bitmap
import android.net.Uri
import android.view.MotionEvent
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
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
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.pointerInteropFilter
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.notes_ffi.PointerEvent
import uniffi.notes_ffi.Session
import uniffi.notes_ffi.Viewer
import kotlin.math.hypot
import kotlin.math.roundToInt

/** Drawing tools, in toolbar order (the string names match the FFI `set_tool`). */
private val TOOLS = listOf(
    "pen" to "Pen",
    "highlighter" to "Marker",
    "eraser" to "Eraser",
    "lasso" to "Lasso",
)

/**
 * The note-taking screen: a dark chrome toolbar above a continuously scrolling
 * page canvas (the same look as the desktop app).
 *
 * The Rust core (`Session`) owns the PDF and the ink; the `Viewer` (also Rust)
 * owns scroll position, zoom and page projection. This composable only
 * translates touch input into pointer events (drawing tools) or scroll deltas
 * (hand), and paints the page rasters (`renderPageWithAnnotations`, RGBA
 * bytes) as Android `Bitmap`s.
 *
 * Touch: with a drawing tool active, touching a page draws / erases / selects
 * there (stylus pressure is forwarded to the core); dragging outside a page or
 * with **Hand** active scrolls. Two fingers pinch-zoom (anchored at the
 * midpoint); a double tap jumps to the next page.
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun NotesScreen(activity: ComponentActivity, initialUri: Uri?) {
    val scope = rememberCoroutineScope()
    var session by remember { mutableStateOf<Session?>(null) }
    var viewer by remember { mutableStateOf<Viewer?>(null) }
    val pageBitmaps = remember { mutableStateMapOf<UInt, ImageBitmap>() }
    var status by remember { mutableStateOf("Open a PDF to start") }
    var tool by remember { mutableStateOf("pen") }
    var hand by remember { mutableStateOf(false) }
    var currentPage by remember { mutableStateOf(0u) }
    var pageCount by remember { mutableStateOf(0u) }
    var documentUri by remember { mutableStateOf<Uri?>(null) }
    var viewportWidth by remember { mutableStateOf(1f) }
    var viewportHeight by remember { mutableStateOf(1f) }
    var zoom by remember { mutableStateOf(1f) }
    val touch = remember { TouchState() }

    /** Renders one page (with the ink annotations) into the bitmap cache. */
    fun renderPage(s: Session, page: UInt) {
        scope.launch {
            val image = withContext(Dispatchers.Default) {
                try {
                    val rendered = s.renderPageWithAnnotations(page, 144f)
                    val width = rendered.width.toInt()
                    val height = rendered.height.toInt()
                    if (width <= 0 || height <= 0) return@withContext null
                    val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
                    val pixels = IntArray(rendered.rgba.size / 4)
                    var i = 0
                    for (p in pixels.indices) {
                        val r = rendered.rgba[i].toInt() and 0xFF
                        val g = rendered.rgba[i + 1].toInt() and 0xFF
                        val b = rendered.rgba[i + 2].toInt() and 0xFF
                        val a = rendered.rgba[i + 3].toInt() and 0xFF
                        pixels[p] = (a shl 24) or (r shl 16) or (g shl 8) or b
                        i += 4
                    }
                    bitmap.setPixels(pixels, 0, width, 0, 0, width, height)
                    bitmap.asImageBitmap()
                } catch (e: Exception) {
                    status = "Render failed: ${e.message}"
                    null
                }
            }
            if (image != null) {
                pageBitmaps[page] = image
                // Keep the bitmaps of the visible pages and the neighbours
                // (scroll back and forth stays instant without re-rendering).
                val keep = (viewer?.visiblePages()?.toSet() ?: emptySet()) + page
                val window = (page.toInt() - 1..page.toInt() + 2).map { it.toUInt() }.toSet()
                pageBitmaps.keys.retainAll { it in keep || it in window }
            }
        }
    }

    fun renderVisible(s: Session, v: Viewer) {
        val visible = v.visiblePages() + v.currentPage()
        for (page in visible) {
            if (page !in pageBitmaps) renderPage(s, page)
        }
        // Prefetch the neighbours so scrolling reveals a ready raster.
        val current = v.currentPage().toInt()
        for (delta in listOf(1, 2)) {
            for (page in listOf(current + delta, current - delta)) {
                if (page >= 0 && page < pageCount.toInt() && page.toUInt() !in pageBitmaps) {
                    renderPage(s, page.toUInt())
                }
            }
        }
    }

    fun open(bytes: ByteArray, uri: Uri?) {
        scope.launch {
            try {
                val s = withContext(Dispatchers.Default) { Session(bytes) }
                session = s
                documentUri = uri
                val sizes = mutableListOf<Float>()
                for (i in 0 until s.pageCount().toInt()) {
                    val info = runCatching { s.page(i.toUInt()) }.getOrNull() ?: break
                    sizes.add(info.widthPt)
                    sizes.add(info.heightPt)
                }
                val v = withContext(Dispatchers.Default) { Viewer(sizes) }
                v.setViewportSize(viewportWidth, viewportHeight)
                viewer = v
                s.setInkPage(0u)
                pageCount = s.pageCount()
                currentPage = 0u
                pageBitmaps.clear()
                zoom = v.zoom()
                status = "Opened ${s.pageCount()} pages"
                renderVisible(s, v)
            } catch (e: Exception) {
                status = "Open failed: ${e.message}"
            }
        }
    }

    // SAF picker: the user picks a PDF; we read its bytes and hand them to the
    // Rust core (the PDF is the only file format — no sidecars). The URI is
    // kept (with a persistable permission) so Save can write back into it.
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
                if (bytes != null) open(bytes, uri)
                else status = "Could not read the PDF"
            }
        }
    }

    // Opened through a VIEW intent (e.g. from a file manager): read the bytes
    // on a background thread and show the document.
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

    fun save(s: Session) {
        scope.launch {
            val bytes = withContext(Dispatchers.IO) {
                runCatching { s.save() }.getOrNull()
            }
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
                val ok = withContext(Dispatchers.IO) {
                    runCatching {
                        activity.contentResolver.openOutputStream(uri, "wt")?.use { it.write(bytes) }
                            ?: return@runCatching false
                        true
                    }.getOrDefault(false)
                }
                status = if (ok) "Saved ${bytes.size / 1024} KB" else "Save failed (no write access)"
            } else {
                // No document URI (opened from a VIEW intent): export into the
                // app's own files directory instead.
                val dir = activity.getExternalFilesDir(null)
                val target = java.io.File(dir, "notes-${System.currentTimeMillis()}.pdf")
                val ok = withContext(Dispatchers.IO) {
                    runCatching { target.writeBytes(bytes) }.isSuccess
                }
                status = if (ok) "Exported to ${target.name}" else "Save failed"
            }
        }
    }

    /** Re-renders the page the current stroke touched. */
    fun refreshPage(page: UInt) {
        val s = session ?: return
        pageBitmaps.remove(page)
        renderPage(s, page)
    }

    Column(modifier = Modifier.fillMaxSize().background(PdfTheme.canvas)) {
        // --- toolbar ---------------------------------------------------------
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(PdfTheme.toolbar)
                .padding(horizontal = 8.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (session == null) {
                ToolButton("Open PDF…", active = true) { pickPdf.launch(arrayOf("application/pdf")) }
            }
            if (session != null) {
                ToolButton("Hand", active = hand) { hand = !hand }
                for ((name, label) in TOOLS) {
                    ToolButton(label, active = tool == name) {
                        runCatching { session?.setTool(name) }
                        tool = name
                    }
                }
                ToolButton("Undo", active = false) {
                    val s = session ?: return@ToolButton
                    if (s.undo()) {
                        refreshPage(s.inkPage())
                    }
                }
                ToolButton("Redo", active = false) {
                    val s = session ?: return@ToolButton
                    if (s.redo()) {
                        refreshPage(s.inkPage())
                    }
                }
                ToolButton("Save", active = false) { session?.let { save(it) } }
            }
        }

        // --- page indicator / status ------------------------------------------
        if (session != null) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 10.dp, vertical = 4.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(status, color = PdfTheme.textWeak, fontSize = 11.sp)
                Text(
                    "${currentPage + 1u} / $pageCount  ·  ${(zoom * 100).roundToInt()}%",
                    color = PdfTheme.textWeak,
                    fontSize = 11.sp,
                )
            }
        }

        // --- canvas / empty state ---------------------------------------------
        Box(modifier = Modifier.weight(1f).fillMaxWidth().background(PdfTheme.canvas)) {
            val s = session
            val v = viewer
            if (s == null || v == null) {
                EmptyState(
                    status = status,
                    onOpen = { pickPdf.launch(arrayOf("application/pdf")) },
                )
            } else {
                Canvas(
                    modifier = Modifier
                        .fillMaxSize()
                        .onSizeChanged { size ->
                            viewportWidth = size.width.toFloat().coerceAtLeast(1f)
                            viewportHeight = size.height.toFloat().coerceAtLeast(1f)
                        }
                        .pointerInteropFilter { event ->
                            handleTouch(event, s, v, touch, hand) { page, x, y, p, phase ->
                                runCatching {
                                    val info = s.page(page)
                                    when (phase) {
                                        0 -> s.pointerDown(
                                            PointerEvent(page, x, y, p),
                                            info.widthPt,
                                            info.heightPt,
                                        )
                                        1 -> s.pointerMove(
                                            PointerEvent(page, x, y, p),
                                            info.widthPt,
                                            info.heightPt,
                                        )
                                        else -> {
                                            s.pointerUp()
                                            s.sync(System.currentTimeMillis().toULong())
                                            refreshPage(page)
                                        }
                                    }
                                }
                            }
                        }
                        .pointerInput(Unit) {
                            detectTapGestures(
                                onDoubleTap = {
                                    val count = pageCount.coerceAtLeast(1u)
                                    val next = (v.currentPage() + 1u) % count
                                    v.gotoPage(next)
                                    s.setInkPage(next)
                                    currentPage = next
                                }
                            )
                        }
                ) {
                    for (page in v.visiblePages()) {
                        val rect = v.pageRect(page) ?: continue
                        val image = pageBitmaps[page]
                        val dst = IntOffset(rect.x.roundToInt(), rect.y.roundToInt())
                        val sizePx = IntSize(
                            rect.width.roundToInt().coerceAtLeast(1),
                            rect.height.roundToInt().coerceAtLeast(1),
                        )
                        if (image != null) {
                            drawImage(image, dstOffset = dst, dstSize = sizePx)
                        } else {
                            drawRect(
                                color = PdfTheme.border,
                                topLeft = Offset(rect.x, rect.y),
                                size = Size(rect.width, rect.height),
                            )
                        }
                    }
                }
                // The viewer must know the viewport: fit-width zoom and scroll
                // clamping depend on it. Re-run whenever the canvas resizes.
                LaunchedEffect(s, v, viewportWidth, viewportHeight) {
                    v.setViewportSize(viewportWidth, viewportHeight)
                    zoom = v.zoom()
                    renderVisible(s, v)
                }
                // Keep the page indicator and the canvas page in sync with the
                // viewer's current page (after scrolls).
                LaunchedEffect(s, v, currentPage, viewportHeight) {
                    val page = v.currentPage()
                    if (page != currentPage) {
                        currentPage = page
                        s.setInkPage(page)
                        renderVisible(s, v)
                    }
                }
            }
        }
    }
}

/** A small pill button in the dark toolbar (accent-filled while active). */
@Composable
private fun ToolButton(label: String, active: Boolean, onClick: () -> Unit) {
    val shape = RoundedCornerShape(8.dp)
    Box(
        modifier = Modifier
            .clip(shape)
            .background(if (active) PdfTheme.accent else PdfTheme.toolbar)
            .border(1.dp, if (active) PdfTheme.accent else PdfTheme.border, shape)
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 6.dp),
    ) {
        BasicText(
            text = label,
            style = androidx.compose.ui.text.TextStyle(
                color = if (active) Color(0xFF1A1B26) else PdfTheme.text,
                fontSize = 12.sp,
                fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal,
            ),
        )
    }
}

/** The start screen shown when no document is open. */
@Composable
private fun EmptyState(status: String, onOpen: () -> Unit) {
    Column(
        modifier = Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text("pdfnotes", color = PdfTheme.text, fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
        Spacer(Modifier.height(8.dp))
        Text(
            "Open a PDF to start drawing.",
            color = PdfTheme.textWeak,
            fontSize = 13.sp,
        )
        Spacer(Modifier.height(16.dp))
        ToolButton("Open PDF…", active = true, onClick = onOpen)
        Spacer(Modifier.height(12.dp))
        Text(status, color = PdfTheme.textWeak, fontSize = 11.sp)
    }
}

private class TouchState {
    var lastY: Float? = null
    var drawing: Boolean = false
    var pinchDistance: Float? = null
}

/**
 * Translates a raw `MotionEvent` into the session (drawing on a page) or into
 * viewer scrolling (touch outside any page / hand mode).
 *
 * `emit(page, x, y, pressure, phase)` with phase 0 = down, 1 = move, 2 = up;
 * `x`/`y` are page coordinates (PDF points), pressure is the `MotionEvent`
 * pressure when present. Returns `true` (the event is consumed).
 */
private fun handleTouch(
    event: MotionEvent,
    s: Session,
    v: Viewer,
    touch: TouchState,
    hand: Boolean,
    emit: (page: UInt, x: Float, y: Float, pressure: Float?, phase: Int) -> Unit,
): Boolean {
    // Two-finger pinch zoom, anchored at the midpoint of the pointers.
    if (event.pointerCount >= 2) {
        val d = hypot(
            event.getX(1) - event.getX(0),
            event.getY(1) - event.getY(0),
        )
        val midX = (event.getX(0) + event.getX(1)) / 2f
        val midY = (event.getY(0) + event.getY(1)) / 2f
        val previous = touch.pinchDistance
        if (previous != null && previous > 0f && d > 0f) {
            v.zoomByAt(d / previous, midX, midY)
        }
        touch.pinchDistance = d
        touch.drawing = false
        touch.lastY = null
        return true
    }
    touch.pinchDistance = null

    val x = event.x
    val y = event.y
    val pressure = event.pressure.takeIf { event.pointerCount == 1 && it in 0.01f..1.0f }
    val hit = v.pageAt(x, y)
    when (event.actionMasked) {
        MotionEvent.ACTION_DOWN -> {
            if (hit != null && !hand) {
                touch.drawing = true
                emit(hit.page, hit.x, hit.y, pressure, 0)
            } else {
                // Hand mode or outside a page: drag scrolls the document.
                touch.drawing = false
                touch.lastY = y
            }
        }
        MotionEvent.ACTION_MOVE -> {
            if (touch.drawing && hit != null) {
                emit(hit.page, hit.x, hit.y, pressure, 1)
            } else if (touch.lastY != null) {
                // Scroll by the finger delta: dragging up moves the document
                // forward (content follows the finger).
                val delta = y - touch.lastY!!
                v.scrollByPx(-delta)
                touch.lastY = y
            }
        }
        MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
            if (touch.drawing && hit != null) {
                emit(hit.page, hit.x, hit.y, pressure, 2)
            }
            touch.drawing = false
            touch.lastY = null
        }
    }
    return true
}
