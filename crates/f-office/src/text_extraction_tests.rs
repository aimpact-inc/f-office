//! Logical text-extraction and reading-order tests over generated DOCX files.
//!
//! Verifies both the engine's text layer (`Document::text_blocks`, `Document::story_text`,
//! `Document::text_map`) and PDF text extraction (`pdftotext` on `Document::write_pdf` output)
//! across Latin, RTL/BiDi, CJK, ligatures, soft/automatic hyphenation, multi-column tables,
//! headers/footers, footnotes, OMML equations, and filled-plus-outlined text.

use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use f_office_docx::testing::{self, WordParts as _};
use f_office_fonts::open_fonts;
use f_office_paint::Item;
use write_fonts::FontBuilder;
use write_fonts::read::tables::glyf::CurvePoint;
use write_fonts::tables::cmap::Cmap;
use write_fonts::tables::glyf::{Bbox, Contour, GlyfLocaBuilder, Glyph, SimpleGlyph};
use write_fonts::tables::head::{Flags, Head};
use write_fonts::tables::hhea::Hhea;
use write_fonts::tables::hmtx::{Hmtx, LongMetric};
use write_fonts::tables::maxp::Maxp;
use write_fonts::tables::name::{Name, NameRecord};
use write_fonts::tables::os2::Os2;
use write_fonts::tables::post::Post;
use write_fonts::types::{FWord, GlyphId, NameId};

use super::{Document, EndHyphen, FontDatabase, Options, TextBlockKind, TextStory};
use crate::test_fonts::{CARLITO, CARLITO_RUN};

const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const OMML: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

pub(crate) const ARIMO_RUN: &str =
    r#"<w:rPr><w:rFonts w:ascii="Arimo CF" w:hAnsi="Arimo CF" w:cs="Arimo CF"/></w:rPr>"#;
pub(crate) const ARIMO_RTL_RUN: &str =
    r#"<w:rPr><w:rFonts w:ascii="Arimo CF" w:hAnsi="Arimo CF" w:cs="Arimo CF"/><w:rtl/></w:rPr>"#;
pub(crate) const CJK_RUN: &str =
    r#"<w:rPr><w:rFonts w:ascii="Carlito" w:hAnsi="Carlito" w:eastAsia="SynthCJK"/></w:rPr>"#;

pub(crate) fn omml_fraction_xml() -> String {
    format!(
        r#"<m:oMath xmlns:m="{OMML}">
             <m:f>
               <m:num><m:r><m:t>a+b</m:t></m:r></m:num>
               <m:den><m:r><m:t>c</m:t></m:r></m:den>
             </m:f>
             <m:r><m:t>=</m:t></m:r>
             <m:sSup>
               <m:e><m:r><m:t>x</m:t></m:r></m:e>
               <m:sup><m:r><m:t>2</m:t></m:r></m:sup>
             </m:sSup>
           </m:oMath>"#
    )
}

const CJK_CHARS: &str = "中文档排版测试日本語テスト한국어문서。、";

/// Builds a tiny deterministic TrueType font containing box glyphs for `chars` under `family`.
pub(crate) fn synthetic_ttf(family: &str, chars: &str) -> Vec<u8> {
    let list: Vec<char> = chars.chars().collect();
    let count = u16::try_from(list.len() + 1).unwrap();
    let mut glyf_builder = GlyfLocaBuilder::new();
    glyf_builder.add_glyph(&box_glyph(50, 0, 550, 700)).unwrap();
    for _ in &list {
        glyf_builder.add_glyph(&box_glyph(80, 0, 920, 820)).unwrap();
    }
    let (glyf, loca, format) = glyf_builder.build();
    let metrics: Vec<LongMetric> = std::iter::once(LongMetric::new(600, 50))
        .chain(list.iter().map(|_| LongMetric::new(1000, 80)))
        .collect();
    let mappings: Vec<(char, GlyphId)> = list
        .iter()
        .enumerate()
        .map(|(i, &ch)| (ch, GlyphId::new(u32::try_from(i + 1).unwrap())))
        .collect();
    let head = Head {
        units_per_em: 1000,
        flags: Flags::empty(),
        x_min: 50,
        y_min: -180,
        x_max: 920,
        y_max: 820,
        lowest_rec_ppem: 8,
        font_direction_hint: 2,
        index_to_loc_format: i16::from(format == write_fonts::tables::loca::LocaFormat::Long),
        ..Head::default()
    };
    let hhea = Hhea {
        ascender: FWord::new(820),
        descender: FWord::new(-180),
        line_gap: FWord::new(0),
        advance_width_max: 1000.into(),
        number_of_h_metrics: count,
        ..Hhea::default()
    };
    let os2 = Os2 {
        s_typo_ascender: 820,
        s_typo_descender: -180,
        us_win_ascent: 820,
        us_win_descent: 180,
        ..Os2::default()
    };
    let mut builder = FontBuilder::new();
    builder.add_table(&head).unwrap();
    builder.add_table(&hhea).unwrap();
    builder.add_table(&Maxp::new(count)).unwrap();
    builder.add_table(&Hmtx::new(metrics, Vec::new())).unwrap();
    builder
        .add_table(&Cmap::from_mappings(mappings).unwrap())
        .unwrap();
    builder.add_table(&glyf).unwrap();
    builder.add_table(&loca).unwrap();
    builder.add_table(&font_name_table(family)).unwrap();
    builder.add_table(&os2).unwrap();
    builder.add_table(&Post::default()).unwrap();
    builder.build()
}

fn box_glyph(x0: i16, y0: i16, x1: i16, y1: i16) -> Glyph {
    let contour = Contour::from(vec![
        CurvePoint::on_curve(x0, y0),
        CurvePoint::on_curve(x1, y0),
        CurvePoint::on_curve(x1, y1),
        CurvePoint::on_curve(x0, y1),
    ]);
    Glyph::Simple(SimpleGlyph {
        bbox: Bbox {
            x_min: x0,
            y_min: y0,
            x_max: x1,
            y_max: y1,
        },
        contours: vec![contour],
        instructions: Vec::new(),
    })
}

fn font_name_table(family: &str) -> Name {
    let records = [
        NameRecord::new(3, 1, 0x0409, NameId::FAMILY_NAME, family.to_owned().into()),
        NameRecord::new(
            3,
            1,
            0x0409,
            NameId::SUBFAMILY_NAME,
            "Regular".to_owned().into(),
        ),
        NameRecord::new(3, 1, 0x0409, NameId::FULL_NAME, family.to_owned().into()),
        NameRecord::new(
            3,
            1,
            0x0409,
            NameId::POSTSCRIPT_NAME,
            family.to_owned().into(),
        ),
    ];
    Name::new(records.into_iter().collect())
}

pub(crate) fn shared_fonts() -> &'static FontDatabase {
    static DB: OnceLock<FontDatabase> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = FontDatabase::new();
        db.add_font(CARLITO.to_vec()).unwrap();
        db.add_font(synthetic_ttf("SynthCJK", CJK_CHARS)).unwrap();
        open_fonts::add_missing(&mut db).unwrap();
        db
    })
}

fn open_docx(docx: &[u8]) -> Document {
    Document::open(docx, shared_fonts(), &Options::default())
        .unwrap()
        .value
}

fn open_body(body: &str) -> Document {
    let docx = testing::docx(body).plain_styles().zip().unwrap();
    open_docx(&docx)
}

/// Extracts UTF-8 text from `pdf` via Poppler's `pdftotext`, returning `None` only when
/// `pdftotext` is absent on the host.
fn pdftotext(pdf: &[u8], raw: bool) -> Option<String> {
    let args: &[&str] = if raw {
        &["-raw", "-enc", "UTF-8", "-", "-"]
    } else {
        &["-enc", "UTF-8", "-", "-"]
    };
    let mut child = match Command::new("pdftotext")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => panic!("failed to spawn pdftotext: {err}"),
    };
    child.stdin.take().unwrap().write_all(pdf).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "pdftotext failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8(output.stdout).unwrap())
}

fn story_lines(doc: &Document, story: TextStory) -> Vec<String> {
    doc.story_text(story).into_iter().map(|p| p.text).collect()
}

fn body_block_texts(doc: &Document) -> Vec<String> {
    doc.text_blocks()
        .iter()
        .filter_map(|b| match &b.kind {
            TextBlockKind::Paragraph { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// Normalizes `pdftotext` output into non-empty lines with form-feeds and directional embeddings
/// stripped and runs of horizontal whitespace collapsed to a single space.
fn normalized_pdf_lines(extracted: &str) -> Vec<String> {
    extracted
        .replace('\u{000C}', "")
        .lines()
        .map(|line| {
            let cleaned: String = line
                .chars()
                .filter(|&ch| !matches!(ch, '\u{202A}' | '\u{202B}' | '\u{202C}'))
                .collect();
            cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .filter(|line| !line.is_empty())
        .collect()
}

fn assert_no_private_use(texts: &[String]) {
    for text in texts {
        assert!(
            !text
                .chars()
                .any(|ch| ('\u{E000}'..='\u{F8FF}').contains(&ch)),
            "unexpected private-use sentinel leaked into extracted text: {text:?}"
        );
    }
}

#[test]
fn extracts_latin_paragraphs_in_logical_order() {
    let expected = [
        "Hello, world! Café résumé naïve.",
        "Second paragraph with “smart quotes” and €42.",
    ];
    let body = format!(
        r"<w:p><w:r>{CARLITO_RUN}<w:t>{}</w:t></w:r></w:p>
           <w:p><w:r>{CARLITO_RUN}<w:t>{}</w:t></w:r></w:p>",
        expected[0], expected[1]
    );
    let doc = open_body(&body);
    assert_eq!(story_lines(&doc, TextStory::Body), expected);
    assert_eq!(body_block_texts(&doc), expected);
    assert_eq!(doc.text_map(0).len(), 2);

    let pdf = doc.write_pdf().unwrap().value;
    if let Some(extracted) = pdftotext(&pdf, false) {
        assert_eq!(normalized_pdf_lines(&extracted), expected);
    }
}

#[test]
fn extracts_rtl_and_bidi_text_in_logical_order() {
    // Arabic, mixed Arabic + embedded LTR/digits, Hebrew + embedded LTR/digits, and Arabic
    // lam-alef ligature (`لا`).
    let pdftotext_body = format!(
        r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r>{ARIMO_RTL_RUN}<w:t>مرحبا بالعالم</w:t></w:r></w:p>
           <w:p><w:pPr><w:bidi/></w:pPr><w:r>{ARIMO_RTL_RUN}<w:t xml:space="preserve">مرحبا </w:t></w:r><w:r>{ARIMO_RUN}<w:t>World 2026</w:t></w:r><w:r>{ARIMO_RTL_RUN}<w:t xml:space="preserve"> عالم</w:t></w:r></w:p>
           <w:p><w:pPr><w:bidi/></w:pPr><w:r>{ARIMO_RTL_RUN}<w:t xml:space="preserve">שלום </w:t></w:r><w:r>{ARIMO_RUN}<w:t>F-Office 123</w:t></w:r><w:r>{ARIMO_RTL_RUN}<w:t xml:space="preserve"> עולם</w:t></w:r></w:p>"#
    );
    let body = format!(
        r"{pdftotext_body}
           <w:p><w:pPr><w:bidi/></w:pPr><w:r>{ARIMO_RTL_RUN}<w:t>السلام عليكم لا إشكال</w:t></w:r></w:p>"
    );
    let expected = [
        "مرحبا بالعالم",
        "مرحبا World 2026 عالم",
        "שלום F-Office 123 עולם",
        "السلام عليكم لا إشكال",
    ];
    let doc = open_body(&body);
    assert_eq!(story_lines(&doc, TextStory::Body), expected);
    assert_eq!(body_block_texts(&doc), expected);

    // Verify the lam-alef ligature glyph carries logical `<06440627>` ("لا") in its glyph run
    // (ISO 32000-1 §9.10.3 logical order).
    let has_logical_lam_alef = doc.pages()[0].items().iter().any(|item| match item {
        Item::Glyphs(run) => run
            .glyphs
            .iter()
            .filter_map(|g| run.glyph_range(g).and_then(|r| run.text.get(r)))
            .any(|slice| slice == "لا"),
        _ => false,
    });
    assert!(
        has_logical_lam_alef,
        "expected logical lam-alef glyph mapping"
    );

    // Verify Poppler `pdftotext` extracts pure Arabic, mixed Arabic+LTR+digits, and mixed
    // Hebrew+LTR+digits in exact logical order.
    let pdf = open_body(&pdftotext_body).write_pdf().unwrap().value;
    if let Some(extracted) = pdftotext(&pdf, false) {
        let lines = normalized_pdf_lines(&extracted);
        assert_eq!(lines[0], "مرحبا بالعالم");
        // Poppler collapses the embedding space between `2026` and `عالم` into `\u{202C}`; verify
        // every token appears in exact logical order.
        assert!(
            lines[1].starts_with("مرحبا World 2026") && lines[1].ends_with("عالم"),
            "{lines:?}"
        );
        assert!(
            lines[2].starts_with("שלום F-Office 123") && lines[2].ends_with("עולם"),
            "{lines:?}"
        );
    }
}

#[test]
fn extracts_cjk_text_in_logical_order() {
    let expected = "中文档排版测试 2026 日本語テスト 한국어문서。";
    let body = format!(r"<w:p><w:r>{CJK_RUN}<w:t>{expected}</w:t></w:r></w:p>");
    let doc = open_body(&body);
    assert_eq!(story_lines(&doc, TextStory::Body), [expected]);
    assert_eq!(body_block_texts(&doc), [expected]);

    let pdf = doc.write_pdf().unwrap().value;
    if let Some(extracted) = pdftotext(&pdf, false) {
        assert_eq!(normalized_pdf_lines(&extracted), [expected]);
    }
}

#[test]
fn extracts_standard_ligatures_as_full_unicode_characters() {
    let expected = "office official shuffle fit flat";
    let body = format!(
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Carlito" w:hAnsi="Carlito"/><w14:ligatures xmlns:w14="{W14}" w14:val="standard"/></w:rPr><w:t>{expected}</w:t></w:r></w:p>"#
    );
    let docx = testing::docx(&body)
        .plain_styles()
        .word_part(
            "rSettings",
            "settings",
            "settings.xml",
            "settings",
            r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>"#,
        )
        .zip()
        .unwrap();
    let doc = Document::open(&docx, &crate::test_fonts::carlito(), &Options::base())
        .unwrap()
        .value;
    assert_eq!(story_lines(&doc, TextStory::Body), [expected]);
    assert_eq!(body_block_texts(&doc), [expected]);

    // Confirm GSUB standard ligatures actually substituted multi-char clusters (`ffi`, `fi`, `fl`).
    let line = &doc.text_map(0)[0];
    let clusters: Vec<&str> = line
        .clusters
        .iter()
        .map(|c| &expected[c.start as usize..c.end as usize])
        .collect();
    assert!(
        clusters.contains(&"ffi") && clusters.contains(&"fl") && clusters.contains(&"fi"),
        "expected GSUB standard ligature clusters (`ffi`, `fi`, `fl`), got {clusters:?}"
    );

    let pdf = doc.write_pdf().unwrap().value;
    if let Some(extracted) = pdftotext(&pdf, false) {
        assert_eq!(normalized_pdf_lines(&extracted), [expected]);
    }
}

#[test]
fn extracts_soft_nonbreaking_and_automatic_hyphenation_without_pua_sentinels() {
    let body = format!(
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Carlito" w:hAnsi="Carlito"/><w:lang w:val="en-US"/></w:rPr><w:t>super</w:t><w:softHyphen/><w:t>califragilistic</w:t><w:softHyphen/><w:t>expialidocious</w:t></w:r></w:p>
           <w:p><w:r>{CARLITO_RUN}<w:t>un</w:t><w:softHyphen/><w:t>broken</w:t></w:r></w:p>
           <w:p><w:r>{CARLITO_RUN}<w:t>non</w:t><w:noBreakHyphen/><w:t>breaking</w:t></w:r></w:p>
           <w:p><w:r><w:rPr><w:rFonts w:ascii="Carlito" w:hAnsi="Carlito"/><w:lang w:val="en-US"/></w:rPr><w:t>internationalization documentation</w:t></w:r></w:p>
           <w:sectPr><w:pgSz w:w="1800" w:h="4000"/><w:pgMar w:top="200" w:right="200" w:bottom="200" w:left="200"/></w:sectPr>"#
    );
    let docx = testing::docx(&body)
        .plain_styles()
        .word_part(
            "rSettings",
            "settings",
            "settings.xml",
            "settings",
            "<w:autoHyphenation/>",
        )
        .zip()
        .unwrap();
    let doc = open_docx(&docx);

    // Text layer omits broken/unbroken soft hyphens and automatic break hyphens from copy text,
    // and maps `w:noBreakHyphen` to U+2011.
    let story = story_lines(&doc, TextStory::Body);
    assert_eq!(
        story,
        [
            "supercalifragilisticexpialidocious",
            "unbroken",
            "non\u{2011}breaking",
            "internationalization documentation",
        ]
    );
    assert_no_private_use(&story);

    // Block extraction keeps U+00AD soft hyphens and U+2011 non-breaking hyphens with zero PUA.
    let blocks = body_block_texts(&doc);
    assert_eq!(
        blocks,
        [
            "super\u{00AD}califragilistic\u{00AD}expialidocious",
            "un\u{00AD}broken",
            "non\u{2011}breaking",
            "internationalization documentation",
        ]
    );
    assert_no_private_use(&blocks);

    // Layout text map records both soft and automatic line-end hyphens.
    let hyphens: Vec<Option<EndHyphen>> = doc.text_map(0).iter().map(|l| l.hyphen).collect();
    assert!(hyphens.contains(&Some(EndHyphen::Soft)), "{hyphens:?}");
    assert!(hyphens.contains(&Some(EndHyphen::Automatic)), "{hyphens:?}");

    let pdf = doc.write_pdf().unwrap().value;
    assert_hyphenation_pdf(&pdf);
}

fn assert_hyphenation_pdf(pdf: &[u8]) {
    if let Some(extracted) = pdftotext(pdf, false) {
        assert_eq!(
            normalized_pdf_lines(&extracted),
            [
                "supercalifragilisticexpialidocious",
                "unbroken",
                "non-breaking",
                "internationalization documentation",
            ]
        );
    }
    if let Some(raw) = pdftotext(pdf, true) {
        assert!(
            raw.contains("super-\ncalifragilistic-\nexpialidocious"),
            "{raw:?}"
        );
        assert!(raw.contains("\nunbroken\n"), "{raw:?}");
        assert!(raw.contains("\nnon-breaking\n"), "{raw:?}");
    }
}

#[test]
fn extracts_multi_column_table_in_row_major_reading_order() {
    let cell = |text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="2800" w:type="dxa"/></w:tcPr><w:p><w:r>{CARLITO_RUN}<w:t>{text}</w:t></w:r></w:p></w:tc>"#
        )
    };
    let body = format!(
        r"<w:tbl>
            <w:tr>{}{}{}</w:tr>
            <w:tr>{}{}{}</w:tr>
           </w:tbl>",
        cell("Col1-Row1"),
        cell("Col2-Row1"),
        cell("Col3-Row1"),
        cell("Col1-Row2"),
        cell("Col2-Row2"),
        cell("Col3-Row2"),
    );
    let expected = [
        "Col1-Row1",
        "Col2-Row1",
        "Col3-Row1",
        "Col1-Row2",
        "Col2-Row2",
        "Col3-Row2",
    ];
    let doc = open_body(&body);
    assert_eq!(story_lines(&doc, TextStory::Body), expected);
    assert_eq!(body_block_texts(&doc), expected);

    // Every table cell paragraph has its cell coordinates in reading order.
    let cell_coords: Vec<_> = doc
        .story_text(TextStory::Body)
        .into_iter()
        .map(|p| p.cell.map(|c| (c.row, c.column)))
        .collect();
    assert_eq!(
        cell_coords,
        [
            Some((1, 1)),
            Some((1, 2)),
            Some((1, 3)),
            Some((2, 1)),
            Some((2, 2)),
            Some((2, 3)),
        ]
    );

    let pdf = doc.write_pdf().unwrap().value;
    // Check raw PDF content-stream order (row-major, cell-by-cell) so Poppler's multi-column
    // heuristic does not reorder sparse wide cells into vertical columns.
    if let Some(raw) = pdftotext(&pdf, true) {
        assert_eq!(
            normalized_pdf_lines(&raw),
            [
                "Col1-Row1 Col2-Row1 Col3-Row1",
                "Col1-Row2 Col2-Row2 Col3-Row2",
            ]
        );
    }
}

#[test]
fn extracts_headers_and_footers_with_body_in_reading_order() {
    let body = format!(
        r#"<w:p><w:r>{CARLITO_RUN}<w:t>Main body text</w:t></w:r></w:p>
           <w:sectPr>
             <w:headerReference w:type="default" r:id="rHdr1"/>
             <w:footerReference w:type="default" r:id="rFtr1"/>
           </w:sectPr>"#
    );
    let hdr_xml = format!(r"<w:p><w:r>{CARLITO_RUN}<w:t>Document Header Banner</w:t></w:r></w:p>");
    let ftr_xml = format!(r"<w:p><w:r>{CARLITO_RUN}<w:t>Document Footer Line</w:t></w:r></w:p>");
    let docx = testing::docx(&body)
        .plain_styles()
        .word_part("rHdr1", "header", "header1.xml", "hdr", &hdr_xml)
        .word_part("rFtr1", "footer", "footer1.xml", "ftr", &ftr_xml)
        .zip()
        .unwrap();
    let doc = open_docx(&docx);
    assert_eq!(
        story_lines(&doc, TextStory::Header { page: 0 }),
        ["Document Header Banner"]
    );
    assert_eq!(story_lines(&doc, TextStory::Body), ["Main body text"]);
    assert_eq!(
        story_lines(&doc, TextStory::Footer { page: 0 }),
        ["Document Footer Line"]
    );

    // Page text map places header, body, and footer in reading order.
    let stories: Vec<TextStory> = doc.text_map(0).iter().map(|l| l.story).collect();
    assert_eq!(
        stories,
        [
            TextStory::Header { page: 0 },
            TextStory::Body,
            TextStory::Footer { page: 0 },
        ]
    );

    let pdf = doc.write_pdf().unwrap().value;
    if let Some(extracted) = pdftotext(&pdf, false) {
        assert_eq!(
            normalized_pdf_lines(&extracted),
            [
                "Document Header Banner",
                "Main body text",
                "Document Footer Line",
            ]
        );
    }
}

#[test]
fn extracts_footnotes_with_body_in_reading_order() {
    let body = format!(
        r#"<w:p>
            <w:r>{CARLITO_RUN}<w:t>Body with note</w:t></w:r>
            <w:r>{CARLITO_RUN}<w:footnoteReference w:id="1"/></w:r>
            <w:r>{CARLITO_RUN}<w:t>continues.</w:t></w:r>
           </w:p>"#
    );
    let fn_xml = format!(
        r#"<w:footnote w:id="1">
            <w:p>
                <w:r>{CARLITO_RUN}<w:footnoteRef/></w:r>
                <w:r>{CARLITO_RUN}<w:t xml:space="preserve"> Footnote explanation text.</w:t></w:r>
            </w:p>
        </w:footnote>"#
    );
    let docx = testing::docx(&body)
        .plain_styles()
        .word_part(
            "rFootnotes",
            "footnotes",
            "footnotes.xml",
            "footnotes",
            &fn_xml,
        )
        .zip()
        .unwrap();
    let doc = open_docx(&docx);
    assert_eq!(
        story_lines(&doc, TextStory::Body),
        ["Body with note1continues."]
    );
    assert_eq!(
        story_lines(&doc, TextStory::Footnotes),
        ["1 Footnote explanation text."]
    );
    let stories: Vec<TextStory> = doc.text_map(0).iter().map(|l| l.story).collect();
    assert_eq!(stories, [TextStory::Body, TextStory::Footnotes]);

    let pdf = doc.write_pdf().unwrap().value;
    if let Some(extracted) = pdftotext(&pdf, false) {
        assert_eq!(
            normalized_pdf_lines(&extracted),
            ["Body with note1continues.", "1 Footnote explanation text."]
        );
    }
}

#[test]
fn extracts_omml_equations_without_internal_sentinels() {
    let omml = omml_fraction_xml();
    let body = format!(
        r#"<w:p>
            <w:r>{CARLITO_RUN}<w:t xml:space="preserve">Formula: </w:t></w:r>
            {omml}
           </w:p>"#
    );
    let doc = open_body(&body);
    let story = story_lines(&doc, TextStory::Body);
    let blocks = body_block_texts(&doc);
    assert_no_private_use(&story);
    assert_no_private_use(&blocks);
    assert_eq!(story, blocks);
    assert!(
        story[0].starts_with("Formula: \u{1D44E}+\u{1D44F}\u{1D450}")
            && story[0].contains('=')
            && story[0].ends_with("\u{1D465}2"),
        "unexpected OMML text: {:?}",
        story[0]
    );

    let pdf = doc.write_pdf().unwrap().value;
    if let Some(extracted) = pdftotext(&pdf, false) {
        let joined = normalized_pdf_lines(&extracted).join(" ");
        assert_no_private_use(std::slice::from_ref(&joined));
        assert_eq!(
            joined,
            "Formula: \u{1D44E}+\u{1D44F} \u{1D450} = \u{1D465}2"
        );
    }
}

#[test]
fn extracts_filled_and_outlined_text_once_in_pdf() {
    let body = format!(
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Carlito" w:hAnsi="Carlito"/><w14:textOutline xmlns:w14="{W14}" w14:w="9525"><w14:solidFill><w14:srgbClr w14:val="CC0000"/></w14:solidFill></w14:textOutline></w:rPr><w:t>OutlinedWord</w:t></w:r></w:p>"#
    );
    let doc = open_body(&body);
    assert_eq!(story_lines(&doc, TextStory::Body), ["OutlinedWord"]);

    let pdf = doc.write_pdf().unwrap().value;
    if let Some(extracted) = pdftotext(&pdf, false) {
        assert_eq!(normalized_pdf_lines(&extracted), ["OutlinedWord"]);
    }
    if let Some(raw) = pdftotext(&pdf, true) {
        assert_eq!(normalized_pdf_lines(&raw), ["OutlinedWord"]);
    }
}
