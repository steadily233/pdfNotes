//! Public-API tests for the recent-documents list and folder listings.

use pdfnotes_library::Recent;
use std::path::PathBuf;

fn p(path: &str) -> PathBuf {
    PathBuf::from(path)
}

#[test]
fn touch_puts_the_most_recent_first_and_deduplicates() {
    let mut recent = Recent::default();
    recent.touch(p("/tmp/a.pdf"));
    recent.touch(p("/tmp/b.pdf"));
    recent.touch(p("/tmp/a.pdf"));

    assert_eq!(recent.entries(), &[p("/tmp/a.pdf"), p("/tmp/b.pdf")]);
}

#[test]
fn touch_keeps_at_most_the_limit_most_recent() {
    let mut recent = Recent::default();
    for index in 0..12u32 {
        recent.touch(p(&format!("/tmp/{index}.pdf")));
    }

    assert_eq!(recent.len(), 8);
    assert_eq!(recent.entries().first(), Some(&p("/tmp/11.pdf")));
    assert_eq!(recent.entries().last(), Some(&p("/tmp/4.pdf")));
}

#[test]
fn remove_drops_one_entry() {
    let mut recent = Recent::default();
    recent.touch(p("/tmp/a.pdf"));
    recent.touch(p("/tmp/b.pdf"));

    assert!(recent.remove(&p("/tmp/a.pdf")));
    assert!(!recent.remove(&p("/tmp/a.pdf")));
    assert_eq!(recent.entries(), &[p("/tmp/b.pdf")]);
}

#[test]
fn prune_drops_entries_the_filter_rejects() {
    let mut recent = Recent::default();
    recent.touch(p("/tmp/a.pdf"));
    recent.touch(p("/tmp/b.pdf"));
    recent.touch(p("/tmp/c.pdf"));

    recent.prune(|path| path != &p("/tmp/b.pdf"));

    assert_eq!(recent.entries(), &[p("/tmp/c.pdf"), p("/tmp/a.pdf")]);
}

#[test]
fn encode_decode_roundtrip_with_spaces_and_unicode() {
    let mut recent = Recent::default();
    recent.touch(p("/Users/x/Notizbücher/Vorlesung 1 – Kapitel 2.pdf"));
    recent.touch(p("/tmp/plain.pdf"));
    recent.touch(p("/tmp/with\nnewline.pdf"));

    let encoded = recent.encode();
    let decoded = Recent::decode(&encoded).unwrap();

    // The header line is fixed; everything else survives a round trip.
    assert_eq!(encoded.lines().next(), Some("pdfnotes-recent v1"));
    assert_eq!(
        decoded.entries(),
        &[
            p("/Users/x/Notizbücher/Vorlesung 1 – Kapitel 2.pdf"),
            p("/tmp/plain.pdf"),
            p("/tmp/with\nnewline.pdf"),
        ]
    );
}

#[test]
fn decode_tolerates_garbage_and_unknown_headers() {
    assert_eq!(Recent::decode(""), None);
    assert_eq!(Recent::decode("other header\n/tmp/a.pdf\n"), None);
    let decoded = Recent::decode("pdfnotes-recent v1\n\n\n/tmp/a.pdf\n\n/tmp/a.pdf\n").unwrap();
    assert_eq!(decoded.entries(), &[p("/tmp/a.pdf")]);
}
