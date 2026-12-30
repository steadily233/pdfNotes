package com.pdfnotes.app

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.dp
import kotlin.math.cos
import kotlin.math.sin

/** All vector icons used by the Android shell (same glyphs as the desktop). */
enum class AppIcon {
    Open,
    Save,
    Pen,
    Fineliner,
    Marker,
    Eraser,
    Lasso,
    ShapeRectangle,
    ShapeEllipse,
    ShapeLine,
    ShapeArrow,
    Undo,
    Redo,
    Trash,
    Pages,
    Settings,
    Close,
    AddPage,
    DeletePage,
    MoveUp,
    MoveDown,
    Hand,
    FitWidth,
    ZoomIn,
    ZoomOut,
}

/** One of the four shape kinds drawn as its own icon. */
fun shapeIcon(kind: String): AppIcon = when (kind) {
    "ellipse" -> AppIcon.ShapeEllipse
    "line" -> AppIcon.ShapeLine
    "arrow" -> AppIcon.ShapeArrow
    else -> AppIcon.ShapeRectangle
}

/** Draws `icon` in a square Canvas of [size] dp with the given tint. */
@Composable
fun AppIconView(icon: AppIcon, tint: Color, modifier: Modifier = Modifier, size: Int = 22) {
    Canvas(modifier.size(size.dp)) { drawAppIcon(icon, tint) }
}

/** Draws `icon` into this DrawScope using normalized 0..1 coordinates. */
fun DrawScope.drawAppIcon(icon: AppIcon, color: Color) {
    val w = size.width
    val h = size.height
    val unit = w / 22f
    val stroke = 1.7f * unit
    fun p(x: Float, y: Float) = Offset(x * w, y * h)
    fun line(x0: Float, y0: Float, x1: Float, y1: Float, width: Float = stroke) {
        drawLine(color, p(x0, y0), p(x1, y1), strokeWidth = width, cap = StrokeCap.Round)
    }
    fun polyline(points: List<Pair<Float, Float>>, close: Boolean = false, width: Float = stroke) {
        val path = Path()
        val first = points.first()
        path.moveTo(first.first * w, first.second * h)
        for ((x, y) in points.drop(1)) path.lineTo(x * w, y * h)
        if (close) path.close()
        drawPath(
            path,
            color,
            style = Stroke(width = width, cap = StrokeCap.Round, join = StrokeJoin.Round),
        )
    }
    fun filled(points: List<Pair<Float, Float>>) {
        val path = Path()
        val first = points.first()
        path.moveTo(first.first * w, first.second * h)
        for ((x, y) in points.drop(1)) path.lineTo(x * w, y * h)
        path.close()
        drawPath(path, color)
    }
    fun circle(cx: Float, cy: Float, radius: Float, filledDot: Boolean = false) {
        if (filledDot) {
            drawCircle(color, radius = radius * w, center = p(cx, cy))
        } else {
            drawCircle(
                color,
                radius = radius * w,
                center = p(cx, cy),
                style = Stroke(width = stroke),
            )
        }
    }
    fun rect(x0: Float, y0: Float, x1: Float, y1: Float, width: Float = stroke) {
        drawRect(
            color,
            topLeft = p(x0, y0),
            size = Size((x1 - x0) * w, (y1 - y0) * h),
            style = Stroke(width = width, join = StrokeJoin.Round),
        )
    }
    fun ellipse(cx: Float, cy: Float, rx: Float, ry: Float, width: Float = stroke) {
        drawOval(
            color,
            topLeft = p(cx - rx, cy - ry),
            size = Size(2f * rx * w, 2f * ry * h),
            style = Stroke(width = width),
        )
    }

    when (icon) {
        AppIcon.Open -> polyline(
            listOf(
                0.08f to 0.80f, 0.08f to 0.22f, 0.40f to 0.22f,
                0.50f to 0.36f, 0.92f to 0.36f, 0.92f to 0.80f,
            ),
            close = true,
        )
        AppIcon.Save -> {
            line(0.50f, 0.14f, 0.50f, 0.60f)
            polyline(listOf(0.30f to 0.42f, 0.50f to 0.62f, 0.70f to 0.42f))
            polyline(listOf(0.18f to 0.70f, 0.18f to 0.86f, 0.82f to 0.86f, 0.82f to 0.70f))
        }
        AppIcon.Pen -> {
            line(0.74f, 0.24f, 0.38f, 0.60f, 2.0f * unit)
            line(0.66f, 0.18f, 0.82f, 0.34f, 1.8f * unit)
            filled(listOf(0.18f to 0.82f, 0.30f to 0.66f, 0.44f to 0.74f))
        }
        AppIcon.Fineliner -> {
            line(0.62f, 0.28f, 0.42f, 0.50f, 2.6f * unit)
            line(0.68f, 0.34f, 0.76f, 0.42f, 1.4f * unit)
            line(0.42f, 0.50f, 0.20f, 0.82f, 1.6f * unit)
            drawCircle(color, radius = 1.6f * unit, center = p(0.20f, 0.82f))
        }
        AppIcon.Marker -> {
            line(0.76f, 0.22f, 0.44f, 0.54f, 3.2f * unit)
            filled(listOf(0.16f to 0.84f, 0.26f to 0.64f, 0.40f to 0.72f, 0.34f to 0.86f))
        }
        AppIcon.Eraser -> {
            polyline(
                listOf(0.24f to 0.64f, 0.56f to 0.26f, 0.86f to 0.50f, 0.54f to 0.84f),
                close = true,
            )
            line(0.40f, 0.46f, 0.70f, 0.68f)
        }
        AppIcon.Lasso -> {
            ellipse(0.52f, 0.44f, 0.36f, 0.30f)
            line(0.30f, 0.70f, 0.22f, 0.88f)
            drawCircle(color, radius = 1.6f * unit, center = p(0.22f, 0.88f))
        }
        AppIcon.ShapeRectangle -> rect(0.16f, 0.26f, 0.84f, 0.74f)
        AppIcon.ShapeEllipse -> ellipse(0.50f, 0.50f, 0.34f, 0.26f)
        AppIcon.ShapeLine -> line(0.16f, 0.78f, 0.84f, 0.22f)
        AppIcon.ShapeArrow -> {
            line(0.16f, 0.78f, 0.82f, 0.22f)
            line(0.82f, 0.22f, 0.60f, 0.24f)
            line(0.82f, 0.22f, 0.78f, 0.46f)
        }
        AppIcon.Undo, AppIcon.Redo -> {
            val mirrored = icon == AppIcon.Redo
            fun mx(x: Float) = if (mirrored) 1f - x else x
            polyline(
                listOf(
                    mx(0.74f) to 0.84f, mx(0.74f) to 0.46f, mx(0.24f) to 0.46f,
                ),
                width = 1.8f * unit,
            )
            line(mx(0.24f), 0.46f, mx(0.42f), 0.28f, 1.8f * unit)
            line(mx(0.24f), 0.46f, mx(0.42f), 0.64f, 1.8f * unit)
        }
        AppIcon.Trash -> {
            line(0.18f, 0.28f, 0.82f, 0.28f)
            polyline(listOf(0.40f to 0.28f, 0.40f to 0.18f, 0.60f to 0.18f, 0.60f to 0.28f))
            polyline(listOf(0.28f to 0.28f, 0.32f to 0.86f, 0.68f to 0.86f, 0.72f to 0.28f))
            line(0.43f, 0.42f, 0.43f, 0.72f)
            line(0.57f, 0.42f, 0.57f, 0.72f)
        }
        AppIcon.Pages -> {
            for ((x, y) in listOf(0.14f to 0.14f, 0.54f to 0.14f, 0.14f to 0.54f, 0.54f to 0.54f)) {
                rect(x, y, x + 0.32f, y + 0.32f, 1.4f * unit)
            }
        }
        AppIcon.Settings -> {
            circle(0.50f, 0.50f, 0.20f)
            for (i in 0 until 8) {
                val a = Math.toRadians((i * 45).toDouble())
                val cosA = cos(a).toFloat()
                val sinA = sin(a).toFloat()
                line(
                    0.50f + cosA * 0.28f, 0.50f + sinA * 0.28f,
                    0.50f + cosA * 0.42f, 0.50f + sinA * 0.42f,
                    1.4f * unit,
                )
            }
        }
        AppIcon.Close -> {
            line(0.22f, 0.22f, 0.78f, 0.78f)
            line(0.78f, 0.22f, 0.22f, 0.78f)
        }
        AppIcon.AddPage -> {
            polyline(
                listOf(
                    0.26f to 0.86f, 0.26f to 0.16f, 0.62f to 0.16f,
                    0.76f to 0.30f, 0.76f to 0.86f,
                ),
                close = true,
            )
            line(0.36f, 0.62f, 0.66f, 0.62f)
            line(0.51f, 0.47f, 0.51f, 0.77f)
        }
        AppIcon.DeletePage -> {
            rect(0.26f, 0.16f, 0.74f, 0.84f)
            line(0.36f, 0.40f, 0.64f, 0.40f)
            line(0.36f, 0.54f, 0.64f, 0.54f)
        }
        AppIcon.MoveUp -> {
            line(0.50f, 0.82f, 0.50f, 0.20f)
            polyline(listOf(0.26f to 0.44f, 0.50f to 0.20f, 0.74f to 0.44f))
        }
        AppIcon.MoveDown -> {
            line(0.50f, 0.18f, 0.50f, 0.80f)
            polyline(listOf(0.26f to 0.56f, 0.50f to 0.80f, 0.74f to 0.56f))
        }
        AppIcon.Hand -> {
            // Simple hand: palm + three fingers.
            line(0.35f, 0.62f, 0.35f, 0.34f, 2.0f * unit)
            line(0.50f, 0.62f, 0.50f, 0.22f, 2.0f * unit)
            line(0.65f, 0.62f, 0.65f, 0.36f, 2.0f * unit)
            polyline(
                listOf(
                    0.35f to 0.62f, 0.35f to 0.80f, 0.44f to 0.86f,
                    0.62f to 0.86f, 0.78f to 0.72f, 0.78f to 0.58f,
                    0.65f to 0.62f,
                )
            )
        }
        AppIcon.FitWidth -> {
            line(0.14f, 0.50f, 0.86f, 0.50f)
            polyline(listOf(0.30f to 0.32f, 0.14f to 0.50f, 0.30f to 0.68f))
            polyline(listOf(0.70f to 0.32f, 0.86f to 0.50f, 0.70f to 0.68f))
            line(0.14f, 0.24f, 0.14f, 0.76f, 1.2f * unit)
            line(0.86f, 0.24f, 0.86f, 0.76f, 1.2f * unit)
        }
        AppIcon.ZoomIn -> {
            circle(0.44f, 0.44f, 0.26f)
            line(0.64f, 0.64f, 0.86f, 0.86f)
            line(0.32f, 0.44f, 0.56f, 0.44f, 1.4f * unit)
            line(0.44f, 0.32f, 0.44f, 0.56f, 1.4f * unit)
        }
        AppIcon.ZoomOut -> {
            circle(0.44f, 0.44f, 0.26f)
            line(0.64f, 0.64f, 0.86f, 0.86f)
            line(0.32f, 0.44f, 0.56f, 0.44f, 1.4f * unit)
        }
    }
}

/** Draws a rounded rectangle stroke helper used by the icons (kept for clarity). */
fun DrawScope.roundedRectStroke(color: Color, topLeft: Offset, size: Size, width: Float) {
    drawRoundRect(
        color,
        topLeft = topLeft,
        size = size,
        cornerRadius = CornerRadius(width, width),
        style = Stroke(width = width),
    )
}
