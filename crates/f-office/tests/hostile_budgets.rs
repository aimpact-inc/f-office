//! Deterministic hostile-input time and memory budget suite.
//!
//! Every untrusted-input parser and renderer must finish cleanly (`Ok` or `Err`, zero panics)
//! inside tight wall-time (`< 2 s` per bomb) and bounded memory budgets using generated inputs
//! only.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::time::{Duration, Instant};

use f_office::{Document, FontDatabase, Length, Limits, Options, Page};
use f_office_docx::testing;
use f_office_opc::{Error as OpcError, Limit as OpcLimit, Package};
use f_office_paint::{FillRule, Image, Item, Orientation, PathCommand, Point, TilingItem};
use f_office_raster::RasterError;
use f_office_svg::{Frame as SvgFrame, PlayOptions, SvgError};
use f_office_xml::{Error as XmlError, Limits as XmlLimits};
use flate2::Compression;
use flate2::write::GzEncoder;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Per-bomb wall-time ceiling: strict `< 2 s` in optimized builds, with headroom in unoptimized
/// debug builds so parallel test runs under CPU contention do not flake while still catching
/// quadratic/exponential regressions.
#[cfg(debug_assertions)]
const MAX_BOMB_TIME: Duration = Duration::from_secs(10);

#[cfg(not(debug_assertions))]
const MAX_BOMB_TIME: Duration = Duration::from_secs(2);

/// Maximum RSS growth allowed for any single bomb on Linux (256 MiB in KiB).
#[cfg(target_os = "linux")]
const MAX_RSS_GROWTH_KIB: u64 = 256 * 1024;

/// Embedded open-source test font supplied via `F_OFFICE_UNIT_TEST_FONTS`.
const CARLITO: &[u8] = include_bytes!(concat!(
    env!("F_OFFICE_UNIT_TEST_FONTS"),
    "/Carlito-Regular.ttf"
));

const DRAWING_NS: &str = concat!(
    r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
    r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
    r#"xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#,
);

const fn pt(points: i64) -> Length {
    Length::from_units(points * Length::UNITS_PER_POINT)
}

const fn inches(count: i64) -> Length {
    Length::from_units(count * Length::UNITS_PER_INCH)
}

/// Builds a font database with one bundled test font for DOCX opens.
fn test_fonts() -> Result<FontDatabase, Box<dyn std::error::Error>> {
    let mut db = FontDatabase::new();
    db.add_font(CARLITO.to_vec())?;
    Ok(db)
}

/// Reads current resident set size in KiB from `/proc/self/status` on Linux.
#[cfg(target_os = "linux")]
fn current_rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

/// Runs `work` and asserts it completes within [`MAX_BOMB_TIME`] and bounded RSS growth.
fn within_budget<T>(name: &str, work: impl FnOnce() -> T) -> T {
    #[cfg(target_os = "linux")]
    let rss_before = current_rss_kib();
    let started = Instant::now();
    let result = work();
    let elapsed = started.elapsed();
    assert!(
        elapsed <= MAX_BOMB_TIME,
        "{name} exceeded budget: {elapsed:?} > {MAX_BOMB_TIME:?}"
    );
    #[cfg(target_os = "linux")]
    if let (Some(before), Some(after)) = (rss_before, current_rss_kib()) {
        let growth = after.saturating_sub(before);
        assert!(
            growth <= MAX_RSS_GROWTH_KIB,
            "{name} RSS grew by {growth} KiB (> {MAX_RSS_GROWTH_KIB} KiB)"
        );
    }
    result
}

/// Builds a ZIP archive containing one highly compressible entry of `uncompressed_bytes` zeros.
fn zip_ratio_bomb(uncompressed_bytes: usize) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer.start_file("word/document.xml", opts)?;
    let chunk = vec![0u8; 65_536];
    let mut remaining = uncompressed_bytes;
    while remaining > 0 {
        let take = remaining.min(chunk.len());
        if let Some(slice) = chunk.get(..take) {
            writer.write_all(slice)?;
        }
        remaining = remaining.saturating_sub(take);
    }
    Ok(writer.finish()?.into_inner())
}

/// Builds a ZIP archive with `count` empty stored entries.
fn zip_many_entries_bomb(count: usize) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut name = String::with_capacity(24);
    for i in 0..count {
        name.clear();
        write!(&mut name, "p/{i}")?;
        writer.start_file(&name, opts)?;
    }
    Ok(writer.finish()?.into_inner())
}

/// Packs a minimal DOCX whose `word/document.xml` is `document_xml`.
fn docx_with_raw_document_xml(document_xml: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    writer.start_file("[Content_Types].xml", opts)?;
    writer.write_all(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?>"#,
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
            r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
            r#"<Default Extension="xml" ContentType="application/xml"/>"#,
            r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
            r#"</Types>"#,
        )
        .as_bytes(),
    )?;
    writer.start_file("_rels/.rels", opts)?;
    writer.write_all(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?>"#,
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
            r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>"#,
            r#"</Relationships>"#,
        )
        .as_bytes(),
    )?;
    writer.start_file("word/document.xml", opts)?;
    writer.write_all(document_xml)?;
    Ok(writer.finish()?.into_inner())
}

/// Packs a DOCX embedding `media` as `word/media/{file_name}` inside an inline drawing.
fn docx_with_picture(
    file_name: &str,
    media: Vec<u8>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let body = format!(
        r#"<w:p><w:r><w:drawing {DRAWING_NS}><wp:inline><wp:extent cx="914400" cy="914400"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rId1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    );
    Ok(testing::docx(&body)
        .relationship(
            testing::DOCUMENT,
            "rId1",
            "image",
            &format!("media/{file_name}"),
        )
        .part(&format!("word/media/{file_name}"), media)
        .zip()?)
}

/// Builds a single EMF+ record (`type`, `flags`, `data`).
fn emf_plus_record(rec_type: u16, flags: u16, data: &[u8]) -> Vec<u8> {
    let pad = (4 - (data.len() % 4)) % 4;
    let data_size = u32::try_from(data.len()).unwrap_or(0);
    let size = data_size
        .saturating_add(12)
        .saturating_add(u32::try_from(pad).unwrap_or(0));
    let mut out = Vec::with_capacity(usize::try_from(size).unwrap_or(12));
    out.extend_from_slice(&rec_type.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&data_size.to_le_bytes());
    out.extend_from_slice(data);
    out.resize(out.len().saturating_add(pad), 0);
    out
}

/// Wraps an EMF+ payload inside a minimal valid EMF file (`100x100` device pixels).
fn wrap_emf_plus(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(140 + payload.len());
    let comment_size = 16u32.saturating_add(u32::try_from(payload.len()).unwrap_or(0));
    let total_bytes = 108u32.saturating_add(comment_size).saturating_add(20);
    // EMR_HEADER (108 bytes).
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&108u32.to_le_bytes());
    for v in [0i32, 0, 100, 100, 0, 0, 2646, 2646] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&0x464D_4520u32.to_le_bytes());
    out.extend_from_slice(&0x0001_0000u32.to_le_bytes());
    out.extend_from_slice(&total_bytes.to_le_bytes());
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&[0u8; 12]);
    for v in [96i32, 96, 25, 25] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&[0u8; 20]);
    // EMR_COMMENT ("EMF+").
    out.extend_from_slice(&70u32.to_le_bytes());
    out.extend_from_slice(&comment_size.to_le_bytes());
    out.extend_from_slice(
        &u32::try_from(payload.len().saturating_add(4))
            .unwrap_or(4)
            .to_le_bytes(),
    );
    out.extend_from_slice(b"EMF+");
    out.extend_from_slice(payload);
    // EMR_EOF (20 bytes).
    out.extend_from_slice(&14u32.to_le_bytes());
    out.extend_from_slice(&20u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&20u32.to_le_bytes());
    out
}

/// Builds a `levels`-deep nested EMF+ metafile where each parent draws its child `draws_per_level` times.
fn nested_emf_plus_bomb(levels: usize, draws_per_level: usize) -> Vec<u8> {
    let ep_hdr = emf_plus_record(
        0x4001,
        0x0001,
        &[
            0x02, 0x10, 0xC0, 0xDB, 0x01, 0x00, 0x00, 0x00, 0x60, 0x00, 0x00, 0x00, 0x60, 0x00,
            0x00, 0x00,
        ],
    );
    let ep_eof = emf_plus_record(0x4002, 0, &[]);
    let mut rect_data = Vec::with_capacity(24);
    rect_data.extend_from_slice(&0xFFFF_0000u32.to_le_bytes());
    rect_data.extend_from_slice(&1u32.to_le_bytes());
    for f in [0.0f32, 0.0, 100.0, 100.0] {
        rect_data.extend_from_slice(&f.to_le_bytes());
    }
    let fill_rect = emf_plus_record(0x400A, 0x8000, &rect_data);
    let mut current =
        wrap_emf_plus(&[ep_hdr.as_slice(), fill_rect.as_slice(), ep_eof.as_slice()].concat());

    let mut draw_data = Vec::with_capacity(48);
    draw_data.extend_from_slice(&0u32.to_le_bytes());
    draw_data.extend_from_slice(&2u32.to_le_bytes());
    for f in [0.0f32, 0.0, 100.0, 100.0] {
        draw_data.extend_from_slice(&f.to_le_bytes());
    }
    draw_data.extend_from_slice(&3u32.to_le_bytes());
    for f in [0.0f32, 0.0, 100.0, 0.0, 0.0, 100.0] {
        draw_data.extend_from_slice(&f.to_le_bytes());
    }
    let draw_img = emf_plus_record(0x401B, 0, &draw_data);

    for _ in 0..levels {
        let mut obj_data = Vec::with_capacity(16 + current.len());
        obj_data.extend_from_slice(&0xDBC0_1002u32.to_le_bytes());
        obj_data.extend_from_slice(&2u32.to_le_bytes());
        obj_data.extend_from_slice(&4u32.to_le_bytes());
        obj_data.extend_from_slice(&u32::try_from(current.len()).unwrap_or(0).to_le_bytes());
        obj_data.extend_from_slice(&current);
        let obj = emf_plus_record(0x4008, 5 << 8, &obj_data);
        let mut payload = Vec::with_capacity(
            ep_hdr.len() + obj.len() + draw_img.len() * draws_per_level + ep_eof.len(),
        );
        payload.extend_from_slice(&ep_hdr);
        payload.extend_from_slice(&obj);
        for _ in 0..draws_per_level {
            payload.extend_from_slice(&draw_img);
        }
        payload.extend_from_slice(&ep_eof);
        current = wrap_emf_plus(&payload);
    }
    current
}

/// Builds a hostile WMF with extreme extents, many saved states, and many rectangle records.
fn hostile_wmf_bomb(records_count: usize) -> Vec<u8> {
    let mut recs = Vec::with_capacity(records_count * 20 + 32);
    // META_SETWINDOWEXT with extreme i16 bounds.
    recs.extend_from_slice(&5u32.to_le_bytes());
    recs.extend_from_slice(&0x020Cu16.to_le_bytes());
    recs.extend_from_slice(&i16::MAX.to_le_bytes());
    recs.extend_from_slice(&i16::MIN.to_le_bytes());
    // Repeated META_SAVEDC + META_RECTANGLE.
    for _ in 0..records_count {
        recs.extend_from_slice(&3u32.to_le_bytes());
        recs.extend_from_slice(&0x001Eu16.to_le_bytes());
        recs.extend_from_slice(&7u32.to_le_bytes());
        recs.extend_from_slice(&0x041Bu16.to_le_bytes());
        for c in [i16::MAX, i16::MAX, i16::MIN, i16::MIN] {
            recs.extend_from_slice(&c.to_le_bytes());
        }
    }
    recs.extend_from_slice(&3u32.to_le_bytes());
    recs.extend_from_slice(&0x0000u16.to_le_bytes());

    let words = 9u32.saturating_add(u32::try_from(recs.len() / 2).unwrap_or(0));
    let mut header = Vec::with_capacity(18);
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&9u16.to_le_bytes());
    header.extend_from_slice(&0x0300u16.to_le_bytes());
    header.extend_from_slice(&words.to_le_bytes());
    header.extend_from_slice(&0u16.to_le_bytes());
    header.extend_from_slice(&7u32.to_le_bytes());
    header.extend_from_slice(&0u16.to_le_bytes());

    let mut place = Vec::with_capacity(22);
    place.extend_from_slice(&0x9AC6_CDD7u32.to_le_bytes());
    place.extend_from_slice(&0u16.to_le_bytes());
    for c in [0i16, 0, 100, 100] {
        place.extend_from_slice(&c.to_le_bytes());
    }
    place.extend_from_slice(&100u16.to_le_bytes());
    place.extend_from_slice(&0u32.to_le_bytes());
    let mut checksum = 0u16;
    for &pair in place.as_chunks::<2>().0 {
        checksum ^= u16::from_le_bytes(pair);
    }
    place.extend_from_slice(&checksum.to_le_bytes());
    [place, header, recs].concat()
}

/// Builds a minimal JPEG header declaring `width x height` (SOF0) to test dimension limits.
fn giant_jpeg_header(width: u16, height: u16) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    // SOF0 marker segment (length = 11: 8-bit precision, height, width, 1 component).
    out.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&[0x01, 0x01, 0x11, 0x00]);
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

/// Builds a tiny valid 2x2 grayscale PNG for raster tiling tests.
fn tiny_png() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let pixels = image::GrayImage::new(2, 2);
    let mut out = Cursor::new(Vec::new());
    pixels.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

// --- 1. OPC / ZIP bombs ---

#[test]
fn opc_zip_compression_ratio_bomb_is_rejected_fast() -> Result<(), Box<dyn std::error::Error>> {
    let bomb = zip_ratio_bomb(8 * 1024 * 1024)?;
    let fonts = test_fonts()?;
    within_budget("opc_zip_ratio_direct", || {
        let err = Package::open(bomb.as_slice(), &Limits::default()).err();
        assert!(
            matches!(err, Some(OpcError::Limit(OpcLimit::Ratio))),
            "expected Ratio limit, got {err:?}"
        );
    });
    within_budget("opc_zip_ratio_docx", || {
        let res = Document::open(&bomb, &fonts, &Options::default());
        assert!(res.is_err(), "ZIP ratio bomb should fail to open as DOCX");
    });
    Ok(())
}

#[test]
fn opc_zip_huge_part_count_bomb_is_rejected_fast() -> Result<(), Box<dyn std::error::Error>> {
    let bomb = zip_many_entries_bomb(20_005)?;
    let fonts = test_fonts()?;
    within_budget("opc_zip_entries_direct", || {
        let err = Package::open(bomb.as_slice(), &Limits::default()).err();
        assert!(
            matches!(err, Some(OpcError::Limit(OpcLimit::Entries))),
            "expected Entries limit, got {err:?}"
        );
    });
    within_budget("opc_zip_entries_docx", || {
        let res = Document::open(&bomb, &fonts, &Options::default());
        assert!(
            res.is_err(),
            "huge-part-count ZIP should fail to open as DOCX"
        );
    });
    Ok(())
}

#[test]
fn opc_zip_part_size_limit_is_enforced_fast() -> Result<(), Box<dyn std::error::Error>> {
    let bomb = zip_ratio_bomb(128 * 1024)?;
    within_budget("opc_zip_part_size", || {
        let mut limits = Limits::default();
        limits.max_part_size = 4_096;
        let err = Package::open(bomb.as_slice(), &limits).err();
        assert!(
            matches!(err, Some(OpcError::Limit(OpcLimit::PartSize))),
            "expected PartSize limit, got {err:?}"
        );
    });
    Ok(())
}

// --- 2. XML bombs ---

#[test]
fn xml_deep_nesting_bomb_is_rejected_fast() -> Result<(), Box<dyn std::error::Error>> {
    let depth = 1_000;
    let mut xml = String::with_capacity(depth * 7);
    for _ in 0..depth {
        xml.push_str("<a>");
    }
    for _ in 0..depth {
        xml.push_str("</a>");
    }
    let fonts = test_fonts()?;
    within_budget("xml_deep_nesting_direct", || {
        let err = f_office_xml::Document::parse(xml.as_bytes(), &XmlLimits::default()).err();
        assert!(
            matches!(err, Some(XmlError::TooDeep)),
            "expected TooDeep, got {err:?}"
        );
    });
    let docx = docx_with_raw_document_xml(xml.as_bytes())?;
    within_budget("xml_deep_nesting_docx", || {
        let res = Document::open(&docx, &fonts, &Options::default());
        assert!(
            res.is_err(),
            "deeply nested document.xml should fail to open"
        );
    });
    Ok(())
}

#[test]
fn xml_billion_laughs_doctype_bomb_is_rejected_fast() -> Result<(), Box<dyn std::error::Error>> {
    let xml = concat!(
        r#"<?xml version="1.0"?>"#,
        r#"<!DOCTYPE lolz ["#,
        r#" <!ENTITY lol "lol">"#,
        r#" <!ENTITY lol1 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;">"#,
        r#" <!ENTITY lol2 "&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;">"#,
        r#" <!ENTITY lol3 "&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;">"#,
        r#" <!ENTITY lol4 "&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;">"#,
        r#"]><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<w:body><w:p><w:r><w:t>&lol4;</w:t></w:r></w:p></w:body></w:document>"#,
    );
    let fonts = test_fonts()?;
    within_budget("xml_billion_laughs_direct", || {
        let err = f_office_xml::Document::parse(xml.as_bytes(), &XmlLimits::default()).err();
        assert!(
            matches!(err, Some(XmlError::DocType)),
            "expected DocType, got {err:?}"
        );
    });
    let docx = docx_with_raw_document_xml(xml.as_bytes())?;
    within_budget("xml_billion_laughs_docx", || {
        let res = Document::open(&docx, &fonts, &Options::default());
        assert!(res.is_err(), "DOCTYPE document.xml should fail to open");
    });
    Ok(())
}

#[test]
fn xml_node_count_limit_is_enforced_fast() {
    let mut xml = String::with_capacity(20_000);
    xml.push_str("<r>");
    for _ in 0..3_000 {
        xml.push_str("<x/>");
    }
    xml.push_str("</r>");
    within_budget("xml_node_limit", || {
        let mut limits = XmlLimits::default();
        limits.max_nodes = 2_000;
        let err = f_office_xml::Document::parse(xml.as_bytes(), &limits).err();
        assert!(
            matches!(err, Some(XmlError::TooManyNodes)),
            "expected TooManyNodes, got {err:?}"
        );
    });
}

// --- 3. EMF+ & WMF metafile bombs ---

#[test]
fn emf_plus_nested_amplification_bomb_stays_within_budget() -> Result<(), Box<dyn std::error::Error>>
{
    // 3 nesting levels * 40 draws/level = 64,000 leaf plays in a few KiB of input.
    let emf = nested_emf_plus_bomb(3, 40);
    let docx = docx_with_picture("image1.emf", emf)?;
    let fonts = test_fonts()?;
    within_budget("emf_plus_nested_amplification", || {
        let _ = Document::open(&docx, &fonts, &Options::default());
    });
    Ok(())
}

#[test]
fn emf_plus_deep_nesting_bomb_stays_within_budget() -> Result<(), Box<dyn std::error::Error>> {
    let emf = nested_emf_plus_bomb(8, 2);
    let docx = docx_with_picture("image1.emf", emf)?;
    let fonts = test_fonts()?;
    within_budget("emf_plus_deep_nesting", || {
        let _ = Document::open(&docx, &fonts, &Options::default());
    });
    Ok(())
}

#[test]
fn wmf_extreme_records_and_extents_stay_within_budget() -> Result<(), Box<dyn std::error::Error>> {
    let wmf = hostile_wmf_bomb(4_000);
    let docx = docx_with_picture("image1.wmf", wmf)?;
    let fonts = test_fonts()?;
    within_budget("wmf_extreme_records", || {
        let _ = Document::open(&docx, &fonts, &Options::default());
    });
    Ok(())
}

// --- 4. DOCX table bombs ---

#[test]
fn docx_extreme_table_spans_and_dimensions_stay_within_budget()
-> Result<(), Box<dyn std::error::Error>> {
    let body = concat!(
        "<w:tbl>",
        "<w:tblGrid><w:gridCol w:w=\"2147483647\"/><w:gridCol w:w=\"999999999\"/></w:tblGrid>",
        "<w:tr><w:trPr><w:gridBefore w:val=\"500000\"/><w:gridAfter w:val=\"500000\"/>",
        "<w:trHeight w:val=\"2147483647\" w:hRule=\"exact\"/></w:trPr>",
        "<w:tc><w:tcPr><w:gridSpan w:val=\"1000000\"/><w:tcW w:w=\"2147483647\" w:type=\"dxa\"/></w:tcPr>",
        "<w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr>",
        "</w:tbl>",
    );
    let docx = testing::docx(body).zip()?;
    let fonts = test_fonts()?;
    within_budget("docx_extreme_table_spans", || {
        let _ = Document::open(&docx, &fonts, &Options::default());
    });
    Ok(())
}

#[test]
fn docx_wide_table_stays_within_budget() -> Result<(), Box<dyn std::error::Error>> {
    // 1,200 grid columns (> MAX_GRID_COLUMNS = 1,000) across 2 rows exercises grid capping and
    // O(C log C) table slot construction without quadratic blowup.
    let cols = 1_200;
    let rows = 2;
    let mut body = String::with_capacity(cols * rows * 44);
    body.push_str("<w:tbl><w:tblGrid>");
    for _ in 0..cols {
        body.push_str("<w:gridCol w:w=\"200\"/>");
    }
    body.push_str("</w:tblGrid>");
    for _ in 0..rows {
        body.push_str("<w:tr>");
        for _ in 0..cols {
            body.push_str("<w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc>");
        }
        body.push_str("</w:tr>");
    }
    body.push_str("</w:tbl>");
    let docx = testing::docx(&body).zip()?;
    let fonts = test_fonts()?;
    within_budget("docx_wide_table_1200x2", || {
        let _ = Document::open(&docx, &fonts, &Options::default());
    });
    Ok(())
}

#[test]
fn docx_deep_nested_tables_stay_within_budget() -> Result<(), Box<dyn std::error::Error>> {
    // 40 nested tables = ~125 XML elements deep (< 256 XML depth limit), exercising table layout.
    let depth = 40;
    let mut body = String::with_capacity(depth * 40 + 64);
    for _ in 0..depth {
        body.push_str("<w:tbl><w:tr><w:tc>");
    }
    body.push_str("<w:p><w:r><w:t>leaf</w:t></w:r></w:p>");
    for _ in 0..depth {
        body.push_str("</w:tc></w:tr></w:tbl>");
    }
    let docx = testing::docx(&body).zip()?;
    let fonts = test_fonts()?;
    within_budget("docx_deep_nested_tables_40", || {
        let _ = Document::open(&docx, &fonts, &Options::default());
    });
    Ok(())
}

#[test]
fn docx_many_repeating_table_header_rows_stay_within_budget()
-> Result<(), Box<dyn std::error::Error>> {
    let mut body = String::with_capacity(32_000);
    body.push_str("<w:tbl>");
    for i in 0..200 {
        let merge = if i == 0 {
            r#"<w:vMerge w:val="restart"/>"#
        } else {
            "<w:vMerge/>"
        };
        write!(
            &mut body,
            "<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:tcPr>{merge}</w:tcPr><w:p><w:r><w:t>H</w:t></w:r></w:p></w:tc></w:tr>"
        )?;
    }
    body.push_str("</w:tbl>");
    let docx = testing::docx(&body).zip()?;
    let fonts = test_fonts()?;
    within_budget("docx_repeating_headers_200", || {
        let _ = Document::open(&docx, &fonts, &Options::default());
    });
    Ok(())
}

// --- 5. JPEG, SVG, and Raster bombs ---

#[test]
fn jpeg_giant_dimensions_bomb_is_rejected_fast() -> Result<(), Box<dyn std::error::Error>> {
    let jpeg = giant_jpeg_header(65_535, 65_535);
    within_budget("jpeg_giant_direct", || {
        let err = f_office_jpeg::decode(&jpeg, 16 * 1024 * 1024).err();
        assert!(
            matches!(err, Some(f_office_jpeg::Error::Limit)),
            "expected JPEG Limit error, got {err:?}"
        );
    });
    let docx = docx_with_picture("image1.jpg", jpeg)?;
    let fonts = test_fonts()?;
    within_budget("jpeg_giant_docx", || {
        let _ = Document::open(&docx, &fonts, &Options::default());
    });
    Ok(())
}

#[test]
fn svg_doctype_depth_and_svgz_bombs_are_rejected_fast() -> Result<(), Box<dyn std::error::Error>> {
    let frame = SvgFrame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: pt(100),
        height: pt(100),
    };
    let opts = PlayOptions::new();

    // Internal-subset DOCTYPE entity bomb.
    let doctype = concat!(
        r#"<!DOCTYPE svg [ <!ENTITY a "aaaaaaaaaa"> ]>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><text>&a;</text></svg>"#,
    );
    within_budget("svg_doctype_bomb", || {
        let err = f_office_svg::play(doctype.as_bytes(), frame, &opts).err();
        assert!(
            matches!(err, Some(SvgError::Unsupported(_))),
            "expected Unsupported for DOCTYPE subset, got {err:?}"
        );
    });

    // Deeply nested <g> bomb (200 levels > MAX_SVG_DEPTH = 64).
    let mut deep =
        String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">"#);
    for _ in 0..200 {
        deep.push_str("<g>");
    }
    deep.push_str(r##"<rect width="1" height="1" fill="#000"/>"##);
    for _ in 0..200 {
        deep.push_str("</g>");
    }
    deep.push_str("</svg>");
    within_budget("svg_deep_groups_bomb", || {
        let err = f_office_svg::play(deep.as_bytes(), frame, &opts).err();
        assert!(err.is_some(), "200-deep SVG should be rejected");
    });

    // SVGZ decompression bomb (> MAX_SVG_BYTES = 8 MiB).
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    let zeros = vec![b' '; 65_536];
    for _ in 0..140 {
        gz.write_all(&zeros)?;
    }
    let svgz_bomb = gz.finish()?;
    within_budget("svgz_gzip_bomb", || {
        let err = f_office_svg::play(&svgz_bomb, frame, &opts).err();
        assert!(
            matches!(err, Some(SvgError::TooLarge)),
            "expected TooLarge for SVGZ bomb, got {err:?}"
        );
    });
    Ok(())
}

#[test]
fn svg_use_amplification_bomb_stays_within_budget() {
    // 10 chained <g> levels where each level references the previous 10 times (10^10 virtual nodes).
    let mut svg = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100"><defs>"#,
    );
    svg.push_str(r##"<rect id="l0" width="1" height="1" fill="#000"/>"##);
    for level in 1..=10 {
        let _ = write!(&mut svg, r#"<g id="l{level}">"#);
        for _ in 0..10 {
            let _ = write!(&mut svg, r##"<use href="#l{}"/>"##, level - 1);
        }
        svg.push_str("</g>");
    }
    svg.push_str(r##"</defs><use href="#l10"/></svg>"##);

    let frame = SvgFrame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: pt(100),
        height: pt(100),
    };
    within_budget("svg_use_amplification", || {
        let res = f_office_svg::play(svg.as_bytes(), frame, &PlayOptions::new());
        assert!(
            res.is_err(),
            "exponential <use> SVG should hit element/node limit"
        );
    });
}

#[test]
fn raster_giant_canvas_and_extreme_tiling_stay_within_budget()
-> Result<(), Box<dyn std::error::Error>> {
    let fonts = FontDatabase::new();

    // Giant side (> MAX_SIDE = 32,768 px).
    let huge_side = Page::new(inches(1_000), inches(10), Orientation::Portrait, Vec::new());
    within_budget("raster_huge_side", || {
        let err = f_office_raster::render_page(&huge_side, &fonts, 96).err();
        assert!(
            matches!(err, Some(RasterError::PageSize)),
            "expected PageSize, got {err:?}"
        );
    });

    // Within MAX_SIDE per axis, but > MAX_PIXELS = 2^26.
    let huge_pixels = Page::new(inches(100), inches(100), Orientation::Portrait, Vec::new());
    within_budget("raster_too_many_pixels", || {
        let err = f_office_raster::render_page(&huge_pixels, &fonts, 96).err();
        assert!(
            matches!(err, Some(RasterError::TooManyPixels { .. })),
            "expected TooManyPixels, got {err:?}"
        );
    });

    // Extreme tiling repeat: 1 half-EMU tile repeated across a Letter page at 72 DPI.
    let tiling = TilingItem::new(
        vec![
            PathCommand::MoveTo(Point {
                x: Length::ZERO,
                y: Length::ZERO,
            }),
            PathCommand::LineTo(Point {
                x: pt(612),
                y: Length::ZERO,
            }),
            PathCommand::LineTo(Point {
                x: pt(612),
                y: pt(792),
            }),
            PathCommand::LineTo(Point {
                x: Length::ZERO,
                y: pt(792),
            }),
            PathCommand::Close,
        ],
        FillRule::NonZero,
        Point {
            x: Length::ZERO,
            y: Length::ZERO,
        },
        (Length::from_units(1), Length::from_units(1)),
        None,
        Image::new(tiny_png()?),
    );
    let tiled = Page::new(
        pt(612),
        pt(792),
        Orientation::Portrait,
        vec![Item::Tiling(tiling)],
    );
    within_budget("raster_extreme_tiling_repeat", || {
        let rendered = f_office_raster::render_page(&tiled, &fonts, 72);
        assert!(
            rendered.is_ok(),
            "extreme tiling repeat should render cleanly: {rendered:?}"
        );
    });
    Ok(())
}
