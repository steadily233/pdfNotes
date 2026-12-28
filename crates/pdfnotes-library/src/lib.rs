//! Recent documents (MRU) and PDF folder listings for the pdfnotes shells.
//!
//! This crate is pure, portable logic (standard library only, no UI and no
//! PDF dependencies): the desktop file sidebar and the future mobile shells
//! decide *what* paths to remember or list; how they are persisted or
//! displayed (SF Symbols, Compose rows) stays in the shell.
//!
//! No document data lives here: a PDF is still the only document format, and
//! the entries are just paths the user opened before.

use std::fs;
use std::path::{Path, PathBuf};

/// Maximum number of remembered recent documents.
pub const MAX_RECENT: usize = 8;
/// Header line of the persisted recent-documents format.
const HEADER: &str = "pdfnotes-recent v1";

/// A most-recently-used list of document paths (newest first, deduplicated).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Recent {
    entries: Vec<PathBuf>,
}

impl Recent {
    /// Creates a list holding at most [`MAX_RECENT`] entries.
    pub fn new(entries: Vec<PathBuf>) -> Self {
        let mut recent = Self::default();
        for path in entries {
            recent.touch(path);
        }
        recent
    }

    /// Marks `path` as the most recently used document, moving it to the
    /// front if it was already listed and dropping the oldest entries beyond
    /// [`MAX_RECENT`].
    pub fn touch(&mut self, path: PathBuf) {
        self.entries.retain(|existing| existing != &path);
        self.entries.insert(0, path);
        self.entries.truncate(MAX_RECENT);
    }

    /// The remembered paths, newest first.
    pub fn entries(&self) -> &[PathBuf] {
        &self.entries
    }

    /// Number of remembered paths.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is remembered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Removes `path`; returns whether it was listed.
    pub fn remove(&mut self, path: &Path) -> bool {
        let before = self.entries.len();
        self.entries.retain(|existing| existing != path);
        before != self.entries.len()
    }

    /// Keeps only the entries for which `keep` returns `true` (e.g. files that
    /// still exist on disk).
    pub fn prune(&mut self, keep: impl FnMut(&PathBuf) -> bool) {
        self.entries.retain(keep);
    }

    /// Serializes the list as a line-based text format (one path per line,
    /// control characters percent-escaped).
    pub fn encode(&self) -> String {
        let mut out = String::new();
        out.push_str(HEADER);
        out.push('\n');
        for path in &self.entries {
            out.push_str(&escape_line(&path.display().to_string()));
            out.push('\n');
        }
        out
    }

    /// Parses the text produced by [`Recent::encode`]. Returns `None` when the
    /// header is missing or unknown; empty lines and duplicates are ignored.
    pub fn decode(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()? != HEADER {
            return None;
        }
        let mut recent = Self::default();
        for line in lines {
            if !line.is_empty() {
                recent.touch(PathBuf::from(unescape_line(line)));
            }
        }
        Some(recent)
    }
}

/// Kind of one folder entry shown in a file browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    /// A subfolder (navigable).
    Folder,
    /// A PDF document (openable).
    Pdf,
    /// Any other file (listed when `include_other` is set).
    Other,
}

/// The entries of one folder, already sorted for display.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FolderListing {
    /// `(name, kind)` pairs: folders first, then PDFs, then other files, each
    /// group sorted case-insensitively by name.
    pub entries: Vec<(String, EntryKind)>,
    /// Number of PDF documents in the folder.
    pub pdf_count: usize,
}

/// Lists the entries of `folder`, hiding dot-files (and dot-folders), with
/// folders and PDFs shown and other files only when `include_other` is set.
/// Fails when the folder cannot be read.
pub fn list_folder_filtered(folder: &Path, include_other: bool) -> std::io::Result<FolderListing> {
    let mut listing = FolderListing::default();
    for entry in fs::read_dir(folder)? {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let kind = if file_type.is_dir() {
            EntryKind::Folder
        } else if name.to_ascii_lowercase().ends_with(".pdf") {
            listing.pdf_count += 1;
            EntryKind::Pdf
        } else if include_other {
            EntryKind::Other
        } else {
            continue;
        };
        listing.entries.push((name, kind));
    }
    listing
        .entries
        .sort_by(|(a_name, a_kind), (b_name, b_kind)| {
            kind_rank(*a_kind)
                .cmp(&kind_rank(*b_kind))
                .then_with(|| a_name.to_lowercase().cmp(&b_name.to_lowercase()))
                .then_with(|| a_name.cmp(b_name))
        });
    Ok(listing)
}

/// Lists folders, PDFs and other files of `folder` (hidden entries skipped).
pub fn list_folder(folder: &Path) -> std::io::Result<FolderListing> {
    list_folder_filtered(folder, true)
}

/// Lists only the PDF documents of `folder` (hidden entries skipped; no
/// folders, no other files).
pub fn list_pdfs(folder: &Path) -> std::io::Result<FolderListing> {
    let mut listing = list_folder_filtered(folder, false)?;
    listing.entries.retain(|(_, kind)| *kind == EntryKind::Pdf);
    Ok(listing)
}

fn kind_rank(kind: EntryKind) -> u8 {
    match kind {
        EntryKind::Folder => 0,
        EntryKind::Pdf => 1,
        EntryKind::Other => 2,
    }
}

/// Escapes control characters (`%XX`) so a path stays on one line.
fn escape_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            let mut buf = [0u8; 4];
            for byte in ch.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Reverses [`escape_line`]; invalid escapes are kept literally.
fn unescape_line(text: &str) -> String {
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

/// The folder shown initially by a file browser: the folder of the focused
/// document when there is one, otherwise the user's home directory.
pub fn default_folder(focused_document: Option<&Path>) -> PathBuf {
    if let Some(parent) = focused_document.and_then(Path::parent)
        && !parent.as_os_str().is_empty()
    {
        return parent.to_path_buf();
    }
    home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// The user's home directory from the environment (`HOME`, Windows `USERPROFILE`).
pub fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}
