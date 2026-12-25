package com.pdfnotes.app

import android.graphics.Bitmap
import android.net.Uri
import android.view.MotionEvent
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInteropFilter
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.notes_ffi.PointerEvent
import uniffi.notes_ffi.Session
import uniffi.notes_ffi.Viewer
import kotlin.math.roundToInt

/**
 * The note-taking screen: a toolbar over a continuously scrolling page canvas.
 *
 * The Rust core (`Session`) owns the PDF and the ink; the `Viewer` object (also
 * Rust) owns scroll position, zoom and page projection. This composable only
 * translates touch input into pointer events (drawing tools) or scroll
 * deltas (free hand), and paints the page rasters
 * (`renderPageWithAnnotations`, RGBA bytes) as Android `Bitmap`s.
 *
 * Touch:
 * - With a drawing tool active, touching a page draws / erases / selects
 *   there; stylus pressure from `MotionEvent` is forwarded to the core.
 * - With the **Hand** toggle on (or touching outside a page), dragging
 *   scrolls the document through the `Viewer` (`scrollByPx`), and the page
 *   indicator follows the `Viewer`'s current page. Rendering is limited to
 *   the visible pages (old page bitmaps are dropped to keep memory bounded).
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun NotesScreen(activity: ComponentActivity, initialBytes: ByteArray?) {
    val scope = rememberCoroutineScope()
    var session by remember { mutableStateOf<Session?>(null) }
    var viewer by remember { mutableStateOf<Viewer?>(null) }
    val pageBitmaps = remember { mutableStateMapOf<UInt, ImageBitmap>() }
    var status by remember { mutableStateOf("Open a PDF or create a notebook") }
    var tool by remember { mutableStateOf("pen") }
    // Hand mode: drag scrolls the document instead of drawing.
    var hand by remember { mutableStateOf(false) }
    var currentPage by remember { mutableStateOf(0u) }
    var pageCount by remember { mutableStateOf(0u) }
    // The PDF picked through SAF; Save writes the edited bytes back to it.
    var documentUri by remember { mutableStateOf<Uri?>(null) }
    var viewportWidth by remember { mutableStateOf(1f) }
    var viewportHeight by remember { mutableStateOf(1f) }
    val touch = remember { TouchState() }

    /** Renders one page (with the ink annotations) into the bitmap cache. */
    fun renderPage(s: Session, page: UInt) {
        scope.launch {
            val image = withContext(Dispatchers.Default) {
                val rendered = s.renderPageWithAnnotations(page, 144f)
                val width = rendered.width.toInt()
                val height = rendered.height.toInt()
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
            }
            pageBitmaps[page] = image
            // Keep only a few pages in memory (the visible ones + current).
            val keep = viewer?.visiblePages()?.toSet() ?: emptySet()
            if (keep.isNotEmpty()) {
                pageBitmaps.keys.retainAll { it in keep || it == page }
            }
        }
    }

    fun renderVisible(s: Session, v: Viewer) {
        val visible = v.visiblePages() + v.currentPage()
        for (page in visible) {
            if (!pageBitmaps.containsKey(page)) renderPage(s, page)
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
                    val info = s.page(i.toUInt())
                    sizes.add(info.widthPt)
                    sizes.add(info.heightPt)
                }
                val v = withContext(Dispatchers.Default) { Viewer(sizes) }
                viewer = v
                s.setInkPage(0u)
                pageCount = s.pageCount()
                currentPage = 0u
                pageBitmaps.clear()
                status = "Opened ${s.pageCount()} pages"
                renderPage(s, 0u)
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
                    activity.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                }
                if (bytes != null) open(bytes, uri)
            }
        }
    }

    if (session == null && initialBytes != null) {
        open(initialBytes, null)
    }

    fun save(s: Session) {
        scope.launch {
            val bytes = withContext(Dispatchers.IO) { s.save() }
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

    Column(modifier = Modifier.fillMaxSize()) {
        // --- toolbar --------------------------------------------------------
        Row(
            modifier = Modifier.fillMaxWidth().background(Color(0xFFF2F2F2)).padding(4.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            Button(onClick = { pickPdf.launch(arrayOf("application/pdf")) }) { Text("Open") }
            Button(onClick = { hand = !hand }) { Text(if (hand) "[Hand]" else "Hand") }
            for ((name, label) in listOf(
                "pen" to "Pen",
                "highlighter" to "Marker",
                "eraser" to "Eraser",
                "lasso" to "Lasso",
            )) {
                Button(onClick = {
                    val s = session ?: return@Button
                    s.setTool(name)
                    tool = name
                }) { Text(if (tool == name) "[$label]" else label) }
            }
            Button(onClick = {
                val s = session ?: return@Button
                s.undo()
                // Undo clears the selection and changes the ink: re-render.
                val page = s.inkPage()
                pageBitmaps.remove(page)
                renderPage(s, page)
            }) { Text("Undo") }
            Button(onClick = {
                val s = session ?: return@Button
                s.redo()
                val page = s.inkPage()
                pageBitmaps.remove(page)
                renderPage(s, page)
            }) { Text("Redo") }
            Button(onClick = { session?.let { save(it) } }) { Text("Save") }
        }
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 2.dp),
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Text(status, modifier = Modifier.padding(2.dp))
            Text("${currentPage + 1u} / $pageCount", modifier = Modifier.padding(2.dp))
        }

        // --- canvas ---------------------------------------------------------
        Box(modifier = Modifier.weight(1f).fillMaxWidth().background(Color(0xFF1A1B26))) {
            val s = session
            val v = viewer
            if (s != null && v != null) {
                Canvas(
                    modifier = Modifier
                        .fillMaxSize()
                        .onSizeChanged { size ->
                            viewportWidth = size.width.toFloat().coerceAtLeast(1f)
                            viewportHeight = size.height.toFloat().coerceAtLeast(1f)
                        }
                        .pointerInteropFilter { event -> handleTouch(event, s, v, touch, hand) { page, x, y, p, phase ->
                            val info = s.page(page)
                            when (phase) {
                                0 -> s.pointerDown(PointerEvent(page, x, y, p), info.widthPt, info.heightPt)
                                1 -> s.pointerMove(PointerEvent(page, x, y, p), info.widthPt, info.heightPt)
                                else -> {
                                    s.pointerUp()
                                    s.sync(System.currentTimeMillis().toULong())
                                    pageBitmaps.remove(page)
                                    renderPage(s, page)
                                }
                            }
                        } }
                ) {
                    for (page in v.visiblePages()) {
                        val rect = v.pageRect(page) ?: continue
                        val image = pageBitmaps[page]
                        val dst = IntOffset(rect.x.roundToInt(), rect.y.roundToInt())
                        val sizePx = IntSize(rect.width.roundToInt(), rect.height.roundToInt())
                        if (image != null) {
                            drawImage(image, dstOffset = dst, dstSize = sizePx)
                        } else {
                            drawRect(
                                color = Color(0xFF2A2E3F),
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

private class TouchState {
    var lastY: Float? = null
    var drawing: Boolean = false
}

/**
 * Translates a raw `MotionEvent` into the session (drawing on a page) or into
 * viewer scrolling (touch outside any page / no page).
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
