use f_office_opc::{Limits, Package};
use f_office_units::Length;

use super::{
    BlockFormat, BlockFormats, BorderLine, BorderSide, FieldKind, FontLook, FormattedBlock, Indent,
    ListItem, ParagraphFormat, ParagraphLook, Spacing, TableFormat, read_block_formats,
};
use crate::Options;
use crate::props::{
    Alignment, BorderStyle, DashStyle, Depth, Gap, HighlightColor, LineSpacing, LineStyle,
    PieceStyle, Strike, Underline, VerticalAlign,
};
use crate::table::Merge;
use crate::testing::{self, WordParts as _};

/// The formats of the blocks of the DOCX file `docx`.
fn formats(docx: &[u8]) -> BlockFormats {
    let package = Package::open(docx, &Limits::default()).unwrap();
    read_block_formats(&package, &Options::default()).unwrap()
}

/// A DOCX file whose body is `body`, with a styles part that holds `styles` after empty
/// document defaults.
fn styled(body: &str, styles: &str) -> Vec<u8> {
    testing::docx(body)
        .word_part(
            "styles",
            "styles",
            "styles.xml",
            "styles",
            &format!("{}{styles}", testing::PLAIN_STYLES),
        )
        .zip()
        .unwrap()
}

/// The block at `address`.
fn block<'f>(formats: &'f BlockFormats, address: &str) -> &'f FormattedBlock {
    formats
        .blocks
        .iter()
        .find(|block| block.block.address.to_string() == address)
        .unwrap_or_else(|| panic!("no block at {address}"))
}

/// The format of the paragraph at `address`.
fn paragraph<'f>(formats: &'f BlockFormats, address: &str) -> &'f ParagraphFormat {
    match &block(formats, address).format {
        BlockFormat::Paragraph(format) => format,
        BlockFormat::Table(_) => panic!("{address} is a table"),
    }
}

/// The format of the table at `address`.
fn table<'f>(formats: &'f BlockFormats, address: &str) -> &'f TableFormat {
    match &block(formats, address).format {
        BlockFormat::Table(format) => format,
        BlockFormat::Paragraph(_) => panic!("{address} is a paragraph"),
    }
}

/// A length of `points` points.
fn points(points: i64) -> Length {
    Length::from_points(points).unwrap()
}

/// A length of `twips` twips.
fn twips(twips: i64) -> Length {
    Length::from_twips(twips).unwrap()
}

/// A solid line of a border of the lines `lines`, `eighths` eighths of a point wide and next to
/// the text.
fn line(lines: LineStyle, eighths: i64, color: Option<[u8; 3]>) -> BorderLine {
    BorderLine::new(
        BorderStyle::Lines(lines),
        Length::from_eighth_points(eighths).unwrap(),
        Length::ZERO,
        color,
    )
}

#[test]
fn gives_each_run_its_font_over_the_paragraph_style() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="Body"><w:name w:val="body text"/><w:rPr><w:rFonts w:ascii="Serif One" w:hAnsi="Serif One"/><w:sz w:val="22"/></w:rPr></w:style><w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>"#;
    let body = r#"<w:p><w:pPr><w:pStyle w:val="Body"/></w:pPr><w:r><w:t xml:space="preserve">plain </w:t></w:r><w:r><w:rPr><w:rStyle w:val="Strong"/></w:rPr><w:t>strong</w:t></w:r><w:r><w:rPr><w:rFonts w:ascii="Sans Two"/><w:i/><w:caps/><w:smallCaps/><w:dstrike/><w:vanish/><w:color w:val="FF0000"/><w:sz w:val="30"/><w:highlight w:val="yellow"/><w:u w:val="double"/><w:vertAlign w:val="superscript"/></w:rPr><w:t>all</w:t></w:r><w:r><w:t xml:space="preserve"> end</w:t></w:r></w:p>"#;
    let formats = formats(&styled(body, styles));
    let format = paragraph(&formats, "p1");
    assert_eq!(format.style_name.as_deref(), Some("body text"));
    let text_font = FontLook {
        name: Some("Serif One".to_owned()),
        size: Length::from_half_points(22).unwrap(),
        ..formats.defaults.font.clone()
    };
    assert_eq!(format.font, text_font);
    let strong = FontLook {
        bold: true,
        ..text_font.clone()
    };
    let all = FontLook {
        name: Some("Sans Two".to_owned()),
        size: Length::from_half_points(30).unwrap(),
        italic: true,
        underline: Underline::Double,
        strike: Strike::Double,
        color: Some([0xFF, 0, 0]),
        highlight: Some(HighlightColor::Yellow),
        vertical: VerticalAlign::Superscript,
        caps: true,
        small_caps: true,
        hidden: true,
        ..text_font.clone()
    };
    let spans: Vec<(&str, &FontLook)> = (format.spans.iter())
        .map(|span| (span.text.as_str(), &span.font))
        .collect();
    assert_eq!(
        spans,
        [
            ("plain ", &text_font),
            ("strong", &strong),
            ("all", &all),
            (" end", &text_font)
        ]
    );
}

#[test]
fn gives_the_paragraph_formatting_after_its_style_and_its_own_properties() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:keepNext/><w:spacing w:before="240"/></w:pPr></w:style>"#;
    let body = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:pageBreakBefore/><w:pBdr><w:bottom w:val="single" w:sz="8" w:space="1" w:color="0000FF"/></w:pBdr><w:shd w:val="clear" w:fill="D9D9D9"/><w:spacing w:after="120" w:line="300" w:lineRule="exact"/><w:ind w:left="1440" w:right="720" w:hanging="360"/><w:jc w:val="center"/></w:pPr><w:r><w:t>title</w:t></w:r></w:p><w:p><w:pPr><w:keepLines/><w:widowControl w:val="0"/><w:bidi/><w:spacing w:beforeLines="100" w:beforeAutospacing="1" w:afterAutospacing="1"/><w:ind w:firstLine="720"/><w:contextualSpacing/><w:jc w:val="left"/></w:pPr><w:r><w:t>text</w:t></w:r></w:p><w:p><w:pPr><w:jc w:val="distribute"/></w:pPr></w:p>"#;
    let formats = formats(&styled(body, styles));
    let plain = &formats.defaults.look;
    assert_eq!(plain.line, LineSpacing::SINGLE);
    // Word reports the start of the first line of a hanging indent as the left indent.
    let title = ParagraphLook {
        alignment: Alignment::Center,
        left: Indent::Length(twips(1080)),
        right: Indent::Length(twips(720)),
        first_line: Indent::Length(twips(-360)),
        before: Spacing::Length(points(12)),
        after: Spacing::Length(points(6)),
        line: LineSpacing::Exact(points(15)),
        page_break_before: true,
        keep_with_next: true,
        shading: Some([0xD9, 0xD9, 0xD9]),
        borders: vec![(
            BorderSide::Bottom,
            Some(BorderLine {
                space: points(1),
                ..line(LineStyle::Single, 8, Some([0, 0, 0xFF]))
            }),
        )],
        ..plain.clone()
    };
    assert_eq!(paragraph(&formats, "p1").look, title);
    let text = ParagraphLook {
        right_to_left: true,
        first_line: Indent::Length(points(36)),
        before: Spacing::Lines(100),
        after: Spacing::Auto,
        keep_lines_together: true,
        widow_control: false,
        contextual_spacing: true,
        ..plain.clone()
    };
    assert_eq!(paragraph(&formats, "p2").look, text);
    // The start of a right-to-left paragraph is its right side.
    let names =
        ["p1", "p2", "p3"].map(|address| paragraph(&formats, address).look.alignment_name());
    assert_eq!(names, ["centered", "right", "distributed"]);
}

#[test]
fn gives_the_defaults_and_the_names_of_the_styles() {
    let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:spacing w:after="160"/></w:pPr><w:rPr><w:sz w:val="24"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/></w:style>"#;
    let body = r#"<w:p><w:r><w:t>a</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Missing"/></w:pPr><w:r><w:t>c</w:t></w:r></w:p>"#;
    let formats = formats(&styled(body, styles));
    assert_eq!(formats.default_style.as_deref(), Some("Normal"));
    assert_eq!(formats.defaults.style_name.as_deref(), Some("Normal"));
    assert_eq!(formats.defaults.look.after, Spacing::Length(points(8)));
    assert_eq!(formats.defaults.font.size, points(12));
    assert_eq!(paragraph(&formats, "p1").look, formats.defaults.look);
    assert_eq!(
        paragraph(&formats, "p2").style_name.as_deref(),
        Some("heading 1")
    );
    // A style that the part does not define gives way to the default paragraph style.
    assert_eq!(
        paragraph(&formats, "p3").style_name.as_deref(),
        Some("Normal")
    );
}

#[test]
fn names_the_style_whose_formatting_a_paragraph_takes() {
    let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:spacing w:after="160"/></w:pPr></w:style><w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style><w:style w:type="table" w:styleId="Grid"><w:name w:val="Table Grid"/><w:pPr><w:spacing w:after="40"/></w:pPr></w:style>"#;
    let named = |id: &str| {
        format!(r#"<w:p><w:pPr><w:pStyle w:val="{id}"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#)
    };
    let body = ["Strong", "Grid", "Missing"].map(named).concat();
    let docx = styled(&body, styles);
    let package = Package::open(&docx, &Limits::default()).unwrap();
    // A target that refers paragraphs to paragraph styles only gives each of these paragraphs
    // the default paragraph style, and one that takes any style gives it the named style, or
    // no style for an ID that the part does not define.
    let cases = [
        (
            "ParagraphStyle",
            [Some("Normal"), Some("Normal"), Some("Normal")],
        ),
        ("AnyStyle", [Some("Strong"), Some("Table Grid"), None]),
    ];
    for (variant, names) in cases {
        let options = Options {
            overrides: crate::profile::Overrides::default()
                .with_quirk("ParagraphStyleReference", variant),
            ..Options::default()
        };
        let formats = read_block_formats(&package, &options).unwrap();
        for (address, name) in ["p1", "p2", "p3"].into_iter().zip(names) {
            assert_eq!(
                paragraph(&formats, address).style_name.as_deref(),
                name,
                "{variant} {address}"
            );
        }
        // The name goes with the formatting: only the default paragraph style gives the
        // spacing after of the defaults.
        assert_eq!(
            paragraph(&formats, "p1").look.after == formats.defaults.look.after,
            variant == "ParagraphStyle",
            "{variant}"
        );
    }
}

#[test]
fn numbers_the_lists_in_the_order_of_the_body_with_their_labels() {
    let bullet = '\u{F0B7}';
    let numbering = format!(
        r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl><w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2)"/></w:lvl></w:abstractNum><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="{bullet}"/><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>"#
    );
    let item = |num: u32, level: u32, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{num}"/></w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let cell = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>"#,
        item(1, 0, "in a cell")
    );
    let body = [
        item(1, 0, "one"),
        item(1, 1, "nested"),
        item(2, 0, "bullet"),
        cell,
        plain("plain"),
    ]
    .concat();
    let docx = testing::docx(&body)
        .plain_styles()
        .word_part("n1", "numbering", "numbering.xml", "numbering", &numbering)
        .zip()
        .unwrap();
    let formats = formats(&docx);
    let list = |address| paragraph(&formats, address).list.clone();
    let listed = |list: u32, level: usize, label: &str| {
        Some(ListItem {
            list: std::num::NonZeroU32::new(list).unwrap(),
            level,
            label: Some(label.to_owned()),
        })
    };
    assert_eq!(list("p1"), listed(1, 0, "1."));
    assert_eq!(list("p2"), listed(1, 1, "a)"));
    // The bullet's code of the Symbol font stands for a bullet.
    assert_eq!(list("p3"), listed(2, 0, "\u{2022}"));
    assert_eq!(list("t1/r1/c1/p1"), listed(1, 0, "2."));
    assert_eq!(list("p4"), None);
    // The level's indent is in the paragraph's look.
    assert_eq!(
        paragraph(&formats, "p1").look.left,
        Indent::Length(twips(360))
    );
}

#[test]
fn gives_the_last_cell_of_each_row_the_last_column_of_a_table_without_a_grid() {
    // Word 16 counts the cells of each row for the style's regions, not the columns of the grid:
    // the last cell of the shorter row takes the last column's fill too.
    let styles = r#"<w:style w:type="table" w:styleId="Last"><w:name w:val="Last"/><w:tblStylePr w:type="lastCol"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="4472C4"/></w:tcPr></w:tblStylePr></w:style>"#;
    let cell = "<w:tc><w:p/></w:tc>";
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="Last"/><w:tblLook w:lastColumn="1" w:noVBand="1" w:noHBand="1"/></w:tblPr><w:tr>{cell}{cell}</w:tr><w:tr>{cell}{cell}{cell}</w:tr></w:tbl>"#
    );
    let formats = formats(&styled(&body, styles));
    let cells: Vec<String> = (table(&formats, "t1").cells.iter())
        .map(|cell| format!("{} {:?}", cell.address, cell.shading))
        .collect();
    assert_eq!(
        cells,
        [
            "t1/r1/c1 None",
            "t1/r1/c2 Some([68, 114, 196])",
            "t1/r2/c1 None",
            "t1/r2/c2 None",
            "t1/r2/c3 Some([68, 114, 196])",
        ]
    );
}

#[test]
fn gives_a_tables_style_borders_merges_and_fills() {
    let styles = r#"<w:style w:type="table" w:styleId="Grid"><w:name w:val="Table Grid"/><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders></w:tblPr><w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="4472C4"/></w:tcPr></w:tblStylePr></w:style>"#;
    let cell = |props: &str, text: &str| {
        format!("<w:tc><w:tcPr>{props}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>")
    };
    let rows = [
        cell(r#"<w:gridSpan w:val="2"/>"#, "header"),
        String::from("</w:tr><w:tr>"),
        cell(r#"<w:vMerge w:val="restart"/>"#, "merged"),
        cell(
            r#"<w:tcBorders><w:left w:val="double" w:sz="12" w:color="FF0000"/><w:right w:val="nil"/></w:tcBorders><w:shd w:val="clear" w:fill="FFFF00"/>"#,
            "own",
        ),
        String::from("</w:tr><w:tr>"),
        cell(r"<w:vMerge/>", ""),
        cell("", "last"),
    ]
    .concat();
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="Grid"/><w:tblBorders><w:bottom w:val="double" w:sz="12" w:color="00FF00"/><w:right w:val="wave" w:sz="6"/></w:tblBorders><w:tblLook w:firstRow="1" w:noVBand="1" w:noHBand="1"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{rows}</w:tr></w:tbl>"#
    );
    let formats = formats(&styled(&body, styles));
    let format = table(&formats, "t1");
    assert_eq!(format.style_name.as_deref(), Some("Table Grid"));
    assert_eq!(
        format.borders,
        [
            (BorderSide::Top, Some(line(LineStyle::Single, 4, None))),
            (
                BorderSide::Bottom,
                Some(line(LineStyle::Double, 12, Some([0, 0xFF, 0])))
            ),
            (
                BorderSide::Right,
                Some(BorderLine {
                    style: BorderStyle::Dashes(DashStyle::Pieces(PieceStyle::Wave)),
                    ..line(LineStyle::Single, 6, None)
                })
            ),
            (
                BorderSide::InsideHorizontal,
                Some(line(LineStyle::Single, 4, None))
            ),
        ]
    );
    let cells: Vec<String> = (format.cells.iter())
        .map(|cell| {
            format!(
                "{} {} {:?} {:?}",
                cell.address, cell.columns, cell.merge, cell.shading
            )
        })
        .collect();
    assert_eq!(
        cells,
        [
            "t1/r1/c1 2 None Some([68, 114, 196])",
            "t1/r2/c1 1 Some(Restart) None",
            "t1/r2/c2 1 None Some([255, 255, 0])",
            "t1/r3/c1 1 Some(Continue) None",
            "t1/r3/c2 1 None None",
        ]
    );
    let own = format.cells.get(2).unwrap();
    assert_eq!(
        own.borders,
        [
            (
                BorderSide::Left,
                Some(line(LineStyle::Double, 12, Some([0xFF, 0, 0])))
            ),
            (BorderSide::Right, None)
        ]
    );
    // The paragraphs of the cells follow the table, each with its own format.
    let text = paragraph(&formats, "t1/r2/c2/p1").spans.first().unwrap();
    assert_eq!(text.text, "own");
}

#[test]
fn gives_the_blocks_of_the_headers_and_footers_with_their_fields() {
    let numbered = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>numbered</w:t></w:r></w:p>"#;
    let header = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve"> of </w:t></w:r><w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>{numbered}"#
    );
    let numbering = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;
    let section = r#"<w:sectPr><w:headerReference w:type="default" r:id="h1"/><w:footerReference w:type="default" r:id="f1"/></w:sectPr>"#;
    let docx = testing::docx(&format!("{}{section}", plain("body")))
        .plain_styles()
        .word_part("h1", "header", "header1.xml", "hdr", &header)
        .word_part("f1", "footer", "footer1.xml", "ftr", &plain("foot"))
        .word_part("n1", "numbering", "numbering.xml", "numbering", numbering)
        .zip()
        .unwrap();
    let formats = formats(&docx);
    let places: Vec<(String, &str, Option<&str>)> = (formats.blocks.iter())
        .map(|block| {
            (
                block.block.address.to_string(),
                block.part.as_str(),
                block.path.as_deref(),
            )
        })
        .collect();
    let place = |address: &str, part, path| (address.to_owned(), part, Some(path));
    assert_eq!(
        places,
        [
            place("p1", testing::DOCUMENT, "w:document/w:body/w:p"),
            place("h1/p1", "word/header1.xml", "w:hdr/w:p[1]"),
            place("h1/p2", "word/header1.xml", "w:hdr/w:p[2]"),
            place("f1/p1", "word/footer1.xml", "w:ftr/w:p"),
        ]
    );
    let page = paragraph(&formats, "h1/p1");
    let spans: Vec<(&str, Option<FieldKind>, bool)> = (page.spans.iter())
        .map(|span| (span.text.as_str(), span.field, span.font.bold))
        .collect();
    assert_eq!(
        spans,
        [
            ("Page ", None, false),
            ("{PAGE}", Some(FieldKind::Page), false),
            (" of ", None, true),
            ("{NUMPAGES}", Some(FieldKind::NumPages), false),
        ]
    );
    // A header's label counts on from the body on its page, which only the layout gives.
    let list = paragraph(&formats, "h1/p2").list.clone().unwrap();
    assert_eq!((list.level, list.label), (0, None));
}

#[test]
fn names_each_value_as_the_file_writes_it() {
    let names = [
        BorderStyle::Lines(LineStyle::ThinThick(Gap::Small)).name(),
        BorderStyle::Lines(LineStyle::Single).name(),
        BorderStyle::Dashes(DashStyle::Dotted).name(),
        BorderStyle::Depth(Depth::Inset).name(),
        BorderSide::InsideVertical.name(),
        Underline::DotDash.name(),
        Strike::Double.name(),
        VerticalAlign::Subscript.name(),
        HighlightColor::DarkBlue.name(),
        Merge::Restart.name(),
        FieldKind::NumPages.name(),
    ];
    assert_eq!(
        names,
        [
            "thinThickSmallGap",
            "single",
            "dotted",
            "inset",
            "inside_v",
            "dotDash",
            "double",
            "subscript",
            "darkBlue",
            "restart",
            "NUMPAGES"
        ]
    );
}

/// A paragraph of plain text.
fn plain(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

/// The address and the path of each block of the DOCX file `docx`.
fn paths(docx: &[u8]) -> Vec<(String, Option<String>)> {
    (formats(docx).blocks.into_iter())
        .map(|block| (block.block.address.to_string(), block.path))
        .collect()
}

#[test]
fn gives_the_path_of_each_paragraph_and_table_of_the_body() {
    let cell = |text: &str| format!("<w:tc>{}</w:tc>", plain(text));
    let body = format!(
        r#"{}<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt><w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}</w:tr><w:tr>{}</w:tr></w:tbl>{}"#,
        plain("first"),
        plain("in a content control"),
        cell("a"),
        cell("b"),
        plain("last"),
    );
    let docx = testing::docx(&body).plain_styles().zip().unwrap();
    let path = |text: &str| Some(text.to_owned());
    assert_eq!(
        paths(&docx),
        [
            ("p1".to_owned(), path("w:document/w:body/w:p[1]")),
            (
                "p2".to_owned(),
                path("w:document/w:body/w:sdt/w:sdtContent/w:p")
            ),
            ("t1".to_owned(), path("w:document/w:body/w:tbl")),
            (
                "t1/r1/c1/p1".to_owned(),
                path("w:document/w:body/w:tbl/w:tr[1]/w:tc/w:p")
            ),
            (
                "t1/r2/c1/p1".to_owned(),
                path("w:document/w:body/w:tbl/w:tr[2]/w:tc/w:p")
            ),
            ("p3".to_owned(), path("w:document/w:body/w:p[2]")),
        ]
    );
}

#[test]
fn names_the_steps_with_the_prefixes_of_the_root_element() {
    // The root binds the default namespace, and the last paragraph names the same namespace by
    // a prefix of its own, which a path below the root cannot use.
    let document = format!(
        r#"<document xmlns="{0}"><body><p><r><t>default namespace</t></r></p><p/><x:p xmlns:x="{0}"/></body></document>"#,
        testing::MAIN,
    );
    let docx = testing::package(document).plain_styles().zip().unwrap();
    let got: Vec<Option<String>> = paths(&docx).into_iter().map(|(_, path)| path).collect();
    let path = |text: &str| Some(text.to_owned());
    assert_eq!(
        got,
        [
            path("document/body/p[1]"),
            path("document/body/p[2]"),
            path("document/body/p[3]")
        ]
    );
}
