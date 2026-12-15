//! Unit tests for the single internal DOCX metafile module and its one-inch inspection cache.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use f_office_fonts::FontDb;
use f_office_opc::Package;
use f_office_paint::{Image, ImageFormat, ImageId, ImageLoader, ImageRef, next_store_id};
use f_office_warnings::Name;

use super::InspectionCache;
use crate::{MetafileRecordType, MetafileWarning, Options, PreparedDocx, Warning};

/// Builds an EMF file with a 1x1 mm frame, the given records, and an EOF record.
pub(crate) fn build_emf(records: &[(u32, &[i32])]) -> Vec<u8> {
    let le = |values: &[i32]| -> Vec<u8> { values.iter().flat_map(|v| v.to_le_bytes()).collect() };
    let record = |kind: u32, fields: Vec<u8>| -> Vec<u8> {
        let size = u32::try_from(8 + fields.len()).unwrap();
        [
            kind.to_le_bytes().to_vec(),
            size.to_le_bytes().to_vec(),
            fields,
        ]
        .concat()
    };
    let mut header = le(&[0, 0, 99, 99, 0, 0, 100, 100]);
    header.extend_from_slice(&0x464D_4520_u32.to_le_bytes());
    header.extend(le(&[0x10000, 0, 0, 0, 0, 0, 0, 100, 100, 10, 10]));
    let mut file = record(1, header);
    for (kind, fields) in records {
        file.extend(record(*kind, le(fields)));
    }
    file.extend(record(14, le(&[0, 0, 0])));
    file
}

pub(crate) fn utf16_i32_words(text: &str) -> Vec<i32> {
    let units: Vec<i32> = text.encode_utf16().map(i32::from).collect();
    units
        .chunks(2)
        .map(|pair| pair[0] | pair.get(1).map_or(0, |unit| unit << 16))
        .collect()
}

/// Builds an EMF containing both a skipped record warning (`PolyBezier16` invalid) and a text run
/// naming `face`.
fn emf_with_warning_and_text(face: &str, text: &str) -> Vec<u8> {
    let font = [vec![1, 12, 0, 0, 0, 0, 0, 0], utf16_i32_words(face)].concat();
    let count = i32::try_from(text.encode_utf16().count()).unwrap();
    let text_rec = [
        vec![0, 0, 0, 0, 1, 0, 0, 0, 0, count, 76, 0, 0, 0, 0, 0, 0],
        utf16_i32_words(text),
    ]
    .concat();
    build_emf(&[
        (85, &[0, 0, 0, 0, 1, 0]),
        (82, &font),
        (37, &[1]),
        (84, &text_rec),
    ])
}

/// Minimal DOCX package holding an EMF referenced from both `word/document.xml` (twice) and
/// `word/header1.xml` (once).
fn docx_with_shared_emf_across_body_and_header(emf_bytes: &[u8]) -> Vec<u8> {
    let picture = |id: &str| {
        format!(
            r#"<w:p><w:pPr><w:rPr><w:rFonts w:ascii="OtherBodyFace" w:hAnsi="OtherBodyFace"/></w:rPr></w:pPr><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/><wp:docPr id="1" name="P"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="1" name="P"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
        )
    };
    let doc_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
  <w:body>
    {p1}{p2}
    <w:sectPr><w:headerReference w:type="default" r:id="rHdr"/></w:sectPr>
  </w:body>
</w:document>"#,
        p1 = picture("rImg"),
        p2 = picture("rImg")
    );
    let hdr_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
       xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
  {p}
</w:hdr>"#,
        p = picture("rHdrImg")
    );
    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/shared.emf"/>
  <Relationship Id="rHdr" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
</Relationships>"#;
    let hdr_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rHdrImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/shared.emf"/>
</Relationships>"#;
    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="emf" ContentType="image/x-emf"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>
</Types>"#;
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

    f_office_opc::testing::zip([
        (
            "[Content_Types].xml".to_owned(),
            content_types.as_bytes().to_vec(),
        ),
        ("_rels/.rels".to_owned(), root_rels.as_bytes().to_vec()),
        ("word/document.xml".to_owned(), doc_xml.into_bytes()),
        (
            "word/_rels/document.xml.rels".to_owned(),
            doc_rels.as_bytes().to_vec(),
        ),
        ("word/header1.xml".to_owned(), hdr_xml.into_bytes()),
        (
            "word/_rels/header1.xml.rels".to_owned(),
            hdr_rels.as_bytes().to_vec(),
        ),
        ("word/media/shared.emf".to_owned(), emf_bytes.to_vec()),
    ])
    .expect("zip docx")
}

#[derive(Debug)]
struct ToggleLoader {
    available: AtomicBool,
    loads: AtomicUsize,
    bytes: Arc<[u8]>,
}

impl ImageLoader for ToggleLoader {
    fn load(&self, _index: u32) -> Option<Arc<[u8]>> {
        self.loads.fetch_add(1, Ordering::Relaxed);
        self.available
            .load(Ordering::Relaxed)
            .then(|| Arc::clone(&self.bytes))
    }
}

#[test]
fn inspection_cache_reuses_single_play_across_parse_warnings_and_repeated_font_scans() {
    let emf = emf_with_warning_and_text("Calibri", "Hello");
    let docx_bytes = docx_with_shared_emf_across_body_and_header(&emf);
    let package = Package::open(&docx_bytes, &f_office_opc::Limits::default()).expect("package");
    let prepared = PreparedDocx::open(package, &Options::default()).expect("open prepared");

    // 1) Shared EMF referenced in body (twice) and header (once) played exactly ONCE during parse.
    assert_eq!(prepared.parsed.metafile_inspections.play_count(), 1);

    // 2) Warning multiplicity per story part is preserved: once for body part + once for header part.
    let skipped = Warning::Metafile {
        part: Name::new("word/media/shared.emf"),
        warning: MetafileWarning::RecordSkipped {
            record: MetafileRecordType::Emf(85),
        },
    };
    let warning_count = prepared
        .parsed
        .warnings
        .iter()
        .find(|(w, _)| **w == skipped)
        .map(|(_, count)| count);
    assert_eq!(warning_count, Some(2));

    // 3) First font scan (empty FontDb) hits the cached inspection (still 1 play!) and asks for
    //    Calibri from the cached metafile text (the body paragraphs use OtherBodyFace).
    let needs_before = prepared.font_needs_with(&FontDb::new());
    assert_eq!(prepared.parsed.metafile_inspections.play_count(), 1);
    assert!(
        needs_before
            .iter()
            .any(|(asked, _, _)| asked.as_deref() == Some("Calibri")),
        "expected Calibri need from metafile text before font load: {needs_before:?}"
    );

    // 4) Second font scan with Carlito (Calibri's stand-in) loaded still hits cache (1 play!) and
    //    resolves the cached metafile text against the updated FontDb so Calibri is satisfied.
    let mut fonts = FontDb::new();
    let carlito = include_bytes!(concat!(
        env!("F_OFFICE_UNIT_TEST_FONTS"),
        "/Carlito-Regular.ttf"
    ));
    fonts.add_font(carlito.as_slice()).expect("add Carlito");
    let needs_after = prepared.font_needs_with(&fonts);
    assert_eq!(prepared.parsed.metafile_inspections.play_count(), 1);
    assert!(
        !needs_after
            .iter()
            .any(|(asked, _, _)| asked.as_deref() == Some("Calibri")),
        "Calibri should resolve against current FontDb: {needs_after:?}"
    );
}

#[test]
fn non_metafile_lazy_image_never_loads_bytes() {
    let emf: Arc<[u8]> = emf_with_warning_and_text("Lost Sans", "Hi").into();
    let loader = Arc::new(ToggleLoader {
        available: AtomicBool::new(false),
        loads: AtomicUsize::new(0),
        bytes: emf,
    });
    let png_lazy = Image::from_ref(
        ImageFormat::Png,
        ImageRef::new(ImageId::new(next_store_id(), 0), 16, loader.clone()),
    );
    let cache = InspectionCache::default();
    assert!(cache.inspect(&png_lazy).is_none());
    assert_eq!(
        (loader.loads.load(Ordering::Relaxed), cache.play_count()),
        (0, 0)
    );
}

#[test]
fn unavailable_lazy_emf_is_not_cached_as_invalid() {
    let emf: Arc<[u8]> = emf_with_warning_and_text("Lost Sans", "Hi").into();
    let loader = Arc::new(ToggleLoader {
        available: AtomicBool::new(false),
        loads: AtomicUsize::new(0),
        bytes: Arc::clone(&emf),
    });
    let emf_lazy = Image::from_ref(
        ImageFormat::Emf,
        ImageRef::new(
            ImageId::new(next_store_id(), 1),
            emf.len() as u64,
            loader.clone(),
        ),
    );
    let cache = InspectionCache::default();

    // Unavailable bytes return None without poisoning the cache.
    assert!(cache.inspect(&emf_lazy).is_none());
    assert_eq!(
        (loader.loads.load(Ordering::Relaxed), cache.play_count()),
        (1, 0)
    );

    // Once available, one play succeeds and subsequent inspects hit cache.
    loader.available.store(true, Ordering::Relaxed);
    let first = cache.inspect(&emf_lazy).expect("inspection succeeds");
    let second = cache.inspect(&emf_lazy).expect("cached inspection");
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(first.texts[0].face, "Lost Sans");
    assert_eq!(
        (loader.loads.load(Ordering::Relaxed), cache.play_count()),
        (2, 1)
    );
}

#[test]
fn malformed_inline_emf_is_cached_as_invalid() {
    let mut bogus = vec![0_u8; 88];
    bogus[0..4].copy_from_slice(&1_u32.to_le_bytes()); // EMR_HEADER
    bogus[40..44].copy_from_slice(&0x464D_4520_u32.to_le_bytes()); // EMF signature, bad size
    let bad_image = Image::new(bogus);
    let cache = InspectionCache::default();
    assert_eq!(bad_image.format, ImageFormat::Emf);
    assert!(cache.inspect(&bad_image).is_none());
    assert!(cache.inspect(&bad_image).is_none());
    assert_eq!(cache.play_count(), 1);
}
