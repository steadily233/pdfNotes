package com.pdfnotes.app

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.ColorMatrix

/**
 * The pdfnotes colour schemes (same three modes as the desktop app): Dark
 * (Tokyo Night chrome, inverted paper), Offwhite (warm cream paper) and Light
 * (cool grey chrome, white paper).
 */
enum class ThemeMode { Dark, Light, Offwhite }

/** All colours of one scheme, mirroring `apps/pdfnotes-desktop/src/theme.rs`. */
data class Palette(
    val canvas: Color,
    val pageBackground: Color,
    val toolbar: Color,
    val border: Color,
    val text: Color,
    val textWeak: Color,
    val iconDisabled: Color,
    val iconActive: Color,
    val accent: Color,
    val accentSoft: Color,
    val selection: Color,
    val error: Color,
    val errorFill: Color,
    val invertPage: Boolean,
    val tintPage: Color?,
)

/** The palette of a theme mode. */
fun palette(mode: ThemeMode): Palette = when (mode) {
    ThemeMode.Dark -> Palette(
        canvas = Color(0xFF1A1B26),
        pageBackground = Color(0xFF16161E),
        toolbar = Color(0xFF1F2335),
        border = Color(0xFF292E42),
        text = Color(0xFFC0CAF5),
        textWeak = Color(0xFF737AA2),
        iconDisabled = Color(0xFF3B4261),
        iconActive = Color(0xFF1A1B26),
        accent = Color(0xFF7AA2F7),
        accentSoft = Color(0xFF283355),
        selection = Color(0xFF7DCFFF),
        error = Color(0xFFF7768E),
        errorFill = Color(0xFF3A212E),
        invertPage = true,
        tintPage = null,
    )
    ThemeMode.Light -> Palette(
        canvas = Color(0xFFE8EAEE),
        pageBackground = Color(0xFFFFFFFF),
        toolbar = Color(0xFFFDFDFE),
        border = Color(0xFFDCDFE4),
        text = Color(0xFF3C4048),
        textWeak = Color(0xFF7A7F8A),
        iconDisabled = Color(0xFFC3C7CF),
        iconActive = Color(0xFFFFFFFF),
        accent = Color(0xFF2F7BF6),
        accentSoft = Color(0xFFE4EEFD),
        selection = Color(0xFF2F7BF6),
        error = Color(0xFFB42B2B),
        errorFill = Color(0xFFFDECEC),
        invertPage = false,
        tintPage = null,
    )
    ThemeMode.Offwhite -> Palette(
        canvas = Color(0xFFECE7DB),
        pageBackground = Color(0xFFECE7DB),
        toolbar = Color(0xFFF6F1E5),
        border = Color(0xFFD8CFBC),
        text = Color(0xFF4A4236),
        textWeak = Color(0xFF8A8070),
        iconDisabled = Color(0xFFBDB5A5),
        iconActive = Color(0xFFFFFAF0),
        accent = Color(0xFFB06A3A),
        accentSoft = Color(0xFFEEE3D0),
        selection = Color(0xFFB06A3A),
        error = Color(0xFFA83E2E),
        errorFill = Color(0xFFF3E0D4),
        invertPage = false,
        tintPage = Color(0xFFFAF6EC),
    )
}

/**
 * The colour filter applied when painting a page raster: dark mode inverts
 * paper and text (like the desktop's dark page look), offwhite multiplies the
 * white paper to cream, light leaves it white.
 */
fun pageColorFilter(palette: Palette): ColorFilter? = when {
    palette.invertPage -> ColorFilter.colorMatrix(
        ColorMatrix(
            floatArrayOf(
                -1f, 0f, 0f, 0f, 255f,
                0f, -1f, 0f, 0f, 255f,
                0f, 0f, -1f, 0f, 255f,
                0f, 0f, 0f, 1f, 0f,
            )
        )
    )
    palette.tintPage != null -> {
        val tint = palette.tintPage
        ColorFilter.colorMatrix(
            ColorMatrix(
                floatArrayOf(
                    tint.red, 0f, 0f, 0f, 0f,
                    0f, tint.green, 0f, 0f, 0f,
                    0f, 0f, tint.blue, 0f, 0f,
                    0f, 0f, 0f, 1f, 0f,
                )
            )
        )
    }
    else -> null
}

/**
 * Dark-mode ink colour: neutral (grey-scale) ink is inverted to stay visible
 * on the dark paper, coloured ink is kept (matches desktop `dark_ink_color`).
 */
fun darkInkColor(color: Color, mode: ThemeMode): Color {
    if (mode != ThemeMode.Dark) return color
    val r = (color.red * 255f).toInt()
    val g = (color.green * 255f).toInt()
    val b = (color.blue * 255f).toInt()
    val spread = maxOf(r, g, b) - minOf(r, g, b)
    return if (spread <= 36) {
        Color(1f - color.red, 1f - color.green, 1f - color.blue, color.alpha)
    } else {
        color
    }
}
