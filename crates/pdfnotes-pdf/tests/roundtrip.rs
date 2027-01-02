//! Behavioural tests for the PDF annotation write path: strokes are written
//! as native `/Ink` annotations with appearance streams and private data, and
//! read back into the same strokes.

use lopdf::dictionary;
use pdfnotes_ink::{InkPoint, Rgba8, Stroke, StrokeId, StrokeKind, StrokeStyle};
use pdfnotes_pdf::{AnnotatedPdf, PdfInk};
use pdfnotes_testkit::{PageSpec, PdfBuilder};

fn pen_stroke(id: u64, page: usize) -> Stroke {
    Stroke {
        id: StrokeId::new(id),
        page,
        style: StrokeStyle::PEN,
        points: vec![
            InkPoint::new(100.0, 120.0),
            InkPoint::new(140.0, 160.0),
            InkPoint::new(200.0, 150.0),
        ],
        pressures: vec![0.6, 0.8, 0.7],
        sharp: false,
    }
}

fn highlight_stroke(id: u64, page: usize) -> Stroke {
    Stroke {
        id: StrokeId::new(id),
        page,
        style: StrokeStyle::highlighter(pdfnotes_ink::StrokeSize::Large),
        points: vec![InkPoint::new(50.0, 300.0), InkPoint::new(350.0, 302.0)],
        pressures: vec![0.9, 0.9],
        sharp: false,
    }
}

fn blank_doc() -> Vec<u8> {
    PdfBuilder::new()
        .page(PageSpec::blank(595.0, 842.0))
        .page(PageSpec::blank(595.0, 842.0))
        .build()
}

fn open(bytes: Vec<u8>) -> AnnotatedPdf {
    AnnotatedPdf::open(bytes).expect("fixture must open")
}

#[test]
fn a_pdf_without_annotations_reads_back_no_strokes() {
    let pdf = open(blank_doc());
    assert_eq!(pdf.page_count(), 2);
    assert!(pdf.read_annotations().unwrap().is_empty());
}

#[test]
fn invalid_bytes_are_rejected() {
    assert!(AnnotatedPdf::open(b"not a pdf".to_vec()).is_err());
}

#[test]
fn stroke_roundtrips_through_the_pdf() {
    let mut pdf = open(blank_doc());
    let stroke = pen_stroke(7, 0);
    pdf.write_annotations(std::slice::from_ref(&stroke))
        .unwrap();

    let saved = pdf.save().unwrap();
    let reloaded = open(saved);
    let read: Vec<PdfInk> = reloaded.read_annotations().unwrap();

    assert_eq!(read.len(), 1);
    let ink = &read[0];
    assert_eq!(ink.page, 0);
    assert_eq!(ink.id, Some(stroke.id));
    assert_eq!(ink.stroke.style, stroke.style);
    assert_eq!(ink.stroke.points, stroke.points);
    assert_eq!(ink.stroke.pressures, stroke.pressures);
}

#[test]
fn highlighter_and_size_presets_survive_the_roundtrip() {
    let mut pdf = open(blank_doc());
    let highlight = highlight_stroke(2, 1);
    let pen = pen_stroke(3, 0);
    pdf.write_annotations(&[pen.clone(), highlight.clone()])
        .unwrap();

    let read = open(pdf.save().unwrap()).read_annotations().unwrap();
    let read_pen = read.iter().find(|ink| ink.page == 0).unwrap();
    let read_highlight = read.iter().find(|ink| ink.page == 1).unwrap();

    assert_eq!(read_pen.stroke.style.kind, StrokeKind::Pen);
    assert_eq!(read_pen.stroke.style, pen.style);
    assert_eq!(read_highlight.stroke.style, highlight.style);
    assert_eq!(read_highlight.stroke.points, highlight.points);
}

#[test]
fn custom_colors_roundtrip_exactly() {
    let mut pdf = open(blank_doc());
    let mut stroke = pen_stroke(1, 0);
    stroke.style = StrokeStyle {
        color: Rgba8::new(12, 34, 56, 200),
        width_pt: 4.5,
        ..stroke.style
    };
    pdf.write_annotations(std::slice::from_ref(&stroke))
        .unwrap();

    let read = open(pdf.save().unwrap()).read_annotations().unwrap();
    assert_eq!(read[0].stroke.style.color, stroke.style.color);
    assert_close(read[0].stroke.style.width_pt, stroke.style.width_pt);
}

#[test]
fn writing_replaces_previous_annotations() {
    let mut pdf = open(blank_doc());
    pdf.write_annotations(&[pen_stroke(1, 0)]).unwrap();
    pdf.write_annotations(&[highlight_stroke(2, 1)]).unwrap();

    let read = open(pdf.save().unwrap()).read_annotations().unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].page, 1);
    assert_eq!(read[0].stroke.style.kind, StrokeKind::Highlighter);
}

#[test]
fn writing_an_empty_list_removes_all_ink() {
    let mut pdf = open(blank_doc());
    pdf.write_annotations(&[pen_stroke(1, 0)]).unwrap();
    pdf.write_annotations(&[]).unwrap();

    let read = open(pdf.save().unwrap()).read_annotations().unwrap();
    assert!(read.is_empty());
}

#[test]
fn the_ink_annotation_is_a_native_pdf_ink_annotation() {
    let mut pdf = open(blank_doc());
    pdf.write_annotations(&[pen_stroke(1, 0)]).unwrap();
    let saved = pdf.save().unwrap();

    let doc = lopdf::Document::load_mem(&saved).unwrap();
    let page_id = doc.get_pages()[&1];
    let annots = doc.get_page_annotations(page_id).unwrap();
    assert_eq!(annots.len(), 1);
    // Text watermarks are the only ink-annotations allowed; ours is an /Ink.
    let annot = annots[0];
    assert_eq!(annot.get(b"Subtype").unwrap().as_name().unwrap(), b"Ink");
    assert!(annot.get(b"Rect").is_ok());
    assert!(annot.has(b"AP"));
    assert!(annot.get(b"PieceInfo").is_ok());
    assert!(annot.get(b"OC").is_ok());

    // The appearance is a Form XObject stream and /InkList has one polyline.
    let ap = annot.get(b"AP").unwrap().as_dict().unwrap();
    let normal = ap.get(b"N").unwrap();
    let object = doc.dereference(normal).unwrap().1;
    let stream = object.as_stream().unwrap();
    assert_eq!(
        stream.dict.get(b"Subtype").unwrap().as_name().unwrap(),
        b"Form"
    );
    // /InkList is an array of ink paths, each an array of [x y] points. One
    // stroke = one path with three points.
    let ink_list = annot.get(b"InkList").unwrap().as_array().unwrap();
    assert_eq!(ink_list.len(), 1);
    let path = ink_list[0].as_array().unwrap();
    assert_eq!(path.len(), 3);
}

#[test]
fn ink_list_is_flipped_to_the_pdf_bottom_left_origin() {
    let mut pdf = open(blank_doc());
    pdf.write_annotations(&[pen_stroke(1, 0)]).unwrap();
    let saved = pdf.save().unwrap();

    let doc = lopdf::Document::load_mem(&saved).unwrap();
    let page_id = doc.get_pages()[&1];
    let annot = doc.get_page_annotations(page_id).unwrap()[0];
    let ink_list = annot.get(b"InkList").unwrap().as_array().unwrap();
    let point = ink_list[0].as_array().unwrap()[0]
        .as_array()
        .unwrap()
        .clone();
    let y = point[1].as_float().unwrap();

    // First point is (100, 120) in the top-left origin on an 842 pt page ->
    // 842 - 120 = 722 in PDF coordinates.
    assert_close(y, 722.0);
}

#[test]
fn appearance_stream_is_a_form_xobject_covering_the_ink() {
    let mut pdf = open(blank_doc());
    pdf.write_annotations(&[pen_stroke(1, 0)]).unwrap();
    let saved = pdf.save().unwrap();

    let doc = lopdf::Document::load_mem(&saved).unwrap();
    let page_id = doc.get_pages()[&1];
    let annot = doc.get_page_annotations(page_id).unwrap()[0];
    let ap = annot.get(b"AP").unwrap().as_dict().unwrap();
    let normal = ap.get(b"N").unwrap();
    let stream = doc.dereference(normal).unwrap().1.as_stream().unwrap();
    let bbox = stream.dict.get(b"BBox").unwrap().as_array().unwrap();
    // The form box starts at the origin and covers the ink extent:
    // 100..200 x 120..160 pt (a 100 x 40 box), padded by half the stroke width
    // plus one point of safety on every side.
    let pad = pdfnotes_ink::StrokeStyle::PEN_WIDTH_PT / 2.0 + 1.0;
    assert_close(bbox[0].as_float().unwrap(), 0.0);
    assert_close(bbox[1].as_float().unwrap(), 0.0);
    assert_close(bbox[2].as_float().unwrap(), 100.0 + 2.0 * pad);
    assert_close(bbox[3].as_float().unwrap(), 40.0 + 2.0 * pad);
    assert_eq!(
        stream.dict.get(b"Subtype").unwrap().as_name().unwrap(),
        b"Form"
    );
    let content = stream.get_plain_content().unwrap();
    assert!(!content.is_empty(), "appearance must paint something");
}

#[test]
fn annotation_is_tagged_with_the_optional_content_layer() {
    let mut pdf = open(blank_doc());
    pdf.write_annotations(&[pen_stroke(1, 0)]).unwrap();
    let saved = pdf.save().unwrap();

    let doc = lopdf::Document::load_mem(&saved).unwrap();
    let page_id = doc.get_pages()[&1];
    let annot = doc.get_page_annotations(page_id).unwrap()[0];
    let oc = annot.get(b"OC").unwrap().as_reference().unwrap();
    let oc_dict = doc.get_dictionary(oc).unwrap();
    assert_eq!(oc_dict.get(b"Type").unwrap().as_name().unwrap(), b"OCG");
    assert!(oc_dict.has(b"Name"));

    let catalog = doc.catalog().unwrap();
    let oc_properties = catalog.get(b"OCProperties").unwrap().as_dict().unwrap();
    let xref_ok = doc.get_object(oc).is_ok();
    assert!(xref_ok);
    assert!(oc_properties.has(b"OCGs"));
    let ocgs = oc_properties.get(b"OCGs").unwrap().as_array().unwrap();
    assert!(ocgs.iter().any(|item| item.as_reference().ok() == Some(oc)));
}

#[test]
fn annotations_of_multiple_pages_are_attached_to_their_pages() {
    let mut pdf = open(blank_doc());
    pdf.write_annotations(&[pen_stroke(1, 0), highlight_stroke(2, 1)])
        .unwrap();
    let saved = pdf.save().unwrap();

    let doc = lopdf::Document::load_mem(&saved).unwrap();
    let pages = doc.get_pages();
    assert_eq!(doc.get_page_annotations(pages[&1]).unwrap().len(), 1);
    assert_eq!(doc.get_page_annotations(pages[&2]).unwrap().len(), 1);
}

#[test]
fn foreign_annotations_on_the_page_are_preserved() {
    let bytes = fixture_with_link_annotation();

    let mut pdf = open(bytes);
    pdf.write_annotations(&[pen_stroke(1, 0)]).unwrap();
    let saved = pdf.save().unwrap();

    let doc = lopdf::Document::load_mem(&saved).unwrap();
    let annots = doc.get_page_annotations(doc.get_pages()[&1]).unwrap();
    assert_eq!(annots.len(), 2);
    assert!(
        annots
            .iter()
            .any(|a| a.get(b"Subtype").unwrap().as_name().unwrap() == b"Link")
    );
}

#[test]
fn foreign_annotations_are_not_read_as_ink() {
    let bytes = fixture_with_link_annotation();

    let read = open(bytes).read_annotations().unwrap();
    assert!(read.is_empty());
}

#[test]
fn repeated_incremental_saves_keep_one_annotation_per_stroke() {
    let mut pdf = open(blank_doc());
    pdf.write_annotations(&[pen_stroke(1, 0)]).unwrap();
    let first = pdf.save().unwrap();

    let mut reopened = open(first);
    let mut strokes: Vec<Stroke> = reopened
        .read_annotations()
        .unwrap()
        .into_iter()
        .map(|ink| ink.stroke)
        .collect();
    strokes.push(highlight_stroke(2, 1));
    reopened.write_annotations(&strokes).unwrap();
    let second = reopened.save().unwrap();

    let after = open(second.clone()).read_annotations().unwrap();
    assert_eq!(after.len(), 2);

    // Saving without changes must not duplicate annotations either.
    let mut stable = open(open(blank_doc()).save().unwrap());
    stable.write_annotations(&[pen_stroke(1, 0)]).unwrap();
    let once = stable.save().unwrap();
    let mut again = open(once.clone());
    again.write_annotations(&[pen_stroke(1, 0)]).unwrap();
    let twice = again.save().unwrap();
    assert_eq!(open(twice).read_annotations().unwrap().len(), 1);
}

#[test]
fn annotations_survive_a_compacting_rewrite() {
    let mut pdf = open(blank_doc());
    pdf.write_annotations(&[pen_stroke(1, 0), highlight_stroke(2, 1)])
        .unwrap();
    let written = pdf.save_compact().unwrap();

    let doc = lopdf::Document::load_mem(&written).unwrap();
    // A compacting save rewrites the whole file: one revision only.
    assert_eq!(doc.revision_count(), 1);
    let read = open(written).read_annotations().unwrap();
    assert_eq!(read.len(), 2);
}

#[test]
fn incremental_and_compacting_saves_are_both_valid_pdfs_for_the_renderer() {
    let mut pdf = open(blank_doc());
    pdf.write_annotations(&[pen_stroke(1, 0), pen_stroke(3, 1)])
        .unwrap();
    for bytes in [pdf.save().unwrap(), pdf.save_compact().unwrap()] {
        let renderer = pdfnotes_render::PdfDocument::open(bytes).unwrap();
        assert_eq!(renderer.page_count(), 2);
    }
}

#[test]
fn the_rendered_appearance_contains_ink_pixels() {
    // Render page 2 of a document whose only ink is on page 2 and compare
    // against a blank document: the appearance stream must visibly paint.
    let mut pdf = open(blank_doc());
    let mut stroke = pen_stroke(1, 1);
    stroke.style = StrokeStyle {
        width_pt: 8.0,
        ..StrokeStyle::PEN
    };
    pdf.write_annotations(&[stroke]).unwrap();
    let saved = pdf.save_compact().unwrap();

    let with_ink = render_gray(&saved, 1);
    let blank = render_gray(&blank_doc(), 1);
    assert_eq!(with_ink.len(), blank.len());
    let changed: usize = with_ink
        .iter()
        .zip(blank.iter())
        .filter(|(a, b)| (**a as i32 - **b as i32).abs() > 32)
        .count();
    assert!(
        changed > 50,
        "expected the annotation appearance to change pixels, changed {changed}"
    );
}

#[test]
fn a_single_point_stroke_survives_the_roundtrip() {
    let mut pdf = open(blank_doc());
    let dot = Stroke {
        id: StrokeId::new(5),
        page: 0,
        style: StrokeStyle::PEN,
        points: vec![InkPoint::new(10.0, 20.0)],
        pressures: vec![1.0],
        sharp: false,
    };
    pdf.write_annotations(std::slice::from_ref(&dot)).unwrap();
    let read = open(pdf.save().unwrap()).read_annotations().unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].stroke.points, dot.points);
    assert_eq!(read[0].stroke.pressures, dot.pressures);
}

#[test]
fn strokes_without_pressures_roundtrip_without_pressures() {
    let mut pdf = open(blank_doc());
    let mut stroke = pen_stroke(1, 0);
    stroke.pressures.clear();
    pdf.write_annotations(std::slice::from_ref(&stroke))
        .unwrap();
    let read = open(pdf.save().unwrap()).read_annotations().unwrap();
    assert!(read[0].stroke.pressures.is_empty());
}

#[test]
fn foreign_ink_without_private_data_is_still_read_as_a_pen_stroke() {
    // An /Ink annotation written by another app: no /PieceInfo, no our key.
    let bytes = fixture_with_annotation(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Ink",
        "Rect" => vec![90.into(), 60.into(), 210.into(), 130.into()],
        "InkList" => vec![lopdf::Object::Array(vec![
            lopdf::Object::Array(vec![100.into(), 100.into()]),
            lopdf::Object::Array(vec![200.into(), 120.into()]),
        ])],
        "C" => vec![1.into(), 0.into(), 0.into()],
        "BS" => dictionary! { "W" => 3 },
    });

    let read = open(bytes).read_annotations().unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].page, 0);
    let stroke = &read[0].stroke;
    assert_eq!(stroke.style.kind, StrokeKind::Pen);
    assert_eq!(stroke.style.color, Rgba8::new(255, 0, 0, 255));
    assert_close(stroke.style.width_pt, 3.0);
    // InkList is in PDF coordinates (bottom-left); 100 -> 842 - 100 = 742.
    assert_eq!(stroke.points.len(), 2);
    assert_close(stroke.points[0].x, 100.0);
    assert_close(stroke.points[0].y, 742.0);
}

#[test]
fn page_sizes_beyond_the_first_are_respected_when_flipping_y() {
    // Second page is a small 200 x 400 page.
    let source = PdfBuilder::new()
        .page(PageSpec::blank(595.0, 842.0))
        .page(PageSpec::blank(200.0, 400.0))
        .build();
    let mut pdf = open(source);
    let stroke = Stroke {
        id: StrokeId::new(1),
        page: 1,
        style: StrokeStyle::PEN,
        points: vec![InkPoint::new(20.0, 50.0), InkPoint::new(60.0, 100.0)],
        pressures: vec![1.0, 1.0],
        sharp: false,
    };
    pdf.write_annotations(&[stroke]).unwrap();
    let saved = pdf.save().unwrap();

    let doc = lopdf::Document::load_mem(&saved).unwrap();
    let annot = doc.get_page_annotations(doc.get_pages()[&2]).unwrap()[0];
    let ink_list = annot.get(b"InkList").unwrap().as_array().unwrap();
    let point = ink_list[0].as_array().unwrap()[0]
        .as_array()
        .unwrap()
        .clone();
    assert_close(point[1].as_float().unwrap(), 350.0);
}

/// A one-page fixture with the given dictionary as its only annotation.
fn fixture_with_annotation(dict: lopdf::Dictionary) -> Vec<u8> {
    let source = PdfBuilder::new()
        .page(PageSpec::blank(595.0, 842.0))
        .build();
    let mut doc = lopdf::Document::load_mem(&source).unwrap();
    let page_id = doc.get_pages()[&1];
    let annot = doc.add_object(dict);
    doc.get_object_mut(page_id)
        .unwrap()
        .as_dict_mut()
        .unwrap()
        .set("Annots", vec![lopdf::Object::Reference(annot)]);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

fn fixture_with_link_annotation() -> Vec<u8> {
    fixture_with_annotation(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Link",
        "Rect" => vec![10.into(), 10.into(), 20.into(), 20.into()],
    })
}

fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 0.01,
        "expected {expected}, got {actual}"
    );
}

fn render_gray(bytes: &[u8], page: usize) -> Vec<u8> {
    let doc = pdfnotes_render::PdfDocument::open(bytes.to_vec()).unwrap();
    let rendered = doc
        .render_page(page, pdfnotes_core::RenderSpec::new(72.0).unwrap())
        .unwrap();
    rendered
        .rgba()
        .chunks_exact(4)
        .map(|px| ((px[0] as u16 + px[1] as u16 + px[2] as u16) / 3) as u8)
        .collect()
}

#[test]
fn write_returns_error_for_unknown_page() {
    let mut pdf = open(blank_doc());
    let mut stroke = pen_stroke(1, 0);
    stroke.page = 9;
    assert!(pdf.write_annotations(&[stroke]).is_err());
}

#[test]
fn read_into_canvas_loads_strokes_into_a_fresh_canvas() {
    let mut pdf = open(blank_doc());
    let strokes = vec![pen_stroke(1, 0), highlight_stroke(2, 1)];
    pdf.write_annotations(&strokes).unwrap();
    let saved = pdf.save().unwrap();

    let reloaded = open(saved);
    let mut canvas = pdfnotes_ink::InkCanvas::new(0);
    reloaded.read_into_canvas(&mut canvas).unwrap();

    assert_eq!(canvas.strokes().len(), 2);
    assert_eq!(canvas.strokes()[0].page, 0);
    assert_eq!(canvas.strokes()[1].page, 1);
    assert_eq!(canvas.strokes()[0].style, strokes[0].style);
    assert_eq!(canvas.strokes()[0].points, strokes[0].points);
    assert_eq!(canvas.strokes()[1].points, strokes[1].points);
}

#[test]
fn read_into_canvas_replaces_the_existing_content() {
    let mut canvas = pdfnotes_ink::InkCanvas::new(0);
    let pdf = open(blank_doc());
    pdf.read_into_canvas(&mut canvas).unwrap();
    assert!(canvas.strokes().is_empty());
}

#[test]
fn highlighter_appearance_uses_multiply_blend_and_alpha() {
    let mut pdf = open(blank_doc());
    pdf.write_annotations(&[highlight_stroke(2, 0)]).unwrap();
    let saved = pdf.save_compact().unwrap();

    let doc = lopdf::Document::load_mem(&saved).unwrap();
    let annot = doc.get_page_annotations(doc.get_pages()[&1]).unwrap()[0].clone();
    let ap = doc
        .dereference(
            annot
                .get(b"AP")
                .unwrap()
                .as_dict()
                .unwrap()
                .get(b"N")
                .unwrap(),
        )
        .unwrap()
        .1
        .as_stream()
        .unwrap()
        .clone();
    let resources = ap.dict.get(b"Resources").unwrap().as_dict().unwrap();
    let ext_gstate = resources.get(b"ExtGState").unwrap().as_dict().unwrap();
    assert_eq!(ext_gstate.len(), 1);
    let (name, state) = ext_gstate.iter().next().unwrap();
    let state = match state {
        lopdf::Object::Reference(id) => doc.get_dictionary(*id).unwrap().clone(),
        other => other.as_dict().unwrap().clone(),
    };
    assert_eq!(state.get(b"BM").unwrap().as_name().unwrap(), b"Multiply");
    let alpha = state.get(b"ca").unwrap().as_float().unwrap();
    assert!(
        (alpha - 120.0 / 255.0).abs() < 0.02,
        "unexpected highlighter alpha {alpha}"
    );
    let content = String::from_utf8(ap.get_plain_content().unwrap()).unwrap();
    assert!(
        content.contains(&format!("{} gs", String::from_utf8_lossy(name))),
        "appearance must select the multiply ExtGState: {content}"
    );
}

#[test]
fn pen_appearance_uses_normal_blending() {
    let mut pdf = open(blank_doc());
    pdf.write_annotations(&[pen_stroke(1, 0)]).unwrap();
    let saved = pdf.save_compact().unwrap();

    let doc = lopdf::Document::load_mem(&saved).unwrap();
    let annot = doc.get_page_annotations(doc.get_pages()[&1]).unwrap()[0].clone();
    let ap = doc
        .dereference(
            annot
                .get(b"AP")
                .unwrap()
                .as_dict()
                .unwrap()
                .get(b"N")
                .unwrap(),
        )
        .unwrap()
        .1
        .as_stream()
        .unwrap()
        .clone();
    let content = String::from_utf8(ap.get_plain_content().unwrap()).unwrap();
    assert!(
        !content.contains(" gs"),
        "pen must not use an ExtGState: {content}"
    );
}

#[test]
fn sharp_shape_stroke_roundtrips() {
    let mut stroke = pen_stroke(77, 0);
    stroke.points = vec![
        InkPoint::new(50.0, 50.0),
        InkPoint::new(250.0, 50.0),
        InkPoint::new(250.0, 150.0),
        InkPoint::new(50.0, 150.0),
        InkPoint::new(50.0, 50.0),
    ];
    stroke.pressures = Vec::new();
    stroke.sharp = true;
    let mut pdf = AnnotatedPdf::open(blank_doc()).unwrap();
    pdf.write_annotations(std::slice::from_ref(&stroke))
        .unwrap();
    let bytes = pdf.save().unwrap();

    let annotations = AnnotatedPdf::open(bytes)
        .unwrap()
        .read_annotations()
        .unwrap();
    assert_eq!(annotations.len(), 1);
    assert!(
        annotations[0].stroke.sharp,
        "the sharp flag survives the PDF roundtrip"
    );
    assert_eq!(annotations[0].stroke.points, stroke.points);
}
