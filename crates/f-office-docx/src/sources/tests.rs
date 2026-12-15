//! Tests of the source index: every paragraph of the body, of its tables at any depth and of
//! its text boxes resolves to its own element, through content controls, custom XML, alternate
//! content and joined paragraphs, and every place of its text resolves to a place of its
//! source and back.

use f_office_opc::{Limits, Package};
use f_office_xml::{NodeKey, XmlPart};

use super::{ContainerKind, ParagraphSource, SourceIndex};
use crate::ns::{MC, V, W, WP};
use crate::text_source::Affinity;
use crate::{MarkupMode, Options, PreparedDocx, TextBlockKind, testing};

/// A run of the text `text`.
fn run(text: &str) -> String {
    format!("<w:r><w:t>{text}</w:t></w:r>")
}

/// A paragraph of the text `text`.
fn paragraph(text: &str) -> String {
    format!("<w:p>{}</w:p>", run(text))
}

/// A content control of `content`.
fn control(content: &str) -> String {
    format!("<w:sdt><w:sdtPr/><w:sdtContent>{content}</w:sdtContent></w:sdt>")
}

/// A table of one column whose rows each hold one cell of `cells`.
fn table(cells: &[&str]) -> String {
    let mut xml = String::from("<w:tbl><w:tblGrid><w:gridCol w:w=\"2000\"/></w:tblGrid>");
    for cell in cells {
        xml.push_str("<w:tr><w:tc>");
        xml.push_str(cell);
        xml.push_str("</w:tc></w:tr>");
    }
    xml.push_str("</w:tbl>");
    xml
}

/// A deleted paragraph mark.
const DELETED_MARK: &str =
    r#"<w:pPr><w:rPr><w:del w:id="1" w:author="a" w:date="2020-01-01T00:00:00Z"/></w:rPr></w:pPr>"#;

/// A body of every kind of container that holds paragraphs.
fn containers_body() -> String {
    let merged = concat!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>H1</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>H2</w:t></w:r></w:p></w:tc>"#,
        "<w:tc>NESTED<w:p/></w:tc></w:tr>",
        r#"<w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>H3</w:t></w:r></w:p></w:tc></w:tr>"#,
        "</w:tbl>",
    )
    .replace("NESTED", &table(&[&paragraph("N1"), &table(&[&paragraph("N2")])]));
    let alternate = format!(
        r#"<mc:AlternateContent xmlns:mc="{MC}"><mc:Choice Requires="w"><w:p>{}</w:p></mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
        run("F"),
        paragraph("FALLBACK"),
    );
    [
        paragraph("A"),
        control(""),
        control(&paragraph("B")),
        control(&[paragraph("C1"), paragraph("C2"), paragraph("C3")].concat()),
        control(&control(&paragraph("D"))),
        format!(
            r#"<w:customXml w:element="x">{}</w:customXml>"#,
            paragraph("E")
        ),
        alternate,
        control(&table(&[&paragraph("G")])),
        merged,
    ]
    .concat()
}

/// A body of a paragraph with a text box, a picture and a field, and paragraphs whose deleted
/// marks join them, with deleted and inserted text.
fn inline_body() -> String {
    let text_box = format!(
        r#"<w:r><w:pict xmlns:v="{V}"><v:rect style="position:absolute;width:20pt;height:20pt"><v:textbox><w:txbxContent>{}</w:txbxContent></v:textbox></v:rect></w:pict></w:r>"#,
        paragraph("T")
    );
    let picture = format!(
        r#"<w:r><w:drawing><wp:inline xmlns:wp="{WP}"><wp:extent cx="91440" cy="91440"/><wp:docPr id="1" name="p"/></wp:inline></w:drawing></w:r>"#
    );
    let field = concat!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>9</w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
    );
    let change = r#"w:id="2" w:author="a" w:date="2020-01-01T00:00:00Z""#;
    [
        format!("<w:p>{}{text_box}{picture}{}{field}{}</w:p>", run("I1"), run("I2"), run("I3")),
        format!("<w:p>{DELETED_MARK}{}</w:p>", run("K1")),
        format!("<w:p>{DELETED_MARK}{}</w:p>", run("K2")),
        paragraph("K3"),
        format!(
            "<w:p>{}<w:del {change}><w:r><w:delText>gone</w:delText></w:r></w:del><w:ins {change}>{}</w:ins></w:p>",
            run("L"),
            run("M"),
        ),
    ]
    .concat()
}

/// The prepared document of `body`, read in the markup mode `markup`, its editable main part
/// and its source index.
fn sources_in(body: &str, markup: MarkupMode) -> (PreparedDocx, XmlPart, SourceIndex) {
    let bytes = testing::docx(body).zip().unwrap();
    let package = Package::open(&bytes, &Limits::default()).unwrap();
    let options = Options {
        markup_mode: markup,
        ..Options::base()
    };
    let prepared = PreparedDocx::open(package, &options).unwrap();
    let part = prepared.main_part().unwrap();
    let index = prepared.sources(&part);
    assert_eq!(index.markup(), markup);
    (prepared, part, index)
}

/// The prepared document of `body` read with its tracked changes accepted, its editable main
/// part and its source index.
fn sources(body: &str) -> (PreparedDocx, XmlPart, SourceIndex) {
    sources_in(body, MarkupMode::NoMarkup)
}

/// The paragraph of `index` whose text is `text`.
fn paragraph_of<'i>(index: &'i SourceIndex, part: &XmlPart, text: &str) -> &'i ParagraphSource {
    let mut found = index
        .paragraphs()
        .iter()
        .filter(|source| index.text(part, source).text() == text);
    let source = found
        .next()
        .unwrap_or_else(|| panic!("no paragraph {text:?}"));
    assert!(found.next().is_none(), "two paragraphs {text:?}");
    source
}

/// The kinds of the containers of the paragraph whose text is `text`.
fn kinds(index: &SourceIndex, part: &XmlPart, text: &str) -> Vec<ContainerKind> {
    paragraph_of(index, part, text).containers.kinds().collect()
}

/// Checks that each text block of `prepared`'s paragraphs names, by its source span, the
/// paragraph that the index gives at its address, and that every paragraph has an address.
fn check_addresses(prepared: &PreparedDocx, part: &XmlPart, index: &SourceIndex) {
    let blocks = prepared.text_blocks();
    let paragraphs = blocks
        .iter()
        .filter(|block| matches!(block.kind, TextBlockKind::Paragraph { .. }));
    let mut count = 0;
    for block in paragraphs {
        count += 1;
        let by_address = index.paragraph_at(&block.address).unwrap();
        let key = part.key_at(block.source.clone().unwrap().start).unwrap();
        let by_span = index.paragraph_of(key).unwrap();
        assert_eq!(by_address.id, by_span.id, "{}", block.address);
        assert_eq!(by_span.node, key);
    }
    assert!(count > 0);
    assert_eq!(index.made(), []);
    assert!(
        index
            .paragraphs()
            .iter()
            .all(|source| source.address.is_some())
    );
}

/// Checks that every byte of each paragraph's text on a boundary of its characters, from both
/// sides, resolves to a place of the source that gives that byte back, and that each run of the
/// paragraph resolves to a `w:r` inside one of its segments.
fn check_places(part: &XmlPart, index: &SourceIndex) {
    for source in index.paragraphs() {
        check_round_trip(&index.text(part, source));
        for run in source.runs.iter().flatten() {
            assert!(part.is(*run, W, "r"));
            assert!(ancestors(part, *run).any(|at| source.segments.contains(&at)));
        }
    }
}

/// Checks that every boundary of the characters of `map`'s text, from both sides, gives a place
/// of the source that gives it back, and that no place lies past its end.
fn check_round_trip(map: &crate::TextSourceMap) {
    let text = map.text();
    let boundaries = text.char_indices().map(|(at, _)| at).chain([text.len()]);
    for at in boundaries {
        for affinity in [Affinity::Before, Affinity::After] {
            let position = map.position(at, affinity).unwrap();
            assert_eq!(map.offset(position), Some(at), "{text:?} {at} {affinity:?}");
        }
    }
    assert_eq!(map.position(text.len() + 1, Affinity::After), None);
}

/// The ancestors of `node` in `part`, from its parent outward.
fn ancestors(part: &XmlPart, node: NodeKey) -> impl Iterator<Item = NodeKey> + '_ {
    std::iter::successors(part.parent(node), |at| part.parent(*at))
}

#[test]
fn resolves_each_paragraph_in_any_container_to_its_own_element() {
    let (prepared, part, index) = sources(&containers_body());
    check_addresses(&prepared, &part, &index);
    check_places(&part, &index);
    let texts: Vec<String> = index
        .paragraphs()
        .iter()
        .map(|source| index.text(&part, source).text().to_owned())
        .filter(|text| !text.is_empty())
        .collect();
    let expected = [
        "A", "B", "C1", "C2", "C3", "D", "E", "F", "G", "H1", "H2", "N1", "N2", "H3",
    ];
    assert_eq!(texts, expected);
    for source in index.paragraphs() {
        assert!(part.is(source.node, W, "p"));
        assert_eq!(source.segments, [source.node]);
        assert_eq!(index.paragraph(source.id), Some(source));
        assert_eq!(index.paragraph_of(source.node), Some(source));
    }
}

#[test]
fn gives_each_paragraph_the_path_of_its_containers() {
    use ContainerKind::{
        AlternateContent, Cell, Choice, ContentControl, ContentControlContent, CustomXml, Row,
        Table,
    };
    let (_, part, index) = sources(&containers_body());
    let control = [ContentControl, ContentControlContent];
    let cell = [Table, Row, Cell];
    let expected: [(&str, Vec<ContainerKind>); 9] = [
        ("A", Vec::new()),
        ("B", control.to_vec()),
        ("C2", control.to_vec()),
        ("D", [control, control].concat()),
        ("E", vec![CustomXml]),
        ("F", vec![AlternateContent, Choice]),
        ("G", [&control[..], &cell].concat()),
        ("H3", cell.to_vec()),
        ("N2", [cell, cell, cell].concat()),
    ];
    for (text, path) in expected {
        assert_eq!(kinds(&index, &part, text), path, "{text}");
    }
    let path = &paragraph_of(&index, &part, "N2").containers;
    let tables: Vec<NodeKey> = path
        .as_slice()
        .iter()
        .filter(|container| container.kind == Table)
        .map(|container| container.node)
        .collect();
    assert!(tables.iter().all(|table| index.table_of(*table).is_some()));
}

#[test]
fn resolves_each_table_row_and_cell_to_its_element() {
    let (_, part, index) = sources(&containers_body());
    assert_eq!(index.tables().len(), 4);
    for table in index.tables() {
        check_table(&part, table);
    }
    // The merged table: a cell over two columns, then a cell that starts a vertical merge
    // beside a cell with a nested table, then the merge's continuation.
    let merged = index
        .tables()
        .iter()
        .find(|table| table.rows.len() == 3)
        .unwrap();
    let cells: Vec<usize> = merged.rows.iter().map(|row| row.cells.len()).collect();
    assert_eq!(cells, [1, 2, 2]);
}

/// The children of `node` in `part` that are the elements `w:{local}`.
fn children_named(part: &XmlPart, node: NodeKey, local: &str) -> Vec<NodeKey> {
    part.children(node)
        .filter(|child| part.is(*child, W, local))
        .collect()
}

/// Checks that each row and each cell of `table` is the row or cell of its element in `part`.
fn check_table(part: &XmlPart, table: &super::TableSource) {
    assert!(part.is(table.node, W, "tbl"));
    let read: Vec<NodeKey> = table.rows.iter().filter_map(|row| row.node).collect();
    assert_eq!(read, children_named(part, table.node, "tr"));
    for row in &table.rows {
        let cells: Vec<Option<NodeKey>> = children_named(part, row.node.unwrap(), "tc")
            .into_iter()
            .map(Some)
            .collect();
        assert_eq!(row.cells, cells);
    }
}

#[test]
fn resolves_text_box_picture_field_and_joined_paragraphs_to_their_sources() {
    let (prepared, part, index) = sources(&inline_body());
    check_addresses(&prepared, &part, &index);
    check_places(&part, &index);
    // The text box's paragraph lies in the main part, inside its drawing.
    let text_box = paragraph_of(&index, &part, "T");
    assert_eq!(
        text_box.containers.kinds().last(),
        Some(ContainerKind::TextBox)
    );
    // The field's code is no text, its result is, the floating text box stands between the
    // runs as an element without text, and the inline picture as one object replacement
    // character.
    let first = paragraph_of(&index, &part, "I1\u{FFFC}I29I3");
    let runs = first.runs.iter().flatten().count();
    assert!(runs >= 4, "{runs} runs");
    // Three paragraphs whose deleted marks join them read as one, which knows all three.
    let joined = paragraph_of(&index, &part, "K1K2K3");
    assert_eq!(joined.segments.len(), 3);
    assert_eq!(joined.segments.last(), Some(&joined.node));
    for segment in &joined.segments {
        assert_eq!(
            index.paragraph_of(*segment).map(|source| source.id),
            Some(joined.id)
        );
    }
    // Deleted text is no text of the paragraph, and inserted text is.
    paragraph_of(&index, &part, "LM");
}

#[test]
fn places_a_position_between_two_text_elements_by_its_side() {
    let (_, part, index) = sources(&inline_body());
    let joined = paragraph_of(&index, &part, "K1K2K3");
    let map = index.text(&part, joined);
    let (before, after) = (
        map.position(2, Affinity::Before).unwrap(),
        map.position(2, Affinity::After).unwrap(),
    );
    assert_ne!(before, after);
    let node = |position| match position {
        crate::SourcePosition::Text { node, offset } => (part.parent(node).unwrap(), offset),
        other => panic!("{other:?}"),
    };
    let (k1, end) = node(before);
    let (k2, start) = node(after);
    assert_eq!((end, start), (2, 0));
    assert!(ancestors(&part, k1).any(|at| at == joined.segments[0]));
    assert!(ancestors(&part, k2).any(|at| at == joined.segments[1]));
}

#[test]
fn shows_the_text_of_tracked_changes_as_the_reader_reads_them_in_each_markup_mode() {
    // With all markup shown, deleted text is text of its paragraph and deleted marks join no
    // paragraphs; with the original text, inserted text is no text of it.
    let (prepared, part, index) = sources_in(&inline_body(), MarkupMode::AllMarkup);
    check_addresses(&prepared, &part, &index);
    check_places(&part, &index);
    for text in ["K1", "K2", "K3", "LgoneM"] {
        let source = paragraph_of(&index, &part, text);
        assert_eq!(source.segments, [source.node]);
    }
    let deleted = paragraph_of(&index, &part, "LgoneM");
    let map = index.text(&part, deleted);
    let crate::SourcePosition::Text { node, offset } = map.position(2, Affinity::After).unwrap()
    else {
        panic!("not in text");
    };
    assert!(part.is(part.parent(node).unwrap(), W, "delText"));
    assert_eq!(offset, 1);
    let (_, part, index) = sources_in(&inline_body(), MarkupMode::Original);
    check_places(&part, &index);
    paragraph_of(&index, &part, "Lgone");
}
