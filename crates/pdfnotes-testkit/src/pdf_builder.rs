use std::io::Write as _;

/// Clockwise page rotation, as stored in the PDF `/Rotate` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rotation {
    /// Upright (0 degrees).
    #[default]
    None,
    /// 90 degrees clockwise.
    Clockwise90,
    /// 180 degrees.
    Clockwise180,
    /// 270 degrees clockwise.
    Clockwise270,
}

impl Rotation {
    /// Rotation in degrees clockwise.
    pub const fn degrees(self) -> u16 {
        match self {
            Self::None => 0,
            Self::Clockwise90 => 90,
            Self::Clockwise180 => 180,
            Self::Clockwise270 => 270,
        }
    }
}

/// Description of one page in a generated fixture.
#[derive(Debug, Clone, PartialEq)]
pub struct PageSpec {
    width_pt: f32,
    height_pt: f32,
    rotation: Rotation,
    content: String,
}

impl PageSpec {
    /// A page with the given size and an empty content stream.
    pub fn blank(width_pt: f32, height_pt: f32) -> Self {
        Self {
            width_pt,
            height_pt,
            rotation: Rotation::None,
            content: String::new(),
        }
    }

    /// A page with the given size and a raw PDF content stream.
    pub fn with_content(width_pt: f32, height_pt: f32, content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            ..Self::blank(width_pt, height_pt)
        }
    }

    /// Applies a clockwise rotation to the page.
    #[must_use]
    pub const fn rotate(mut self, rotation: Rotation) -> Self {
        self.rotation = rotation;
        self
    }
}

/// Builds a minimal, spec-conformant PDF 1.7 document with a classic xref table.
///
/// Object numbers: 1 = catalog, 2 = page tree, then for every page `i`
/// (zero-based) object `3 + 2i` = page and `4 + 2i` = its content stream.
#[derive(Debug, Default, Clone)]
pub struct PdfBuilder {
    pages: Vec<PageSpec>,
}

impl PdfBuilder {
    /// Creates an empty builder. A document without pages gets one blank
    /// A4-sized page so the result is always a valid PDF.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a page.
    #[must_use]
    pub fn page(mut self, page: PageSpec) -> Self {
        self.pages.push(page);
        self
    }

    /// Serializes the document.
    pub fn build(&self) -> Vec<u8> {
        let pages = if self.pages.is_empty() {
            vec![PageSpec::blank(595.0, 842.0)]
        } else {
            self.pages.clone()
        };

        let mut objects: Vec<(u32, Vec<u8>)> = Vec::with_capacity(2 + pages.len() * 2);
        objects.push((1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()));

        let kids = (0..pages.len())
            .map(|i| format!("{} 0 R", 3 + 2 * i))
            .collect::<Vec<_>>()
            .join(" ");
        objects.push((
            2,
            format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()).into_bytes(),
        ));

        for (i, page) in pages.iter().enumerate() {
            let page_no = (3 + 2 * i) as u32;
            let content_no = page_no + 1;

            objects.push((
                page_no,
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Rotate {} \
                     /Resources << >> /Contents {content_no} 0 R >>",
                    format_number(page.width_pt),
                    format_number(page.height_pt),
                    page.rotation.degrees()
                )
                .into_bytes(),
            ));

            let mut stream = Vec::new();
            let _ = write!(stream, "<< /Length {} >>\nstream\n", page.content.len());
            stream.extend_from_slice(page.content.as_bytes());
            stream.extend_from_slice(b"\nendstream");
            objects.push((content_no, stream));
        }

        let total_objects = 1 + objects.len();
        let mut out = Vec::new();
        out.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");

        let mut offsets = vec![0usize; total_objects];
        for (number, body) in &objects {
            offsets[*number as usize] = out.len();
            let _ = writeln!(out, "{number} 0 obj");
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }

        let xref_offset = out.len();
        let _ = write!(out, "xref\n0 {total_objects}\n");
        out.extend_from_slice(b"0000000000 65535 f \n");
        for offset in &offsets[1..] {
            let _ = writeln!(out, "{offset:010} 00000 n ");
        }
        let _ = write!(
            out,
            "trailer\n<< /Size {total_objects} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n"
        );

        out
    }
}

/// Formats a number the way PDF expects: plain integers without a decimal point.
fn format_number(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}
