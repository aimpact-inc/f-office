//! Tier 1 & Tier 2 tests for tracked authoring, revision-aware paragraph cursor, multi-round
//! negotiation nesting rules, Accept/Reject mechanics, `w:trackRevisions` in `settings.xml`,
//! global `w:id` uniqueness, escaping/security, and OOXML structural invariants.

use std::collections::HashSet;

use f_office_opc::{Limits, Package, write_package};
use f_office_xml::{Document, Limits as XmlLimits, NodeId};

use super::comments::assert_package_valid;
use super::{
    At, Builder, EditOptions, File, Operation, PatchError, PatchFault, Payload, Position,
    ShapeFault, TrackChanges, Verb, add_text, add_xml, address, blocks_of, body_xml, has_part, p,
    part_text, path, remove_node, remove_text, replace_node, replace_text, texts,
};
use crate::ns::{self, W};
use crate::patch::plan;
use crate::testing::{DOCUMENT, WordParts as _, assert_frozen};

fn track(author: &str) -> TrackChanges {
    let mut tc = TrackChanges::new(author.to_owned());
    tc.date = Some("2026-12-07T09:00:00Z".to_owned());
    tc
}

fn track_with_settings(author: &str) -> TrackChanges {
    let mut tc = track(author);
    tc.enable_in_settings = true;
    tc
}

fn apply_tracked(bytes: &[u8], ops: &[Operation], tc: Option<TrackChanges>) -> Vec<u8> {
    let pkg = Package::open(bytes, &Limits::default()).unwrap();
    let blocks = blocks_of(bytes);
    let options = EditOptions {
        track_changes: tc,
        ..EditOptions::default()
    };
    let planned = plan(&pkg, &blocks, ops, &options).unwrap();
    let out = write_package(bytes, &planned.part_changes(), &Limits::default()).unwrap();
    assert_ooxml_structural_invariants(&out);
    if let Some(expected) = &planned.expected {
        let after = blocks_of(&out);
        expected.compare(&after).unwrap();
    }
    out
}

fn accept_op(at: At) -> Operation {
    let mut op = Operation::new(Verb::Accept);
    op.at = Some(at);
    op
}

fn reject_op(at: At) -> Operation {
    let mut op = Operation::new(Verb::Reject);
    op.at = Some(at);
    op
}

/// Tier 2 structural validator: checks well-formed XML across every XML/rels part, global
/// uniqueness of `w:id` on revision elements inside `document.xml`, that no `<w:t>` appears
/// inside `<w:del>`, and that every relationship target in `.rels` exists in the package.
fn assert_ooxml_structural_invariants(bytes: &[u8]) {
    let pkg = Package::open(bytes, &Limits::default()).unwrap();
    assert_all_xml_parts_parse(&pkg);
    assert_document_revision_invariants(pkg.part(DOCUMENT).unwrap());
    assert_document_rels_resolve(&pkg);
}

fn assert_all_xml_parts_parse(pkg: &Package) {
    for name in pkg.part_names() {
        let data = pkg.part(name).unwrap();
        let ext = std::path::Path::new(name).extension();
        if ext.is_some_and(|e| e.eq_ignore_ascii_case("xml") || e.eq_ignore_ascii_case("rels")) {
            Document::parse(data, &XmlLimits::default())
                .unwrap_or_else(|e| panic!("invalid XML in {name}: {e}"));
        }
    }
}

fn assert_document_revision_invariants(main: &[u8]) {
    let doc =
        Document::parse_with_aliases(main, &XmlLimits::default(), ns::STRICT_ALIASES).unwrap();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut stack: Vec<(NodeId, bool)> = vec![(doc.root().unwrap(), false)];
    while let Some((node, in_del)) = stack.pop() {
        assert!(
            !(in_del && doc.is(node, W, "t")),
            "found <w:t> inside <w:del> in document.xml: {}",
            String::from_utf8_lossy(main)
        );
        if is_revision_element(&doc, node)
            && let Some(id) = doc.attribute(node, Some(W), "id")
        {
            assert!(
                seen_ids.insert(id.to_owned()),
                "duplicate revision w:id={id} in document.xml: {}",
                String::from_utf8_lossy(main)
            );
        }
        let next_in_del = in_del || doc.is(node, W, "del") || doc.is(node, W, "moveFrom");
        for child in doc.child_elements(node) {
            stack.push((child, next_in_del));
        }
    }
}

fn is_revision_element(doc: &Document, node: NodeId) -> bool {
    [
        "ins",
        "del",
        "moveFrom",
        "moveTo",
        "pPrChange",
        "rPrChange",
        "sectPrChange",
        "tblPrChange",
        "trPrChange",
        "tcPrChange",
    ]
    .iter()
    .any(|local| doc.is(node, W, local))
}

fn assert_document_rels_resolve(pkg: &Package) {
    let Ok(rels) = pkg.relationships(DOCUMENT) else {
        return;
    };
    for rel in &rels.relationships {
        assert!(
            rel.external || pkg.part(&rel.target).is_some(),
            "dangling relationship target {} in document.xml.rels",
            rel.target
        );
    }
}

fn assert_contains_all(haystack: &str, needles: &[&str]) {
    for needle in needles {
        assert!(
            haystack.contains(needle),
            "missing {needle:?} in: {haystack}"
        );
    }
}

fn assert_contains_none(haystack: &str, needles: &[&str]) {
    for needle in needles {
        assert!(
            !haystack.contains(needle),
            "unexpected {needle:?} in: {haystack}"
        );
    }
}

#[test]
fn tracked_replace_add_remove_preserve_rpr_whitespace_and_unicode() {
    let body = concat!(
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Pay in </w:t></w:r>"#,
        r#"<w:r><w:rPr><w:i/></w:rPr><w:t>30 days</w:t></w:r>"#,
        r#"<w:r><w:t xml:space="preserve"> café 日本語 🎉</w:t></w:r></w:p>"#
    );
    let file = File::new(body);
    let ops = [
        replace_text("p1", "in 30 days", "within 60 days"),
        add_text("p1", "café", Position::After, " crème"),
        remove_text("p1", "🎉"),
    ];
    let out = apply_tracked(&file.bytes, &ops, Some(track("Alice")));
    let xml = part_text(&out, DOCUMENT);
    assert_contains_all(
        &xml,
        &[
            r#"<w:del w:id="0" w:author="Alice""#,
            r#"<w:delText xml:space="preserve">in </w:delText>"#,
            "<w:rPr><w:i/></w:rPr><w:delText>30 days</w:delText>",
            "<w:r><w:rPr><w:b/></w:rPr><w:t>within 60 days</w:t></w:r></w:ins>",
            r#"<w:t xml:space="preserve"> crème</w:t>"#,
            "<w:delText>🎉</w:delText>",
        ],
    );
    assert_eq!(
        texts(&blocks_of(&out)),
        ["Pay within 60 days café crème 日本語 "]
    );

    let accepted = apply_tracked(&out, &[accept_op(At::AllRevisions)], None);
    let rejected = apply_tracked(&out, &[reject_op(At::AllRevisions)], None);
    assert_eq!(
        texts(&blocks_of(&accepted)),
        ["Pay within 60 days café crème 日本語 "]
    );
    assert_eq!(
        texts(&blocks_of(&rejected)),
        ["Pay in 30 days café 日本語 🎉"]
    );
}

#[test]
fn multi_round_negotiation_same_author_and_cross_author_nesting() {
    let file = File::new(&p("Payment is due in 30 days."));
    let round1 = apply_tracked(
        &file.bytes,
        &[replace_text("p1", "30 days", "45 business days")],
        Some(track("Alice")),
    );
    // Same author edits inside own <w:ins>: in-place, no self-nested <w:del>.
    let same_author = apply_tracked(
        &round1,
        &[replace_text("p1", "45 business", "60 calendar")],
        Some(track("Alice")),
    );
    assert_eq!(
        texts(&blocks_of(&same_author)),
        ["Payment is due in 60 calendar days."]
    );
    assert_contains_none(&part_text(&same_author, DOCUMENT), &["45 business"]);

    // Removing all text of own <w:ins> drops the wrapper completely.
    let emptied = apply_tracked(
        &same_author,
        &[remove_text("p1", "60 calendar days")],
        Some(track("Alice")),
    );
    assert_contains_none(&part_text(&emptied, DOCUMENT), &["<w:ins"]);
    assert_eq!(texts(&blocks_of(&emptied)), ["Payment is due in ."]);

    // Cross-author edit nests Bob's <w:del> in Alice's <w:ins>, adds Bob's sibling <w:ins>,
    // and splits Alice's tail into a fresh <w:ins>.
    let cross_author = apply_tracked(
        &same_author,
        &[replace_text("p1", "calendar", "banking")],
        Some(track("Bob")),
    );
    assert_eq!(
        texts(&blocks_of(&cross_author)),
        ["Payment is due in 60 banking days."]
    );
    assert_contains_all(
        &part_text(&cross_author, DOCUMENT),
        &[
            r#"w:author="Bob" w:date="2026-12-07T09:00:00Z"><w:r><w:delText>calendar</w:delText></w:r></w:del></w:ins><w:ins"#,
            r#"w:author="Bob" w:date="2026-12-07T09:00:00Z"><w:r><w:t>banking</w:t></w:r></w:ins><w:ins"#,
        ],
    );

    // Round 3: Carol spans across Alice's <w:ins> and Bob's <w:del>.
    let round3 = apply_tracked(
        &cross_author,
        &[replace_text("p1", "in 60 banking", "within 90")],
        Some(track("Carol")),
    );
    assert_eq!(
        texts(&blocks_of(&round3)),
        ["Payment is due within 90 days."]
    );
    let accepted = apply_tracked(&round3, &[accept_op(At::AllRevisions)], None);
    let rejected = apply_tracked(&round3, &[reject_op(At::AllRevisions)], None);
    assert_eq!(
        texts(&blocks_of(&accepted)),
        ["Payment is due within 90 days."]
    );
    assert_eq!(texts(&blocks_of(&rejected)), ["Payment is due in 30 days."]);
}

#[test]
fn partial_accept_and_reject_on_nested_revisions() {
    let body = r#"<w:p><w:ins w:id="10" w:author="Alice"><w:r><w:t xml:space="preserve">alpha </w:t></w:r><w:del w:id="11" w:author="Bob"><w:r><w:delText>beta</w:delText></w:r></w:del></w:ins><w:ins w:id="12" w:author="Bob"><w:r><w:t>gamma</w:t></w:r></w:ins></w:p>"#;
    let file = File::new(body);

    let acc10 = apply_tracked(
        &file.bytes,
        &[accept_op(At::Revision("10".to_owned()))],
        None,
    );
    assert_contains_none(&part_text(&acc10, DOCUMENT), &[r#"w:id="10""#]);
    assert_contains_all(
        &part_text(&acc10, DOCUMENT),
        &[r#"<w:del w:id="11""#, r#"<w:ins w:id="12""#],
    );
    assert_eq!(texts(&blocks_of(&acc10)), ["alpha gamma"]);

    let rej10 = apply_tracked(
        &file.bytes,
        &[reject_op(At::Revision("10".to_owned()))],
        None,
    );
    assert_contains_none(
        &part_text(&rej10, DOCUMENT),
        &[r#"w:id="10""#, r#"w:id="11""#],
    );
    assert_contains_all(&part_text(&rej10, DOCUMENT), &[r#"<w:ins w:id="12""#]);
    assert_eq!(texts(&blocks_of(&rej10)), ["gamma"]);

    let acc11 = apply_tracked(
        &file.bytes,
        &[accept_op(At::Revision("11".to_owned()))],
        None,
    );
    assert_contains_all(&part_text(&acc11, DOCUMENT), &[r#"<w:ins w:id="10""#]);
    assert_contains_none(&part_text(&acc11, DOCUMENT), &[r#"w:id="11""#]);
    assert_eq!(texts(&blocks_of(&acc11)), ["alpha gamma"]);

    let rej11 = apply_tracked(
        &file.bytes,
        &[reject_op(At::Revision("11".to_owned()))],
        None,
    );
    assert_contains_all(
        &part_text(&rej11, DOCUMENT),
        &[r#"<w:ins w:id="10""#, "<w:t>beta</w:t>"],
    );
    assert_contains_none(&part_text(&rej11, DOCUMENT), &[r#"w:id="11""#]);
    assert_eq!(texts(&blocks_of(&rej11)), ["alpha betagamma"]);
}

#[test]
fn spans_across_existing_del_leaving_old_del_bytes_untouched() {
    let old_del = r#"<w:del w:id="5" w:author="OldAuthor" w:date="2026-01-01T00:00:00Z"><w:r><w:delText>stale</w:delText></w:r></w:del>"#;
    let body = format!("<w:p><w:r><w:t>foo</w:t></w:r>{old_del}<w:r><w:t>bar</w:t></w:r></w:p>");
    let file = File::new(&body);
    let out = apply_tracked(
        &file.bytes,
        &[replace_text("p1", "foobar", "baz")],
        Some(track("NewAuthor")),
    );
    assert_contains_all(&part_text(&out, DOCUMENT), &[old_del]);
    assert_eq!(texts(&blocks_of(&out)), ["baz"]);
}

fn structural_fixture() -> File {
    let body = concat!(
        r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>Heading</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Remove me</w:t></w:r></w:p>"#,
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Row1</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Row2</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#
    );
    File::new(body)
}

#[test]
fn tracked_paragraph_add_and_remove() {
    let file = structural_fixture();
    let after_add = apply_tracked(
        &file.bytes,
        &[add_xml(address("p1"), Position::After, &p("Inserted para"))],
        Some(track("Alice")),
    );
    assert_contains_all(&part_text(&after_add, DOCUMENT), &["<w:pPr><w:rPr><w:ins "]);
    assert_eq!(
        texts(&blocks_of(&after_add)),
        ["Heading", "Inserted para", "Remove me", "Row1", "Row2"]
    );
    let rej_add = apply_tracked(&after_add, &[reject_op(At::AllRevisions)], None);
    assert_eq!(
        texts(&blocks_of(&rej_add)),
        ["Heading", "Remove me", "Row1", "Row2"]
    );

    let p2_xml = "<w:p><w:r><w:t>Remove me</w:t></w:r></w:p>";
    let after_rem = apply_tracked(
        &file.bytes,
        &[remove_node(address("p2"), Some(p2_xml))],
        Some(track("Alice")),
    );
    assert_contains_all(
        &part_text(&after_rem, DOCUMENT),
        &["<w:pPr><w:rPr><w:del ", "<w:delText>Remove me</w:delText>"],
    );
    let rej_rem = apply_tracked(&after_rem, &[reject_op(At::AllRevisions)], None);
    assert_eq!(
        texts(&blocks_of(&rej_rem)),
        ["Heading", "Remove me", "Row1", "Row2"]
    );
}

/// Word reads a break that stands in its paragraph without a run as a run of its own without
/// properties, and its comparison writes it so inside a change mark; a tab that stands without
/// a run it reads as nothing, and a mark leaves it where it stands.
#[test]
fn tracked_paragraphs_put_a_break_without_a_run_into_a_run_of_its_own() {
    let lines = "<w:p><w:r><w:t>Line one</w:t></w:r><w:br/><w:r><w:t>line two.</w:t></w:r></w:p>";
    let file = structural_fixture();
    let added = apply_tracked(
        &file.bytes,
        &[add_xml(address("p1"), Position::After, lines)],
        Some(track("Alice")),
    );
    assert_contains_all(
        &part_text(&added, DOCUMENT),
        &["<w:t>Line one</w:t></w:r><w:r><w:br/></w:r><w:r><w:t>line two.</w:t></w:r></w:ins>"],
    );
    assert_package_valid(&added);
    let rejected = apply_tracked(&added, &[reject_op(At::AllRevisions)], None);
    assert_eq!(
        texts(&blocks_of(&rejected)),
        ["Heading", "Remove me", "Row1", "Row2"]
    );

    let file = File::new(&format!("{lines}<w:p><w:r><w:t>Next</w:t></w:r></w:p>"));
    let removed = apply_tracked(
        &file.bytes,
        &[remove_node(address("p1"), Some(lines))],
        Some(track("Alice")),
    );
    assert_contains_all(
        &part_text(&removed, DOCUMENT),
        &["<w:r><w:br/></w:r></w:del>"],
    );
    assert_package_valid(&removed);
    let accepted = apply_tracked(&removed, &[accept_op(At::AllRevisions)], None);
    assert_eq!(texts(&blocks_of(&accepted)), ["Next"]);

    let tab = "<w:p><w:r><w:t>Name</w:t></w:r><w:tab/><w:r><w:t>Value</w:t></w:r></w:p>";
    let added = apply_tracked(
        &structural_fixture().bytes,
        &[add_xml(address("p1"), Position::After, tab)],
        Some(track("Alice")),
    );
    let main = part_text(&added, DOCUMENT);
    assert_contains_all(&main, &["<w:t>Name</w:t></w:r></w:ins><w:tab/><w:ins "]);
    assert_contains_none(&main, &["<w:r><w:tab/></w:r>"]);
}

#[test]
fn tracked_table_row_and_property_changes() {
    let file = structural_fixture();
    let new_row = "<w:tr><w:tc><w:p><w:r><w:t>Row3</w:t></w:r></w:p></w:tc></w:tr>";
    let row2_xml = "<w:tr><w:tc><w:p><w:r><w:t>Row2</w:t></w:r></w:p></w:tc></w:tr>";
    let after_rows = apply_tracked(
        &file.bytes,
        &[
            add_xml(address("t1/r2"), Position::After, new_row),
            remove_node(address("t1/r2"), Some(row2_xml)),
        ],
        Some(track("Alice")),
    );
    assert_contains_all(
        &part_text(&after_rows, DOCUMENT),
        &["<w:trPr><w:ins ", "<w:trPr><w:del "],
    );
    assert_eq!(
        texts(&blocks_of(&after_rows)),
        ["Heading", "Remove me", "Row1", "Row3"]
    );
    let acc_rows = apply_tracked(&after_rows, &[accept_op(At::AllRevisions)], None);
    let rej_rows = apply_tracked(&after_rows, &[reject_op(At::AllRevisions)], None);
    assert_eq!(
        texts(&blocks_of(&acc_rows)),
        ["Heading", "Remove me", "Row1", "Row3"]
    );
    assert_eq!(
        texts(&blocks_of(&rej_rows)),
        ["Heading", "Remove me", "Row1", "Row2"]
    );

    let after_props = apply_tracked(
        &file.bytes,
        &[
            replace_node(
                path("w:document/w:body/w:p[1]/w:pPr"),
                Some(r#"<w:pPr><w:jc w:val="left"/></w:pPr>"#),
                r#"<w:pPr><w:jc w:val="center"/></w:pPr>"#,
            ),
            replace_node(
                path("w:document/w:body/w:p[1]/w:r[1]/w:rPr"),
                Some("<w:rPr><w:b/></w:rPr>"),
                "<w:rPr><w:i/></w:rPr>",
            ),
        ],
        Some(track("Alice")),
    );
    assert_contains_all(
        &part_text(&after_props, DOCUMENT),
        &[
            "<w:pPrChange w:id=",
            r#"<w:jc w:val="left"/>"#,
            "<w:rPrChange w:id=",
            "<w:b/>",
        ],
    );
    let rej_props = apply_tracked(&after_props, &[reject_op(At::AllRevisions)], None);
    let rej_xml = part_text(&rej_props, DOCUMENT);
    assert_contains_all(&rej_xml, &[r#"<w:jc w:val="left"/>"#, "<w:b/>"]);
    assert_contains_none(&rej_xml, &[r#"<w:jc w:val="center"/>"#, "<w:i/>"]);
}

#[test]
fn settings_track_revisions_created_inserted_in_xsd_order_and_not_duplicated() {
    // Case A: settings.xml absent -> created with relationship and content-type override.
    let file = File::new(&p("Hello"));
    assert!(!has_part(&file.bytes, "word/settings.xml"));
    let out = apply_tracked(
        &file.bytes,
        &[replace_text("p1", "Hello", "World")],
        Some(track_with_settings("Alice")),
    );
    assert!(has_part(&out, "word/settings.xml"));
    let settings = part_text(&out, "word/settings.xml");
    assert!(settings.contains("<w:trackRevisions/>"), "{settings}");
    assert!(
        part_text(&out, "[Content_Types].xml").contains(
            r#"PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml""#
        )
    );

    // Case B: settings.xml already has <w:trackRevisions/> -> never duplicated!
    let out2 = apply_tracked(
        &out,
        &[replace_text("p1", "World", "Again")],
        Some(track_with_settings("Alice")),
    );
    let settings2 = part_text(&out2, "word/settings.xml");
    assert_eq!(
        settings2.matches("trackRevisions").count(),
        1,
        "{settings2}"
    );

    // Case C: settings.xml exists with <w:zoom/> and <w:defaultTabStop/> -> inserts between them.
    let existing_settings = r#"<w:zoom w:percent="100"/><w:defaultTabStop w:val="720"/>"#;
    let file_with_settings = File::with(&p("Hello"), |b| {
        b.word_part(
            "settings",
            "settings",
            "settings.xml",
            "settings",
            existing_settings,
        )
    });
    let out3 = apply_tracked(
        &file_with_settings.bytes,
        &[replace_text("p1", "Hello", "There")],
        Some(track_with_settings("Alice")),
    );
    let settings3 = part_text(&out3, "word/settings.xml");
    let zoom_pos = settings3.find("zoom").unwrap();
    let tr_pos = settings3.find("trackRevisions").unwrap();
    let tab_pos = settings3.find("defaultTabStop").unwrap();
    assert!(
        zoom_pos < tr_pos && tr_pos < tab_pos,
        "trackRevisions must be placed in CT_Settings sequence order: {settings3}"
    );
}

#[test]
fn settings_track_revisions_turns_a_switch_that_is_off_on() {
    let file = File::with(&p("Hello"), |b| {
        b.word_part(
            "settings",
            "settings",
            "settings.xml",
            "settings",
            r#"<w:zoom w:percent="100"/><w:trackRevisions w:val="0"/>"#,
        )
    });
    let out = apply_tracked(
        &file.bytes,
        &[replace_text("p1", "Hello", "There")],
        Some(track_with_settings("Alice")),
    );
    let settings = part_text(&out, "word/settings.xml");
    assert!(
        settings.contains(r#"<w:zoom w:percent="100"/><w:trackRevisions/>"#),
        "{settings}"
    );
}

#[test]
fn global_w_id_uniqueness_across_document_comments_and_headers() {
    let header_xml =
        r#"<w:p><w:ins w:id="42" w:author="HeaderAuth"><w:r><w:t>Hdr</w:t></w:r></w:ins></w:p>"#;
    let file = File::with(
        &format!("{}{}", p("Clause text"), p("Comment anchor")),
        |b| b.word_part("header", "header", "header1.xml", "hdr", header_xml),
    );
    let mut comment = Operation::new(Verb::Add);
    comment.at = Some(address("p2"));
    comment.text = Some("anchor".to_owned());
    comment.payload = Some(Payload::Comment(crate::patch::Comment::new(
        "Alice".to_owned(),
        "Note".to_owned(),
    )));
    let out = apply_tracked(
        &file.bytes,
        &[replace_text("p1", "text", "word"), comment],
        Some(track("Alice")),
    );
    let xml = part_text(&out, DOCUMENT);
    // All newly allocated IDs must be strictly greater than header's 42 and distinct.
    assert!(xml.contains(r#"w:id="43""#), "{xml}");
    assert!(xml.contains(r#"w:id="44""#), "{xml}");
    assert!(xml.contains(r#"w:id="45""#), "{xml}");
}

#[test]
fn escaping_validation_and_all_or_none_atomicity() {
    let file = File::new(&p("Clause A"));
    // Special XML characters in author, date, and replacement text are properly escaped.
    let mut special = TrackChanges::new(r#"O'Brien & <Legal> "LLP""#.to_owned());
    special.date = Some("2026-12-07T09:00:00Z".to_owned());
    let out = apply_tracked(
        &file.bytes,
        &[replace_text("p1", "Clause A", "Clause <A & B> ]]>")],
        Some(special),
    );
    let xml = part_text(&out, DOCUMENT);
    assert!(
        xml.contains(r#"w:author="O'Brien &amp; &lt;Legal&gt; &quot;LLP&quot;""#),
        "{xml}"
    );
    assert_eq!(texts(&blocks_of(&out)), ["Clause <A & B> ]]>"]);

    // Empty / whitespace author is rejected.
    let err = file
        .plan_tracked(
            &[replace_text("p1", "Clause A", "X")],
            TrackChanges::new("  ".to_owned()),
        )
        .unwrap_err();
    assert_eq!(
        err,
        PatchError {
            edit: None,
            fault: PatchFault::EmptyAuthor
        }
    );

    // Control character in author is rejected.
    let err = file
        .plan_tracked(
            &[replace_text("p1", "Clause A", "X")],
            TrackChanges::new("Bad\0Author".to_owned()),
        )
        .unwrap_err();
    assert_eq!(
        err,
        PatchError {
            edit: None,
            fault: PatchFault::BadCharacter('\0'),
        }
    );

    // Fault at index 1 (non-existent revision:999) fails atomically with edit: Some(1).
    let err = file
        .plan(&[
            replace_text("p1", "Clause A", "Clause B"),
            accept_op(At::Revision("999".to_owned())),
        ])
        .unwrap_err();
    assert_eq!(
        err,
        PatchError {
            edit: Some(1),
            fault: PatchFault::NoRevision("999".to_owned()),
        }
    );

    // Shape checks on Accept/Reject.
    let mut bad_review = accept_op(address("p1"));
    assert_eq!(
        file.plan(&[bad_review.clone()]).unwrap_err().fault,
        PatchFault::Shape(ShapeFault::ReviewTarget)
    );
    bad_review.at = Some(At::AllRevisions);
    bad_review.text = Some("x".to_owned());
    assert_eq!(
        file.plan(&[bad_review]).unwrap_err().fault,
        PatchFault::Shape(ShapeFault::ReviewFields)
    );
}

#[test]
fn validates_xsd_datetime_on_track_changes_and_comments() {
    let file = File::new(r"<w:p><w:r><w:t>Clause A</w:t></w:r></w:p>");
    for valid in [
        "2026-12-07T09:00:00Z",
        "2026-12-07T09:00:00.123456Z",
        "2026-12-07T09:00:00+02:00",
        "2026-12-07T09:00:00-05:30",
        "2024-02-29T23:59:59Z",
        "2026-12-07T09:00:00",
    ] {
        let mut tc = TrackChanges::new("Alice".to_owned());
        tc.date = Some(valid.to_owned());
        file.plan_tracked(&[replace_text("p1", "Clause A", "Clause B")], tc)
            .unwrap();

        let mut comment = crate::patch::Comment::new("Alice".to_owned(), "Note".to_owned());
        comment.date = Some(valid.to_owned());
        let mut op = Operation::new(Verb::Add);
        op.at = Some(address("p1"));
        op.payload = Some(Payload::Comment(comment));
        file.plan(&[op]).unwrap();
    }

    for invalid in [
        "yesterday",
        "",
        "2026-12-07",
        "2026-02-29T00:00:00Z",
        "2026-13-01T00:00:00Z",
        "2026-12-07 09:00:00Z",
        "2026-12-07T25:00:00Z",
        "2026-12-07T09:00:00+14:30",
        "2026-12-07T09:00:00.Z",
    ] {
        let mut tc = TrackChanges::new("Alice".to_owned());
        tc.date = Some(invalid.to_owned());
        let err = file
            .plan_tracked(&[replace_text("p1", "Clause A", "Clause B")], tc)
            .unwrap_err();
        assert_eq!(err.fault, PatchFault::InvalidDate(invalid.to_owned()));

        let mut comment = crate::patch::Comment::new("Alice".to_owned(), "Note".to_owned());
        comment.date = Some(invalid.to_owned());
        let mut op = Operation::new(Verb::Add);
        op.at = Some(address("p1"));
        op.payload = Some(Payload::Comment(comment));
        let err = file.plan(&[op]).unwrap_err();
        assert_eq!(err.fault, PatchFault::InvalidDate(invalid.to_owned()));
    }
}

#[test]
fn reject_all_strips_orphaned_comment_anchor_and_dissolves_inserted_paragraph() {
    let body = concat!(
        r#"<w:p><w:r><w:t>First</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:rPr><w:ins w:id="1" w:author="Alice" w:date="2026-12-01T00:00:00Z"/></w:rPr></w:pPr>"#,
        r#"<w:commentRangeStart w:id="0"/>"#,
        r#"<w:ins w:id="2" w:author="Alice" w:date="2026-12-01T00:00:00Z">"#,
        r#"<w:r><w:t>Inserted</w:t></w:r>"#,
        r#"<w:commentRangeEnd w:id="0"/>"#,
        r#"<w:r><w:commentReference w:id="0"/></w:r>"#,
        r#"</w:ins></w:p>"#,
    );
    let file = File::new(body);
    let out_bytes = apply_tracked(&file.bytes, &[reject_op(At::AllRevisions)], None);
    let out = part_text(&out_bytes, DOCUMENT);
    assert!(
        !out.contains("commentRangeStart"),
        "orphaned commentRangeStart should be stripped: {out}"
    );
    assert!(
        !out.contains("Inserted"),
        "rejected insertion text should be removed: {out}"
    );
    assert_eq!(
        out.matches("<w:p>").count() + out.matches("<w:p ").count(),
        1,
        "dissolved inserted paragraph should not remain as an empty ghost paragraph: {out}"
    );
}

/// A paragraph "due in 45 business days" whose "45 business" is Alice's insertion 7.
const ALICE_INSERTED: &str = concat!(
    r#"<w:p><w:r><w:t xml:space="preserve">due in </w:t></w:r>"#,
    r#"<w:ins w:id="7" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:r><w:t>45 business</w:t></w:r></w:ins>"#,
    r#"<w:r><w:t xml:space="preserve"> days</w:t></w:r></w:p>"#,
);

/// A paragraph "alpha gamma" of Alice's insertion 10, which holds Bob's deletion 11 of "beta",
/// and Bob's insertion 12 of "gamma".
const BOB_IN_ALICE: &str = concat!(
    r#"<w:p><w:ins w:id="10" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:r><w:t xml:space="preserve">alpha </w:t></w:r>"#,
    r#"<w:del w:id="11" w:author="Bob" w:date="2026-12-02T00:00:00Z"><w:r><w:delText>beta</w:delText></w:r></w:del></w:ins>"#,
    r#"<w:ins w:id="12" w:author="Bob" w:date="2026-12-02T00:00:00Z"><w:r><w:t>gamma</w:t></w:r></w:ins></w:p>"#,
);

/// Each tracked edit of a revision of another edit: what it does, its body, its author and
/// its operation.
fn nested_edits() -> Vec<(&'static str, &'static str, &'static str, Operation)> {
    vec![
        (
            "the author of an insertion replaces a part of it",
            ALICE_INSERTED,
            "Alice",
            replace_text("p1", "45", "60"),
        ),
        (
            "the author of an insertion removes a part of it",
            ALICE_INSERTED,
            "Alice",
            remove_text("p1", "business"),
        ),
        (
            "another author replaces a part of an insertion",
            ALICE_INSERTED,
            "Bob",
            replace_text("p1", "business", "calendar"),
        ),
        (
            "another author removes a whole insertion",
            ALICE_INSERTED,
            "Bob",
            remove_text("p1", "45 business"),
        ),
        (
            "another author adds text inside an insertion",
            ALICE_INSERTED,
            "Bob",
            add_text("p1", "business", Position::Before, "working "),
        ),
        (
            "another author replaces text across an insertion and plain text",
            ALICE_INSERTED,
            "Bob",
            replace_text("p1", "in 45", "within 90"),
        ),
        (
            "a third author replaces text across two authors' insertions and a deletion",
            BOB_IN_ALICE,
            "Carol",
            replace_text("p1", "alpha gamma", "delta"),
        ),
        (
            "the author of a deletion inside an insertion replaces the insertion's text",
            BOB_IN_ALICE,
            "Bob",
            replace_text("p1", "alpha", "omega"),
        ),
    ]
}

#[test]
fn tracked_edits_of_revisions_write_the_frozen_authors_numbers_and_dates() {
    let expected: Vec<(&str, &str)> = vec![
        (
            "the author of an insertion replaces a part of it",
            r#"<w:p><w:r><w:t xml:space="preserve">due in </w:t></w:r><w:ins w:id="7" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:r><w:t>60</w:t></w:r><w:r><w:t xml:space="preserve"> business</w:t></w:r></w:ins><w:r><w:t xml:space="preserve"> days</w:t></w:r></w:p>"#,
        ),
        (
            "the author of an insertion removes a part of it",
            r#"<w:p><w:r><w:t xml:space="preserve">due in </w:t></w:r><w:ins w:id="7" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:r><w:t xml:space="preserve">45 </w:t></w:r></w:ins><w:r><w:t xml:space="preserve"> days</w:t></w:r></w:p>"#,
        ),
        (
            "another author replaces a part of an insertion",
            r#"<w:p><w:r><w:t xml:space="preserve">due in </w:t></w:r><w:ins w:id="7" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:r><w:t xml:space="preserve">45 </w:t></w:r><w:del w:id="8" w:author="Bob" w:date="2026-12-07T09:00:00Z"><w:r><w:delText>business</w:delText></w:r></w:del></w:ins><w:ins w:id="9" w:author="Bob" w:date="2026-12-07T09:00:00Z"><w:r><w:t>calendar</w:t></w:r></w:ins><w:r><w:t xml:space="preserve"> days</w:t></w:r></w:p>"#,
        ),
        (
            "another author removes a whole insertion",
            r#"<w:p><w:r><w:t xml:space="preserve">due in </w:t></w:r><w:ins w:id="7" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:del w:id="8" w:author="Bob" w:date="2026-12-07T09:00:00Z"><w:r><w:delText>45 business</w:delText></w:r></w:del></w:ins><w:r><w:t xml:space="preserve"> days</w:t></w:r></w:p>"#,
        ),
        (
            "another author adds text inside an insertion",
            r#"<w:p><w:r><w:t xml:space="preserve">due in </w:t></w:r><w:ins w:id="7" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:r><w:t xml:space="preserve">45 </w:t></w:r></w:ins><w:ins w:id="8" w:author="Bob" w:date="2026-12-07T09:00:00Z"><w:r><w:t xml:space="preserve">working </w:t></w:r></w:ins><w:ins w:id="9" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:r><w:t>business</w:t></w:r></w:ins><w:r><w:t xml:space="preserve"> days</w:t></w:r></w:p>"#,
        ),
        (
            "another author replaces text across an insertion and plain text",
            r#"<w:p><w:r><w:t xml:space="preserve">due </w:t></w:r><w:del w:id="8" w:author="Bob" w:date="2026-12-07T09:00:00Z"><w:r><w:delText xml:space="preserve">in </w:delText></w:r></w:del><w:ins w:id="7" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:del w:id="9" w:author="Bob" w:date="2026-12-07T09:00:00Z"><w:r><w:delText>45</w:delText></w:r></w:del></w:ins><w:ins w:id="10" w:author="Bob" w:date="2026-12-07T09:00:00Z"><w:r><w:t>within 90</w:t></w:r></w:ins><w:ins w:id="11" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:r><w:t xml:space="preserve"> business</w:t></w:r></w:ins><w:r><w:t xml:space="preserve"> days</w:t></w:r></w:p>"#,
        ),
        (
            "a third author replaces text across two authors' insertions and a deletion",
            r#"<w:p><w:ins w:id="10" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:del w:id="13" w:author="Carol" w:date="2026-12-07T09:00:00Z"><w:r><w:delText xml:space="preserve">alpha </w:delText></w:r></w:del><w:del w:id="11" w:author="Bob" w:date="2026-12-02T00:00:00Z"><w:r><w:delText>beta</w:delText></w:r></w:del></w:ins><w:ins w:id="12" w:author="Bob" w:date="2026-12-02T00:00:00Z"><w:del w:id="14" w:author="Carol" w:date="2026-12-07T09:00:00Z"><w:r><w:delText>gamma</w:delText></w:r></w:del></w:ins><w:ins w:id="15" w:author="Carol" w:date="2026-12-07T09:00:00Z"><w:r><w:t>delta</w:t></w:r></w:ins></w:p>"#,
        ),
        (
            "the author of a deletion inside an insertion replaces the insertion's text",
            r#"<w:p><w:ins w:id="10" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:del w:id="13" w:author="Bob" w:date="2026-12-07T09:00:00Z"><w:r><w:delText>alpha</w:delText></w:r></w:del></w:ins><w:ins w:id="14" w:author="Bob" w:date="2026-12-07T09:00:00Z"><w:r><w:t>omega</w:t></w:r></w:ins><w:ins w:id="15" w:author="Alice" w:date="2026-12-01T00:00:00Z"><w:r><w:t xml:space="preserve"> </w:t></w:r><w:del w:id="11" w:author="Bob" w:date="2026-12-02T00:00:00Z"><w:r><w:delText>beta</w:delText></w:r></w:del></w:ins><w:ins w:id="12" w:author="Bob" w:date="2026-12-02T00:00:00Z"><w:r><w:t>gamma</w:t></w:r></w:ins></w:p>"#,
        ),
    ];
    let found: Vec<(&str, String)> = nested_edits()
        .into_iter()
        .map(|(name, body, author, operation)| {
            let file = File::new(body);
            let bytes = apply_tracked(&file.bytes, &[operation], Some(track(author)));
            (name, body_xml(&bytes))
        })
        .collect();
    assert_frozen(&found, &expected);
}

/// A header, a footer, footnotes, endnotes and comments whose largest annotation numbers
/// (`w:id`) are 42, 50, 61, 70 and 80.
fn numbered_parts(builder: Builder) -> Builder {
    builder
        .word_part(
            "rIdHeader",
            "header",
            "header1.xml",
            "hdr",
            r#"<w:p><w:bookmarkStart w:id="42" w:name="h"/><w:bookmarkEnd w:id="42"/></w:p>"#,
        )
        .word_part(
            "rIdFooter",
            "footer",
            "footer1.xml",
            "ftr",
            r#"<w:p><w:ins w:id="50" w:author="X"><w:r><w:t>f</w:t></w:r></w:ins></w:p>"#,
        )
        .word_part(
            "rIdFootnotes",
            "footnotes",
            "footnotes.xml",
            "footnotes",
            r#"<w:footnote w:id="61"><w:p/></w:footnote>"#,
        )
        .word_part(
            "rIdEndnotes",
            "endnotes",
            "endnotes.xml",
            "endnotes",
            r#"<w:endnote w:id="70"><w:p/></w:endnote>"#,
        )
        .word_part(
            "rIdComments",
            "comments",
            "comments.xml",
            "comments",
            r#"<w:comment w:id="80" w:author="X"><w:p/></w:comment>"#,
        )
}

#[test]
fn new_annotation_numbers_are_above_those_of_every_part_that_the_main_part_names() {
    let file = File::with(
        &format!("{}{}", p("Clause text"), p("anchor")),
        numbered_parts,
    );
    let mut comment = Operation::new(Verb::Add);
    comment.at = Some(address("p2"));
    comment.text = Some("anchor".to_owned());
    comment.payload = Some(Payload::Comment(crate::patch::Comment::new(
        "Alice".to_owned(),
        "Note".to_owned(),
    )));
    let bytes = apply_tracked(
        &file.bytes,
        &[replace_text("p1", "text", "word"), comment],
        Some(track("Alice")),
    );
    assert_eq!(
        body_xml(&bytes),
        r#"<w:p><w:r><w:t xml:space="preserve">Clause </w:t></w:r><w:del w:id="82" w:author="Alice" w:date="2026-12-07T09:00:00Z"><w:r><w:delText>text</w:delText></w:r></w:del><w:ins w:id="83" w:author="Alice" w:date="2026-12-07T09:00:00Z"><w:r><w:t>word</w:t></w:r></w:ins></w:p><w:p><w:commentRangeStart w:id="81"/><w:r><w:t xml:space="preserve">anchor</w:t></w:r><w:commentRangeEnd w:id="81"/><w:r><w:commentReference w:id="81"/></w:r></w:p>"#
    );
}
