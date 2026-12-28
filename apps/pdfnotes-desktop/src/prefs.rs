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

use pdfnotes_library::Recent;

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

/// Per-document drawing preferences, restored when that document is reopened.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DocumentPrefs {
    /// Path of the document (the key).
    pub path: PathBuf,
    /// Active tool ("pen", "fineliner", "highlighter", "eraser", "lasso", "shape").
    pub tool: String,
    /// Stroke size preset ("small", "medium", "large").
    pub size: String,
    /// Pen colour as `#rrggbb`.
    pub pen_color: String,
    /// Highlighter colour as `#rrggbb`.
    pub highlighter_color: String,
    /// Stabiliser strength in percent (0..=90).
    pub stabilizer: u8,
    /// Eraser mode ("whole" or "split").
    pub eraser_mode: String,
    /// Shape kind ("rectangle", "ellipse", "line", "arrow").
    pub shape_kind: String,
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
    /// Whether the free colour picker is shown in the toolbar (togglable in
    /// Settings → Toolbar). Off by default: only the palette swatches show.
    pub color_picker: bool,
    /// Whether the page overview overlay (thumbnails grid) is open.
    pub page_overlay: bool,
    /// Whether fit-width fits each page to the viewport on its own (mixed page
    /// sizes) instead of the widest page's zoom for all.
    pub fit_width_per_page: bool,
    /// Per-document drawing settings, keyed by the document path.
    pub documents: Vec<DocumentPrefs>,
    /// Recently opened documents, newest first (the file sidebar).
    pub recent: Vec<PathBuf>,
    /// Folder shown by the file sidebar (persisted across launches).
    pub folder: Option<PathBuf>,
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
    out.push_str(&format!("color_picker {}\n", u8::from(prefs.color_picker)));
    out.push_str(&format!("page_overlay {}\n", u8::from(prefs.page_overlay)));
    out.push_str(&format!(
        "fit_width_per_page {}\n",
        u8::from(prefs.fit_width_per_page)
    ));
    for path in &prefs.tabs {
        out.push_str(&format!("tab {}\n", path.display()));
    }
    for doc in &prefs.documents {
        out.push_str(&format!(
            "doc {}|{}|{}|{}|{}|{}|{}|{}\n",
            escape_field(&doc.path.display().to_string()),
            escape_field(&doc.tool),
            escape_field(&doc.size),
            escape_field(&doc.pen_color),
            escape_field(&doc.highlighter_color),
            doc.stabilizer,
            escape_field(&doc.eraser_mode),
            escape_field(&doc.shape_kind)
        ));
    }
    for path in &prefs.recent {
        out.push_str(&format!("recent {}\n", path.display()));
    }
    if let Some(folder) = &prefs.folder {
        out.push_str(&format!("folder {}\n", folder.display()));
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
        } else if let Some(rest) = line.strip_prefix("color_picker ") {
            prefs.color_picker = rest.trim() == "1";
        } else if let Some(rest) = line.strip_prefix("page_overlay ") {
            prefs.page_overlay = rest.trim() == "1";
        } else if let Some(rest) = line.strip_prefix("fit_width_per_page ") {
            prefs.fit_width_per_page = rest.trim() == "1";
        } else if let Some(rest) = line.strip_prefix("doc ") {
            let fields: Vec<String> = rest.split('|').map(unescape_field).collect();
            if fields.len() == 8 && !fields[0].is_empty() {
                prefs.documents.push(DocumentPrefs {
                    path: PathBuf::from(&fields[0]),
                    tool: fields[1].clone(),
                    size: fields[2].clone(),
                    pen_color: fields[3].clone(),
                    highlighter_color: fields[4].clone(),
                    stabilizer: fields[5].parse().unwrap_or(50),
                    eraser_mode: fields[6].clone(),
                    shape_kind: fields[7].clone(),
                });
            }
        } else if let Some(rest) = line.strip_prefix("recent ")
            && !rest.is_empty()
        {
            prefs.recent.push(PathBuf::from(rest));
        } else if let Some(rest) = line.strip_prefix("folder ")
            && !rest.is_empty()
        {
            prefs.folder = Some(PathBuf::from(rest));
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

/// Escapes `|`, `%` and control characters for a `|`-separated field.
fn escape_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '|' => out.push_str("%7C"),
            c if c.is_control() => out.push_str(&format!("%{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Reverses [`escape_field`]; invalid escapes are kept literally.
fn unescape_field(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    let hex = |byte: u8| -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    };
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            out.push(high << 4 | low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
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

/// File name of the recent-documents list in the config directory.
pub const RECENT_FILE: &str = "recent.txt";

/// Full path of the workspace state file, if a config directory is available.
pub fn state_file() -> Option<PathBuf> {
    state_dir().map(|dir| dir.join(FILE_NAME))
}

/// Full path of the recent-documents file, if a config directory is available.
pub fn recent_file() -> Option<PathBuf> {
    state_dir().map(|dir| dir.join(RECENT_FILE))
}

/// Writes the recent-documents list to the config directory (atomic temp
/// rename with an in-place fallback, like the workspace prefs).
pub fn save_recent(recent: &Recent) {
    let Some(path) = recent_file() else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let bytes = recent.encode();
    let temp = parent.join(format!(".{RECENT_FILE}.tmp"));
    if fs::write(&temp, &bytes).is_ok() {
        if fs::rename(&temp, &path).is_ok() {
            return;
        }
        let _ = fs::remove_file(&temp);
    }
    let _ = fs::write(path, bytes);
}

/// Loads the recent-documents list from the config directory.
pub fn load_recent() -> Option<Recent> {
    Recent::decode(&fs::read_to_string(recent_file()?).ok()?)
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
            color_picker: true,
            page_overlay: false,
            fit_width_per_page: true,
            documents: vec![DocumentPrefs {
                path: PathBuf::from("/tmp/Notebook.pdf"),
                tool: "highlighter".to_string(),
                size: "large".to_string(),
                pen_color: "#112233".to_string(),
                highlighter_color: "#ffe84d".to_string(),
                stabilizer: 35,
                eraser_mode: "split".to_string(),
                shape_kind: "arrow".to_string(),
            }],
            recent: vec![
                PathBuf::from("/tmp/Notebook.pdf"),
                PathBuf::from("/tmp/Lecture notes.pdf"),
            ],
            folder: Some(PathBuf::from("/tmp/Documents")),
        };

        let decoded = decode(&encode(&prefs)).unwrap();

        assert_eq!(decoded, prefs);
    }

    #[test]
    fn doc_paths_with_pipes_and_percent_signs_roundtrip() {
        let prefs = WorkspacePrefs {
            tabs: vec![PathBuf::from("/tmp/a|b.pdf")],
            focused: 0,
            split: false,
            sidebar_open: true,
            documents: vec![DocumentPrefs {
                path: PathBuf::from("/tmp/a|b %20.pdf"),
                tool: "pen".to_string(),
                size: "medium".to_string(),
                pen_color: "#1a1a1a".to_string(),
                highlighter_color: "#ffe04d".to_string(),
                stabilizer: 35,
                eraser_mode: "whole".to_string(),
                shape_kind: "rectangle".to_string(),
            }],
            ..WorkspacePrefs::default()
        };
        let decoded = decode(&encode(&prefs)).unwrap();
        assert_eq!(decoded.documents[0].path, PathBuf::from("/tmp/a|b %20.pdf"));
        // Old unescaped entries still parse.
        let old = "pdfnotes-workspace v1\nfocused 0\nsplit 0\nsidebar 1\ndoc /tmp/plain.pdf|pen|medium|#1a1a1a|#ffe04d|35|whole|rectangle\n";
        let decoded = decode(old).unwrap();
        assert_eq!(decoded.documents[0].path, PathBuf::from("/tmp/plain.pdf"));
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
            ..WorkspacePrefs::default()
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
            ..WorkspacePrefs::default()
        };
        let decoded = decode(&encode(&prefs)).unwrap();
        assert_eq!(decoded.toolbar_position, ToolbarPosition::Bottom);
    }

    #[test]
    fn recent_and_folder_roundtrip_and_default_when_missing() {
        let prefs = WorkspacePrefs {
            tabs: vec![PathBuf::from("/tmp/a.pdf")],
            focused: 0,
            split: false,
            sidebar_open: true,
            recent: vec![
                PathBuf::from("/tmp/a.pdf"),
                PathBuf::from("/tmp/with space.pdf"),
            ],
            folder: Some(PathBuf::from("/tmp/Documents")),
            ..WorkspacePrefs::default()
        };
        let decoded = decode(&encode(&prefs)).unwrap();
        assert_eq!(decoded.recent, prefs.recent);
        assert_eq!(decoded.folder, prefs.folder);

        // Workspace files from older versions have neither key.
        let old = "pdfnotes-workspace v1\nfocused 0\nsplit 0\nsidebar 1\ntab /tmp/a.pdf\n";
        let decoded = decode(old).unwrap();
        assert!(decoded.recent.is_empty());
        assert_eq!(decoded.folder, None);
    }

    #[test]
    fn old_prefs_default_to_top() {
        let text = "pdfnotes-workspace v1\nfocused 0\nsplit 0\nsidebar 1\ntab /tmp/a.pdf\n";
        assert_eq!(decode(text).unwrap().toolbar_position, ToolbarPosition::Top);
    }
}
