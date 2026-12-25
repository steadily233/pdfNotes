package com.pdfnotes.app

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import uniffi.notes_ffi.Session

/**
 * Single-activity shell for pdfnotes on Android.
 *
 * The whole UI lives in [NotesScreen]: a toolbar (pen / highlighter / eraser /
 * lasso, undo/redo, save, open), a page canvas fed by the Rust renderer
 * (`Session.renderPage`) and touch input forwarded as pointer events
 * (`Session.pointerDown/Move/Up`). The pdfnotes core lives in `libnotes_ffi.so`
 * (built by the CI workflow from `crates/notes-ffi`), the UniFFI Kotlin
 * bindings in `uniffi/notes_ffi/notes_ffi.kt`.
 */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            MaterialTheme {
                Surface(modifier = Modifier.fillMaxSize()) {
                    NotesScreen(activity = this, initialBytes = initialDocument())
                }
            }
        }
    }

    /** Document bytes from the intent (VIEW of a PDF), or null for the empty state. */
    private fun initialDocument(): ByteArray? {
        val uri = intent?.data ?: return null
        return runCatching { contentResolver.openInputStream(uri)?.use { it.readBytes() } }.getOrNull()
    }
}
