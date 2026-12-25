//! Persistent workspace preferences for the desktop app.
//!
//! Remembers which documents (tabs) were open, which one was focused and
//! whether the split view was active, so the next launch reopens the last
//! workspace. The preferences live in the platform's per-user config directory
//! (macOS `~/Library/Application Support/pdfnotes/workspace.txt`, Linux
//! `$XDG_CONFIG_HOME/pdfnotes/workspace.txt`, Windows `%APPDATA%\pdfnotes\`).
//!
//! This is application state, not document data: the PDFs themselves remain
//! the only document format and are never modified by this module.

use std::fs;
use std::path::{Path, PathBuf};

/// File name inside the per-user config directory.
pub const FILE_NAME: &str = "workspace.txt";
/// Header line identifying the format and version.
const HEADER: &str = "pdfnotes-workspace v1";

/// Where the floating toolbar is docked over the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolbarPosition {
    /// Floating at the top of the canvas (below the tab bar) — the default.
    #[default]
    Top,
    /// Floating at the bottom of the window.
    Bottom,
}

impl ToolbarPosition {
    /// Parses `"top"` / `"bottom"`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }

    /// Serializes as `"top"` / `"bottom"`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
}

/// The workspace state restored on the next launch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkspacePrefs {
    /// Paths of the open documents, in tab order.
    pub tabs: Vec<PathBuf>,
    /// Index into `tabs` of the focused tab.
    pub focused: usize,
    /// Whether split view was active.
    pub split: bool,
    /// Whether the page sidebar was open.
    pub sidebar_open: bool,
    /// Where the floating toolbar is shown.
    pub toolbar_position: ToolbarPosition,
}

/// Serializes `prefs` into its line-based text format.
///
/// Format: a header line, then `focused <index>`, `split <0|1>` and one
/// `tab <path>` line per open document.
pub fn encode(prefs: &WorkspacePrefs) -> String {
    let mut out = String::new();
    out.push_str(HEADER);
    out.push('\n');
    out.push_str(&format!("focused {}\n", prefs.focused));
    out.push_str(&format!("split {}\n", u8::from(prefs.split)));
    out.push_str(&format!("sidebar {}\n", u8::from(prefs.sidebar_open)));
    out.push_str(&format!("toolbar {}\n", prefs.toolbar_position.as_str()));
    for path in &prefs.tabs {
        out.push_str(&format!("tab {}\n", path.display()));
    }
    out
}

/// Parses the text format produced by [`encode`]. Returns `None` for a
/// missing/unsupported header or malformed numeric fields.
pub fn decode(text: &str) -> Option<WorkspacePrefs> {
    let mut lines = text.lines();
    if lines.next()? != HEADER {
        return None;
    }
    let mut prefs = WorkspacePrefs::default();
    for line in lines {
        if let Some(rest) = line.strip_prefix("focused ") {
            prefs.focused = rest.trim().parse().ok()?;
        } else if let Some(rest) = line.strip_prefix("split ") {
            prefs.split = rest.trim() == "1";
        } else if let Some(rest) = line.strip_prefix("sidebar ") {
            prefs.sidebar_open = rest.trim() == "1";
        } else if let Some(rest) = line.strip_prefix("toolbar ") {
            if let Some(position) = ToolbarPosition::parse(rest.trim()) {
                prefs.toolbar_position = position;
            }
        } else if let Some(rest) = line.strip_prefix("tab ")
            && !rest.is_empty()
        {
            prefs.tabs.push(PathBuf::from(rest));
        }
    }
    if prefs.focused >= prefs.tabs.len() {
        prefs.focused = 0;
    }
    if !text.contains("sidebar ") {
        prefs.sidebar_open = true;
    }
    Some(prefs)
}

/// Per-user configuration directory for pdfnotes (created on save).
pub fn state_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Library/Application Support/pdfnotes"))
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(|appdata| PathBuf::from(appdata).join("pdfnotes"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .map(|base| base.join("pdfnotes"))
    }
}

/// Full path of the workspace state file, if a config directory is available.
pub fn state_file() -> Option<PathBuf> {
    state_dir().map(|dir| dir.join(FILE_NAME))
}

/// Reads preferences from `path`; `None` when missing or unreadable.
pub fn load_from(path: &Path) -> Option<WorkspacePrefs> {
    decode(&fs::read_to_string(path).ok()?)
}

/// Writes preferences to `path` (creates parent directories, tries an atomic
/// temp-file rename first and falls back to an in-place write).
pub fn save_to(path: &Path, prefs: &WorkspacePrefs) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let bytes = encode(prefs);
    let temp = parent.join(format!(".{FILE_NAME}.tmp"));
    if fs::write(&temp, &bytes).is_ok() {
        if fs::rename(&temp, path).is_ok() {
            return;
        }
        let _ = fs::remove_file(&temp);
    }
    let _ = fs::write(path, bytes);
}

/// Loads the workspace preferences from the platform config directory.
pub fn load() -> Option<WorkspacePrefs> {
    load_from(&state_file()?)
}

/// Saves the workspace preferences to the platform config directory.
pub fn save(prefs: &WorkspacePrefs) {
    if let Some(path) = state_file() {
        save_to(&path, prefs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode_roundtrip() {
        let prefs = WorkspacePrefs {
            tabs: vec![
                PathBuf::from("/tmp/Notebook.pdf"),
                PathBuf::from("/tmp/Lecture notes.pdf"),
            ],
            focused: 1,
            split: true,
            sidebar_open: true,
            toolbar_position: ToolbarPosition::Bottom,
        };

        let decoded = decode(&encode(&prefs)).unwrap();

        assert_eq!(decoded, prefs);
    }

    #[test]
    fn decode_rejects_unknown_headers_and_bad_numbers() {
        assert_eq!(decode("something else\n"), None);
        assert_eq!(decode(""), None);
        assert_eq!(decode("pdfnotes-workspace v1\nfocused nope\n"), None);
    }

    #[test]
    fn decode_clamps_an_out_of_range_focus_index() {
        let text = "pdfnotes-workspace v1\nfocused 9\nsplit 0\ntab /tmp/a.pdf\n";

        let decoded = decode(text).unwrap();

        assert_eq!(decoded.focused, 0);
        assert_eq!(decoded.tabs, vec![PathBuf::from("/tmp/a.pdf")]);
        assert!(!decoded.split);
    }

    #[test]
    fn save_to_and_load_from_roundtrip_in_a_directory() {
        let dir = std::env::temp_dir().join(format!(
            "pdfnotes-prefs-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let path = dir.join("workspace.txt");
        let prefs = WorkspacePrefs {
            tabs: vec![PathBuf::from("/tmp/one.pdf")],
            focused: 0,
            split: false,
            sidebar_open: true,
            toolbar_position: ToolbarPosition::Top,
        };

        save_to(&path, &prefs);

        assert_eq!(load_from(&path), Some(prefs));
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod toolbar_position_tests {
    use super::*;

    #[test]
    fn toolbar_position_roundtrips() {
        let prefs = WorkspacePrefs {
            tabs: vec![PathBuf::from("/tmp/a.pdf")],
            focused: 0,
            split: false,
            sidebar_open: true,
            toolbar_position: ToolbarPosition::Bottom,
        };
        let decoded = decode(&encode(&prefs)).unwrap();
        assert_eq!(decoded.toolbar_position, ToolbarPosition::Bottom);
    }

    #[test]
    fn old_prefs_default_to_top() {
        let text = "pdfnotes-workspace v1\nfocused 0\nsplit 0\nsidebar 1\ntab /tmp/a.pdf\n";
        assert_eq!(decode(text).unwrap().toolbar_position, ToolbarPosition::Top);
    }
}
