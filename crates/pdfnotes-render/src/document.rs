use hayro::hayro_interpret::{InterpreterSettings, RenderContent};
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::page::Page;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use pdfnotes_core::{Error, PageSize, PixelSize, RenderSpec, RenderedPage, Result};

/// An opened PDF document that can report page metadata and rasterize pages.
///
/// `PdfDocument` is `Send + Sync`; it can be shared across threads (for
/// example between a UI thread and a background render thread). Every
/// `render_page` call creates its own scratch cache, so concurrent renders do
/// not contend on shared mutable state.
pub struct PdfDocument {
    pdf: Pdf,
}

impl PdfDocument {
    /// Opens a PDF from its raw bytes.
    ///
    /// The bytes are copied into an `Arc` internally, so the caller's buffer
    /// can be dropped after this call.
    pub fn open(bytes: Vec<u8>) -> Result<Self> {
        let pdf = Pdf::new(bytes).map_err(|err| Error::InvalidPdf(err.to_string()))?;
        Ok(Self { pdf })
    }

    /// Number of pages in the document.
    pub fn page_count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// Physical size of a page in PDF points, rotated as displayed.
    pub fn page_size(&self, page: usize) -> Result<PageSize> {
        let dimensions = self.page(page)?.render_dimensions();
        PageSize::new(dimensions.0, dimensions.1)
    }

    /// Rasterizes a page into straight RGBA8 pixels, white background,
    /// including annotation appearance streams.
    pub fn render_page(&self, page: usize, spec: RenderSpec) -> Result<RenderedPage> {
        self.render_page_inner(page, spec, true)
    }

    /// Rasterizes a page like [`PdfDocument::render_page`], but paints only the
    /// page's own content and skips annotation appearance streams.
    ///
    /// Used by the editor: ink annotations are edited as an editable layer in
    /// the canvas and painted on top of the page, so rendering them into the
    /// page background as well would draw them twice and make erased ink look
    /// "burned into" the page.
    pub fn render_page_content(&self, page: usize, spec: RenderSpec) -> Result<RenderedPage> {
        self.render_page_inner(page, spec, false)
    }

    fn render_page_inner(
        &self,
        page: usize,
        spec: RenderSpec,
        render_annotations: bool,
    ) -> Result<RenderedPage> {
        let page_ref = self.page(page)?;
        let page_size = self.page_size(page)?;
        let expected = spec.pixel_size(page_size)?;

        let cache = RenderCache::new();
        let interpreter_settings = InterpreterSettings {
            render_content: if render_annotations {
                RenderContent::all()
            } else {
                RenderContent::PAGE
            },
            ..InterpreterSettings::default()
        };
        let render_settings = RenderSettings::default();
        let pixmap_settings = PixmapSettings {
            x_scale: spec.scale(),
            y_scale: spec.scale(),
            bg_color: WHITE,
        };
        let pixmap = render(
            page_ref,
            &cache,
            &interpreter_settings,
            &render_settings,
            &pixmap_settings,
        );

        let size = PixelSize::new(u32::from(pixmap.width()), u32::from(pixmap.height()))?;
        if size != expected {
            return Err(Error::Render(format!(
                "rasterizer produced {} x {} px, expected {} x {} px",
                size.width(),
                size.height(),
                expected.width(),
                expected.height()
            )));
        }

        let rgba = pixmap.take_rgba8(hayro::vello_cpu::peniko::ImageAlphaType::Alpha);
        RenderedPage::new(size, rgba)
    }

    fn page(&self, index: usize) -> Result<&Page<'_>> {
        self.pdf.pages().get(index).ok_or(Error::PageOutOfRange {
            requested: index,
            count: self.page_count(),
        })
    }
}

impl std::fmt::Debug for PdfDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PdfDocument")
            .field("page_count", &self.page_count())
            .finish()
    }
}
