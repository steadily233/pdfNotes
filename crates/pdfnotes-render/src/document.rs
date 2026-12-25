use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{InterpreterSettings, RenderContent};
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{PixmapSettings, RenderCache, RenderSettings, render, render_into};
use pdfnotes_core::{Error, PageSize, PixelSize, RenderSpec, RenderedPage, Result, TextLine};

use crate::region::PageRegion;
use crate::text::collect_text_lines;

/// An opened PDF document that can report page metadata and rasterize pages.
///
/// `PdfDocument` is `Send + Sync`; it can be shared across threads (for
/// example between a UI thread and a background render thread). Every
/// `render_page` call creates its own scratch cache, so concurrent renders do
/// not contend on shared mutable state.
pub struct PdfDocument {
    pdf: Pdf,
    /// Extracted text lines per page, computed lazily on first use.
    text_cache: Mutex<HashMap<usize, Arc<[TextLine]>>>,
}

impl PdfDocument {
    /// Opens a PDF from its raw bytes.
    ///
    /// The bytes are copied into an `Arc` internally, so the caller's buffer
    /// can be dropped after this call. To avoid the copy when the caller
    /// already has an `Arc`, use [`PdfDocument::open_shared`].
    pub fn open(bytes: Vec<u8>) -> Result<Self> {
        Self::open_shared(Arc::new(bytes))
    }

    /// Opens a PDF from bytes shared with other components (the session holds
    /// one copy of the document bytes for the renderer, the annotation writer
    /// and itself).
    ///
    /// The buffer is shared with hayro (`PdfData` accepts an `Arc` directly),
    /// so no byte copy is made.
    pub fn open_shared(bytes: Arc<Vec<u8>>) -> Result<Self> {
        let pdf = Pdf::new(bytes).map_err(|err| Error::InvalidPdf(err.to_string()))?;
        Ok(Self {
            pdf,
            text_cache: Mutex::new(HashMap::new()),
        })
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

    /// Rasterizes only `region` of a page (page content only, like
    /// [`PdfDocument::render_page_content`], white background) at the full
    /// resolution of `spec`.
    ///
    /// This is the viewport-tile path for deep zoom: a full A4 page cannot be
    /// rasterized at high dpi because of the pixel budget
    /// ([`pdfnotes_core::MAX_PIXELS`]), but the visible part of the page can.
    /// The region is clamped to the page and snapped to the pixel grid of a
    /// full-page raster at `spec` — see [`PageRegion::pixel_bounds`]; the
    /// returned image has exactly that size and its top-left pixel corresponds
    /// to page point `(x0 / spec.scale(), y0 / spec.scale())`.
    ///
    /// Returns `Error::InvalidSpec` when the region has no area inside the page
    /// or its pixel size exceeds the pixel limits.
    pub fn render_page_region(
        &self,
        page: usize,
        spec: RenderSpec,
        region: PageRegion,
    ) -> Result<RenderedPage> {
        let page_ref = self.page(page)?;
        let page_size = self.page_size(page)?;
        let (x0, y0, x1, y1) = region
            .pixel_bounds(page_size, spec)
            .ok_or_else(|| Error::InvalidSpec(format!("empty page region {region:?}")))?;
        let size = PixelSize::new(x1 - x0, y1 - y0)?;

        let cache = RenderCache::new();
        let interpreter_settings = InterpreterSettings {
            render_content: RenderContent::PAGE,
            ..InterpreterSettings::default()
        };
        let render_settings = RenderSettings::default();
        let mut ctx = RenderContext::new(size.width() as u16, size.height() as u16);
        let transform = Affine::translate((-f64::from(x0), -f64::from(y0)))
            * Affine::scale(f64::from(spec.scale()))
            * page_ref.initial_transform(true).to_kurbo();
        render_into(
            page_ref,
            &cache,
            &interpreter_settings,
            &render_settings,
            &mut ctx,
            transform,
        );
        ctx.flush();

        let mut pixmap = hayro::vello_cpu::Pixmap::new(size.width() as u16, size.height() as u16);
        ctx.render_with(
            &mut pixmap,
            &mut Resources::default(),
            RasterizerSettings {
                target_init: TargetInit::Clear(WHITE),
                ..Default::default()
            },
        );
        let rgba = pixmap.take_rgba8(hayro::vello_cpu::peniko::ImageAlphaType::Alpha);
        RenderedPage::new(size, rgba)
    }

    /// Pixel bounds `(x0, y0, x1, y1)` that [`PdfDocument::render_page_region`]
    /// renders for `region`, in the pixel grid of a full-page raster at `spec`.
    pub fn region_pixel_bounds(
        &self,
        page: usize,
        spec: RenderSpec,
        region: PageRegion,
    ) -> Result<(u32, u32, u32, u32)> {
        let page_size = self.page_size(page)?;
        region
            .pixel_bounds(page_size, spec)
            .ok_or_else(|| Error::InvalidSpec(format!("empty page region {region:?}")))
    }

    /// Text lines on a page, in page points (top-left origin, y down) and in
    /// the displayed page orientation, ordered top to bottom and then left to
    /// right.
    ///
    /// The lines are extracted from the page's actual text operators (via the
    /// PDF interpreter's glyph runs): several glyphs with overlapping vertical
    /// ranges and only small horizontal gaps form one line; a wide gap (e.g.
    /// between table columns) starts a new box. The box spans the advance and
    /// inked extent of the glyphs. Scanned pages (images, no text operators)
    /// yield an empty list.
    ///
    /// The result is cached per page; calling this for the same page again
    /// returns a copy of the cached list.
    pub fn text_lines(&self, page: usize) -> Result<Vec<TextLine>> {
        if let Some(cached) = self
            .text_cache
            .lock()
            .ok()
            .and_then(|cache| cache.get(&page).cloned())
        {
            return Ok(cached.to_vec());
        }
        let page_ref = self.page(page)?;
        let lines = collect_text_lines(page_ref)?;
        let shared: Arc<[TextLine]> = Arc::from(lines);
        if let Ok(mut cache) = self.text_cache.lock() {
            cache.insert(page, Arc::clone(&shared));
        }
        Ok(shared.to_vec())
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
