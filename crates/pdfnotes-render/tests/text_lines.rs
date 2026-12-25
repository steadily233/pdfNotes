//! Behavioural tests for text line extraction (`PdfDocument::text_lines`).

use pdfnotes_core::{Error, PageSize, TextLine};
use pdfnotes_render::PdfDocument;

/// Builds a minimal PDF with a standard Helvetica font resource and the given
/// page content stream (width/height in points).
fn text_pdf(width: f32, height: f32, content: &str) -> Vec<u8> {
    let mut objects: Vec<(u32, Vec<u8>)> = Vec::new();
    objects.push((1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()));
    objects.push((2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()));
    objects.push((
        3,
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] \
             /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>"
        )
        .into_bytes(),
    ));
    let mut stream = Vec::new();
    stream.extend_from_slice(format!("<< /Length {} >>\nstream\n", content.len()).as_bytes());
    stream.extend_from_slice(content.as_bytes());
    stream.extend_from_slice(b"\nendstream");
    objects.push((4, stream));
    objects.push((
        5,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_vec(),
    ));

    let total = objects.len() + 1;
    let mut out = Vec::new();
    out.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets = vec![0usize; total];
    for (number, body) in &objects {
        offsets[*number as usize] = out.len();
        out.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {total}\n0000000000 65535 f \n").as_bytes());
    for offset in &offsets[1..] {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {total} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    out
}

fn open(content: &str) -> PdfDocument {
    PdfDocument::open(text_pdf(595.0, 842.0, content)).expect("fixture must open")
}

#[test]
fn text_lines_are_extracted_from_the_page_content() {
    // Two lines of 12 pt Helvetica at PDF baselines y=720 and y=700
    // (page top-left y = 842 - 720 = 122 and 842 - 700 = 142).
    let doc = open(
        "BT /F1 12 Tf 72 720 Td (Hello World) Tj ET\n\
         BT /F1 12 Tf 72 700 Td (Second line here) Tj ET\n",
    );
    let lines = doc.text_lines(0).expect("text extraction works");
    assert_eq!(lines.len(), 2, "{lines:?}");

    let first = lines[0];
    assert!((first.x0 - 72.0).abs() < 1.0, "{first:?}");
    assert!((first.x1 - 134.0).abs() < 2.0, "{first:?}");
    // 12 pt cap height above the baseline at 122.
    assert!(first.y0 < 115.0 && first.y0 > 112.0, "{first:?}");
    assert!((first.y1 - 122.2).abs() < 1.0, "{first:?}");

    let second = lines[1];
    assert!((second.x0 - 72.0).abs() < 1.0, "{second:?}");
    assert!((second.x1 - 162.0).abs() < 2.0, "{second:?}");
    assert!((second.y0 - 133.0).abs() < 1.5, "{second:?}");
    assert!((second.y1 - 142.3).abs() < 1.0, "{second:?}");

    // Lines are ordered top to bottom.
    assert!(first.y0 < second.y0);
}

#[test]
fn separate_lines_get_separate_boxes() {
    let doc = open(
        "BT /F1 12 Tf 72 600 Td (Top) Tj ET\n\
         BT /F1 12 Tf 300 400 Td (Middle) Tj ET\n\
         BT /F1 12 Tf 72 200 Td (Bottom) Tj ET\n",
    );
    let lines = doc.text_lines(0).unwrap();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines[0].x1 < lines[1].x0 + 20.0);
    assert!(lines[0].y1 < lines[1].y0);
    assert!(lines[1].y1 < lines[2].y0);
}

#[test]
fn blank_pages_have_no_text_lines() {
    let doc = open("");
    assert!(doc.text_lines(0).unwrap().is_empty());
}

#[test]
fn wide_horizontal_gaps_start_a_new_box() {
    // Two text runs on the same baseline, far apart (like table columns).
    let doc = open(
        "BT /F1 12 Tf 72 720 Td (Left) Tj ET\n\
         BT /F1 12 Tf 320 720 Td (Right) Tj ET\n",
    );
    let lines = doc.text_lines(0).unwrap();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].x1 < 120.0, "{lines:?}");
    assert!(lines[1].x0 > 300.0, "{lines:?}");
}

#[test]
fn text_lines_are_cached_and_stable_across_calls() {
    let doc = open("BT /F1 12 Tf 72 720 Td (Hello World) Tj ET");
    let first = doc.text_lines(0).unwrap();
    let second = doc.text_lines(0).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.len(), 1);
}

#[test]
fn content_stream_graphics_are_not_text() {
    let doc = open("1 0 0 rg 0 0 100 100 re f");
    assert!(doc.text_lines(0).unwrap().is_empty());
}

#[test]
fn text_lines_reject_out_of_range_pages() {
    let doc = open("BT /F1 12 Tf 72 720 Td (Hello) Tj ET");
    let err = doc.text_lines(5).unwrap_err();
    assert!(
        matches!(
            err,
            Error::PageOutOfRange {
                requested: 5,
                count: 1
            }
        ),
        "{err}"
    );
}

#[test]
fn text_lines_follow_page_rotation() {
    // A rotated page: the extracted boxes must be in the displayed (rotated)
    // page coordinates (width 842, height 595), not the unrotated ones.
    let mut pdf = text_pdf(595.0, 842.0, "BT /F1 12 Tf 72 720 Td (Rotated) Tj ET");
    // Patch the /Rotate value into the page object.
    let marker = b"/MediaBox [0 0 595 842]";
    let pos = pdf
        .windows(marker.len())
        .position(|w| w == marker)
        .expect("media box present");
    let insert_at = pos + marker.len();
    let insertion = b" /Rotate 90";
    pdf.splice(insert_at..insert_at, insertion.iter().copied());
    let doc = PdfDocument::open(pdf).expect("rotated fixture must open");
    assert_eq!(
        doc.page_size(0).unwrap(),
        PageSize::new(842.0, 595.0).unwrap()
    );
    let lines = doc.text_lines(0).unwrap();
    assert!(!lines.is_empty(), "rotated text must be found");
    for line in &lines {
        assert!(line.x0 >= 0.0 && line.x1 <= 842.0, "{line:?}");
        assert!(line.y0 >= 0.0 && line.y1 <= 595.0, "{line:?}");
    }
    let bbox = lines.iter().fold(None::<TextLine>, |acc, line| {
        Some(match acc {
            None => *line,
            Some(a) => TextLine::new(
                a.x0.min(line.x0),
                a.y0.min(line.y0),
                a.x1.max(line.x1),
                a.y1.max(line.y1),
            ),
        })
    });
    // The text that was at PDF y=720 (near the top) is now a vertical run
    // around x ~= 720, y ~= 73..113 on the rotated page.
    let bbox = bbox.unwrap();
    assert!((bbox.x0 - 720.0).abs() < 2.0, "{bbox:?}");
    assert!((bbox.y0 - 73.0).abs() < 2.0, "{bbox:?}");
    assert!((bbox.y1 - 113.0).abs() < 2.0, "{bbox:?}");
}
