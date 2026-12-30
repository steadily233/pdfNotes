package com.pdfnotes.app

import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier

/**
 * Single-activity shell for pdfnotes on Android.
 *
 * The whole UI lives in [NotesScreen]: a toolbar (hand / pen / marker / eraser
 * / lasso, undo, redo, save, open), a page canvas fed by the Rust renderer
 * (`Session.renderPageWithAnnotations`) and touch input forwarded as pointer
 * events (`Session.pointerDown/Move/Up`). The pdfnotes core lives in
 * `libnotes_ffi.so` (built by the CI workflow from `crates/notes-ffi`), the
 * UniFFI Kotlin bindings in `uniffi/notes_ffi/notes_ffi.kt`.
 */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Draw behind the system bars (dark chrome): transparent bars with
        // light icons, matching the app's dark theme.
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
        )
        // Keep the content URI from the intent: the PDF is read on a
        // background thread inside NotesScreen (never on the main thread).
        val initialUri: Uri? = intent?.data
        setContent {
            MaterialTheme(colorScheme = androidx.compose.material3.darkColorScheme()) {
                Surface(modifier = Modifier.fillMaxSize()) {
                    NotesScreen(activity = this, initialUri = initialUri)
                }
            }
        }
    }
}
