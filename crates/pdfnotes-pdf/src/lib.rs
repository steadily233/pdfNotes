//! PDF annotation writer and reader for pdfnotes.
//!
//! pdfnotes stores its ink annotations *inside* the PDF as native `/Ink`
//! annotations — no sidecar files. Every stroke becomes one annotation on its
//! page with:
//!
//! * `/InkList` — the stroke polyline in PDF page coordinates (bottom-left
//!   origin; [`pdfnotes_ink::Stroke`] uses top-left, so y is flipped on the
//!   way in and out),
//! * `/AP /N` — a Form XObject appearance stream that paints the variable-width
//!   ink ribbon, so viewers that do not know pdfnotes (Preview, Acrobat,
//!   Chrome, …) still show the handwriting,
//! * `/PieceInfo` — the private, lossless serialized stroke (id, kind, RGBA
//!   colour, width, points, pressures), which is what pdfnotes reads back,
//! * `/OC` — a reference to an optional content group ("pdfnotes Ink"), so
//!   viewers can toggle the annotation layer,
//! * `/Contents` — a short human-readable default appearance string.
//!
//! Two save modes are offered: [`AnnotatedPdf::save`] appends an incremental
//! update to the original bytes (fast, keeps the original untouched), and
//! [`AnnotatedPdf::save_compact`] rewrites the file from scratch (smaller,
//! drops stale revisions).
//!
//! The crate is pure Rust on top of [`lopdf`], contains no `unsafe` and no
//! platform-specific code.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use pdfnotes_core::{Error, PageSize, Result};
use pdfnotes_ink::{
    ImageElement, ImageFormat, InkPoint, Rgba8, Stroke, StrokeId, StrokeKind, StrokeStyle,
};

/// Application key used in the PDF `/PieceInfo` dictionary of ink annotations.
pub const APP_KEY: &str = "pdfnotes";
/// Marker key under `/PieceInfo /pdfnotes` that identifies pdfnotes ink data.
pub const PRIVATE_KEY: &str = "InkData";
/// Format version of the private stroke payload.
pub const FORMAT_VERSION: u64 = 1;
/// Name of the optional content layer the ink annotations are put on.
pub const LAYER_NAME: &str = "pdfnotes Ink";

const MIN_HIGHLIGHTER_ALPHA: f32 = 0.12;

/// Width of an A4 page in PDF points (210 mm) — default notebook size.
pub const A4_WIDTH_PT: f32 = 595.276;
/// Height of an A4 page in PDF points (297 mm) — default notebook size.
pub const A4_HEIGHT_PT: f32 = 841.89;
/// Distance between the lines of a grid page in PDF points (5 mm).
pub const GRID_STEP_PT: f32 = 14.173_228;
/// Stroke width of the grid lines in PDF points.
pub const GRID_LINE_WIDTH_PT: f32 = 0.4;
/// Distance between the lines of a ruled page in PDF points (8 mm).
pub const RULED_STEP_PT: f32 = 22.677_167;
/// Distance between the dots of a dotted page in PDF points (5 mm).
pub const DOT_STEP_PT: f32 = 14.173_228;
/// Radius of a dot on a dotted page in PDF points (0.45 pt ≈ 0.16 mm).
pub const DOT_RADIUS_PT: f32 = 0.45;
/// Distance between the grid lines of an isometric page in PDF points
/// (vertical spacing of the ±30° lines: 5 mm).
pub const ISOMETRIC_STEP_PT: f32 = 14.173_228;
/// Distance between the grid lines of a hexagonal page in PDF points (7 mm).
pub const HEX_STEP_PT: f32 = 19.842_52;

/// Template of a page inserted via [`AnnotatedPdf::insert_page_after`] or of
/// the pages of a new notebook ([`new_notebook`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageTemplate {
    /// Empty white page.
    Blank,
    /// White page with a light 5 mm square grid ("karriert").
    Grid,
    /// Ruled page: light 8 mm horizontal lines ("liniert").
    Ruled,
    /// Dot grid: small grey dots on a 5 mm lattice ("Punktkariert").
    Dotted,
    /// Isometric grid: light lines at ±30° to the horizontal on a 5 mm step
    /// ("isometrisch").
    Isometric,
    /// Hexagonal grid: light honeycomb (pointy-top hexagons) on a 7 mm step
    /// ("hexagonal").
    Hexagonal,
}

impl PageTemplate {
    /// Every template, in the order they are offered to the user.
    pub const ALL: [Self; 6] = [
        Self::Blank,
        Self::Grid,
        Self::Ruled,
        Self::Dotted,
        Self::Isometric,
        Self::Hexagonal,
    ];

    /// Short human-readable name of the template (English UI label).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Blank => "Blank",
            Self::Grid => "Grid",
            Self::Ruled => "Ruled",
            Self::Dotted => "Dotted",
            Self::Isometric => "Isometric",
            Self::Hexagonal => "Hexagonal",
        }
    }
}

/// One ink annotation read from (or written to) a PDF page.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfInk {
    /// Zero-based page index the annotation lives on.
    pub page: usize,
    /// The stroke, in pdfnotes page coordinates (top-left origin, y down).
    pub stroke: Stroke,
    /// Stroke id if the annotation was written by pdfnotes (or explicitly
    /// carries an id); `None` for foreign `/Ink` annotations.
    pub id: Option<StrokeId>,
}

/// An opened PDF that can carry pdfnotes ink annotations.
///
/// Wraps a [`lopdf::Document`] together with the original file bytes so an
/// incremental save can append an update to them.
pub struct AnnotatedPdf {
    /// The document bytes of the last saved revision, shared with the
    /// renderer/session (`Arc`) so one copy of a large PDF serves all of them.
    original: Arc<Vec<u8>>,
    doc: Document,
    /// Ids of objects added or modified since the last save: they form the
    /// next incremental update.
    changed: BTreeSet<ObjectId>,
    /// Minimal metadata (no objects!) of the last saved revision; used to
    /// build the next incremental update without re-parsing the file.
    save_state: Option<Document>,
    /// Cached pdfnotes-owned annotations currently in `doc` (object id + the
    /// stroke they represent), so `write_annotations` only rebuilds the
    /// annotations whose stroke actually changed.
    known_annotations: Option<Vec<(ObjectId, Stroke)>>,
    /// Cached pdfnotes-owned image annotations (object id + the image).
    known_images: Option<Vec<(ObjectId, ImageElement)>>,
    /// Object id of the ink layer's `/OCG`, resolved lazily.
    layer: Option<ObjectId>,
}

impl std::fmt::Debug for AnnotatedPdf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnnotatedPdf")
            .field("original_len", &self.original.len())
            .field("pages", &self.doc.get_pages().len())
            .finish()
    }
}

impl AnnotatedPdf {
    /// Opens a PDF from its raw bytes.
    ///
    /// Returns [`Error::InvalidPdf`] if the bytes cannot be parsed as a PDF.
    pub fn open(bytes: Vec<u8>) -> Result<Self> {
        Self::open_shared(Arc::new(bytes))
    }

    /// Opens a PDF from bytes shared with the renderer (`PdfDocument::open_shared`)
    /// and the session — no copy of the document bytes is made.
    pub fn open_shared(bytes: Arc<Vec<u8>>) -> Result<Self> {
        let doc = Document::load_mem(bytes.as_slice()).map_err(pdf_err)?;
        Ok(Self {
            original: bytes,
            doc,
            changed: BTreeSet::new(),
            save_state: None,
            known_annotations: None,
            known_images: None,
            layer: None,
        })
    }

    /// Number of pages in the document.
    pub fn page_count(&self) -> usize {
        self.doc.get_pages().len()
    }

    /// Physical size of a page in PDF points, **rotated as displayed** (like
    /// `pdfnotes_render::PdfDocument::page_size`), or `None` for an
    /// out-of-range index.
    ///
    /// Ink coordinates are in displayed space, so this is the page size the
    /// writer/reader use for the y-flip; the unrotated `/MediaBox` is used
    /// internally together with [`AnnotatedPdf::page_rotation`].
    pub fn page_size(&self, page: usize) -> Option<PageSize> {
        let page_id = self.page_object(page)?;
        let media_box = page_media_box(&self.doc, page_id);
        let (w, h) = (media_box[2] - media_box[0], media_box[3] - media_box[1]);
        let (w, h) = match page_rotation(&self.doc, page_id) {
            90 | 270 => (h, w),
            _ => (w, h),
        };
        PageSize::new(w, h).ok()
    }

    /// Clockwise `/Rotate` of a page in degrees (0, 90, 180 or 270), inherited
    /// through the page tree and normalised to a quarter turn.
    pub fn page_rotation(&self, page: usize) -> u16 {
        self.page_object(page)
            .map(|page_id| page_rotation(&self.doc, page_id))
            .unwrap_or(0)
    }

    /// Reads all `/Ink` annotations from the document, page by page and in the
    /// order they appear on each page.
    ///
    /// Annotations written by pdfnotes are decoded from their private payload;
    /// foreign `/Ink` annotations (third-party apps) are converted best-effort
    /// from `/InkList`, `/C` and `/BS /W`. Invalid payloads are skipped rather
    /// than failing the whole document.
    pub fn read_annotations(&self) -> Result<Vec<PdfInk>> {
        let pages: Vec<(u32, ObjectId)> = self.doc.get_pages().into_iter().collect();
        let mut result = Vec::new();
        for (number, page_id) in pages {
            let page = number.saturating_sub(1) as usize;
            let space = PageSpace::for_page(&self.doc, page_id);
            for annot in page_annots(&self.doc, page_id) {
                let Some(dict) = resolve_dict(&self.doc, &annot) else {
                    continue;
                };
                if !is_ink_dict(dict) {
                    continue;
                }
                if let Some(ink) = decode_annotation(&self.doc, page, space, dict) {
                    result.push(ink);
                }
            }
        }
        Ok(result)
    }

    /// Reads all ink annotations into `canvas`, replacing its content
    /// (see [`pdfnotes_ink::InkCanvas::replace_strokes`]).
    pub fn read_into_canvas(&self, canvas: &mut pdfnotes_ink::InkCanvas) -> Result<()> {
        let strokes = self
            .read_annotations()?
            .into_iter()
            .map(|ink| ink.stroke)
            .collect();
        canvas.replace_strokes(strokes);
        let images = self.read_images()?;
        canvas.replace_images(images);
        Ok(())
    }

    /// Replaces all pdfnotes ink annotations in the document with the given
    /// strokes.
    ///
    /// Foreign annotations on the same pages are left untouched. Strokes whose
    /// page is out of range are rejected with [`Error::PageOutOfRange`].
    /// Passing an empty list removes all pdfnotes ink annotations.
    pub fn write_annotations(&mut self, strokes: &[Stroke]) -> Result<()> {
        let page_count = self.page_count();
        if let Some(bad) = strokes.iter().find(|stroke| stroke.page >= page_count) {
            return Err(Error::PageOutOfRange {
                requested: bad.page,
                count: page_count,
            });
        }

        // Existing pdfnotes-owned annotations (cached after the first scan).
        let known = match self.known_annotations.take() {
            Some(known) => known,
            None => self.scan_known_annotations(),
        };
        let old_ids: std::collections::HashSet<ObjectId> =
            known.iter().map(|(id, _)| *id).collect();

        // Match provided strokes to existing annotations by content, so an
        // unchanged stroke keeps its annotation object: later saves only write
        // the annotations that actually changed.
        let mut by_hash: std::collections::HashMap<u64, Vec<usize>> =
            std::collections::HashMap::new();
        for (index, (_, existing)) in known.iter().enumerate() {
            by_hash
                .entry(stroke_hash(existing))
                .or_default()
                .push(index);
        }
        let mut used = vec![false; known.len()];
        let mut annotation_for_stroke: Vec<ObjectId> = Vec::with_capacity(strokes.len());
        let mut new_indices: Vec<usize> = Vec::new();
        for (index, stroke) in strokes.iter().enumerate() {
            let matched = by_hash.get(&stroke_hash(stroke)).and_then(|candidates| {
                candidates
                    .iter()
                    .copied()
                    .find(|&candidate| !used[candidate] && known[candidate].1 == *stroke)
            });
            if let Some(candidate) = matched {
                used[candidate] = true;
                annotation_for_stroke.push(known[candidate].0);
            } else {
                new_indices.push(index);
                annotation_for_stroke.push((0, 0)); // filled below
            }
        }

        // Page object ids in document order (needed for the per-page
        // coordinate mapping and the /Annots rewrite below).
        let page_ids: Vec<ObjectId> = self.doc.get_pages().into_values().collect();

        // Build annotations only for new or changed strokes.
        if !new_indices.is_empty() {
            let layer = self.ensure_layer()?;
            let before_max = self.doc.max_id;
            for index in new_indices {
                let stroke = &strokes[index];
                if stroke.page >= page_count {
                    return Err(Error::PageOutOfRange {
                        requested: stroke.page,
                        count: page_count,
                    });
                }
                let page_id = page_ids[stroke.page];
                let space = PageSpace::for_page(&self.doc, page_id);
                let id = build_annotation(&mut self.doc, stroke, space, layer, index);
                annotation_for_stroke[index] = id;
            }
            self.mark_new_objects_since(before_max);
        }

        // Rewrite the /Annots array only on pages whose annotation list changed.
        for (page_index, page_id) in page_ids.iter().enumerate() {
            let current = page_annots(&self.doc, *page_id);
            let mut desired: Vec<Object> = current
                .iter()
                .filter(|annot| {
                    annot
                        .as_reference()
                        .ok()
                        .is_none_or(|id| !old_ids.contains(&id))
                })
                .cloned()
                .collect();
            for (stroke, id) in strokes.iter().zip(&annotation_for_stroke) {
                if stroke.page == page_index {
                    desired.push(Object::Reference(*id));
                }
            }
            if desired != current {
                write_page_annots(&mut self.doc, *page_id, desired)?;
                self.changed.insert(*page_id);
            }
        }

        // Remove annotations whose strokes disappeared. The old objects stay
        // in earlier revisions (unreferenced) — a later compact save drops them.
        for (index, (id, _)) in known.iter().enumerate() {
            if !used[index] {
                self.doc.delete_object(*id);
            }
        }

        self.known_annotations = Some(
            strokes
                .iter()
                .cloned()
                .zip(annotation_for_stroke)
                .map(|(stroke, id)| (id, stroke))
                .collect(),
        );
        Ok(())
    }

    /// Scans the document for pdfnotes-owned annotations and decodes their
    /// strokes (used lazily by [`AnnotatedPdf::write_annotations`]).
    fn scan_known_annotations(&self) -> Vec<(ObjectId, Stroke)> {
        let mut result = Vec::new();
        let pages: Vec<(u32, ObjectId)> = self.doc.get_pages().into_iter().collect();
        for (number, page_id) in pages {
            let page = number.saturating_sub(1) as usize;
            let space = PageSpace::for_page(&self.doc, page_id);
            for annot in page_annots(&self.doc, page_id) {
                let Ok(id) = annot.as_reference() else {
                    continue;
                };
                let Some(dict) = resolve_dict(&self.doc, &annot) else {
                    continue;
                };
                if !is_ink_dict(dict) || !is_pdfnotes_dict(dict) {
                    continue;
                }
                if let Some(ink) = decode_annotation(&self.doc, page, space, dict) {
                    result.push((id, ink.stroke));
                }
            }
        }
        result
    }

    /// Reads all pdfnotes image annotations from the document, page by page.
    pub fn read_images(&self) -> Result<Vec<ImageElement>> {
        let pages: Vec<(u32, ObjectId)> = self.doc.get_pages().into_iter().collect();
        let mut result = Vec::new();
        for (number, page_id) in pages {
            let page = number.saturating_sub(1) as usize;
            for annot in page_annots(&self.doc, page_id) {
                let Some(dict) = resolve_dict(&self.doc, &annot) else {
                    continue;
                };
                if !is_image_annot_dict(dict) {
                    continue;
                }
                if let Some(image) = decode_image(&self.doc, page, dict) {
                    result.push(image);
                }
            }
        }
        Ok(result)
    }

    /// Replaces all pdfnotes image annotations with the given images (one
    /// annotation per image: an `/Annot` with an image XObject appearance).
    /// Foreign annotations are left untouched.
    pub fn write_images(&mut self, images: &[ImageElement]) -> Result<()> {
        let page_count = self.page_count();
        if let Some(bad) = images.iter().find(|image| image.page >= page_count) {
            return Err(Error::PageOutOfRange {
                requested: bad.page,
                count: page_count,
            });
        }
        let known = match self.known_images.take() {
            Some(known) => known,
            None => self.scan_known_images(),
        };
        let old_ids: std::collections::HashSet<ObjectId> =
            known.iter().map(|(id, _)| *id).collect();

        // Content matching: unchanged images keep their annotation object.
        let mut by_hash: std::collections::HashMap<u64, Vec<usize>> =
            std::collections::HashMap::new();
        for (index, (_, existing)) in known.iter().enumerate() {
            by_hash.entry(image_hash(existing)).or_default().push(index);
        }
        let mut used = vec![false; known.len()];
        let mut annotation_for_image: Vec<ObjectId> = vec![(0, 0); images.len()];
        let mut new_indices = Vec::new();
        for (index, image) in images.iter().enumerate() {
            let matched = by_hash.get(&image_hash(image)).and_then(|candidates| {
                candidates
                    .iter()
                    .copied()
                    .find(|&candidate| !used[candidate] && known[candidate].1 == *image)
            });
            if let Some(candidate) = matched {
                used[candidate] = true;
                annotation_for_image[index] = known[candidate].0;
            } else {
                new_indices.push(index);
            }
        }
        // Page object ids in document order (per-page coordinate mapping).
        let page_ids: Vec<ObjectId> = self.doc.get_pages().into_values().collect();
        if !new_indices.is_empty() {
            let layer = self.ensure_layer()?;
            let before_max = self.doc.max_id;
            for index in new_indices {
                let image = &images[index];
                if image.page >= page_count {
                    return Err(Error::PageOutOfRange {
                        requested: image.page,
                        count: page_count,
                    });
                }
                let page_id = page_ids[image.page];
                let space = PageSpace::for_page(&self.doc, page_id);
                let id = build_image_annotation(&mut self.doc, image, space, layer, index);
                annotation_for_image[index] = id;
            }
            self.mark_new_objects_since(before_max);
        }

        // Rewrite /Annots only on pages whose annotation list changed.
        for (page_index, page_id) in page_ids.iter().enumerate() {
            let current = page_annots(&self.doc, *page_id);
            let mut desired: Vec<Object> = current
                .iter()
                .filter(|annot| {
                    annot
                        .as_reference()
                        .ok()
                        .is_none_or(|id| !old_ids.contains(&id))
                })
                .cloned()
                .collect();
            for (image, id) in images.iter().zip(&annotation_for_image) {
                if image.page == page_index {
                    desired.push(Object::Reference(*id));
                }
            }
            if desired != current {
                write_page_annots(&mut self.doc, *page_id, desired)?;
                self.changed.insert(*page_id);
            }
        }
        for (index, (id, _)) in known.iter().enumerate() {
            if !used[index] {
                self.doc.delete_object(*id);
            }
        }
        self.known_images = Some(
            images
                .iter()
                .cloned()
                .zip(annotation_for_image)
                .map(|(image, id)| (id, image))
                .collect(),
        );
        Ok(())
    }

    fn scan_known_images(&self) -> Vec<(ObjectId, ImageElement)> {
        let mut result = Vec::new();
        let pages: Vec<(u32, ObjectId)> = self.doc.get_pages().into_iter().collect();
        for (number, page_id) in pages {
            let page = number.saturating_sub(1) as usize;
            for annot in page_annots(&self.doc, page_id) {
                let Ok(id) = annot.as_reference() else {
                    continue;
                };
                let Some(dict) = resolve_dict(&self.doc, &annot) else {
                    continue;
                };
                if is_image_annot_dict(dict)
                    && let Some(image) = decode_image(&self.doc, page, dict)
                {
                    result.push((id, image));
                }
            }
        }
        result
    }

    /// Saves the document incrementally: the current bytes are returned with the
    /// changed objects, a new cross-reference section and `/Prev` appended.
    ///
    /// The original file bytes are not rewritten; the result is the original
    /// document plus an appended update. Subsequent saves start from the new
    /// bytes, so the `/Prev` chain stays valid.
    pub fn save(&mut self) -> Result<Vec<u8>> {
        Ok(self.save_arc()?.as_ref().clone())
    }

    /// Incremental save returning the new revision as a shared `Arc` (the same
    /// allocation the writer keeps for the next update, so the caller does not
    /// need another copy of a large document).
    pub fn save_arc(&mut self) -> Result<Arc<Vec<u8>>> {
        // Previous revision: parsed once after opening, afterwards a tiny
        // metadata-only skeleton (no objects) of the last saved revision.
        let previous = match self.save_state.take() {
            Some(state) => state,
            None => Document::load_mem(self.original.as_slice()).map_err(pdf_err)?,
        };
        // lopdf's IncrementalDocument copies `prev_bytes` into its own Vec;
        // unavoidable through that API (one copy of the previous revision).
        let mut incremental =
            lopdf::IncrementalDocument::create_from(self.original.as_ref().clone(), previous);

        // True incremental update: only the objects added or changed since the
        // last save are appended; everything else stays in the previous
        // revision (no document-size growth per save).
        let mut update = Document::new_from_prev(incremental.get_prev_documents());
        update.max_id = self.doc.max_id.max(update.max_id);
        let changed: Vec<ObjectId> = self.changed.iter().copied().collect();
        self.changed.clear();
        for id in changed {
            if let Some(object) = self.doc.objects.get(&id) {
                update.objects.insert(id, object.clone());
            }
        }
        let mut next_state = skeleton_of(&update);
        incremental.new_document = update;

        let mut out = Vec::new();
        incremental.save_to(&mut out).map_err(pdf_err)?;

        if let Some(xref_start) = find_startxref(&out) {
            next_state.xref_start = xref_start;
        }
        // The skeleton is the previous revision of the next incremental
        // update. Carry forward everything `Document::new_from_prev` reads
        // from it (trailer, xref type, ids, counts) and the new `xref_start`
        // computed above; otherwise the next `/Prev` chain would point at the
        // wrong xref section.
        next_state.xref_section_count = incremental.new_document.xref_section_count;
        self.save_state = Some(next_state);
        let shared = Arc::new(out);
        self.original = Arc::clone(&shared);
        Ok(shared)
    }

    /// Inserts a new page directly after page `after` (zero-based).
    ///
    /// The new page has the same size as the page it follows; its content is
    /// chosen by `template` (blank or a light 5 mm square grid). Returns the
    /// zero-based index of the inserted page (`after + 1`).
    pub fn insert_page_after(&mut self, after: usize, template: PageTemplate) -> Result<usize> {
        let page_count = self.page_count();
        if after >= page_count {
            return Err(Error::PageOutOfRange {
                requested: after,
                count: page_count,
            });
        }
        let page_ids: Vec<ObjectId> = self.doc.get_pages().into_values().collect();
        let reference_id = page_ids[after];
        let media_box = page_media_box(&self.doc, reference_id);

        let before_max = self.doc.max_id;

        // The new page becomes a sibling of the reference page: it is inserted
        // right after it in the reference page's own /Pages node. Inserting at
        // the root tree instead would place the page after the whole top-level
        // subtree, i.e. at a wrong spot when the page tree is nested.
        let parent_id = self
            .doc
            .get_dictionary(reference_id)
            .ok()
            .and_then(|page| page.get(b"Parent").ok())
            .and_then(|parent| parent.as_reference().ok())
            .unwrap_or(self.root_pages_id()?);

        let new_page_id = build_template_page(&mut self.doc, parent_id, media_box, template);

        let (mut kids, old_count) = self.node_entry(parent_id)?;
        let insert_at = kids
            .iter()
            .position(|kid| kid.as_reference().ok() == Some(reference_id))
            .map_or_else(
                || insertion_index(&self.doc, &kids, after),
                |position| position + 1,
            );
        kids.insert(insert_at, Object::Reference(new_page_id));
        let parent = self.doc.get_dictionary_mut(parent_id).map_err(pdf_err)?;
        parent.set("Kids", Object::Array(kids));
        parent.set("Count", Object::Integer(old_count + 1));
        let mut modified_nodes = vec![parent_id];

        // Bump /Count on every ancestor up to the root page tree.
        let mut ancestor = self
            .doc
            .get_dictionary(parent_id)
            .ok()
            .and_then(|node| node.get(b"Parent").ok())
            .and_then(|node| node.as_reference().ok());
        while let Some(id) = ancestor {
            let (count, next) = {
                let node = self.doc.get_dictionary(id).map_err(pdf_err)?;
                let count = node
                    .get(b"Count")
                    .ok()
                    .and_then(|count| count.as_i64().ok())
                    .unwrap_or(0);
                let next = node
                    .get(b"Parent")
                    .ok()
                    .and_then(|node| node.as_reference().ok());
                (count, next)
            };
            let node = self.doc.get_dictionary_mut(id).map_err(pdf_err)?;
            node.set("Count", Object::Integer(count + 1));
            modified_nodes.push(id);
            ancestor = next;
        }
        self.mark_new_objects_since(before_max);
        for id in modified_nodes {
            self.changed.insert(id);
        }

        Ok(after + 1)
    }

    /// Deletes the page at zero-based `page` from the document.
    ///
    /// The page is removed from its page-tree node (and its ancestors' counts
    /// are reduced); the page object, its content stream and its annotations
    /// stay in earlier revisions (unreferenced) until the next compact save
    /// drops them. Deleting the only page of a document is rejected with
    /// [`Error::InvalidSpec`].
    pub fn delete_page(&mut self, page: usize) -> Result<()> {
        let page_count = self.page_count();
        if page >= page_count {
            return Err(Error::PageOutOfRange {
                requested: page,
                count: page_count,
            });
        }
        if page_count <= 1 {
            return Err(Error::InvalidSpec(
                "cannot delete the only page of a document".to_string(),
            ));
        }
        let page_id = self.page_object(page).ok_or(Error::PageOutOfRange {
            requested: page,
            count: page_count,
        })?;
        let parent_id = self
            .doc
            .get_dictionary(page_id)
            .ok()
            .and_then(|page| page.get(b"Parent").ok())
            .and_then(|parent| parent.as_reference().ok())
            .ok_or_else(|| pdf_err("page has no parent"))?;
        let (kids, _) = self.node_entry(parent_id)?;
        let mut new_kids = Vec::with_capacity(kids.len());
        let mut removed = false;
        for kid in &kids {
            if kid.as_reference().ok() == Some(page_id) {
                removed = true;
            } else {
                new_kids.push(kid.clone());
            }
        }
        if !removed {
            return Err(pdf_err("page not found in its page tree node"));
        }
        // Drop the removed page's annotations from the writers' known lists so
        // they are neither re-attached to a moved page nor left referenced.
        self.forget_page_annotations(page_id);
        let node = self.doc.get_dictionary_mut(parent_id).map_err(pdf_err)?;
        node.set("Kids", Object::Array(new_kids.clone()));
        let old_count = node
            .get(b"Count")
            .ok()
            .and_then(|count| count.as_i64().ok())
            .unwrap_or(new_kids.len() as i64 + 1);
        node.set("Count", Object::Integer((old_count - 1).max(0)));
        let mut modified_nodes = vec![parent_id];
        let mut ancestor = self
            .doc
            .get_dictionary(parent_id)
            .ok()
            .and_then(|node| node.get(b"Parent").ok())
            .and_then(|parent| parent.as_reference().ok());
        while let Some(id) = ancestor {
            let (count, next) = {
                let node = self.doc.get_dictionary(id).map_err(pdf_err)?;
                let count = node
                    .get(b"Count")
                    .ok()
                    .and_then(|count| count.as_i64().ok())
                    .unwrap_or(0);
                let next = node
                    .get(b"Parent")
                    .ok()
                    .and_then(|node| node.as_reference().ok());
                (count, next)
            };
            let node = self.doc.get_dictionary_mut(id).map_err(pdf_err)?;
            node.set("Count", Object::Integer((count - 1).max(0)));
            modified_nodes.push(id);
            ancestor = next;
        }
        for id in modified_nodes {
            self.changed.insert(id);
        }
        self.invalidate_annotation_cache();
        Ok(())
    }

    /// Moves the page at zero-based index `from` to index `to` (the index it
    /// has after the move). Moving a page to its own index is a no-op.
    ///
    /// A flat `/Pages` node with the pages in the new order replaces the page
    /// tree (nested trees are flattened); the page objects, their content
    /// streams and annotations are kept and reused. Moving a page to its own
    /// index does nothing; out-of-range indices are rejected with
    /// [`Error::PageOutOfRange`]. The order change is written by the next
    /// save.
    pub fn move_page(&mut self, from: usize, to: usize) -> Result<()> {
        let page_count = self.page_count();
        for index in [from, to] {
            if index >= page_count {
                return Err(Error::PageOutOfRange {
                    requested: index,
                    count: page_count,
                });
            }
        }
        if from == to {
            return Ok(());
        }
        let existing: Vec<ObjectId> = self.doc.get_pages().into_values().collect();
        let moved = existing[from];
        let mut order: Vec<ObjectId> = Vec::with_capacity(existing.len());
        for (index, page_id) in existing.into_iter().enumerate() {
            if index != from {
                order.push(page_id);
            }
        }
        order.insert(to, moved);

        let root_id = self.root_pages_id()?;
        let before_max = self.doc.max_id;
        let kids: Vec<Object> = order.iter().map(|id| Object::Reference(*id)).collect();
        {
            let root = self.doc.get_dictionary_mut(root_id).map_err(pdf_err)?;
            root.set("Kids", Object::Array(kids));
            root.set("Count", Object::Integer(order.len() as i64));
            root.remove(b"Parent");
        }
        for page_id in &order {
            let page = self.doc.get_dictionary_mut(*page_id).map_err(pdf_err)?;
            page.set("Parent", Object::Reference(root_id));
            self.changed.insert(*page_id);
        }
        self.mark_new_objects_since(before_max);
        self.changed.insert(root_id);
        self.invalidate_annotation_cache();
        Ok(())
    }

    /// Drops the cached pdfnotes annotation/image lists (they reference object
    /// ids and pages that a page tree change may have moved).
    fn invalidate_annotation_cache(&mut self) {
        self.known_annotations = None;
        self.known_images = None;
    }

    /// Removes the annotations that belong to `page_id` from the known lists
    /// (called before the page leaves the page tree).
    fn forget_page_annotations(&mut self, page_id: ObjectId) {
        let annots: std::collections::HashSet<ObjectId> = page_annots(&self.doc, page_id)
            .iter()
            .filter_map(|annot| annot.as_reference().ok())
            .collect();
        if let Some(known) = self.known_annotations.as_mut() {
            known.retain(|(id, _)| !annots.contains(id));
        }
        if let Some(known) = self.known_images.as_mut() {
            known.retain(|(id, _)| !annots.contains(id));
        }
    }

    /// Exports a page selection as a new, self-contained PDF.
    ///
    /// `pages` are zero-based page indices; the exported document contains
    /// those pages in the given order (their page content, resources and
    /// fonts are copied; pdfnotes ink annotations are re-attached as editable
    /// annotations on the exported pages). Out-of-range indices are rejected
    /// with [`Error::PageOutOfRange`]; an empty selection with
    /// [`Error::InvalidSpec`].
    pub fn extract_pages(&self, pages: &[usize]) -> Result<Vec<u8>> {
        self.extract_pages_impl(pages, true)
    }

    /// Like [`AnnotatedPdf::extract_pages`], but the exported pages do not
    /// carry any ink annotations (the pure document content).
    pub fn extract_pages_without_ink(&self, pages: &[usize]) -> Result<Vec<u8>> {
        self.extract_pages_impl(pages, false)
    }

    fn extract_pages_impl(&self, pages: &[usize], include_ink: bool) -> Result<Vec<u8>> {
        if pages.is_empty() {
            return Err(Error::InvalidSpec(
                "export needs at least one page".to_string(),
            ));
        }
        let page_count = self.page_count();
        for &page in pages {
            if page >= page_count {
                return Err(Error::PageOutOfRange {
                    requested: page,
                    count: page_count,
                });
            }
        }

        // Copy the selected pages (with everything reachable from them) into a
        // fresh document: a clean single-level page tree with the wanted order.
        let mut exporter = PageExporter {
            source: &self.doc,
            target: Document::with_version("1.7"),
            mapping: std::collections::HashMap::new(),
            pending: Vec::new(),
        };
        let mut kids: Vec<Object> = Vec::with_capacity(pages.len());
        let pages_id = exporter.target.new_object_id();
        let mut annots_by_page: Vec<Vec<Object>> = Vec::with_capacity(pages.len());

        for &source_page in pages {
            let source_id = self.page_object(source_page).ok_or(Error::PageOutOfRange {
                requested: source_page,
                count: page_count,
            })?;
            let media_box = page_media_box(&self.doc, source_id);
            let content = exporter.copy_page_content(source_id, pages_id, media_box)?;
            // Annotations: copy foreign ones (all annotations except our ink
            // when `include_ink` is false). pdfnotes ink is re-built from the
            // decoded strokes below so the export stays a "normal" PDF.
            let mut annots: Vec<Object> = Vec::new();
            for annot in page_annots(&self.doc, source_id) {
                let Ok(id) = annot.as_reference() else {
                    continue;
                };
                let is_ink = self.doc.get_dictionary(id).is_ok_and(is_pdfnotes_dict);
                if is_ink && !include_ink {
                    continue;
                }
                if !is_ink {
                    let copied = exporter.copy_object(Object::Reference(id))?;
                    annots.push(copied);
                }
            }
            let resources = content
                .dictionary
                .get(b"Resources")
                .cloned()
                .unwrap_or_else(|_| Object::Dictionary(Dictionary::new()));
            let contents = content
                .dictionary
                .get(b"Contents")
                .cloned()
                .unwrap_or_else(|_| Object::Array(Vec::new()));
            let rotate = content
                .dictionary
                .get(b"Rotate")
                .cloned()
                .unwrap_or(Object::Integer(0));
            let mut page_dict = Dictionary::new();
            page_dict.set("Type", "Page");
            page_dict.set("Parent", Object::Reference(pages_id));
            page_dict.set("MediaBox", Object::Array(real_array(&media_box)));
            page_dict.set("Resources", resources);
            page_dict.set("Contents", contents);
            page_dict.set("Rotate", rotate);
            let page_id = exporter.target.add_object(Object::Dictionary(page_dict));
            kids.push(Object::Reference(page_id));
            annots_by_page.push(annots);
        }

        exporter.target.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => Object::Array(kids),
                "Count" => pages.len() as i64,
            }),
        );
        let catalog_id = exporter.target.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        });
        exporter
            .target
            .trailer
            .set("Root", Object::Reference(catalog_id));

        // Serialize the copied content, then attach ink annotations through the
        // regular annotation writer (so they are proper /Ink annotations).
        let mut bytes = Vec::new();
        let mut doc = exporter.target;
        doc.trailer.set("Root", Object::Reference(catalog_id));
        doc.save_to(&mut bytes).map_err(pdf_err)?;

        if include_ink {
            // Attach the ink annotations of the selected pages through the
            // regular annotation writer, so the export carries normal /Ink
            // annotations.
            let mut annotated = AnnotatedPdf::open(bytes.clone())?;
            let page_count = annotated.page_count();
            let strokes: Vec<Stroke> = self
                .read_annotations()?
                .into_iter()
                .filter_map(|mut ink| {
                    let target_page = pages.iter().position(|page| *page == ink.page)?;
                    if target_page >= page_count {
                        return None;
                    }
                    // Both the annotation page and the stroke's own page index
                    // must point at the remapped page in the exported document.
                    ink.page = target_page;
                    ink.stroke.page = target_page;
                    Some(ink.stroke)
                })
                .collect();
            let images: Vec<ImageElement> = self
                .read_images()?
                .into_iter()
                .filter_map(|mut image| {
                    let target_page = pages.iter().position(|page| *page == image.page)?;
                    if target_page >= page_count {
                        return None;
                    }
                    image.page = target_page;
                    Some(image)
                })
                .collect();
            if !strokes.is_empty() || !images.is_empty() {
                if !strokes.is_empty() {
                    annotated.write_annotations(&strokes)?;
                }
                if !images.is_empty() {
                    annotated.write_images(&images)?;
                }
                return annotated.save_compact();
            }
            return Ok(bytes);
        }
        Ok(bytes)
    }

    /// Rewrites the complete document from scratch (no stale revisions), with
    /// only the objects of the current state.
    pub fn save_compact(&mut self) -> Result<Vec<u8>> {
        Ok(self.save_compact_arc()?.as_ref().clone())
    }

    /// Compacting save returning the new revision as a shared `Arc`.
    pub fn save_compact_arc(&mut self) -> Result<Arc<Vec<u8>>> {
        let mut doc = self.doc.clone();
        let mut out = Vec::new();
        doc.save_to(&mut out).map_err(pdf_err)?;
        let shared = Arc::new(out);
        self.original = Arc::clone(&shared);
        self.changed.clear();
        // The next incremental save starts from this compacted revision.
        self.save_state = None;
        Ok(shared)
    }

    fn mark_new_objects_since(&mut self, before_max: u32) {
        for id in (before_max + 1)..=self.doc.max_id {
            self.changed.insert((id, 0));
        }
    }

    // --- internals ----------------------------------------------------------

    fn root_pages_id(&self) -> Result<ObjectId> {
        let catalog_id = self
            .doc
            .trailer
            .get(b"Root")
            .ok()
            .and_then(|object| object.as_reference().ok())
            .ok_or_else(|| pdf_err("PDF has no /Root catalog"))?;
        self.doc
            .get_dictionary(catalog_id)
            .ok()
            .and_then(|catalog| catalog.get(b"Pages").ok())
            .and_then(|pages| pages.as_reference().ok())
            .ok_or_else(|| pdf_err("PDF catalog has no /Pages tree"))
    }

    fn node_entry(&self, node_id: ObjectId) -> Result<(Vec<Object>, i64)> {
        let dict = self.doc.get_dictionary(node_id).map_err(pdf_err)?;
        let kids = dict
            .get(b"Kids")
            .ok()
            .and_then(|kids| resolve_array(&self.doc, kids))
            .ok_or_else(|| pdf_err("page tree has no /Kids"))?;
        let count = dict
            .get(b"Count")
            .ok()
            .and_then(|count| count.as_i64().ok())
            .unwrap_or_else(|| kids.iter().map(|kid| subtree_pages(&self.doc, kid)).sum());
        Ok((kids, count))
    }

    fn page_object(&self, page: usize) -> Option<ObjectId> {
        self.doc.get_pages().get(&(page as u32 + 1)).copied()
    }

    fn ensure_layer(&mut self) -> Result<ObjectId> {
        if let Some(layer) = self.layer {
            return Ok(layer);
        }
        if let Some(layer) = self.find_layer() {
            self.layer = Some(layer);
            return Ok(layer);
        }

        let before_max = self.doc.max_id;
        let layer = self.doc.add_object(dictionary! {
            "Type" => "OCG",
            "Name" => text_string(LAYER_NAME),
        });
        let catalog_id = self
            .doc
            .trailer
            .get(b"Root")
            .map_err(pdf_err)?
            .as_reference()
            .map_err(pdf_err)?;
        let mut oc_properties = self
            .existing_dict(catalog_id, b"OCProperties")
            .unwrap_or_default();
        oc_properties.remove(b"Type");
        let mut default_config = oc_properties
            .get(b"D")
            .ok()
            .and_then(|d| resolve_dict(&self.doc, d))
            .cloned()
            .unwrap_or_default();
        default_config.remove(b"Type");

        let mut ocgs = oc_properties
            .get(b"OCGs")
            .ok()
            .and_then(|ocgs| resolve_array(&self.doc, ocgs))
            .unwrap_or_default();
        if !ocgs
            .iter()
            .any(|item| item.as_reference().ok() == Some(layer))
        {
            ocgs.push(Object::Reference(layer));
        }
        oc_properties.set("OCGs", ocgs);
        oc_properties.remove(b"Type");

        let mut order = default_config
            .get(b"Order")
            .ok()
            .and_then(|order| resolve_array(&self.doc, order))
            .unwrap_or_default();
        if !default_config.has(b"Order") {
            order.push(Object::Reference(layer));
            default_config.set("Order", order);
        }
        oc_properties.set("D", default_config);

        // Build a fresh, plain dictionary: reused sub-dictionaries may carry a
        // stray `/Type` entry that would turn them into something else.
        let mut plain = Dictionary::new();
        plain.set(
            "OCGs",
            oc_properties
                .get(b"OCGs")
                .cloned()
                .unwrap_or(Object::Array(Vec::new())),
        );
        plain.set("D", Object::Dictionary(default_config_for(&oc_properties)));
        self.doc
            .get_object_mut(catalog_id)
            .and_then(Object::as_dict_mut)
            .map_err(pdf_err)?
            .set("OCProperties", plain);

        self.mark_new_objects_since(before_max);
        self.changed.insert(catalog_id);
        self.layer = Some(layer);
        Ok(layer)
    }

    fn existing_dict(&self, id: ObjectId, key: &[u8]) -> Option<Dictionary> {
        let dict = self.doc.get_dictionary(id).ok()?;
        let value = dict.get(key).ok()?;
        resolve_dict(&self.doc, value).cloned()
    }

    fn find_layer(&self) -> Option<ObjectId> {
        let catalog_id = self.doc.trailer.get(b"Root").ok()?.as_reference().ok()?;
        let oc_properties = self.existing_dict(catalog_id, b"OCProperties")?;
        let ocgs = oc_properties
            .get(b"OCGs")
            .ok()
            .and_then(|ocgs| resolve_array(&self.doc, ocgs))?;
        for item in ocgs {
            let Ok(id) = item.as_reference() else {
                continue;
            };
            if let Ok(dict) = self.doc.get_dictionary(id)
                && dict
                    .get(b"Name")
                    .ok()
                    .and_then(|name| name.as_str().ok())
                    .is_some_and(|name| name == LAYER_NAME.as_bytes())
            {
                return Some(id);
            }
        }
        None
    }
}

fn default_config_for(oc_properties: &Dictionary) -> Dictionary {
    let mut dict = oc_properties
        .get(b"D")
        .ok()
        .and_then(|d| match d {
            Object::Dictionary(dict) => Some(dict.clone()),
            _ => None,
        })
        .unwrap_or_default();
    dict.remove(b"Type");
    dict
}

// --- page / annotation plumbing ---------------------------------------------

fn page_annots(doc: &Document, page_id: ObjectId) -> Vec<Object> {
    doc.get_dictionary(page_id)
        .ok()
        .and_then(|page| page.get(b"Annots").ok())
        .and_then(|annots| resolve_array(doc, annots))
        .unwrap_or_default()
}

fn write_page_annots(doc: &mut Document, page_id: ObjectId, annots: Vec<Object>) -> Result<()> {
    let page = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(pdf_err)?;
    if annots.is_empty() {
        page.remove(b"Annots");
    } else {
        page.set("Annots", annots);
    }
    Ok(())
}

fn resolve_dict<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Dictionary> {
    match object {
        Object::Reference(id) => doc
            .get_object(*id)
            .ok()
            .and_then(|object| object.as_dict().ok()),
        Object::Dictionary(dict) => Some(dict),
        Object::Stream(stream) => Some(&stream.dict),
        _ => None,
    }
}

fn resolve_array(doc: &Document, object: &Object) -> Option<Vec<Object>> {
    match object {
        Object::Array(array) => Some(array.clone()),
        Object::Reference(id) => doc
            .get_object(*id)
            .ok()
            .and_then(|object| object.as_array().ok())
            .cloned(),
        _ => None,
    }
}

fn page_media_box(doc: &Document, page_id: ObjectId) -> [f32; 4] {
    let mut node = Some(page_id);
    while let Some(id) = node {
        let Ok(dict) = doc.get_dictionary(id) else {
            break;
        };
        let parent = dict
            .get(b"Parent")
            .ok()
            .and_then(|parent| parent.as_reference().ok());
        if let Ok(media_box) = dict.get(b"MediaBox") {
            let numbers = resolve_array(doc, media_box)
                .unwrap_or_default()
                .iter()
                .filter_map(|value| value.as_float().ok())
                .collect::<Vec<f32>>();
            if numbers.len() == 4 {
                return [numbers[0], numbers[1], numbers[2], numbers[3]];
            }
        }
        node = parent;
    }
    [0.0, 0.0, 595.0, 842.0]
}

/// Clockwise `/Rotate` of a page (0, 90, 180 or 270), inherited through the
/// page tree and normalised (negative values wrap, non-multiples of 90 round).
fn page_rotation(doc: &Document, page_id: ObjectId) -> u16 {
    let mut node = Some(page_id);
    while let Some(id) = node {
        let Ok(dict) = doc.get_dictionary(id) else {
            break;
        };
        let parent = dict
            .get(b"Parent")
            .ok()
            .and_then(|parent| parent.as_reference().ok());
        if let Ok(rotate) = dict.get(b"Rotate") {
            let degrees = rotate.as_i64().unwrap_or_else(|_| {
                resolve_array(doc, rotate)
                    .and_then(|values| values.first().and_then(|value| value.as_i64().ok()))
                    .unwrap_or(0)
            });
            let quarter = degrees.rem_euclid(360) / 90;
            return (quarter * 90) as u16;
        }
        node = parent;
    }
    0
}

fn is_ink_dict(dict: &Dictionary) -> bool {
    dict.get(b"Subtype")
        .and_then(Object::as_name)
        .ok()
        .is_some_and(|subtype| subtype == b"Ink")
}

fn piece_info(dict: &Dictionary) -> Option<Dictionary> {
    let piece = dict.get(b"PieceInfo").ok()?;
    let piece = match piece {
        Object::Dictionary(dict) => dict.clone(),
        _ => return None,
    };
    let app = piece.get(APP_KEY.as_bytes()).ok()?;
    let app = match app {
        Object::Dictionary(dict) => dict.clone(),
        _ => return None,
    };
    Some(app)
}

/// Whether an annotation dictionary is owned by pdfnotes (an ink or image
/// annotation carrying our private payload). Used to recognise our own
/// annotations when replacing/removing them and when exporting pages.
fn is_pdfnotes_dict(dict: &Dictionary) -> bool {
    (is_ink_dict(dict) || is_image_subtype(dict))
        && piece_info(dict).is_some_and(|app| app.has(b"Private"))
}

fn is_image_subtype(dict: &Dictionary) -> bool {
    dict.get(b"Subtype")
        .and_then(Object::as_name)
        .ok()
        .is_some_and(|subtype| subtype == b"Image")
}

/// Coordinate mapping for one page: pdfnotes ink coordinates are **displayed**
/// page space (top-left origin, y down, rotated as shown), while PDF user
/// space is the unrotated `/MediaBox` (bottom-left origin, y up). The mapping
/// depends on the page's `/Rotate`:
///
/// | `/Rotate` | displayed size | ink (x, y) -> PDF user space |
/// |-----------|----------------|-------------------------------|
/// | 0         | W x H          | (x, H - y)                    |
/// | 90        | H x W          | (y, x)                        |
/// | 180       | W x H          | (W - x, y)                    |
/// | 270       | H x W          | (W - y, H - x)                |
///
/// (`W`, `H` = the unrotated `/MediaBox` width and height in points.)
#[derive(Debug, Clone, Copy, PartialEq)]
struct PageSpace {
    /// Unrotated `/MediaBox` width (W).
    width: f32,
    /// Unrotated `/MediaBox` height (H).
    height: f32,
    /// `/Rotate` in degrees: 0, 90, 180 or 270.
    rotation: u16,
}

impl PageSpace {
    /// Builds the page space of `page` from its `/MediaBox` and `/Rotate`.
    fn for_page(doc: &Document, page_id: ObjectId) -> Self {
        let media_box = page_media_box(doc, page_id);
        Self {
            width: media_box[2] - media_box[0],
            height: media_box[3] - media_box[1],
            rotation: page_rotation(doc, page_id),
        }
    }

    /// Displayed ink point (top-left origin, y down) -> PDF user space
    /// (bottom-left origin, y up, unrotated MediaBox).
    fn to_pdf(self, point: InkPoint) -> (f32, f32) {
        let (x, y) = (point.x, point.y);
        let (w, h) = (self.width, self.height);
        match self.rotation {
            90 => (y, x),
            180 => (w - x, y),
            270 => (w - y, h - x),
            _ => (x, h - y),
        }
    }

    /// PDF user space point -> displayed ink point (inverse of [`Self::to_pdf`]).
    fn to_ink(self, x: f32, y: f32) -> InkPoint {
        let (w, h) = (self.width, self.height);
        match self.rotation {
            90 => InkPoint::new(y, x),
            180 => InkPoint::new(w - x, y),
            270 => InkPoint::new(h - y, w - x),
            _ => InkPoint::new(x, h - y),
        }
    }
}

// --- annotation construction -------------------------------------------------

fn build_annotation(
    doc: &mut Document,
    stroke: &Stroke,
    space: PageSpace,
    layer: ObjectId,
    index: usize,
) -> ObjectId {
    let (rect, bbox) = annotation_boxes(stroke, space);
    // Highlighters paint with multiply blending and their stored alpha, so
    // text underneath stays visible (in PDF terms this is an ExtGState).
    let (resources, content) = if stroke.style.kind == StrokeKind::Highlighter {
        let state = dictionary! {
            "Type" => "ExtGState",
            "BM" => "Multiply",
            "ca" => real(opacity(&stroke.style)),
        };
        let state_id = doc.add_object(state);
        let resources = dictionary! {
            "ExtGState" => dictionary! { "H" => Object::Reference(state_id) },
        };
        (resources, build_appearance(stroke, bbox, space, Some("H")))
    } else {
        (dictionary! {}, build_appearance(stroke, bbox, space, None))
    };
    // The form's own coordinate space starts at the origin: its /BBox is the
    // ink extent translated to (0, 0). Viewers map /BBox onto /Rect.
    let form_bbox = [0.0, 0.0, bbox[2] - bbox[0], bbox[3] - bbox[1]];
    let appearance_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "FormType" => 1,
            "BBox" => real_array(&form_bbox),
            "Resources" => resources,
        },
        content,
    ));

    doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Ink",
        "Rect" => real_array(&rect),
        "Contents" => text_string(&appearance_string(stroke)),
        "T" => text_string("pdfnotes"),
        "NM" => text_string(&annotation_name(index, stroke)),
        "M" => text_string("D:20250101000000Z"),
        "F" => 4,
        "C" => color_array(stroke.style.color),
        "CA" => real(opacity(&stroke.style)),
        "BS" => dictionary! { "Type" => "Border", "W" => real(stroke.style.width_pt) },
        "AP" => dictionary! { "N" => Object::Reference(appearance_id) },
        "OC" => Object::Reference(layer),
        "PieceInfo" => dictionary! {
            APP_KEY => dictionary! {
                "LastModified" => text_string("D:20250101000000Z"),
                "Private" => ink_payload(stroke),
            },
        },
        "InkList" => ink_list(stroke, space),
        "Subj" => text_string(match stroke.style.kind {
            StrokeKind::Pen => "Pen",
            StrokeKind::Highlighter => "Highlighter",
            StrokeKind::FixedPen => "FixedPen",
        }),
    })
}

fn annotation_name(index: usize, stroke: &Stroke) -> String {
    format!("pdfnotes-{index}-{}", stroke.id.value())
}

fn ink_list(stroke: &Stroke, space: PageSpace) -> Vec<Object> {
    let line: Vec<Object> = stroke
        .points
        .iter()
        .map(|point| {
            let (x, y) = space.to_pdf(*point);
            Object::Array(vec![real(x), real(y)])
        })
        .collect();
    vec![Object::Array(line)]
}

fn color_array(color: Rgba8) -> Vec<Object> {
    vec![
        real(channel(color.r)),
        real(channel(color.g)),
        real(channel(color.b)),
    ]
}

fn channel(value: u8) -> f32 {
    value as f32 / 255.0
}

/// Highlighter strokes are stored with their real alpha, but many viewers paint
/// ink annotations fully opaque; the appearance's `/CA` entry compensates a bit
/// so a highlighter still reads as a marker.
fn opacity(style: &StrokeStyle) -> f32 {
    channel(style.color.a)
}

fn annotation_boxes(stroke: &Stroke, space: PageSpace) -> ([f32; 4], [f32; 4]) {
    let Some((min_x, min_y, max_x, max_y)) = stroke.bounds() else {
        return ([0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0]);
    };
    let pad = stroke.style.width_pt / 2.0 + 1.0;
    // The bounding box in PDF user space: map the ink corners through the
    // page mapping (a 90/270 rotation swaps the extents).
    let corners = [
        InkPoint::new(min_x, min_y),
        InkPoint::new(max_x, min_y),
        InkPoint::new(max_x, max_y),
        InkPoint::new(min_x, max_y),
    ];
    let mut bbox = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for corner in corners {
        let (x, y) = space.to_pdf(corner);
        bbox[0] = bbox[0].min(x);
        bbox[1] = bbox[1].min(y);
        bbox[2] = bbox[2].max(x);
        bbox[3] = bbox[3].max(y);
    }
    bbox[0] = (bbox[0] - pad).max(0.0);
    bbox[1] = (bbox[1] - pad).max(0.0);
    bbox[2] += pad;
    bbox[3] += pad;
    (bbox, bbox)
}

/// Builds the Form XObject content stream: round-capped stroked paths, one
/// `/InkList` polyline per stroke, in Form space (origin at `bbox` bottom-left).
///
/// Stroked paths (round join + round cap) are smaller, smoother and more
/// universally supported than a triangle mesh, and some viewers (hayro, Chrome)
/// only paint annotation appearances reliably when at least one path is active
/// outside the `q`/`Q` pair before `f*`.
fn build_appearance(
    stroke: &Stroke,
    bbox: [f32; 4],
    space: PageSpace,
    gstate: Option<&str>,
) -> Vec<u8> {
    let mut out = String::new();
    if let Some(name) = gstate {
        out.push_str(&format!("/{name} gs\n"));
    }
    let color = stroke.style.color;
    push_number(&mut out, channel(color.r));
    out.push(' ');
    push_number(&mut out, channel(color.g));
    out.push(' ');
    push_number(&mut out, channel(color.b));
    out.push_str(" RG\n");
    push_number(&mut out, stroke.style.width_pt);
    out.push_str(" w 1 J 1 j\n");
    let mut first = true;
    for point in &stroke.points {
        let (px, py) = appearance_point(point, bbox, space);
        push_number(&mut out, px);
        out.push(' ');
        push_number(&mut out, py);
        out.push_str(if first { " m\n" } else { " l\n" });
        first = false;
    }
    if !first {
        if stroke.points.len() == 1 {
            // A zero-length segment paints the round cap as a dot.
            let (px, py) = appearance_point(&stroke.points[0], bbox, space);
            push_number(&mut out, px);
            out.push(' ');
            push_number(&mut out, py);
            out.push_str(" l\n");
        }
        out.push_str("S\n");
    }
    out.into_bytes()
}

/// Maps a stroke point (displayed space, top-left origin, y down) into form
/// space, whose origin is the bottom-left of the form `/BBox` (`bbox` is in
/// PDF user space, bottom-left origin).
fn appearance_point(point: &InkPoint, bbox: [f32; 4], space: PageSpace) -> (f32, f32) {
    let (x, y) = space.to_pdf(*point);
    (x - bbox[0], y - bbox[1])
}

/// Serializes the stroke into the private payload dictionary.
fn ink_payload(stroke: &Stroke) -> Dictionary {
    let kind = match stroke.style.kind {
        StrokeKind::Pen => 0,
        StrokeKind::Highlighter => 1,
        StrokeKind::FixedPen => 2,
    };
    let mut points = Vec::with_capacity(stroke.points.len() * 2);
    for point in &stroke.points {
        points.push(real(point.x));
        points.push(real(point.y));
    }
    dictionary! {
        "V" => FORMAT_VERSION as i64,
        "Id" => stroke.id.value() as i64,
        "K" => kind,
        "C" => color_array(stroke.style.color),
        "A" => stroke.style.color.a as i64,
        "W" => real(stroke.style.width_pt),
        "S" => i64::from(u8::from(stroke.sharp)),
        "P" => Object::Array(points),
        "R" => Object::Array(
            stroke
                .pressures
                .iter()
                .map(|pressure| real(*pressure))
                .collect()
        ),
    }
}

fn text_string(text: &str) -> Object {
    Object::String(encode_utf16be(text), lopdf::StringFormat::Hexadecimal)
}

fn encode_utf16be(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFE, 0xFF];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    bytes
}

fn real(value: f32) -> Object {
    // Direct conversion instead of formatting and re-parsing a string for
    // every number (that dominated `write_annotations` for large notebooks).
    // `f64::from(f32)` is exact, so values round-trip bit-identically.
    Object::Real(f64::from(value))
}

/// Cheap content hash of a stroke (FNV-1a over its serialized fields), used to
/// match provided strokes against existing annotations quickly.
fn stroke_hash(stroke: &Stroke) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut write = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    write(&stroke.id.value().to_le_bytes());
    write(&(stroke.page as u64).to_le_bytes());
    write(&stroke.style.width_pt.to_bits().to_le_bytes());
    write(&[
        stroke.style.color.r,
        stroke.style.color.g,
        stroke.style.color.b,
        stroke.style.color.a,
    ]);
    write(&[match stroke.style.kind {
        StrokeKind::Pen => 0,
        StrokeKind::Highlighter => 1,
        StrokeKind::FixedPen => 2,
    }]);
    write(&(stroke.points.len() as u64).to_le_bytes());
    for point in &stroke.points {
        write(&point.x.to_bits().to_le_bytes());
        write(&point.y.to_bits().to_le_bytes());
    }
    write(&(stroke.pressures.len() as u64).to_le_bytes());
    for pressure in &stroke.pressures {
        write(&pressure.to_bits().to_le_bytes());
    }
    hash
}

fn real_array(values: &[f32]) -> Vec<Object> {
    values.iter().map(|value| real(*value)).collect()
}

fn push_number(out: &mut String, value: f32) {
    let rounded = (value * 10_000.0).round() / 10_000.0;
    if rounded == 0.0 {
        out.push('0');
    } else {
        out.push_str(&format!("{rounded}"));
    }
}

// --- reading -----------------------------------------------------------------

fn decode_annotation(
    doc: &Document,
    page: usize,
    space: PageSpace,
    dict: &Dictionary,
) -> Option<PdfInk> {
    if let Some(app) = piece_info(dict)
        && let Some(private) = private_from_app(doc, &app)
        && let Ok(stroke) = decode_payload(&private, page)
    {
        let id = Some(stroke.id);
        return Some(PdfInk { page, stroke, id });
    }
    decode_foreign(page, space, dict)
}

fn private_from_app(doc: &Document, app: &Dictionary) -> Option<Dictionary> {
    let private = app.get(b"Private").ok()?;
    let dict = resolve_dict(doc, private)?;
    // Current layout: /Private << /V 1 /Id .. /P [..] >>; tolerate a named
    // wrapper (/Private << /InkData << .. >> >>) from earlier drafts.
    if !dict.has(b"P")
        && let Some(inner) = dict.get(PRIVATE_KEY.as_bytes()).ok()
        && let Some(inner) = resolve_dict(doc, inner)
    {
        return Some(inner.clone());
    }
    Some(dict.clone())
}

fn decode_payload(private: &Dictionary, page: usize) -> CoreResult<Stroke> {
    let id = private
        .get(b"Id")
        .ok()
        .and_then(|value| value.as_i64().ok())
        .filter(|value| *value >= 0)
        .map(|value| StrokeId::new(value as u64))
        .ok_or_else(|| malformed("missing id"))?;
    let kind = match private.get(b"K").ok().and_then(|value| value.as_i64().ok()) {
        Some(0) => StrokeKind::Pen,
        Some(1) => StrokeKind::Highlighter,
        Some(2) => StrokeKind::FixedPen,
        _ => return Err(malformed("unknown stroke kind")),
    };
    let color = decode_color(
        private.get(b"C").map_err(|_| malformed("missing color"))?,
        private.get(b"A").ok(),
    )?;
    let width_pt = private
        .get(b"W")
        .ok()
        .and_then(|value| value.as_float().ok())
        .ok_or_else(|| malformed("missing width"))?;
    let points = private
        .get(b"P")
        .ok()
        .and_then(|value| value.as_array().ok())
        .ok_or_else(|| malformed("missing points"))?;
    if points.len() % 2 != 0 {
        return Err(malformed("odd point array"));
    }
    let mut decoded_points = Vec::with_capacity(points.len() / 2);
    for pair in points.chunks_exact(2) {
        let x = pair[0].as_float().map_err(|_| malformed("bad point"))?;
        let y = pair[1].as_float().map_err(|_| malformed("bad point"))?;
        decoded_points.push(InkPoint::new(x, y));
    }
    let pressures: Vec<f32> = private
        .get(b"R")
        .ok()
        .and_then(|value| value.as_array().ok())
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_float().ok())
                .collect()
        })
        .unwrap_or_default();
    let pressures = if pressures.len() == decoded_points.len() {
        pressures
    } else {
        Vec::new()
    };
    let sharp = private.get(b"S").ok().and_then(|value| value.as_i64().ok()) == Some(1);
    Ok(Stroke {
        id,
        page,
        style: StrokeStyle {
            kind,
            color,
            width_pt,
        },
        points: decoded_points,
        pressures,
        sharp,
    })
}

fn decode_color(color: &Object, alpha: Option<&Object>) -> CoreResult<Rgba8> {
    let array = color.as_array().map_err(|_| malformed("bad color"))?;
    if array.len() < 3 {
        return Err(malformed("short color array"));
    }
    let channel = |index: usize| -> u8 {
        array
            .get(index)
            .and_then(|value| value.as_float().ok())
            .map_or(0, |value| (value * 255.0).clamp(0.0, 255.0).round() as u8)
    };
    let a = alpha
        .and_then(|value| {
            value
                .as_float()
                .ok()
                .or_else(|| value.as_i64().ok().map(|v| v as f32))
        })
        .map_or(255.0, |value| value.clamp(0.0, 255.0))
        .round() as u8;
    Ok(Rgba8::new(channel(0), channel(1), channel(2), a))
}

fn decode_foreign(page: usize, space: PageSpace, dict: &Dictionary) -> Option<PdfInk> {
    let ink_list = dict.get(b"InkList").ok()?.as_array().ok()?;
    let mut pdf_points = Vec::new();
    // Tolerate both the spec layout (`[[[x y] ...]]`: paths -> polylines ->
    // points) and the looser layout some writers use (`[[x y] ...]`).
    collect_ink_points(ink_list, &mut pdf_points)?;
    let points: Vec<InkPoint> = pdf_points
        .iter()
        .map(|point| space.to_ink(point.x, point.y))
        .collect();
    if points.is_empty() {
        return None;
    }
    let color = dict
        .get(b"C")
        .ok()
        .and_then(|value| decode_color(value, None).ok())
        .unwrap_or(StrokeStyle::PEN.color);
    let width_pt = dict
        .get(b"BS")
        .ok()
        .and_then(|bs| resolve_dict_like(bs))
        .and_then(|bs| bs.get(b"W").ok())
        .and_then(|width| width.as_float().ok())
        .unwrap_or(StrokeStyle::PEN_WIDTH_PT);
    let kind = if dict
        .get(b"Subj")
        .ok()
        .and_then(|value| value.as_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case(b"Highlighter"))
        || width_pt >= 8.0
    {
        StrokeKind::Highlighter
    } else {
        StrokeKind::Pen
    };
    let alpha = dict.get(b"CA").ok().and_then(|value| value.as_float().ok());
    let color = match (kind, alpha) {
        (StrokeKind::Highlighter, Some(alpha)) => Rgba8::new(
            color.r,
            color.g,
            color.b,
            ((alpha * 255.0).clamp(MIN_HIGHLIGHTER_ALPHA * 255.0, 255.0)).round() as u8,
        ),
        _ => color,
    };
    let id = dict
        .get(b"NM")
        .ok()
        .and_then(|value| value.as_str().ok())
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .and_then(|name| name.strip_prefix("pdfnotes-"))
        .and_then(|rest| rest.rsplit('-').next())
        .and_then(|id| id.parse::<u64>().ok())
        .map(StrokeId::new);
    Some(PdfInk {
        page,
        id,
        stroke: Stroke {
            id: id.unwrap_or_else(|| StrokeId::new(0)),
            page,
            style: StrokeStyle {
                kind,
                color,
                width_pt,
            },
            points,
            pressures: Vec::new(),
            sharp: false,
        },
    })
}

/// Walks a nested `/InkList` array and appends every `[x y]` point (with y
/// flipped to the top-left origin used by pdfnotes).
/// Flattens a PDF `/InkList` into raw PDF user-space points (the caller maps
/// them into displayed ink space via [`PageSpace::to_ink`]).
fn collect_ink_points(array: &[Object], points: &mut Vec<InkPoint>) -> Option<()> {
    // Detect whether this array is a point list: two or more numeric entries.
    let is_point = array.len() >= 2 && array.iter().all(|entry| entry.as_float().is_ok());
    if is_point {
        let x = array[0].as_float().ok()?;
        let y = array[1].as_float().ok()?;
        points.push(InkPoint::new(x, y));
        return Some(());
    }
    for entry in array {
        collect_ink_points(entry.as_array().ok()?, points)?;
    }
    Some(())
}

fn resolve_dict_like(object: &Object) -> Option<&Dictionary> {
    match object {
        Object::Dictionary(dict) => Some(dict),
        _ => None,
    }
}

fn appearance_string(stroke: &Stroke) -> String {
    let color = stroke.style.color;
    let kind = match stroke.style.kind {
        StrokeKind::Pen => "pen",
        StrokeKind::Highlighter => "highlighter",
        StrokeKind::FixedPen => "fineliner",
    };
    format!(
        "pdfnotes {kind} #{:02x}{:02x}{:02x} alpha {:02x} {:.1}pt",
        color.r, color.g, color.b, color.a, stroke.style.width_pt
    )
}

type CoreResult<T> = std::result::Result<T, Error>;

fn malformed(reason: &str) -> Error {
    Error::InvalidPdf(format!("malformed pdfnotes ink data: {reason}"))
}

/// Metadata-only copy of a document (trailer, version, xref settings and id
/// ceilings) — no objects. Used as the "previous revision" skeleton for
/// incremental saves without cloning or re-parsing the whole document.
fn skeleton_of(source: &Document) -> Document {
    let mut doc = Document::new();
    doc.version = source.version.clone();
    doc.binary_mark = source.binary_mark.clone();
    doc.trailer = source.trailer.clone();
    doc.reference_table = source.reference_table.clone();
    doc.max_id = source.max_id;
    doc.max_bookmark_id = source.max_bookmark_id;
    doc
}

/// Offset of the last cross-reference section in a PDF file (the value written
/// after the final `startxref`).
fn find_startxref(bytes: &[u8]) -> Option<usize> {
    const KEY: &[u8] = b"startxref";
    let position = bytes.windows(KEY.len()).rposition(|window| window == KEY)?;
    let mut digits = Vec::new();
    for byte in &bytes[position + KEY.len()..] {
        match byte {
            b'0'..=b'9' => digits.push(*byte),
            _ => {
                if !digits.is_empty() {
                    break;
                }
            }
        }
    }
    std::str::from_utf8(&digits).ok()?.parse().ok()
}

fn pdf_err(err: impl std::fmt::Display) -> Error {
    Error::InvalidPdf(err.to_string())
}

/// Creates a brand-new notebook PDF: `pages` A4 pages, each either blank or
/// carrying a light 5 mm square grid — no existing PDF needed.
///
/// The result is a regular PDF (catalog, page tree, one content stream per
/// page) that opens in any viewer and can be annotated and saved like any
/// other document. Zero pages are rejected with [`Error::InvalidSpec`].
pub fn new_notebook(pages: usize, template: PageTemplate) -> Result<Vec<u8>> {
    let size = PageSize::new(A4_WIDTH_PT, A4_HEIGHT_PT)?;
    new_notebook_with_size(size, pages, template)
}

/// Like [`new_notebook`], with a custom page size.
pub fn new_notebook_with_size(
    size: PageSize,
    pages: usize,
    template: PageTemplate,
) -> Result<Vec<u8>> {
    if pages == 0 {
        return Err(Error::InvalidSpec(
            "a new notebook needs at least one page".to_string(),
        ));
    }
    let media_box = [0.0, 0.0, size.width_pt(), size.height_pt()];

    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::with_capacity(pages);
    for _ in 0..pages {
        let page_id = build_template_page(&mut doc, pages_id, media_box, template);
        kids.push(Object::Reference(page_id));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => Object::Array(kids),
            "Count" => pages as i64,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => Object::Reference(pages_id),
    });
    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(pdf_err)?;
    Ok(out)
}

// --- page insertion plumbing ------------------------------------------------

/// Number of pages in a page-tree node (1 for a leaf page, `/Count` or the
/// recursive sum for a `/Pages` node).
fn subtree_pages(doc: &Document, object: &Object) -> i64 {
    let dict = match object {
        Object::Reference(id) => match doc.get_dictionary(*id) {
            Ok(dict) => dict,
            Err(_) => return 0,
        },
        Object::Dictionary(dict) => dict,
        _ => return 0,
    };
    let is_page = dict
        .get(b"Type")
        .ok()
        .and_then(|kind| kind.as_name().ok())
        .is_some_and(|name| name == b"Page");
    if is_page {
        return 1;
    }
    if let Ok(count) = dict.get(b"Count").and_then(|count| count.as_i64()) {
        return count.max(0);
    }
    dict.get(b"Kids")
        .ok()
        .and_then(|kids| resolve_array(doc, kids))
        .map(|kids| kids.iter().map(|kid| subtree_pages(doc, kid)).sum())
        .unwrap_or(0)
}

/// Index in the root `/Kids` array after which a new page must be inserted so
/// that it follows page `after` in document order.
fn insertion_index(doc: &Document, kids: &[Object], after: usize) -> usize {
    let mut cumulative = 0i64;
    for (index, kid) in kids.iter().enumerate() {
        cumulative += subtree_pages(doc, kid);
        if cumulative > after as i64 {
            return index + 1;
        }
    }
    kids.len()
}

/// Builds the content stream of a squared grid page (light 5 mm grid covering
/// the whole media box).
/// Content stream of the given page template: the page content a new page is
/// created with (empty for [`PageTemplate::Blank`]), plus an optional tiling
/// pattern cell the content paints via `/Pattern cs /P0 scn`.
struct TemplateContent {
    /// The page content stream bytes.
    content: Vec<u8>,
    /// Optional tiling pattern: the cell content stream and its BBox
    /// (`[0, 0, cell_w, cell_h]`). The page resources get `/Pattern /P0`.
    pattern: Option<(Vec<u8>, [f32; 4])>,
}

fn template_content(template: PageTemplate, media_box: [f32; 4]) -> TemplateContent {
    let plain = |content: Vec<u8>| TemplateContent {
        content,
        pattern: None,
    };
    match template {
        PageTemplate::Blank => plain(Vec::new()),
        PageTemplate::Grid => plain(grid_content(media_box)),
        PageTemplate::Ruled => plain(ruled_content(media_box)),
        PageTemplate::Dotted => plain(dotted_content(media_box)),
        PageTemplate::Isometric => plain(isometric_content(media_box)),
        PageTemplate::Hexagonal => {
            let (content, cell) = hexagonal_content(media_box);
            let step = HEX_STEP_PT;
            let height = step * 3.0;
            TemplateContent {
                content,
                pattern: Some((cell, [0.0, 0.0, step, height])),
            }
        }
    }
}

/// Builds a page dictionary for `template` inside `doc`: the content stream
/// plus (for the hexagonal template) the tiling pattern cell registered in
/// the page resources as `/Pattern /P0`. Returns the page object id.
fn build_template_page(
    doc: &mut Document,
    parent: ObjectId,
    media_box: [f32; 4],
    template: PageTemplate,
) -> ObjectId {
    let built = template_content(template, media_box);
    let content_id = doc.add_object(Stream::new(Dictionary::new(), built.content));
    let mut resources = Dictionary::new();
    if let Some((cell, bbox)) = built.pattern {
        // Tiling pattern: a small cell painted repeatedly inside the clip of
        // the filled rectangle the page content draws (`/Pattern cs /P0 scn`).
        let cell_w = bbox[2] - bbox[0];
        let cell_h = bbox[3] - bbox[1];
        let pattern_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "Pattern",
                "PatternType" => 1,
                "PaintType" => 1,
                "TilingType" => 1,
                "BBox" => real_array(&bbox),
                "XStep" => cell_w,
                "YStep" => cell_h,
                "Resources" => Dictionary::new(),
            },
            cell,
        ));
        resources.set(
            "Pattern",
            Object::Dictionary(dictionary! { "P0" => Object::Reference(pattern_id) }),
        );
    }
    doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => Object::Reference(parent),
        "MediaBox" => Object::Array(real_array(&media_box)),
        "Resources" => Object::Dictionary(resources),
        "Contents" => Object::Reference(content_id),
    })
}

/// Light grid/page-line colour shared by all templates (light grey-blue so
/// it stays subtle on white paper and reads in both themes).
const TEMPLATE_LINE_RGB: &str = "0.86 0.87 0.90 RG";
const TEMPLATE_FILL_RGB: &str = "0.80 0.82 0.87 rg";

fn grid_content(media_box: [f32; 4]) -> Vec<u8> {
    let [x0, y0, x1, y1] = media_box;
    let mut out = String::new();
    let _ = writeln!(out, "q");
    let _ = writeln!(out, "{TEMPLATE_LINE_RGB}");
    let _ = writeln!(out, "{GRID_LINE_WIDTH_PT} w");
    let mut x = x0 + GRID_STEP_PT;
    while x < x1 - 0.01 {
        let _ = writeln!(out, "{x:.2} {y0:.2} m {x:.2} {y1:.2} l S");
        x += GRID_STEP_PT;
    }
    let mut y = y0 + GRID_STEP_PT;
    while y < y1 - 0.01 {
        let _ = writeln!(out, "{x0:.2} {y:.2} m {x1:.2} {y:.2} l S");
        y += GRID_STEP_PT;
    }
    let _ = writeln!(out, "Q");
    out.into_bytes()
}

/// Ruled ("liniert") page: horizontal lines every [`RULED_STEP_PT`] (8 mm),
/// starting a bit below the top edge like a school exercise book.
fn ruled_content(media_box: [f32; 4]) -> Vec<u8> {
    let [x0, y0, x1, y1] = media_box;
    let mut out = String::new();
    let _ = writeln!(out, "q");
    let _ = writeln!(out, "{TEMPLATE_LINE_RGB}");
    let _ = writeln!(out, "{GRID_LINE_WIDTH_PT} w");
    let mut y = y0 + RULED_STEP_PT;
    while y < y1 - 0.01 {
        let _ = writeln!(out, "{x0:.2} {y:.2} m {x1:.2} {y:.2} l S");
        y += RULED_STEP_PT;
    }
    let _ = writeln!(out, "Q");
    out.into_bytes()
}

/// Dotted page: small filled dots on a 5 mm square lattice.
fn dotted_content(media_box: [f32; 4]) -> Vec<u8> {
    let [x0, y0, x1, y1] = media_box;
    let mut out = String::new();
    let _ = writeln!(out, "q");
    let _ = writeln!(out, "{TEMPLATE_FILL_RGB}");
    // Dots are drawn as one path per *row band*: a row of dots is a sequence
    // of `m ... l l l f` diamonds; at 0.45 pt radius a diamond is
    // indistinguishable from a circle and the stream stays small.
    let radius = DOT_RADIUS_PT;
    let mut y = y0 + DOT_STEP_PT;
    while y < y1 - 0.01 {
        let mut x = x0 + DOT_STEP_PT;
        while x < x1 - 0.01 {
            let _ = writeln!(
                out,
                "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l f",
                x + radius,
                y,
                x,
                y + radius,
                x - radius,
                y,
                x,
                y - radius,
            );
            x += DOT_STEP_PT;
        }
        y += DOT_STEP_PT;
    }
    let _ = writeln!(out, "Q");
    out.into_bytes()
}

/// Isometric page: two families of evenly spaced lines at +30° and −30° to
/// the horizontal (and, optionally, vertical lines), forming the classic
/// isometric paper grid.
fn isometric_content(media_box: [f32; 4]) -> Vec<u8> {
    let [x0, y0, x1, y1] = media_box;
    let mut out = String::new();
    let _ = writeln!(out, "q");
    let _ = writeln!(out, "{TEMPLATE_LINE_RGB}");
    let _ = writeln!(out, "{GRID_LINE_WIDTH_PT} w");
    // Lines at ±30°: a family of parallel lines `y = tan(30°)·x + c` clipped
    // to the page box. The step is measured along the vertical axis so the
    // perpendicular distance between lines is `step·cos(30°)` ≈ 6 mm for the
    // 5 mm step (an isometric lattice).
    let slope = (std::f32::consts::PI / 6.0).tan(); // tan 30° ≈ 0.5774
    let mut c = y0 - (x1 - x0) * slope;
    let c_max = y1 + (x1 - x0) * slope;
    while c <= c_max + 0.01 {
        // y = slope*x + c  ->  at x0 and x1
        let (ax, ay) = (x0, slope * x0 + c);
        let (bx, by) = (x1, slope * x1 + c);
        // Clip a segment to the page box (Liang–Barsky).
        if let Some((p0, p1)) = clip_segment((ax, ay), (bx, by), [x0, y0, x1, y1]) {
            let _ = writeln!(out, "{:.2} {:.2} m {:.2} {:.2} l S", p0.0, p0.1, p1.0, p1.1);
        }
        c += ISOMETRIC_STEP_PT;
    }
    // The mirrored family: y = -slope·x + c
    let mut c = y0 + slope * x0;
    let c_max = y1 + slope * x1;
    while c <= c_max + 0.01 {
        let (ax, ay) = (x0, -slope * x0 + c);
        let (bx, by) = (x1, -slope * x1 + c);
        if let Some((p0, p1)) = clip_segment((ax, ay), (bx, by), [x0, y0, x1, y1]) {
            let _ = writeln!(out, "{:.2} {:.2} m {:.2} {:.2} l S", p0.0, p0.1, p1.0, p1.1);
        }
        c += ISOMETRIC_STEP_PT;
    }
    let _ = writeln!(out, "Q");
    out.into_bytes()
}

/// Hexagonal page: a pointy-top honeycomb, built from a small tiling
/// *pattern* (a tiling-pattern cell holding two staggered hexagon outlines)
/// so the page content stream is just one filled rectangle — the file does
/// not grow with the page size.
///
/// The function returns `(page content, pattern cell content)`.
fn hexagonal_content(media_box: [f32; 4]) -> (Vec<u8>, Vec<u8>) {
    let [x0, y0, x1, y1] = media_box;
    let size = HEX_STEP_PT;
    let half_width = size * 0.5;
    // The pattern cell is `size` × `3·size` with the hexagon centres
    // (half_width, 0.5·size) and (size, 2·size); `build_template_page` sets
    // the cell's XStep/YStep from the returned bbox.
    let mut cell = String::new();
    let _ = writeln!(cell, "{TEMPLATE_LINE_RGB}");
    let _ = writeln!(cell, "{GRID_LINE_WIDTH_PT} w");
    let hex = |cx: f32, cy: f32, out: &mut String| {
        let v = [
            (cx, cy - size),
            (cx + half_width, cy - size * 0.5),
            (cx + half_width, cy + size * 0.5),
            (cx, cy + size),
            (cx - half_width, cy + size * 0.5),
            (cx - half_width, cy - size * 0.5),
        ];
        let _ = write!(out, "{:.2} {:.2} m", v[0].0, v[0].1);
        for point in &v[1..] {
            let _ = write!(out, " {:.2} {:.2} l", point.0, point.1);
        }
        let _ = writeln!(out, " S");
    };
    hex(half_width, size * 0.5, &mut cell);
    hex(size, size * 2.0, &mut cell);

    let mut out = String::new();
    let _ = writeln!(out, "q");
    let _ = writeln!(out, "/Pattern cs /P0 scn");
    let _ = writeln!(out, "{x0:.2} {y0:.2} {:.2} {:.2} re f", x1 - x0, y1 - y0);
    let _ = writeln!(out, "Q");
    (out.into_bytes(), cell.into_bytes())
}

/// Clips the segment `a → b` to the axis-aligned box `[bx0, by0, bx1, by1]`
/// (Liang–Barsky). Returns the clipped endpoints, or `None` when the segment
/// does not intersect the box.
fn clip_segment(a: (f32, f32), b: (f32, f32), box_: [f32; 4]) -> Option<((f32, f32), (f32, f32))> {
    let [bx0, by0, bx1, by1] = box_;
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    let checks = [
        (-dx, a.0 - bx0),
        (dx, bx1 - a.0),
        (-dy, a.1 - by0),
        (dy, by1 - a.1),
    ];
    for (p, q) in checks {
        if p.abs() <= f32::EPSILON {
            if q < 0.0 {
                return None;
            }
            continue;
        }
        let r = q / p;
        if p < 0.0 {
            t0 = t0.max(r);
        } else {
            t1 = t1.min(r);
        }
        if t0 > t1 {
            return None;
        }
    }
    Some((
        (a.0 + dx * t0, a.1 + dy * t0),
        (a.0 + dx * t1, a.1 + dy * t1),
    ))
}

// --- page export plumbing ---------------------------------------------------

/// Copies objects reachable from selected pages into a fresh document.
struct PageExporter<'a> {
    source: &'a Document,
    target: Document,
    /// Map of source object id -> target object id.
    mapping: std::collections::HashMap<ObjectId, ObjectId>,
    /// Objects still to copy (recursive references).
    pending: Vec<ObjectId>,
}

struct CopiedContent {
    /// A temporary page dictionary holding the copied page entries.
    dictionary: Dictionary,
}

impl PageExporter<'_> {
    /// Copies the page's `/Resources` and `/Contents` (and everything they
    /// reference) into the target document.
    fn copy_page_content(
        &mut self,
        source_id: ObjectId,
        parent_pages: ObjectId,
        media_box: [f32; 4],
    ) -> Result<CopiedContent> {
        let _ = media_box;
        let source_dict = self
            .source
            .get_dictionary(source_id)
            .map_err(pdf_err)?
            .clone();
        let mut entries = Dictionary::new();

        for key in [b"Resources".as_slice(), b"Contents".as_slice()] {
            if let Ok(value) = source_dict.get(key) {
                let copied = self.copy_object(value.clone())?;
                entries.set(key.to_vec(), copied);
            }
        }
        if let Ok(rotate) = source_dict.get(b"Rotate") {
            entries.set("Rotate", rotate.clone());
        }
        // Resolve any pending references now that the page entries are copied.
        self.drain_pending()?;
        let _ = parent_pages;
        Ok(CopiedContent {
            dictionary: entries,
        })
    }

    /// Copies an object (recursively) into the target document, remapping
    /// references. Streams keep their data; dictionaries/arrays are cloned with
    /// their references remapped.
    fn copy_object(&mut self, object: Object) -> Result<Object> {
        match object {
            Object::Reference(id) => {
                if let Some(&mapped) = self.mapping.get(&id) {
                    return Ok(Object::Reference(mapped));
                }
                // Reserve a target id first (handles cycles).
                let target_id = self.target.new_object_id();
                self.mapping.insert(id, target_id);
                self.pending.push(id);
                Ok(Object::Reference(target_id))
            }
            Object::Array(values) => {
                let mut copied = Vec::with_capacity(values.len());
                for value in values {
                    copied.push(self.copy_object(value)?);
                }
                Ok(Object::Array(copied))
            }
            Object::Dictionary(dict) => {
                let mut copied = Dictionary::new();
                for (key, value) in dict.iter() {
                    let value = self.copy_object(value.clone())?;
                    copied.set(key.clone(), value);
                }
                Ok(Object::Dictionary(copied))
            }
            Object::Stream(mut stream) => {
                let dict = std::mem::replace(&mut stream.dict, Dictionary::new());
                let mut copied = Dictionary::new();
                for (key, value) in dict.iter() {
                    if key.eq_ignore_ascii_case(b"Length") {
                        continue;
                    }
                    let value = self.copy_object(value.clone())?;
                    copied.set(key.clone(), value);
                }
                stream.dict = copied;
                Ok(Object::Stream(stream))
            }
            other => Ok(other),
        }
    }

    /// Copies all pending referenced objects into the target document.
    fn drain_pending(&mut self) -> Result<()> {
        while let Some(id) = self.pending.pop() {
            let Some(&target_id) = self.mapping.get(&id) else {
                continue;
            };
            let Ok(source_object) = self.source.get_object(id) else {
                continue;
            };
            let copied = self.copy_object(source_object.clone())?;
            self.target.set_object(target_id, copied);
        }
        Ok(())
    }
}

// --- image annotations ------------------------------------------------------

/// Whether an annotation dictionary is a pdfnotes image annotation.
fn is_image_annot_dict(dict: &Dictionary) -> bool {
    is_image_subtype(dict) && is_pdfnotes_dict(dict)
}

/// Builds the `/Annot` annotation for an image: an image XObject as the
/// appearance (`/AP /N`), positioned by `/Rect`; the original image bytes and
/// placement are stored in the private payload (`/PieceInfo`).
fn build_image_annotation(
    doc: &mut Document,
    image: &ImageElement,
    space: PageSpace,
    layer: ObjectId,
    index: usize,
) -> ObjectId {
    // /Rect in PDF user space (unrotated MediaBox, bottom-left origin): map
    // the four displayed corners of the image through the page rotation and
    // take their bounding box.
    let corners = [
        InkPoint::new(image.origin.x, image.origin.y),
        InkPoint::new(image.origin.x + image.width_pt, image.origin.y),
        InkPoint::new(
            image.origin.x + image.width_pt,
            image.origin.y + image.height_pt,
        ),
        InkPoint::new(image.origin.x, image.origin.y + image.height_pt),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for corner in corners {
        let (x, y) = space.to_pdf(corner);
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let rect = [min_x, min_y, max_x, max_y];
    // The appearance stream paints the image into the annotation /BBox in its
    // own (displayed) orientation: on a rotated page the form is rotated back
    // so the image appears upright inside the rotated /Rect.
    let (w, h) = (image.width_pt, image.height_pt);

    // The appearance stream draws the image XObject scaled to the annotation
    // rectangle. The image is a Form XObject with its own bbox starting at 0,0.
    let image_stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => i64::from(image.pixel_width),
            "Height" => i64::from(image.pixel_height),
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        flate_rgb_pixels(image),
    );
    let image_id = doc.add_object(image_stream);
    // Map the unit square to the image size (the Do operator paints a unit
    // square for XObjects): `width 0 0 height 0 0 cm` then `Im0 Do`.
    // On a rotated page the form's own space follows the displayed page (the
    // /Rect is axis-aligned in user space), so the image is painted upright
    // relative to the displayed page: the form gets the swapped extent and a
    // rotation that undoes the page rotation inside the box.
    let (bw, bh) = match space.rotation {
        90 | 270 => (h, w),
        _ => (w, h),
    };
    let appearance = match space.rotation {
        90 => format!("q 0 {w} -{h} 0 {h} 0 cm\n/Im0 Do\nQ\n", w = w, h = h),
        180 => format!("q -{w} 0 0 -{h} {w} {h} cm\n/Im0 Do\nQ\n", w = w, h = h),
        270 => format!("q 0 -{w} {h} 0 0 {w} cm\n/Im0 Do\nQ\n", w = w, h = h),
        _ => format!("q {w} 0 0 {h} 0 0 cm\n/Im0 Do\nQ\n", w = w, h = h),
    };
    let form_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "FormType" => 1,
            "BBox" => real_array(&[0.0, 0.0, bw, bh]),
            "Resources" => dictionary! {
                "XObject" => dictionary! { "Im0" => Object::Reference(image_id) },
            },
        },
        appearance.into_bytes(),
    ));

    doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Image",
        "Rect" => real_array(&rect),
        "T" => text_string("pdfnotes"),
        "NM" => text_string(&format!("pdfnotes-image-{index}-{}", image.id.value())),
        "M" => text_string("D:20250101000000Z"),
        "F" => 4,
        "AP" => dictionary! { "N" => Object::Reference(form_id) },
        "OC" => Object::Reference(layer),
        "PieceInfo" => dictionary! {
            APP_KEY => dictionary! {
                "LastModified" => text_string("D:20250101000000Z"),
                "Private" => image_payload(image),
            },
        },
    })
}

/// Encodes the image pixels as Flate-compressed RGB8 (for a PDF image XObject).
///
/// The original encoded bytes (PNG/JPEG) are stored losslessly in the private
/// payload; this RGB stream is what other viewers paint from the `/AP`.
fn flate_rgb_pixels(image: &ImageElement) -> Vec<u8> {
    use std::io::Write as _;
    let mut rgb = Vec::with_capacity((image.pixel_width * image.pixel_height * 3) as usize);
    if image.format == ImageFormat::Png
        && let Some(decoded) = decode_png_rgb8(&image.data)
    {
        rgb = decoded;
    }
    // Raw deflate stream (PDF /FlateDecode is zlib).
    let mut out = Vec::new();
    {
        let mut encoder = flate2::write::ZlibEncoder::new(&mut out, flate2::Compression::fast());
        let _ = encoder.write_all(&rgb);
        let _ = encoder.finish();
    }
    // Fallback to a valid (black) image if decoding failed.
    if out.is_empty() {
        let black = vec![0u8; (image.pixel_width * image.pixel_height * 3) as usize];
        let mut encoder = flate2::write::ZlibEncoder::new(&mut out, flate2::Compression::fast());
        let _ = encoder.write_all(&black);
        let _ = encoder.finish();
    }
    out
}

/// Private payload of an image annotation: format, placement and the original
/// encoded bytes (lossless roundtrip).
fn image_payload(image: &ImageElement) -> Dictionary {
    let format = match image.format {
        ImageFormat::Png => 0,
        ImageFormat::Jpeg => 1,
    };
    dictionary! {
        "V" => FORMAT_VERSION as i64,
        "Id" => image.id.value() as i64,
        "F" => format,
        "X" => real(image.origin.x),
        "Y" => real(image.origin.y),
        "W" => real(image.width_pt),
        "H" => real(image.height_pt),
        "PW" => i64::from(image.pixel_width),
        "PH" => i64::from(image.pixel_height),
        "D" => Object::String(image.data.clone(), lopdf::StringFormat::Literal),
    }
}

fn decode_image(doc: &Document, page: usize, dict: &Dictionary) -> Option<ImageElement> {
    let app = piece_info(dict)?;
    let private = private_from_app(doc, &app)?;
    let data = match private.get(b"D").ok()? {
        Object::String(bytes, _) => bytes.clone(),
        _ => return None,
    };
    let format = match private.get(b"F").ok()?.as_i64().ok()? {
        0 => ImageFormat::Png,
        1 => ImageFormat::Jpeg,
        _ => return None,
    };
    let id = private
        .get(b"Id")
        .ok()
        .and_then(|value| value.as_i64().ok())
        .filter(|value| *value >= 0)
        .map(|value| StrokeId::new(value as u64))?;
    let origin = InkPoint::new(
        private.get(b"X").ok()?.as_float().ok()?,
        private.get(b"Y").ok()?.as_float().ok()?,
    );
    let width_pt = private.get(b"W").ok()?.as_float().ok()?;
    let height_pt = private.get(b"H").ok()?.as_float().ok()?;
    let pixel_width = private.get(b"PW").ok()?.as_i64().ok()?.max(1) as u32;
    let pixel_height = private.get(b"PH").ok()?.as_i64().ok()?.max(1) as u32;
    Some(ImageElement {
        id,
        page,
        origin,
        width_pt,
        height_pt,
        pixel_width,
        pixel_height,
        data,
        format,
    })
}

fn image_hash(image: &ImageElement) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut write = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    write(&image.id.value().to_le_bytes());
    write(&(image.page as u64).to_le_bytes());
    for value in [
        image.origin.x,
        image.origin.y,
        image.width_pt,
        image.height_pt,
    ] {
        write(&value.to_bits().to_le_bytes());
    }
    write(&(image.data.len() as u64).to_le_bytes());
    write(&image.data);
    hash
}

/// Decodes a PNG's pixels to RGB8 (used for the PDF image XObject stream).
/// Supports 8-bit RGB/RGBA/grayscale PNGs (no interlacing promise needed for
/// screenshots; falls back to `None` on anything unusual).
fn decode_png_rgb8(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let info = reader.next_frame(&mut buffer).ok()?;
    let data = &buffer[..info.buffer_size()];
    match info.color_type {
        png::ColorType::Rgb => Some(data.to_vec()),
        png::ColorType::Rgba => {
            let mut rgb = Vec::with_capacity((info.width * info.height * 3) as usize);
            for px in data.chunks_exact(4) {
                // Composite alpha over white.
                let alpha = px[3] as u16;
                for channel in &px[..3] {
                    let value = (*channel as u16 * alpha + 255 * (255 - alpha)) / 255;
                    rgb.push(value as u8);
                }
            }
            Some(rgb)
        }
        png::ColorType::Grayscale => {
            let mut rgb = Vec::with_capacity(data.len() * 3);
            for value in data {
                rgb.extend_from_slice(&[*value, *value, *value]);
            }
            Some(rgb)
        }
        png::ColorType::GrayscaleAlpha => {
            let mut rgb = Vec::with_capacity(data.len() / 2 * 3);
            for px in data.chunks_exact(2) {
                let alpha = px[1] as u16;
                let value = ((px[0] as u16 * alpha + 255 * (255 - alpha)) / 255) as u8;
                rgb.extend_from_slice(&[value, value, value]);
            }
            Some(rgb)
        }
        png::ColorType::Indexed => None,
    }
}
