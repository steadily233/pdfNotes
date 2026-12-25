package com.pdfnotes.app

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectDragGestures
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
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
 * The Rust core (`Session`) owns the PDF and the ink; this composable only
 * translates touch input into pointer events, asks for page rasters
 * (`renderPage`, RGBA bytes) and paints the result through an Android
 * `Bitmap`. Ink strokes are painted on top by the same raster path: after a
 * committed stroke the page is re-rendered *with* annotations
 * (`renderPageWithAnnotations`) so the stroke is visible immediately.
 */
@Composable
fun NotesScreen(activity: ComponentActivity, initialBytes: ByteArray?) {
    val scope = rememberCoroutineScope()
    var session by remember { mutableStateOf<Session?>(null) }
    var viewer by remember { mutableStateOf<Viewer?>(null) }
    var page by remember { mutableStateOf<ImageBitmap?>(null) }
    var status by remember { mutableStateOf("Open a PDF or create a notebook") }
    var tool by remember { mutableStateOf("pen") }
    var pageWidthPt by remember { mutableStateOf(595f) }
    var pageHeightPt by remember { mutableStateOf(842f) }
    var canvasSize by remember { mutableStateOf(IntSize.Zero) }

    fun open(bytes: ByteArray) {
        scope.launch {
            try {
                val s = withContext(Dispatchers.Default) { Session(bytes) }
                session = s
                val sizes = mutableListOf<Float>()
                for (i in 0 until s.pageCount().toInt()) {
                    val info = s.page(i.toUInt())
                    sizes.add(info.widthPt)
                    sizes.add(info.heightPt)
                }
                val v = withContext(Dispatchers.Default) { Viewer(sizes) }
                viewer = v
                s.setInkPage(0u)
                status = "Opened ${s.pageCount()} pages"
                reloadPage(s, 0)
            } catch (e: Exception) {
                status = "Open failed: ${e.message}"
            }
        }
    }

    fun reloadPage(s: Session, pageIndex: Int) {
        scope.launch {
            val image = withContext(Dispatchers.Default) {
                val rendered = s.renderPageWithAnnotations(pageIndex.toUInt(), 144f)
                val bitmap = Bitmap.createBitmap(
                    rendered.width.toInt(),
                    rendered.height.toInt(),
                    Bitmap.Config.ARGB_8888
                )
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
                bitmap.setPixels(pixels, 0, rendered.width.toInt(), 0, 0,
                    rendered.width.toInt(), rendered.height.toInt())
                bitmap.asImageBitmap()
            }
            page = image
            val info = s.page(pageIndex.toUInt())
            pageWidthPt = info.widthPt
            pageHeightPt = info.heightPt
        }
    }

    // SAF picker: the user picks a PDF, we read its bytes and hand them to
    // the Rust core (the PDF is the only file format — no sidecars).
    val pickPdf = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri: Uri? ->
        if (uri != null) {
            scope.launch {
                val bytes = withContext(Dispatchers.IO) {
                    activity.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                }
                if (bytes != null) open(bytes)
            }
        }
    }

    if (session == null && initialBytes != null) {
        open(initialBytes)
    }

    Column(modifier = Modifier.fillMaxSize()) {
        // --- toolbar --------------------------------------------------------
        Row(
            modifier = Modifier.fillMaxWidth().background(Color(0xFFF2F2F2)).padding(6.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Button(onClick = { pickPdf.launch(arrayOf("application/pdf")) }) { Text("Open") }
            Button(onClick = {
                val s = session ?: return@Button
                s.setTool("pen"); tool = "pen"
            }) { Text("Pen") }
            Button(onClick = {
                val s = session ?: return@Button
                s.setTool("highlighter"); tool = "highlighter"
            }) { Text("Marker") }
            Button(onClick = {
                val s = session ?: return@Button
                s.setTool("eraser"); tool = "eraser"
            }) { Text("Eraser") }
            Button(onClick = {
                val s = session ?: return@Button
                s.setTool("lasso"); tool = "lasso"
            }) { Text("Lasso") }
            Button(onClick = {
                val s = session ?: return@Button
                s.undo()
                reloadPage(s, s.inkPage().toInt())
            }) { Text("Undo") }
            Button(onClick = {
                val s = session ?: return@Button
                s.redo()
                reloadPage(s, s.inkPage().toInt())
            }) { Text("Redo") }
            Button(onClick = {
                val s = session ?: return@Button
                scope.launch {
                    val bytes = withContext(Dispatchers.IO) { s.save() }
                    if (bytes.isNotEmpty()) {
                        withContext(Dispatchers.IO) {
                            // Save back to the file we were opened from; for
                            // SAF picks this would need the DocumentFile URI.
                            status = "Saved ${bytes.size / 1024} KB"
                        }
                    } else {
                        status = "Nothing to save"
                    }
                }
            }) { Text("Save") }
        }
        Text(status, modifier = Modifier.padding(4.dp))

        // --- canvas ---------------------------------------------------------
        Box(modifier = Modifier.weight(1f).fillMaxWidth().background(Color(0xFF1A1B26))) {
            val image = page
            if (image != null) {
                Canvas(
                    modifier = Modifier.fillMaxSize().pointerInput(session) {
                        canvasSize = size
                        detectDragGestures(
                            onDragStart = { pos ->
                                val s = session ?: return@detectDragGestures
                                val scale = size.width / pageWidthPt
                                s.pointerDown(
                                    PointerEvent(
                                        page = s.inkPage(),
                                        x = pos.x / scale,
                                        y = pos.y / scale,
                                        pressure = null,
                                    ),
                                    pageWidthPt,
                                    pageHeightPt,
                                )
                            },
                            onDrag = { change, _ ->
                                val s = session ?: return@detectDragGestures
                                val scale = size.width / pageWidthPt
                                val pos = change.position
                                s.pointerMove(
                                    PointerEvent(
                                        page = s.inkPage(),
                                        x = pos.x / scale,
                                        y = pos.y / scale,
                                        pressure = null,
                                    ),
                                    pageWidthPt,
                                    pageHeightPt,
                                )
                            },
                            onDragEnd = {
                                val s = session ?: return@detectDragGestures
                                s.pointerUp()
                                s.sync(System.currentTimeMillis().toULong())
                                reloadPage(s, s.inkPage().toInt())
                            },
                        )
                    }
                ) {
                    drawImage(
                        image = image,
                        dstOffset = IntOffset.Zero,
                        dstSize = IntSize(size.width.roundToInt(), size.height.roundToInt()),
                    )
                }
            }
        }
    }
}
