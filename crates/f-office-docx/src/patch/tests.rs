//! Tests of the patch on small generated packages: the new bytes that each operation makes on
//! nodes, ranges of text and whole parts, the faults of each, and the check after on the blocks
//! that the body reader reads from the new main document part.

mod comments;
mod parts;
mod review;
mod revisions;

use f_office_opc::{Limits, Package, write_package};
use f_office_xml::{Document, Limits as XmlLimits};

use super::{
    At, EditOptions, ExpectedBlocks, NewRelationship, Operation, PatchError, PatchFault, Path,
    Payload, Plan, Position, ShapeFault, TextFault, TrackChanges, Verb, node_texts, plan,
};
use crate::body::Body;
use crate::ns::{self, W};
use crate::quirks::BodyFieldResults;
use crate::reader::PartReader;
use crate::testing::{Builder, DOCUMENT, WordParts as _, docx};
use crate::text_blocks::{TextBlock, TextBlockKind, text_blocks};

/// The styles of the test files: Normal by default, a heading whose next style is Normal, a
/// quote, and a table style.
const STYLES: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:next w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/></w:style><w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/></w:style>"#;

/// The content types of the test files, which a comment, a picture or a new part adds to.
const CONTENT_TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#;

/// A file with `body`: its bytes and its text blocks.
struct File {
    bytes: Vec<u8>,
    blocks: Vec<TextBlock>,
}

impl File {
    fn new(body: &str) -> Self {
        Self::with(body, |builder| builder)
    }

    /// The file of `body` with the parts that `parts` adds.
    fn with(body: &str, parts: impl FnOnce(Builder) -> Builder) -> Self {
        Self::with_types(body, CONTENT_TYPES, parts)
    }

    /// The file of `body` with the content types part `types` and the parts that `parts` adds.
    fn with_types(body: &str, types: &str, parts: impl FnOnce(Builder) -> Builder) -> Self {
        let builder = docx(body)
            .word_part("styles", "styles", "styles.xml", "styles", STYLES)
            .part("[Content_Types].xml", types);
        let bytes = parts(builder).zip().unwrap();
        let blocks = blocks_of(&bytes);
        Self { bytes, blocks }
    }

    fn package(&self) -> Package {
        Package::open(&self.bytes, &Limits::default()).unwrap()
    }

    /// The plan of `operations`.
    fn plan(&self, operations: &[Operation]) -> Result<Plan, PatchError> {
        plan(
            &self.package(),
            &self.blocks,
            operations,
            &EditOptions::default(),
        )
    }

    /// The plan of `operations` with tracked changes enabled.
    fn plan_tracked(
        &self,
        operations: &[Operation],
        track: TrackChanges,
    ) -> Result<Plan, PatchError> {
        let options = EditOptions {
            track_changes: Some(track),
            ..EditOptions::default()
        };
        plan(&self.package(), &self.blocks, operations, &options)
    }

    /// The fault of `operations`, with its operation.
    fn fault(&self, operations: &[Operation]) -> (Option<usize>, PatchFault) {
        let PatchError { edit, fault } = self.plan(operations).unwrap_err();
        (edit, fault)
    }

    /// The new file of `operations`, after the check after passes when the plan has expected
    /// blocks: its main document part and its text blocks.
    fn edited(&self, operations: &[Operation]) -> (String, Vec<TextBlock>) {
        let (bytes, blocks) = self.edited_file(operations);
        (part_text(&bytes, DOCUMENT), blocks)
    }

    /// The new file of `operations`, after the check after passes when the plan has expected
    /// blocks: its bytes and its text blocks. Each XML part of it parses.
    fn edited_file(&self, operations: &[Operation]) -> (Vec<u8>, Vec<TextBlock>) {
        let planned = self.plan(operations).unwrap();
        let bytes =
            write_package(&self.bytes, &planned.part_changes(), &Limits::default()).unwrap();
        let edited = Package::open(&bytes, &Limits::default()).unwrap();
        for name in edited.part_names() {
            let data = edited.part(name).unwrap();
            let extension = std::path::Path::new(name).extension();
            if extension.is_some_and(|ext| {
                ext.eq_ignore_ascii_case("xml") || ext.eq_ignore_ascii_case("rels")
            }) {
                Document::parse(data, &XmlLimits::default()).unwrap();
            }
        }
        let blocks = blocks_of(&bytes);
        if let Some(expected) = &planned.expected {
            expected.compare(&blocks).unwrap();
        }
        (bytes, blocks)
    }
}

/// Whether the DOCX file `bytes` holds the part `name`.
fn has_part(bytes: &[u8], name: &str) -> bool {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    package.part(name).is_some()
}

/// The part `name` of the DOCX file `bytes`, as text.
fn part_text(bytes: &[u8], name: &str) -> String {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    String::from_utf8(package.part(name).unwrap().to_vec()).unwrap()
}

/// The XML that the `w:body` of the main document part of the DOCX file `bytes` holds.
fn body_xml(bytes: &[u8]) -> String {
    let main = part_text(bytes, DOCUMENT);
    let start = main.find("<w:body>").unwrap() + "<w:body>".len();
    let end = main.rfind("</w:body>").unwrap();
    main[start..end].to_owned()
}

/// The text blocks of the body of the DOCX file `bytes`, as the body reader numbers them.
fn blocks_of(bytes: &[u8]) -> Vec<TextBlock> {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    let main = package.part(DOCUMENT).unwrap();
    let mut doc =
        Document::parse_with_aliases(main, &XmlLimits::default(), ns::STRICT_ALIASES).unwrap();
    let settings = crate::reader::settings::ReaderSettings::base()
        .with_body_results(BodyFieldResults::ComputesFields)
        .with_section_ends(crate::quirks::ContinuousSectionEnd::OnlyBlockKeepsLine);
    crate::revisions::accept(&mut doc, settings);
    let body = doc.child(doc.root().unwrap(), W, "body").unwrap();
    let read = Body::read(
        &mut PartReader::new(&doc),
        body,
        (settings, crate::mode::ModeRules::default()),
    );
    text_blocks(
        &read.blocks,
        &[],
        (&crate::styles::Styles::without_part(), None),
    )
}

/// The address `text`.
fn address(text: &str) -> At {
    At::Address(text.parse().unwrap())
}

/// The path `text`.
fn path(text: &str) -> At {
    At::Path(text.parse::<Path>().unwrap())
}

/// An operation of `verb` at `at`.
fn at(verb: Verb, at: At) -> Operation {
    let mut operation = Operation::new(verb);
    operation.at = Some(at);
    operation
}

/// The operation with the content `value`.
fn with_value(mut operation: Operation, value: &str) -> Operation {
    operation.payload = Some(Payload::Value(value.to_owned()));
    operation
}

/// A replace of the range `text` of the paragraph at `address` with `value`.
fn replace_text(address_text: &str, text: &str, value: &str) -> Operation {
    let mut operation = with_value(at(Verb::Replace, address(address_text)), value);
    operation.text = Some(text.to_owned());
    operation
}

/// An add of `value` at `pos` of the range `text` of the paragraph at `address`.
fn add_text(address_text: &str, text: &str, pos: Position, value: &str) -> Operation {
    let mut operation = with_value(at(Verb::Add, address(address_text)), value);
    operation.text = Some(text.to_owned());
    operation.pos = Some(pos);
    operation
}

/// A remove of the range `text` of the paragraph at `address`.
fn remove_text(address_text: &str, text: &str) -> Operation {
    let mut operation = at(Verb::Remove, address(address_text));
    operation.text = Some(text.to_owned());
    operation
}

/// An add of the XML `value` at `pos` of the element at `target`.
fn add_xml(target: At, pos: Position, value: &str) -> Operation {
    let mut operation = with_value(at(Verb::Add, target), value);
    operation.pos = Some(pos);
    operation
}

/// A replace of the node at `target`, which must be `expect`, with `value`.
fn replace_node(target: At, expect: Option<&str>, value: &str) -> Operation {
    let mut operation = with_value(at(Verb::Replace, target), value);
    operation.expect = expect.map(str::to_owned);
    operation
}

/// A remove of the node at `target`, which must be `expect`.
fn remove_node(target: At, expect: Option<&str>) -> Operation {
    let mut operation = at(Verb::Remove, target);
    operation.expect = expect.map(str::to_owned);
    operation
}

/// A paragraph of one run with `text`.
fn p(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

/// The texts of the paragraphs of `blocks`.
fn texts(blocks: &[TextBlock]) -> Vec<&str> {
    blocks
        .iter()
        .filter_map(|block| match &block.kind {
            TextBlockKind::Paragraph { text, .. } => Some(text.as_str()),
            TextBlockKind::Table { .. } => None,
        })
        .collect()
}

/// The style of the paragraph of `blocks` at `address`.
fn style_at<'b>(blocks: &'b [TextBlock], address: &str) -> Option<&'b str> {
    let address: crate::Address = address.parse().unwrap();
    blocks
        .iter()
        .find(|block| block.address == address)
        .and_then(|block| match &block.kind {
            TextBlockKind::Paragraph { style, .. } => style.as_deref(),
            TextBlockKind::Table { .. } => None,
        })
}

#[test]
fn replaces_text_across_runs_in_the_formatting_of_the_first_run() {
    let body = r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Pay in 30 </w:t></w:r><w:r><w:t>days now</w:t></w:r></w:p>"#;
    let file = File::new(body);
    let (xml, blocks) = file.edited(&[replace_text("p1", "30 days", "45 days")]);
    assert!(
        xml.contains(r#"<w:r><w:rPr><w:b/></w:rPr><w:t>Pay in 45 days</w:t></w:r><w:r><w:t xml:space="preserve"> now</w:t></w:r>"#),
        "{xml}"
    );
    assert_eq!(texts(&blocks), ["Pay in 45 days now"]);
}

#[test]
fn makes_two_replaces_of_one_text_element() {
    let file = File::new(&p("Pay in 30 days now"));
    let (_, blocks) = file.edited(&[
        replace_text("p1", "30", "45"),
        replace_text("p1", "now", "later"),
    ]);
    assert_eq!(texts(&blocks), ["Pay in 45 days later"]);
    assert_eq!(
        file.fault(&[
            replace_text("p1", "30 days", "x"),
            replace_text("p1", "days", "y")
        ]),
        (Some(1), PatchFault::Overlap { other: 0 })
    );
}

#[test]
fn adds_text_before_and_after_a_range_and_removes_a_range() {
    let body = r#"<w:p><w:r><w:t xml:space="preserve">Pay in 30 </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>days now</w:t></w:r></w:p>"#;
    let file = File::new(body);
    let (xml, blocks) = file.edited(&[
        add_text("p1", "30", Position::Before, "about "),
        add_text("p1", "days", Position::After, " or so"),
        remove_text("p1", " now"),
    ]);
    assert_eq!(texts(&blocks), ["Pay in about 30 days or so"]);
    // Text after a range joins the run where the range ends.
    assert!(
        xml.contains(r"<w:rPr><w:i/></w:rPr><w:t>days or so</w:t>"),
        "{xml}"
    );
    // An add at the start of a replaced range stays before the new text.
    let (_, blocks) = file.edited(&[
        replace_text("p1", "30 days", "45 days"),
        add_text("p1", "30 days", Position::Before, "about "),
    ]);
    assert_eq!(texts(&blocks), ["Pay in about 45 days now"]);
}

#[test]
fn puts_several_adds_at_one_place_in_the_order_of_the_list() {
    let file = File::new(&p("one two"));
    let (_, blocks) = file.edited(&[
        add_text("p1", "one", Position::After, " a"),
        add_text("p1", "one", Position::After, " b"),
        add_text("p1", "two", Position::Before, "c "),
        add_text("p1", "one", Position::Before, "0 "),
        replace_text("p1", "two", "2"),
    ]);
    assert_eq!(texts(&blocks), ["0 one a b c 2"]);
    // An add inside a range that another operation changes conflicts with it.
    assert_eq!(
        file.fault(&[
            replace_text("p1", "one two", "x"),
            add_text("p1", "one", Position::After, "y"),
        ]),
        (Some(1), PatchFault::Overlap { other: 0 })
    );
}

#[test]
fn refuses_a_text_that_is_not_once_in_the_paragraph() {
    let file = File::new(&p("one and one"));
    assert_eq!(
        file.fault(&[replace_text("p1", "two", "x")]),
        (Some(0), PatchFault::Text(TextFault::NotFound))
    );
    assert_eq!(
        file.fault(&[replace_text("p1", "one", "x")]),
        (Some(0), PatchFault::Text(TextFault::Ambiguous { count: 2 }))
    );
    assert_eq!(
        file.fault(&[replace_text("p1", "", "x")]),
        (Some(0), PatchFault::Text(TextFault::Empty))
    );
    assert_eq!(
        file.fault(&[replace_text("p1", "and", "a\nb")]),
        (Some(0), PatchFault::BadCharacter('\n'))
    );
}

#[test]
fn refuses_a_match_across_a_tab_or_the_edge_of_a_hyperlink() {
    let body = r#"<w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t></w:r><w:hyperlink r:id="x"><w:r><w:t>link</w:t></w:r></w:hyperlink><w:r><w:t>end</w:t></w:r></w:p>"#;
    let file = File::new(body);
    assert_eq!(
        file.fault(&[replace_text("p1", "a\tb", "x")]),
        (
            Some(0),
            PatchFault::Text(TextFault::CrossesElement { element: "w:tab" })
        )
    );
    assert_eq!(
        file.fault(&[remove_text("p1", "linkend")]),
        (
            Some(0),
            PatchFault::Text(TextFault::CrossesEdge {
                element: "w:hyperlink"
            })
        )
    );
    let (_, blocks) = file.edited(&[replace_text("p1", "link", "site")]);
    assert_eq!(texts(&blocks), ["a\tbsiteend"]);
}

#[test]
fn takes_no_text_of_an_equation_and_no_match_across_one() {
    let equation = format!(
        r#"<m:oMath xmlns:m="{}"><m:r><m:t>x</m:t></m:r></m:oMath>"#,
        ns::M
    );
    let body = format!("<w:p><w:r><w:t>ab</w:t></w:r>{equation}<w:r><w:t>cd</w:t></w:r></w:p>");
    let file = File::new(&body);
    assert_eq!(
        file.fault(&[replace_text("p1", "abcd", "y")]),
        (
            Some(0),
            PatchFault::Text(TextFault::CrossesElement { element: "m:oMath" })
        )
    );
    assert_eq!(
        file.fault(&[replace_text("p1", "x", "y")]),
        (
            Some(0),
            PatchFault::Text(TextFault::NotFoundOutsideEquations)
        )
    );
    let (_, blocks) = file.edited(&[replace_text("p1", "ab", "AB")]);
    assert!(texts(&blocks)[0].starts_with("AB"), "{:?}", texts(&blocks));
}

#[test]
fn trims_unpreserved_whitespace_in_ranges_of_text() {
    let trimmed = File::new("<w:p><w:r><w:t>a </w:t></w:r><w:r><w:t>b</w:t></w:r></w:p>");
    assert_eq!(texts(&trimmed.blocks), ["ab"]);
    assert_eq!(
        trimmed.fault(&[replace_text("p1", "a b", "x")]),
        (Some(0), PatchFault::Text(TextFault::NotFound))
    );
    let (xml, blocks) = trimmed.edited(&[replace_text("p1", "ab", "XY")]);
    assert_eq!(texts(&blocks), ["XY"]);
    assert!(!xml.contains(r#"xml:space="preserve""#), "{xml}");
}

#[test]
fn keeps_inherited_xml_space_and_literal_tabs_in_ranges_of_text() {
    let inherited = File::new(
        r#"<w:p xml:space="preserve"><w:r><w:t>a </w:t></w:r><w:r><w:t>b</w:t></w:r></w:p>"#,
    );
    assert_eq!(texts(&inherited.blocks), ["a b"]);
    let (_, blocks) = inherited.edited(&[replace_text("p1", "a b", "XY")]);
    assert_eq!(texts(&blocks), ["XY"]);

    let literal_tab = File::new(r#"<w:p><w:r><w:t xml:space="preserve">a&#9;b</w:t></w:r></w:p>"#);
    assert_eq!(
        literal_tab.fault(&[replace_text("p1", "a\tb", "x")]),
        (
            Some(0),
            PatchFault::Text(TextFault::CrossesElement { element: "w:tab" })
        )
    );
    let (xml, blocks) = literal_tab.edited(&[replace_text("p1", "a", "A")]);
    assert_eq!(texts(&blocks), ["A\tb"]);
    assert!(xml.contains(r#"xml:space="preserve""#), "{xml}");
}

#[test]
fn matches_composed_marks_while_keeping_the_untouched_raw_text() {
    let composed = File::new("<w:p><w:r><w:t>e&#x301; b</w:t></w:r></w:p>");
    assert_eq!(texts(&composed.blocks), ["\u{00E9} b"]);
    let (_, blocks) = composed.edited(&[replace_text("p1", "\u{00E9}", "E")]);
    assert_eq!(texts(&blocks), ["E b"]);
    let (xml, blocks) = composed.edited(&[replace_text("p1", "b", "c")]);
    assert_eq!(texts(&blocks), ["\u{00E9} c"]);
    assert!(xml.contains("e\u{0301} c"), "{xml}");
}

#[test]
fn adds_elements_next_to_and_inside_an_element_by_address_and_path() {
    let file = File::new(&format!("{}{}", p("one"), p("two")));
    let (xml, blocks) = file.edited(&[
        add_xml(address("p1"), Position::After, &p("after one")),
        add_xml(
            path("w:document/w:body/w:p[2]"),
            Position::Before,
            &p("before two"),
        ),
        add_xml(
            path("w:document/w:body/w:p[2]"),
            Position::Prepend,
            r#"<w:pPr><w:jc w:val="center"/></w:pPr>"#,
        ),
        add_xml(address("p2"), Position::Append, "<w:r><w:t>!</w:t></w:r>"),
    ]);
    assert_eq!(texts(&blocks), ["one", "after one", "before two", "two!"]);
    assert!(
        xml.contains(r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r>"#),
        "{xml}"
    );
}

#[test]
fn puts_several_adds_next_to_one_element_in_the_order_of_the_list() {
    let file = File::new(&format!("{}{}", p("one"), p("two")));
    let (_, blocks) = file.edited(&[
        add_xml(address("p2"), Position::Before, &p("b1")),
        add_xml(address("p1"), Position::After, &p("a1")),
        add_xml(address("p2"), Position::Before, &p("b2")),
        add_xml(address("p1"), Position::After, &p("a2")),
    ]);
    // The adds after the first paragraph come before those before the second, each in the
    // order of the list.
    assert_eq!(texts(&blocks), ["one", "a1", "a2", "b1", "b2", "two"]);
}

#[test]
fn replaces_and_removes_an_element_that_equals_its_expect() {
    let row = |text: &str| format!("<w:tr><w:tc>{}</w:tc></w:tr>", p(text));
    let body = format!(
        "{}<w:tbl>{}{}</w:tbl>{}",
        p("one"),
        row("a"),
        row("b"),
        p("end")
    );
    let file = File::new(&body);
    let (_, blocks) = file.edited(&[
        replace_node(address("p1"), Some(&p("one")), &p("ONE")),
        remove_node(address("t1/r2"), Some(&row("b"))),
    ]);
    assert_eq!(texts(&blocks), ["ONE", "a", "end"]);
    assert_eq!(
        file.fault(&[remove_node(address("p1"), Some(&p("two")))]),
        (Some(0), PatchFault::ExpectDiffers)
    );
    assert_eq!(
        file.fault(&[remove_node(address("p1"), None)]),
        (Some(0), PatchFault::Shape(ShapeFault::NoExpect))
    );
    assert_eq!(
        file.fault(&[replace_node(address("p1"), Some(&p("one")), " ")]),
        (Some(0), PatchFault::EmptyValue)
    );
}

/// Word reads each Strict namespace as its Transitional twin, in a document of either form:
/// an expect value and a new element that declare a namespace of the other form than the
/// paragraph read as the same markup.
#[test]
fn reads_a_strict_namespace_of_an_expect_and_a_value_as_its_transitional_twin() {
    let strict = |text: &str| {
        format!(
            r#"<w:p><s:r xmlns:s="http://purl.oclc.org/ooxml/wordprocessingml/main"><s:t xml:space="preserve">{text}</s:t></s:r></w:p>"#
        )
    };
    let file = File::new(&format!("{}{}{}", p("one"), strict("two"), p("end")));
    let (main, blocks) = file.edited(&[
        replace_node(address("p1"), Some(&strict("one")), &strict("ONE")),
        remove_node(address("p2"), Some(&p("two"))),
    ]);
    assert_eq!(texts(&blocks), ["ONE", "end"]);
    assert!(main.contains("ONE"), "{main}");
}

#[test]
fn changes_an_attribute_and_the_text_of_an_element() {
    let body = r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p>"#;
    let file = File::new(body);
    let (xml, blocks) = file.edited(&[
        replace_node(
            path("w:document/w:body/w:p/w:pPr/w:jc/@w:val"),
            Some("left"),
            "center",
        ),
        replace_node(path("w:document/w:body/w:p/w:r/w:t/text()"), None, "a & b"),
    ]);
    assert!(xml.contains(r#"<w:jc w:val="center"/>"#), "{xml}");
    assert!(xml.contains("<w:t>a &amp; b</w:t>"), "{xml}");
    assert_eq!(texts(&blocks), ["a & b"]);
    let (xml, _) = file.edited(&[
        remove_node(path("w:document/w:body/w:p/w:pPr/w:jc/@w:val"), None),
        with_value(
            at(Verb::Add, path("w:document/w:body/w:p/w:r/@w:rsidR")),
            "00A1B2C3",
        ),
    ]);
    assert!(xml.contains("<w:jc/>"), "{xml}");
    assert!(xml.contains(r#"<w:r w:rsidR="00A1B2C3">"#), "{xml}");
}

#[test]
fn changes_an_attribute_where_and_as_the_part_writes_it() {
    let body = "<w:p><w:pPr><w:jc w:val = 'a>/b'  /></w:pPr><w:r><w:t>one</w:t></w:r></w:p>";
    let file = File::new(body);
    let jc = || path("w:document/w:body/w:p/w:pPr/w:jc/@w:val");
    let (xml, _) = file.edited(&[replace_node(jc(), Some("a>/b"), "c'd")]);
    assert!(xml.contains("<w:jc w:val = 'c&apos;d'  />"), "{xml}");
    let (xml, _) = file.edited(&[remove_node(jc(), None)]);
    assert!(xml.contains("<w:jc  />"), "{xml}");
    let (xml, _) = file.edited(&[with_value(
        at(Verb::Add, path("w:document/w:body/w:p/w:pPr/w:jc/@w:rsid")),
        "1",
    )]);
    assert!(
        xml.contains(r#"<w:jc w:val = 'a>/b' w:rsid="1"  />"#),
        "{xml}"
    );
}

#[test]
fn refuses_a_change_of_an_attribute_or_a_text_that_does_not_fit_the_element() {
    let body = r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p>"#;
    let file = File::new(body);
    assert_eq!(
        file.fault(&[with_value(
            at(Verb::Add, path("w:document/w:body/w:p/w:pPr/w:jc/@w:val")),
            "x"
        )]),
        (Some(0), PatchFault::AttributeExists)
    );
    assert_eq!(
        file.fault(&[remove_node(
            path("w:document/w:body/w:p/w:r/@w:rsidR"),
            None
        )]),
        (Some(0), PatchFault::NoAttribute)
    );
    assert_eq!(
        file.fault(&[replace_node(
            path("w:document/w:body/w:p/w:r/text()"),
            None,
            "x"
        )]),
        (Some(0), PatchFault::NotTextOnly)
    );
    assert_eq!(
        file.fault(&[replace_node(
            path("w:document/w:body/w:p/w:pPr/w:jc/@w:val"),
            Some("right"),
            "x"
        )]),
        (Some(0), PatchFault::ExpectDiffers)
    );
}

#[test]
fn refuses_operations_whose_nodes_overlap_when_one_changes_its_node() {
    let file = File::new(&format!("{}{}", p("one"), p("two")));
    assert_eq!(
        file.fault(&[
            replace_node(address("p1"), Some(&p("one")), &p("x")),
            add_xml(address("p1"), Position::Append, "<w:r/>"),
        ]),
        (Some(1), PatchFault::Overlap { other: 0 })
    );
    assert_eq!(
        file.fault(&[
            replace_node(path("w:document/w:body/w:p[1]/w:r/w:t/text()"), None, "x"),
            remove_node(address("p1"), Some(&p("one"))),
        ]),
        (Some(1), PatchFault::Overlap { other: 0 })
    );
    // An add next to a changed element does not overlap it.
    let (_, blocks) = file.edited(&[
        remove_node(address("p1"), Some(&p("one"))),
        add_xml(address("p1"), Position::After, &p("new")),
    ]);
    assert_eq!(texts(&blocks), ["new", "two"]);
}

#[test]
fn changes_a_node_of_another_part_by_its_path() {
    let file = File::new(&p("x"));
    let mut operation = replace_node(
        path("w:styles/w:style[@w:styleId='Quote']/w:name/@w:val"),
        Some("Quote"),
        "Intense Quote",
    );
    operation.part = Some("word/styles.xml".to_owned());
    let (bytes, _) = file.edited_file(&[operation.clone()]);
    let styles = part_text(&bytes, "word/styles.xml");
    assert!(
        styles.contains(r#"<w:name w:val="Intense Quote"/>"#),
        "{styles}"
    );
    // The expected blocks stay, since the main document part does not change.
    assert!(file.plan(&[operation]).unwrap().expected.is_none());
    let mut wrong = replace_node(address("p1"), Some(&p("x")), &p("y"));
    wrong.part = Some("word/styles.xml".to_owned());
    assert_eq!(
        file.fault(&[wrong]),
        (Some(0), PatchFault::AddressOutsideMain)
    );
    let mut missing = remove_node(path("w:styles/w:style"), None);
    missing.part = Some("word/missing.xml".to_owned());
    assert_eq!(
        file.fault(&[missing]),
        (
            Some(0),
            PatchFault::NoSuchPart("word/missing.xml".to_owned())
        )
    );
}

/// The path and the text of each node of the main document part of `package` that the path
/// `text` matches.
fn search(package: &Package, text: &str) -> Result<Vec<(String, String)>, PatchFault> {
    let at = text.parse::<Path>().unwrap();
    let found = node_texts(package, DOCUMENT, &at, &XmlLimits::default())?;
    Ok((found.into_iter())
        .map(|node| (node.path.unwrap(), node.text))
        .collect())
}

#[test]
fn reads_the_node_of_a_path_as_an_expect_gives_it() {
    let file =
        File::new(r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p>"#);
    let package = file.package();
    let read = |text: &str| {
        let found = search(&package, text)?;
        assert_eq!(found.len(), 1, "{found:?}");
        Ok::<_, PatchFault>(found.into_iter().map(|(_, text)| text).collect::<String>())
    };
    assert_eq!(
        read("w:document/w:body/w:p/w:pPr").as_deref(),
        Ok(r#"<w:pPr><w:jc w:val="left"/></w:pPr>"#)
    );
    assert_eq!(
        read("w:document/w:body/w:p/w:pPr/w:jc/@w:val").as_deref(),
        Ok("left")
    );
    assert_eq!(
        read("w:document/w:body/w:p/w:r/w:t/text()").as_deref(),
        Ok("one")
    );
    assert_eq!(
        read("w:document/w:body/w:p/w:r/@w:rsidR"),
        Err(PatchFault::NoAttribute)
    );
    assert_eq!(
        read("w:document/w:body/w:tbl"),
        Err(PatchFault::NoMatch { step: 3 })
    );
}

/// A file of three paragraphs of the body, the second with `w:keepNext`, and a table of one
/// cell after the second.
fn searched_file() -> File {
    let cell = |text: &str| format!("<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>", p(text));
    let body = format!(
        r"{}<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>two</w:t></w:r></w:p>{}{}",
        p("one"),
        cell("in a cell"),
        p("three"),
    );
    File::new(&body)
}

/// The paths of the nodes of the main document part of `package` that `text` matches.
fn found_paths(package: &Package, text: &str) -> Vec<String> {
    (search(package, text).unwrap().into_iter())
        .map(|(path, _)| path)
        .collect()
}

#[test]
fn finds_every_node_that_a_path_matches_with_the_path_of_each() {
    let package = searched_file().package();
    assert_eq!(
        found_paths(&package, "w:document/w:body/w:p"),
        [
            "w:document/w:body/w:p[1]",
            "w:document/w:body/w:p[2]",
            "w:document/w:body/w:p[3]",
        ]
    );
    // [1] of a descendant step counts among the siblings of each parent.
    assert_eq!(
        found_paths(&package, "w:document//w:p[1]"),
        [
            "w:document/w:body/w:p[1]",
            "w:document/w:body/w:tbl/w:tr/w:tc/w:p",
        ]
    );
    assert_eq!(
        found_paths(&package, "w:document//w:keepNext"),
        ["w:document/w:body/w:p[2]/w:pPr/w:keepNext"]
    );
    let texts: Vec<String> = (search(&package, "w:document//w:t/text()")
        .unwrap()
        .into_iter())
    .map(|(path, text)| format!("{path} {text}"))
    .collect();
    assert_eq!(
        texts,
        [
            "w:document/w:body/w:p[1]/w:r/w:t/text() one",
            "w:document/w:body/w:p[2]/w:r/w:t/text() two",
            "w:document/w:body/w:tbl/w:tr/w:tc/w:p/w:r/w:t/text() in a cell",
            "w:document/w:body/w:p[3]/w:r/w:t/text() three",
        ]
    );
}

#[test]
fn finds_an_element_below_two_matches_of_a_descendant_step_once_in_the_order_of_the_part() {
    let inner = format!("<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>", p("inner"));
    let body = format!(
        "<w:tbl><w:tr><w:tc>{}{inner}{}</w:tc></w:tr></w:tbl>",
        p("before"),
        p("after")
    );
    let package = File::new(&body).package();
    let outer = "w:document/w:body/w:tbl/w:tr/w:tc";
    assert_eq!(
        found_paths(&package, "w:document//w:tc//w:p"),
        [
            format!("{outer}/w:p[1]"),
            format!("{outer}/w:tbl/w:tr/w:tc/w:p"),
            format!("{outer}/w:p[2]"),
        ]
    );
}

#[test]
fn names_the_fault_of_a_search_that_finds_nothing_and_keeps_one_element_for_an_operation() {
    let file = searched_file();
    let package = file.package();
    assert_eq!(
        search(&package, "w:document//w:drawing"),
        Err(PatchFault::NoMatch { step: 2 })
    );
    assert_eq!(
        search(&package, "w:document//w:p/@w:rsidR"),
        Err(PatchFault::NoAttribute)
    );
    assert_eq!(
        file.fault(&[remove_node(path("w:document//w:p[1]"), None)]),
        (Some(0), PatchFault::Ambiguous { step: 2, count: 2 })
    );
    let (edited, _) = file.edited(&[remove_node(
        path("w:document//w:keepNext"),
        Some("<w:keepNext/>"),
    )]);
    assert!(!edited.contains("keepNext"), "{edited}");
}

#[test]
fn starts_a_path_with_the_root_element_of_its_part() {
    let file = File::new(&p("one"));
    let fault = file.fault(&[remove_node(path("w:body/w:p"), None)]);
    assert_eq!(
        fault,
        (Some(0), PatchFault::NoRoot("w:document".to_owned()))
    );
    assert!(
        fault
            .1
            .to_string()
            .ends_with("start the path with w:document/"),
        "{}",
        fault.1
    );
    let mut style = add_xml(
        path("w:styles"),
        Position::Append,
        r#"<w:style w:type="paragraph" w:styleId="Note"><w:name w:val="Note"/></w:style>"#,
    );
    style.part = Some("word/styles.xml".to_owned());
    let (bytes, _) = file.edited_file(&[style]);
    let styles = part_text(&bytes, "word/styles.xml");
    assert!(
        styles.ends_with(r#"<w:style w:type="paragraph" w:styleId="Note"><w:name w:val="Note"/></w:style></w:styles>"#),
        "{styles}"
    );
    let root = path("w:document");
    for operation in [
        add_xml(root.clone(), Position::Before, &p("two")),
        add_xml(root.clone(), Position::After, &p("two")),
        replace_node(root.clone(), None, "<w:document/>"),
        remove_node(root, None),
    ] {
        assert_eq!(file.fault(&[operation]), (Some(0), PatchFault::RootElement));
    }
}

#[test]
fn takes_the_fields_that_fit_its_verb_and_its_target() {
    let file = File::new(&p("one"));
    let shape = |operation: Operation| file.fault(&[operation]).1;
    assert_eq!(
        shape(Operation::new(Verb::Remove)),
        PatchFault::Shape(ShapeFault::NoTarget)
    );
    assert_eq!(
        shape(add_text("p1", "one", Position::Append, "x")),
        PatchFault::Shape(ShapeFault::PosForText)
    );
    assert_eq!(
        shape(with_value(remove_text("p1", "one"), "x")),
        PatchFault::Shape(ShapeFault::ContentOnRemove)
    );
    assert_eq!(
        shape(at(Verb::Replace, address("p1"))),
        PatchFault::Shape(ShapeFault::NoContent)
    );
    let mut file_on_node = at(Verb::Replace, address("p1"));
    file_on_node.payload = Some(Payload::File(b"x".to_vec()));
    assert_eq!(
        shape(file_on_node),
        PatchFault::Shape(ShapeFault::FileNotForNode)
    );
    let mut rel_on_node = add_xml(address("p1"), Position::After, &p("x"));
    rel_on_node.rel = Some(NewRelationship::new(String::new(), "rId9".to_owned()));
    assert_eq!(
        shape(rel_on_node),
        PatchFault::Shape(ShapeFault::RelNotTaken)
    );
    assert_eq!(
        shape(with_value(
            at(Verb::Add, path("w:document/w:body/w:p/w:r/w:t/text()")),
            "x"
        )),
        PatchFault::Shape(ShapeFault::AddToText)
    );
}

#[test]
fn edits_a_range_of_text_in_a_file_with_tracked_changes() {
    let tracked = r#"<w:p><w:ins w:id="1" w:author="a"><w:r><w:t>x</w:t></w:r></w:ins></w:p>"#;
    let file = File::new(tracked);
    let (xml, blocks) = file.edited(&[replace_text("p1", "x", "y")]);
    assert!(xml.contains("<w:t>y</w:t>"), "{xml}");
    assert_eq!(blocks.len(), 1);
    let (xml, _) = file.edited(&[replace_node(
        path("w:document/w:body/w:p/w:ins/w:r/w:t/text()"),
        Some("x"),
        "y",
    )]);
    assert!(xml.contains("<w:t>y</w:t>"), "{xml}");
    let plain = File::new(&p("x"));
    assert_eq!(
        plain.fault(&[replace_text("p9", "x", "y")]),
        (Some(0), PatchFault::NoBlock("p9".parse().unwrap()))
    );
}

#[test]
fn says_that_a_removed_note_reference_leaves_its_note() {
    let noted = r#"<w:p><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;
    let file = File::new(&format!("{noted}{}", p("end")));
    assert!(
        file.plan(&[remove_node(address("p1"), Some(noted))])
            .unwrap()
            .notes_kept
    );
    assert!(
        !file
            .plan(&[remove_node(address("p2"), Some(&p("end")))])
            .unwrap()
            .notes_kept
    );
}

#[test]
fn knows_the_blocks_only_when_no_operation_changes_the_main_part_as_xml() {
    let file = File::new(&format!("{}{}", p("one"), p("two")));
    let planned = file.plan(&[replace_text("p2", "two", "three")]).unwrap();
    let expected = planned.expected.unwrap();
    let mismatch = expected.compare(&file.blocks).unwrap_err();
    assert_eq!(mismatch.at, "p2");
    assert!(
        mismatch.to_string().contains(r#"the text "three""#),
        "{mismatch}"
    );
    assert_eq!(
        ExpectedBlocks::new(&file.blocks, &[]).compare(&file.blocks),
        Ok(())
    );
    let mixed = file
        .plan(&[
            replace_text("p2", "two", "three"),
            add_xml(address("p1"), Position::After, &p("new")),
        ])
        .unwrap();
    assert!(mixed.expected.is_none());
}

#[test]
fn a_new_paragraph_of_xml_keeps_the_style_that_it_names() {
    let file = File::new(&p("one"));
    let quote = r#"<w:p><w:pPr><w:pStyle w:val="Quote"/></w:pPr><w:r><w:t>q</w:t></w:r></w:p>"#;
    let (_, blocks) = file.edited(&[add_xml(address("p1"), Position::After, quote)]);
    assert_eq!(style_at(&blocks, "p2"), Some("Quote"));
}

/// A paragraph "see" that holds the reference of footnote 1.
const FOOTNOTE_REFERENCED: &str =
    r#"<w:p><w:r><w:t>see</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;

/// A paragraph that holds the reference of endnote 2.
const ENDNOTE_REFERENCED: &str = r#"<w:p><w:r><w:endnoteReference w:id="2"/></w:r></w:p>"#;

/// The paragraph of footnote 1, which holds a reference of its own.
const NOTE_PARAGRAPH: &str =
    r#"<w:p><w:r><w:footnoteRef/></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;

/// The paragraphs [`FOOTNOTE_REFERENCED`] and [`ENDNOTE_REFERENCED`], a plain paragraph "end",
/// and footnotes whose note 1 is [`NOTE_PARAGRAPH`].
fn noted_file() -> File {
    let body = format!("{FOOTNOTE_REFERENCED}{ENDNOTE_REFERENCED}{}", p("end"));
    File::with(&body, |builder| {
        builder.word_part(
            "notes",
            "footnotes",
            "footnotes.xml",
            "footnotes",
            &format!(r#"<w:footnote w:id="1">{NOTE_PARAGRAPH}</w:footnote>"#),
        )
    })
}

/// Each operation on [`noted_file`]: what it does, the operation, and whether its plan says
/// that a note stays without its reference.
fn note_reference_edits() -> Vec<(&'static str, Operation, bool)> {
    let mut in_notes = remove_node(path("w:footnotes/w:footnote/w:p"), Some(NOTE_PARAGRAPH));
    in_notes.part = Some("word/footnotes.xml".to_owned());
    vec![
        (
            "a removal of the paragraph of a footnote reference",
            remove_node(address("p1"), Some(FOOTNOTE_REFERENCED)),
            true,
        ),
        (
            "a replace of the paragraph of an endnote reference",
            replace_node(address("p2"), Some(ENDNOTE_REFERENCED), &p("plain")),
            true,
        ),
        (
            "a removal of the run of a reference",
            remove_node(
                path("w:document/w:body/w:p[1]/w:r[2]"),
                Some(r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#),
            ),
            true,
        ),
        (
            "a replace of a paragraph by one that holds its reference again",
            replace_node(
                address("p1"),
                Some(FOOTNOTE_REFERENCED),
                r#"<w:p><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#,
            ),
            true,
        ),
        (
            "a removal of a paragraph without a reference",
            remove_node(address("p3"), Some(&p("end"))),
            false,
        ),
        (
            "an add after the paragraph of a reference",
            add_xml(address("p1"), Position::After, &p("new")),
            false,
        ),
        (
            "a removal of the text of the paragraph of a reference",
            remove_text("p1", "see"),
            false,
        ),
        (
            "a replace of the number that a reference names",
            replace_node(
                path("w:document/w:body/w:p[1]/w:r[2]/w:footnoteReference/@w:id"),
                Some("1"),
                "3",
            ),
            false,
        ),
        (
            "a replace of a text node of the paragraph of a reference",
            replace_node(
                path("w:document/w:body/w:p[1]/w:r[1]/w:t/text()"),
                None,
                "x",
            ),
            false,
        ),
        (
            "a removal of a paragraph that holds a reference in another part",
            in_notes,
            false,
        ),
    ]
}

#[test]
fn says_that_a_note_stays_only_after_a_main_part_element_with_its_reference_goes() {
    let file = noted_file();
    for (name, operation, kept) in note_reference_edits() {
        let plan = file.plan(std::slice::from_ref(&operation));
        assert_eq!(
            plan.as_ref().map(|plan| plan.notes_kept),
            Ok(kept),
            "{name}"
        );
        let tracked = file.plan_tracked(&[operation], TrackChanges::new("Ann".to_owned()));
        assert_eq!(
            tracked.as_ref().map(|plan| plan.notes_kept),
            Ok(kept),
            "{name}, tracked"
        );
    }
}
