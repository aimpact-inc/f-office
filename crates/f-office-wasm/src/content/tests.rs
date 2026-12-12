//! Tests of what a viewer reads from a document.

use f_office::{FaceStyle, FontNeed, Options, font_needs};

use super::{OutlineEntry, RunGlyph, TextRun};
use crate::testing::{CARLITO, TWO_PAGES, docx};
use crate::{Error, Renderer};

fn with_carlito() -> Renderer {
    let mut renderer = Renderer::new();
    renderer.add_font(CARLITO).unwrap();
    renderer
}

/// A paragraph of 24-point Calibri (drawn by Carlito) with `ppr` as its properties and `text` as its text.
fn paragraph(ppr: &str, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr>{ppr}</w:pPr><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="48"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
    )
}

#[test]
fn says_once_each_font_that_the_text_asks_for_before_any_font_is_added() {
    let needs = Renderer::fonts_needed(&docx(TWO_PAGES), &Options::default()).unwrap();
    let [FontNeed { family, tried, .. }] = needs.as_slice() else {
        panic!("{needs:?}");
    };
    assert_eq!(family.as_deref(), Some("Calibri"));
    assert_eq!(tried.first().map(String::as_str), Some("Calibri"));
    // With the font added, the text asks for nothing more.
    let document = with_carlito()
        .open_docx(&docx(TWO_PAGES), &Options::default())
        .unwrap();
    assert_eq!(font_needs(document.warnings()), []);
}

#[test]
fn says_the_font_of_a_paragraph_mark_that_no_text_asks_for() {
    // An empty paragraph whose mark sets its line's height in a font that no text names.
    let body = format!(
        r#"<w:p><w:pPr><w:rPr><w:rFonts w:ascii="Lost Serif" w:hAnsi="Lost Serif"/></w:rPr></w:pPr></w:p>{TWO_PAGES}"#
    );
    let needs = Renderer::fonts_needed(&docx(&body), &Options::default()).unwrap();
    let families: Vec<_> = needs.iter().map(|need| need.family.as_deref()).collect();
    // The fonts of text come first.
    assert_eq!(families, [Some("Calibri"), Some("Lost Serif")]);
    assert_eq!(
        needs
            .get(1)
            .and_then(|need| need.tried.first())
            .map(String::as_str),
        Some("Lost Serif")
    );
    // With the text's font added, the mark still asks for its own.
    let document = with_carlito()
        .open_docx(&docx(&body), &Options::default())
        .unwrap();
    let left: Vec<_> = font_needs(document.warnings())
        .into_iter()
        .map(|need| need.family)
        .collect();
    assert_eq!(left, [Some("Lost Serif".to_owned())]);
}

#[test]
fn says_the_styles_of_the_faces_that_the_text_asks_for_and_those_that_the_layout_lacks() {
    let run = |props: &str, text: &str| {
        format!(
            r#"<w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/>{props}</w:rPr><w:t>{text}</w:t></w:r>"#
        )
    };
    let body = format!(
        "<w:p>{}{}</w:p>{TWO_PAGES}",
        run("<w:b/>", "Bold"),
        run("<w:i/>", "Italic")
    );
    // The paragraph marks take the document's default font, which asks for its regular face.
    let calibri = |needs: &[FontNeed]| {
        let found = needs
            .iter()
            .find(|need| need.family.as_deref() == Some("Calibri"));
        found.map(|need| need.faces.clone())
    };
    let needs = Renderer::fonts_needed(&docx(&body), &Options::default()).unwrap();
    assert_eq!(
        calibri(&needs),
        Some(vec![FaceStyle::Regular, FaceStyle::Bold, FaceStyle::Italic])
    );
    // With the regular face alone, the layout draws the bold and the italic text with a
    // synthetic bold and italic, and asks for those two faces.
    let document = with_carlito()
        .open_docx(&docx(&body), &Options::default())
        .unwrap();
    let left = font_needs(document.warnings());
    assert_eq!(
        calibri(&left),
        Some(vec![FaceStyle::Bold, FaceStyle::Italic])
    );
    let warning = (document.warnings().iter())
        .map(|(warning, _)| warning.to_string())
        .find(|text| text.contains("synthetic"));
    assert_eq!(
        warning.as_deref(),
        Some(
            "font Calibri has no face of the style bold, italic, and its text in that style is \
             drawn with a synthetic bold or italic"
        )
    );
}

#[test]
fn says_the_face_that_a_table_style_gives_the_cells_of_a_region() {
    use f_office_docx::testing::WordParts;
    // A table style that bolds the header row, whose look the table turns on.
    let styles = r#"<w:style w:type="table" w:styleId="Grid"><w:tblStylePr w:type="firstRow"><w:rPr><w:b/></w:rPr></w:tblStylePr></w:style>"#;
    let cell = |text: &str| {
        format!(
            r#"<w:tc><w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr><w:t>{text}</w:t></w:r></w:p></w:tc>"#
        )
    };
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="Grid"/><w:tblLook w:val="0020" w:firstRow="1"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}</w:tr><w:tr>{}</w:tr></w:tbl>{TWO_PAGES}"#,
        cell("Head"),
        cell("Body")
    );
    let file = (f_office_docx::testing::docx(&body))
        .word_part("styles", "styles", "styles.xml", "styles", styles)
        .zip()
        .unwrap();
    let calibri = |needs: &[FontNeed]| {
        let found = needs
            .iter()
            .find(|need| need.family.as_deref() == Some("Calibri"));
        found.map(|need| need.faces.clone())
    };
    let needs = Renderer::fonts_needed(&file, &Options::default()).unwrap();
    assert_eq!(
        calibri(&needs),
        Some(vec![FaceStyle::Regular, FaceStyle::Bold])
    );
    // The layout with the regular face alone draws the header row in a synthetic bold, and
    // asks for the bold face that the scan named.
    let document = with_carlito()
        .open_docx(&file, &Options::default())
        .unwrap();
    assert_eq!(
        calibri(&font_needs(document.warnings())),
        Some(vec![FaceStyle::Bold])
    );
}

#[test]
fn names_with_the_fonts_the_font_in_which_the_layout_looks_for_a_character_that_the_face_lacks() {
    let body = format!("{}{TWO_PAGES}", paragraph("", "Thai \u{0E01}"));
    let prepared = f_office::PreparedDocument::open(&docx(&body), &Options::default()).unwrap();
    let names = |needs: &[FontNeed]| -> Vec<Option<String>> {
        needs.iter().map(|need| need.family.clone()).collect()
    };
    let thai = Some("Leelawadee UI".to_owned());
    // Without fonts the scan cannot tell which characters a face lacks.
    assert!(!names(&prepared.font_needs()).contains(&thai));
    // With Carlito, which lacks the Thai letter, it names the face of the table of substitute
    // faces, as the layout with Carlito does, and no longer Calibri.
    let renderer = with_carlito();
    let scanned = names(&renderer.font_needs_of(&prepared).unwrap());
    assert!(scanned.contains(&thai), "{scanned:?}");
    assert!(
        !scanned.contains(&Some("Calibri".to_owned())),
        "{scanned:?}"
    );
    let document = renderer
        .open_docx(&docx(&body), &Options::default())
        .unwrap();
    assert!(names(&font_needs(document.warnings())).contains(&thai));
}

#[test]
fn names_with_the_fonts_the_east_asian_fonts_in_which_the_layout_looks_for_a_character() {
    // An East Asian character in a run whose East Asian font is Calibri, which Carlito draws:
    // a face that keeps no East Asian text and lacks the character.
    let run = r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri"/></w:rPr><w:t>&#x4E00;</w:t></w:r></w:p>"#;
    let body = format!("{run}{TWO_PAGES}");
    let prepared = f_office::PreparedDocument::open(&docx(&body), &Options::default()).unwrap();
    let names = |needs: &[FontNeed]| -> Vec<String> {
        needs
            .iter()
            .filter_map(|need| need.family.clone())
            .collect()
    };
    let renderer = with_carlito();
    let scanned = names(&renderer.font_needs_of(&prepared).unwrap());
    // The substitute of the East Asian slot, and the last font of Word's East Asian list.
    for family in ["MS Mincho", "Microsoft JhengHei"] {
        assert!(scanned.iter().any(|name| name == family), "{scanned:?}");
    }
    // Every font that the layout with Carlito asks for, the scan named before it.
    let document = renderer
        .open_docx(&docx(&body), &Options::default())
        .unwrap();
    let laid_out = names(&font_needs(document.warnings()));
    assert_ne!(laid_out, Vec::<String>::new());
    for family in &laid_out {
        assert!(
            scanned.contains(family),
            "{family} of {laid_out:?} in {scanned:?}"
        );
    }
}

/// The fonts and faces that the scan with Carlito names for `file`, once it is checked that
/// the layout with Carlito asks for no face that the scan did not name.
fn scanned_faces_covering_the_layout(file: &[u8]) -> Vec<(String, FaceStyle)> {
    let faces = |needs: &[FontNeed]| -> Vec<(String, FaceStyle)> {
        needs
            .iter()
            .flat_map(|need| {
                let family = need.family.clone().unwrap_or_default();
                need.faces.iter().map(move |&face| (family.clone(), face))
            })
            .collect()
    };
    let prepared = f_office::PreparedDocument::open(file, &Options::default()).unwrap();
    let renderer = with_carlito();
    let scanned = faces(&renderer.font_needs_of(&prepared).unwrap());
    let document = renderer.open_docx(file, &Options::default()).unwrap();
    let laid_out = faces(&font_needs(document.warnings()));
    for face in &laid_out {
        assert!(
            scanned.contains(face),
            "{face:?} of {laid_out:?} in {scanned:?}"
        );
    }
    scanned
}

#[test]
fn names_with_the_fonts_the_face_of_the_letters_of_a_run_that_splits_by_its_suffixed_font_name() {
    use f_office_docx::testing::WordParts;
    // A bold run in Calibri CYR, a suffixed name of Calibri whose font table entry names the
    // Cyrillic character set and no alternate: its Cyrillic letter takes Calibri in the run's
    // style, while Carlito stands for Calibri in regular only.
    let fonts = r#"<w:font w:name="Calibri CYR"><w:charset w:val="CC"/></w:font>"#;
    let run = r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri CYR" w:hAnsi="Calibri CYR"/><w:b/></w:rPr><w:t>&#x416;</w:t></w:r></w:p>"#;
    let file = f_office_docx::testing::docx(&format!("{run}{TWO_PAGES}"))
        .word_part("fonts", "fontTable", "fontTable.xml", "fonts", fonts)
        .zip()
        .unwrap();
    let scanned = scanned_faces_covering_the_layout(&file);
    let bold = ("Calibri".to_owned(), FaceStyle::Bold);
    assert!(scanned.contains(&bold), "{scanned:?}");
}

#[test]
fn names_the_face_of_the_space_after_a_list_label() {
    use f_office_docx::testing::WordParts;
    // A list label in a bold paragraph mark, followed by a space, which Word draws in Arial in
    // the label's style.
    let numbering = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:suff w:val="space"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;
    let item = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:b/></w:rPr></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr><w:t>Item</w:t></w:r></w:p>"#;
    let file = f_office_docx::testing::docx(&format!("{item}{TWO_PAGES}"))
        .word_part(
            "numbering",
            "numbering",
            "numbering.xml",
            "numbering",
            numbering,
        )
        .zip()
        .unwrap();
    let scanned = scanned_faces_covering_the_layout(&file);
    let bold = ("Arial".to_owned(), FaceStyle::Bold);
    assert!(scanned.contains(&bold), "{scanned:?}");
}

#[test]
fn refuses_to_read_the_fonts_of_a_file_that_is_not_a_docx() {
    let needs = Renderer::fonts_needed(b"not a zip", &Options::default());
    assert!(matches!(needs, Err(Error::Docx(_))), "{needs:?}");
}

#[test]
fn staged_font_needs_matches_full_layout_across_lists_math_symbols_fields_notes_and_headers() {
    use f_office_docx::testing::{WordParts, docx as docx_builder};
    use f_office_fonts::FontDb;
    use std::collections::BTreeSet;

    let body = concat!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>"#,
        r#"<w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr><w:t>Bullet item</w:t></w:r></w:p>"#,
        r#"<w:p xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">"#,
        r#"<m:oMath><m:f><m:num><m:r><m:t>x</m:t></m:r></m:num><m:den><m:r><m:t>y</m:t></m:r></m:den></m:f></m:oMath></w:p>"#,
        r#"<w:p><w:r><w:sym w:font="Wingdings" w:char="F0E0"/></w:r></w:p>"#,
        r#"<w:p><w:fldSimple w:instr=" PAGE \* MERGEFORMAT "><w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/></w:rPr><w:t>1</w:t></w:r></w:fldSimple></w:p>"#,
        // A simple field's computed value takes no face of its result run, so neither the scan
        // nor layout asks for Verdana.
        r#"<w:p><w:fldSimple w:instr=" PAGE "><w:r><w:rPr><w:rFonts w:ascii="Verdana" w:hAnsi="Verdana"/></w:rPr><w:t>1</w:t></w:r></w:fldSimple></w:p>"#,
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr><w:t>Ref</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr><w:footnoteReference w:id="1"/></w:r></w:p>"#,
        r#"<w:sectPr xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
        r#"<w:headerReference w:type="default" r:id="rHeader"/>"#,
        r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#,
    );
    let numbering = concat!(
        r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/>"#,
        r#"<w:lvlText w:val="&#xF0B7;"/>"#,
        r#"<w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr></w:lvl></w:abstractNum>"#,
        r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
    );
    let footnotes = concat!(
        r#"<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr><w:separator/></w:r></w:p></w:footnote>"#,
        r#"<w:footnote w:id="1"><w:p><w:r><w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/></w:rPr><w:t>Note text</w:t></w:r></w:p></w:footnote>"#,
    );
    let header = r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Trebuchet MS" w:hAnsi="Trebuchet MS"/></w:rPr><w:t>Header</w:t></w:r></w:p>"#;
    let bytes = docx_builder(body)
        .word_part("rNum", "numbering", "numbering.xml", "numbering", numbering)
        .word_part("rFn", "footnotes", "footnotes.xml", "footnotes", footnotes)
        .word_part("rHeader", "header", "header1.xml", "hdr", header)
        .zip()
        .unwrap();

    let options = Options::default();
    let staged = Renderer::fonts_needed(&bytes, &options).unwrap();
    let full = f_office::Document::open(&bytes, &FontDb::default(), &options).unwrap();
    let layout_needs = font_needs(&full.warnings);

    let to_set = |list: &[FontNeed]| -> BTreeSet<(Option<String>, Vec<String>)> {
        list.iter()
            .map(|n| (n.family.clone(), n.tried.clone()))
            .collect()
    };
    let staged_families: BTreeSet<Option<&str>> =
        staged.iter().map(|n| n.family.as_deref()).collect();
    for expected in [
        "Symbol",
        "Calibri",
        "Cambria Math",
        "Wingdings",
        "Courier New",
        "Georgia",
        "Trebuchet MS",
    ] {
        assert!(
            staged_families.contains(&Some(expected)),
            "missing {expected} in staged font_needs: {staged:?}"
        );
    }
    assert!(!staged_families.contains(&Some("Verdana")), "{staged:?}");
    assert_eq!(to_set(&staged), to_set(&layout_needs));
}

#[test]
fn says_the_font_of_the_text_that_the_layout_writes_into_the_balloons() {
    use f_office_docx::testing::{WordParts, docx as docx_builder};
    use std::collections::BTreeSet;

    const CALIBRI: &str = r#"<w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr>"#;
    let commented = format!(
        r#"<w:p><w:r>{CALIBRI}<w:t>Term</w:t></w:r><w:r><w:commentReference w:id="0"/></w:r></w:p>"#
    );
    let formatted = r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:b/><w:rPrChange w:id="1" w:author="Ann"><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr></w:rPrChange></w:rPr><w:t>Fee</w:t></w:r></w:p>"#.to_owned();
    let comments = format!(
        r#"<w:comment w:id="0" w:author="Ann" w:initials="A"><w:p><w:r>{CALIBRI}<w:t>Why?</w:t></w:r></w:p></w:comment>"#
    );
    let plain = format!(r"<w:p><w:r>{CALIBRI}<w:t>Term</w:t></w:r></w:p>");
    let to_set = |list: &[FontNeed]| -> BTreeSet<(Option<String>, Vec<String>)> {
        list.iter()
            .map(|n| (n.family.clone(), n.tried.clone()))
            .collect()
    };
    let segoe = |list: &[FontNeed]| {
        list.iter()
            .any(|need| need.family.as_deref() == Some("Segoe UI"))
    };
    // On the default target, Word for Windows prints the balloons, and their own text in Segoe
    // UI, with all markup only; a document with balloons needs their font in every mode, from
    // which a viewer or a call may switch to all markup.
    for mode in ["no-markup", "simple-markup", "all-markup", "original"] {
        let options = crate::document::options_with_markup(None, None, Some(mode)).unwrap();
        for (body, comments, balloons) in [
            (commented.clone(), Some(comments.as_str()), true),
            (formatted.clone(), None, true),
            (plain.clone(), None, false),
        ] {
            let builder = docx_builder(&body);
            let bytes = match comments {
                Some(comments) => {
                    builder.word_part("rId1", "comments", "comments.xml", "comments", comments)
                }
                None => builder,
            }
            .zip()
            .unwrap();
            let staged = Renderer::fonts_needed(&bytes, &options).unwrap();
            // The layout with the text's font, which draws the text that a change of formatting
            // marks, asks for no font that the scan leaves out.
            let laid = with_carlito()
                .open_docx(&bytes, &options)
                .unwrap()
                .font_needs();
            let shown = balloons && mode == "all-markup";
            assert_eq!(
                (segoe(&staged), segoe(&laid)),
                (balloons, shown),
                "{mode}: {body}"
            );
            assert!(
                to_set(&laid).is_subset(&to_set(&staged)),
                "{mode}: {body}: {laid:?} {staged:?}"
            );
        }
    }
}

#[test]
fn document_font_needs_resolves_face_names_symbols_and_pan_unicode() {
    use f_office_docx::testing::{WordParts, docx as docx_builder};
    use f_office_fonts::FontDb;
    use std::collections::{BTreeMap, BTreeSet};

    // Arial Unicode MS with w:charset="80" (Shift JIS) routes through Yu Gothic on Word for
    // Windows, while an ANSI (w:charset="00") or untabled entry uses word_uses = "Arial".
    let font_table = concat!(
        r#"<w:font w:name="Arial Unicode MS"><w:charset w:val="00"/>"#,
        r#"<w:sig w:csb0="003F01FF" w:csb1="00000000"/></w:font>"#,
    );
    let run = |family: &str, text: &str| {
        format!(
            r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="{family}" w:hAnsi="{family}"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let body = format!(
        "{}{}{}{}",
        run("Arial Bold", "Heading"),
        run("Calibri Bold", "Subheading"),
        r#"<w:p><w:r><w:sym w:font="Symbol" w:char="F0B7"/></w:r></w:p>"#,
        run("Arial Unicode MS", "Clause"),
    );
    let bytes = docx_builder(&body)
        .plain_styles()
        .word_part(
            "rFontTable",
            "fontTable",
            "fontTable.xml",
            "fonts",
            font_table,
        )
        .zip()
        .unwrap();

    let options = Options::default();
    let staged = Renderer::fonts_needed(&bytes, &options).unwrap();
    let full = f_office::Document::open(&bytes, &FontDb::default(), &options).unwrap();
    let layout_needs = font_needs(&full.warnings);

    let to_set = |list: &[FontNeed]| -> BTreeSet<(Option<String>, Vec<String>)> {
        list.iter()
            .map(|n| (n.family.clone(), n.tried.clone()))
            .collect()
    };
    assert_eq!(to_set(&staged), to_set(&layout_needs));

    let by_family: BTreeMap<&str, &[String]> = staged
        .iter()
        .filter_map(|n| Some((n.family.as_deref()?, n.tried.as_slice())))
        .collect();

    assert!(
        by_family
            .get("Symbol")
            .is_some_and(|t| t.iter().any(|name| name == "Noto Symbols CF")),
        "Symbol must request Noto Symbols CF: {by_family:?}"
    );
    assert!(
        by_family
            .get("Arial Bold")
            .is_some_and(|t| t.iter().any(|name| name == "Arial")),
        "Arial Bold must include base family Arial: {by_family:?}"
    );
    assert!(
        by_family
            .get("Calibri Bold")
            .is_some_and(|t| t.iter().any(|name| name == "Calibri")),
        "Calibri Bold must include base family Calibri: {by_family:?}"
    );
    let aums = by_family
        .get("Arial Unicode MS")
        .expect("Arial Unicode MS must appear in font_needs");
    assert!(
        aums.iter().any(|name| name == "Arial"),
        "Arial Unicode MS (Latin) must include Arial: {aums:?}"
    );
    assert!(
        !aums.iter().any(|name| name == "Yu Gothic"),
        "Arial Unicode MS (Latin) must not trigger Yu Gothic / Noto Sans JP CF: {aums:?}"
    );
}

#[test]
fn gives_each_page_its_size_in_points() {
    let document = with_carlito()
        .open_docx(&docx(TWO_PAGES), &Options::default())
        .unwrap();
    let sizes = document.page_points();
    assert_eq!(sizes.len(), 2);
    for (width, height) in sizes {
        // The 4000 twip width snaps to 1667 device dots of 0.12 pt on the default target.
        assert!((width - 200.04).abs() < 1e-9, "{width}");
        assert!((height - 300.0).abs() < 1e-9, "{height}");
    }
}

/// The one text run of the second page of [`TWO_PAGES`], "Two" in 24-point Carlito.
fn second_page_run() -> TextRun {
    let document = with_carlito()
        .open_docx(&docx(TWO_PAGES), &Options::default())
        .unwrap();
    let runs = document.text_runs(1).unwrap();
    let [run] = runs.as_slice() else {
        panic!("{runs:?}");
    };
    run.clone()
}

#[test]
fn gives_a_run_its_text_and_the_cells_of_its_glyphs() {
    let run = second_page_run();
    assert_eq!((run.text.as_str(), run.size), ("Two", 24.0));
    assert_eq!(run.utf16_ends(), [1, 2, 3]);
    let ranges: Vec<_> = run.glyphs.iter().map(|glyph| glyph.text.clone()).collect();
    assert_eq!(ranges, [0..1, 1..2, 2..3]);
    // The glyphs follow one another from the left margin, each near the end of the one before,
    // which pair kerning moves.
    let lefts: Vec<f64> = run.glyphs.iter().map(|glyph| glyph.left).collect();
    assert!(
        lefts.first().is_some_and(|left| (left - 36.0).abs() < 0.5),
        "{lefts:?}"
    );
    let gaps: Vec<f64> = run
        .glyphs
        .windows(2)
        .filter_map(|pair| match pair {
            [a, b] => Some(b.left - a.left - a.width),
            _ => None,
        })
        .collect();
    assert!(gaps.iter().all(|gap| gap.abs() < 1.5), "{gaps:?}");
}

#[test]
fn gives_a_run_the_box_of_its_glyphs_from_the_ascender_to_the_descender_of_its_font() {
    let run = second_page_run();
    let (first, last) = (run.glyphs.first().unwrap(), run.glyphs.last().unwrap());
    assert_eq!(run.left, first.left);
    assert!((run.left + run.width - last.left - last.width).abs() < 1e-9);
    let mut fonts = f_office_fonts::FontDb::default();
    let carlito = fonts.add_font(CARLITO).unwrap();
    let metrics = fonts.metrics(*carlito.first().unwrap()).unwrap();
    let scale = 24.0 / f64::from(metrics.units_per_em);
    let ascender = f64::from(metrics.hhea.ascender) * scale;
    let descender = f64::from(metrics.hhea.descender) * scale;
    assert!((run.baseline - run.top - ascender).abs() < 1e-9);
    assert!((run.height - ascender + descender).abs() < 1e-9);
}

#[test]
fn refuses_the_text_runs_of_a_page_that_does_not_exist() {
    let document = with_carlito()
        .open_docx(&docx(TWO_PAGES), &Options::default())
        .unwrap();
    assert_eq!(
        document.text_runs(2),
        Err(Error::NoPage { index: 2, count: 2 })
    );
}

#[test]
fn counts_the_end_of_each_glyphs_text_in_utf16_code_units() {
    let glyph = |text| RunGlyph {
        left: 0.0,
        width: 0.0,
        text,
    };
    let run = TextRun {
        text: "a\u{1F600}b".to_owned(),
        size: 12.0,
        left: 0.0,
        top: 0.0,
        width: 0.0,
        height: 0.0,
        baseline: 0.0,
        glyphs: vec![glyph(0..1), glyph(1..5), glyph(5..6)],
    };
    assert_eq!(run.utf16_ends(), [1, 3, 4]);
}

#[test]
fn lists_the_headings_with_their_levels_text_and_first_pages() {
    let level = |level: u8| format!(r#"<w:outlineLvl w:val="{level}"/>"#);
    let body = [
        paragraph(&level(0), "Title"),
        paragraph("", "Body text"),
        paragraph(&level(9), "Not a heading"),
        paragraph("<w:pageBreakBefore/>", "Second page"),
        paragraph(&level(1), " Part\tone "),
        paragraph(&level(2), " "),
        r#"<w:sectPr><w:pgSz w:w="4000" w:h="6000"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr>"#.to_owned(),
    ]
    .concat();
    let document = with_carlito()
        .open_docx(&docx(&body), &Options::default())
        .unwrap();
    let entry = |level, text: &str, page, address: &str| {
        OutlineEntry::new(level, text.to_owned(), page, address.parse().unwrap())
    };
    assert_eq!(
        document.outline(),
        [entry(0, "Title", 0, "p1"), entry(1, "Part one", 1, "p5")]
    );
}

/// The styles of the outline tests that follow a table of contents: `toc 1` and `toc 2` for its
/// entries, `heading 1` and `Clause` with outline levels 0 and 1, and `Short` without one.
const TOC_STYLES: &str = r#"<w:style w:type="paragraph" w:styleId="TOC1"><w:name w:val="toc 1"/></w:style><w:style w:type="paragraph" w:styleId="TOC2"><w:name w:val="toc 2"/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Clause"><w:name w:val="Clause"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Short"><w:name w:val="Short"/></w:style>"#;

/// A run of the field mark `kind`: `begin`, `separate` or `end`.
fn mark(kind: &str) -> String {
    format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#)
}

/// A run of field code.
fn code(text: &str) -> String {
    format!(r#"<w:r><w:instrText xml:space="preserve"> {text} </w:instrText></w:r>"#)
}

/// A run of text.
fn text(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

/// A paragraph of the style `style` that holds `content`.
fn styled(style: &str, content: &str) -> String {
    format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{content}</w:p>"#)
}

/// A `PAGEREF` field to `bookmark` with the stored result 1.
fn page_ref(bookmark: &str) -> String {
    [
        mark("begin"),
        code(&format!(r"PAGEREF {bookmark} \h")),
        mark("separate"),
        text("1"),
        mark("end"),
    ]
    .concat()
}

/// The start and end of the bookmark `name`.
fn bookmark(name: &str) -> String {
    format!(r#"<w:bookmarkStart w:id="{name}" w:name="{name}"/><w:bookmarkEnd w:id="{name}"/>"#)
}

/// The outline of a document whose body is `body` with the styles of [`TOC_STYLES`], as
/// (level, text, address).
fn toc_outline(body: &str) -> Vec<(u8, String, String)> {
    use f_office_docx::testing::WordParts as _;
    let docx = f_office_docx::testing::docx(body)
        .word_part("styles", "styles", "styles.xml", "styles", TOC_STYLES)
        .zip()
        .unwrap();
    let document = with_carlito()
        .open_docx(&docx, &Options::default())
        .unwrap();
    (document.outline().into_iter())
        .map(|entry| (entry.level, entry.text, entry.address.to_string()))
        .collect()
}

#[test]
fn lists_what_the_stored_entries_of_the_table_of_contents_link_to_at_their_levels() {
    // The switches select only `Short`, and the clause without a bookmark has an outline
    // level; the stored entries, which link to the two bookmarks, decide.
    let body = [
        styled(
            "TOC1",
            &[
                mark("begin"),
                code(r#"TOC \h \z \t "Short,1""#),
                mark("separate"),
                text("Alpha"),
                page_ref("_Toc1"),
            ]
            .concat(),
        ),
        styled(
            "TOC2",
            &[text("Beta"), page_ref("_Toc2"), mark("end")].concat(),
        ),
        styled("Short", &[bookmark("_Toc1"), text("Alpha")].concat()),
        styled("Clause", &text("A clause")),
        styled("Clause", &[bookmark("_Toc2"), text("Beta")].concat()),
    ]
    .concat();
    let entry = |level, text: &str, address: &str| (level, text.to_owned(), address.to_owned());
    assert_eq!(
        toc_outline(&body),
        [entry(0, "Alpha", "p3"), entry(1, "Beta", "p5")]
    );
}

#[test]
fn lists_what_the_switches_select_when_no_stored_entry_links_to_a_paragraph() {
    // `\o "1-1"` takes the heading but not the clause of level 1, `\t` takes `Short` at level
    // 2, and `\l "1-3"` takes the paragraph of the `TC` field of level 3.
    let body = [
        styled(
            "TOC1",
            &[
                mark("begin"),
                code(r#"TOC \o "1-1" \t "Short,2" \l "1-3""#),
                mark("separate"),
                text("No table of contents entries found."),
                mark("end"),
            ]
            .concat(),
        ),
        styled("Heading1", &text("One")),
        styled("Clause", &text("A clause")),
        styled("Short", &text("Two")),
        format!(
            "<w:p>{}</w:p>",
            [
                text("Three"),
                mark("begin"),
                code(r#"TC "Three" \l 3"#),
                mark("end"),
            ]
            .concat()
        ),
    ]
    .concat();
    let entry = |level, text: &str, address: &str| (level, text.to_owned(), address.to_owned());
    assert_eq!(
        toc_outline(&body),
        [
            entry(0, "One", "p2"),
            entry(1, "Two", "p4"),
            entry(2, "Three", "p5")
        ]
    );
}

#[test]
fn lists_the_outline_levels_beside_a_table_of_figures_only() {
    let body = [
        styled(
            "TOC1",
            &[
                mark("begin"),
                code(r#"TOC \h \c "Figure""#),
                mark("separate"),
                text("Figure 1"),
                page_ref("_Toc1"),
                mark("end"),
            ]
            .concat(),
        ),
        styled("Short", &[bookmark("_Toc1"), text("Figure 1")].concat()),
        styled("Heading1", &text("One")),
    ]
    .concat();
    assert_eq!(toc_outline(&body), [(0, "One".to_owned(), "p3".to_owned())]);
}
