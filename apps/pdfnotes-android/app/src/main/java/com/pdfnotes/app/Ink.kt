package com.pdfnotes.app

import android.graphics.Bitmap
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import uniffi.notes_ffi.PreviewStroke
import uniffi.notes_ffi.RenderedImage

/**
 * A committed stroke prepared for vector drawing: its polyline in page
 * coordinates (PDF points) plus the appearance. Built once per ink revision and
 * reused across frames, so drawing a stroke never re-rasterizes the page.
 */
class CachedStroke(
    val path: Path,
    val color: Color,
    val alpha: Float,
    val widthPt: Float,
    val sharp: Boolean,
)

/** Parses "#rrggbb" into an opaque Compose colour. */
fun parseHexColor(hex: String): Color {
    val text = hex.removePrefix("#")
    val value = text.toLongOrNull(16) ?: 0L
    return Color(0xFF000000L or (value and 0xFFFFFFL))
}

/** Builds a polyline path in page points from flattened `[x0, y0, ...]`. */
fun buildPath(points: List<Float>): Path {
    val path = Path()
    if (points.size < 2) return path
    path.moveTo(points[0], points[1])
    var index = 2
    while (index + 1 < points.size) {
        path.lineTo(points[index], points[index + 1])
        index += 2
    }
    return path
}

/** Converts an FFI stroke into a cached drawable stroke. */
fun buildStroke(stroke: PreviewStroke): CachedStroke = CachedStroke(
    path = buildPath(stroke.points),
    color = parseHexColor(stroke.color),
    alpha = (stroke.alpha.toInt() and 0xFF) / 255f,
    widthPt = stroke.widthPt,
    sharp = stroke.sharp,
)

/** Converts a list of FFI strokes into cached drawable strokes. */
fun buildStrokes(strokes: List<PreviewStroke>): List<CachedStroke> = strokes.map(::buildStroke)

/**
 * Draws one committed stroke. Must be called inside a transform that maps page
 * points to screen pixels (translate to the page's top-left, scale by zoom), so
 * the stroke width in points scales with the zoom automatically.
 */
fun DrawScope.drawInkStroke(stroke: CachedStroke, mode: ThemeMode) {
    if (stroke.path.isEmpty) return
    val color = darkInkColor(stroke.color, mode).copy(alpha = stroke.alpha)
    drawPath(
        stroke.path,
        color,
        style = Stroke(
            width = stroke.widthPt,
            cap = StrokeCap.Round,
            join = if (stroke.sharp) StrokeJoin.Miter else StrokeJoin.Round,
            miter = 4f,
        ),
    )
}

/** Draws a live preview stroke (active pen stroke / snapped highlight). */
fun DrawScope.drawPreviewStroke(stroke: PreviewStroke, mode: ThemeMode) {
    val path = buildPath(stroke.points)
    if (path.isEmpty) return
    val color = darkInkColor(parseHexColor(stroke.color), mode)
        .copy(alpha = (stroke.alpha.toInt() and 0xFF) / 255f)
    drawPath(
        path,
        color,
        style = Stroke(
            width = stroke.widthPt,
            cap = StrokeCap.Round,
            join = if (stroke.sharp) StrokeJoin.Miter else StrokeJoin.Round,
            miter = 4f,
        ),
    )
}

/** Draws a flattened polyline `[x0, y0, ...]` in the current transform space. */
fun DrawScope.drawPolyline(points: List<Float>, color: Color, width: Float, close: Boolean = false) {
    if (points.size < 4) return
    val path = buildPath(points)
    if (close) path.close()
    drawPath(
        path,
        color,
        style = Stroke(width = width, cap = StrokeCap.Round, join = StrokeJoin.Round),
    )
}

/**
 * Converts a rendered RGBA page (straight RGBA8) into an Android `ImageBitmap`.
 * Runs on a background thread; the pixel loop packs the bytes into ARGB ints.
 */
fun rgbaToImageBitmap(rendered: RenderedImage): ImageBitmap? {
    val width = rendered.width.toInt()
    val height = rendered.height.toInt()
    if (width <= 0 || height <= 0) return null
    val rgba = rendered.rgba
    val pixels = width * height
    if (rgba.size < pixels * 4) return null
    val ints = IntArray(pixels)
    var i = 0
    for (p in 0 until pixels) {
        val r = rgba[i].toInt() and 0xFF
        val g = rgba[i + 1].toInt() and 0xFF
        val b = rgba[i + 2].toInt() and 0xFF
        val a = rgba[i + 3].toInt() and 0xFF
        ints[p] = (a shl 24) or (r shl 16) or (g shl 8) or b
        i += 4
    }
    val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
    bitmap.setPixels(ints, 0, width, 0, 0, width, height)
    return bitmap.asImageBitmap()
}
