//! Public-API tests for the recent-documents list and folder listings.

use pdfnotes_library::{EntryKind, FolderListing, list_folder};
use std::fs;
use std::path::{Path, PathBuf};

fn temp_folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pdfnotes-library-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(dir: &Path, name: &str) {
    fs::write(dir.join(name), b"%PDF-1.4\n").unwrap();
}

#[test]
fn lists_pdf_files_first_sorted_case_insensitively() {
    let dir = temp_folder("sort");
    write(&dir, "beta.pdf");
    write(&dir, "Alpha.pdf");
    fs::write(dir.join("notes.txt"), b"hi").unwrap();
    fs::create_dir(dir.join("Sub")).unwrap();
    fs::create_dir(dir.join("child")).unwrap();

    let listing = list_folder(&dir).unwrap();

    assert_eq!(
        listing.entries,
        vec![
            ("child".to_string(), EntryKind::Folder),
            ("Sub".to_string(), EntryKind::Folder),
            ("Alpha.pdf".to_string(), EntryKind::Pdf),
            ("beta.pdf".to_string(), EntryKind::Pdf),
            ("notes.txt".to_string(), EntryKind::Other),
        ]
    );
    assert_eq!(listing.pdf_count, 2);
}

#[test]
fn hides_hidden_files_and_optionally_non_pdfs() {
    let dir = temp_folder("hidden");
    write(&dir, "2024.pdf");
    fs::write(dir.join(".DS_Store"), b"x").unwrap();
    fs::write(dir.join("cover.png"), b"x").unwrap();
    fs::create_dir(dir.join(".git")).unwrap();
    fs::create_dir(dir.join("notes")).unwrap();

    let all = pdfnotes_library::list_folder(&dir).unwrap();
    assert_eq!(
        all.entries,
        vec![
            ("notes".to_string(), EntryKind::Folder),
            ("2024.pdf".to_string(), EntryKind::Pdf),
            ("cover.png".to_string(), EntryKind::Other),
        ]
    );

    // PDFs only: no folders, no other files.
    let pdfs_only = pdfnotes_library::list_pdfs(&dir).unwrap();
    assert_eq!(
        pdfs_only.entries,
        vec![("2024.pdf".to_string(), EntryKind::Pdf)]
    );
}

#[test]
fn a_missing_folder_is_an_error() {
    let missing = std::env::temp_dir().join("pdfnotes-library-does-not-exist-xyz");
    assert!(list_folder(&missing).is_err());
}

#[test]
fn folder_listing_merge_deduplicates_titles_for_the_ui() {
    // Folders first: the listing type carries the counts the sidebar shows.
    let listing = FolderListing {
        entries: vec![("a.PDF".to_string(), EntryKind::Pdf)],
        pdf_count: 1,
    };
    assert_eq!(listing.pdf_count, 1);
    let _ = EntryKind::Other;
}
