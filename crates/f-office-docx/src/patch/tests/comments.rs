//! Tier 1 & 2 tests for threaded comments (`comments.xml`, `commentsExtended.xml`, `w14:paraId`,
//! replies, resolve/reopen, cascading delete, tracked-change interoperability, and package-check
//! validation).

use std::collections::HashSet;

use f_office_opc::{Limits, Package, write_package};
use f_office_xml::{Document, Limits as XmlLimits};

use super::super::{
    At, Comment, EditOptions, Operation, PatchFault, Payload, Position, ShapeFault, TrackChanges,
    Verb, plan,
};
use super::{
    File, add_text, address, blocks_of, body_xml, p, part_text, remove_text, replace_text,
};
use crate::configuration::Target;
use crate::ns::{W, W14, W15};
use crate::package_check::{PackageCheck, Severity};
use crate::params::MAX_PARA_ID;
use crate::testing::assert_frozen;

fn apply_bytes(bytes: &[u8], ops: &[Operation], options: &EditOptions) -> Vec<u8> {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    let blocks = blocks_of(bytes);
    let planned = plan(&package, &blocks, ops, options).unwrap();
    let changes = planned.part_changes();
    write_package(bytes, &changes, &Limits::default()).unwrap()
}

fn fault_bytes(bytes: &[u8], ops: &[Operation]) -> (Option<usize>, PatchFault) {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    let blocks = blocks_of(bytes);
    let error = plan(&package, &blocks, ops, &EditOptions::default()).unwrap_err();
    (error.edit, error.fault)
}

pub(super) fn assert_package_valid(bytes: &[u8]) {
    let findings = PackageCheck::of(Target::default())
        .unwrap()
        .check(bytes, &Limits::default())
        .unwrap();
    let errors: Vec<_> = findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    assert!(errors.is_empty(), "PackageCheck errors: {errors:#?}");
}

fn add_root_comment(at: &str, text: Option<&str>, author: &str, body: &str) -> Operation {
    let mut op = Operation::new(Verb::Add);
    op.at = Some(address(at));
    op.text = text.map(str::to_owned);
    op.payload = Some(Payload::Comment(Comment::new(
        author.to_owned(),
        body.to_owned(),
    )));
    op
}

fn reply_op(parent_id: &str, author: &str, body: &str) -> Operation {
    let mut op = Operation::new(Verb::Add);
    op.at = Some(At::Comment(parent_id.to_owned()));
    op.payload = Some(Payload::Comment(Comment::new(
        author.to_owned(),
        body.to_owned(),
    )));
    op
}

fn resolve_op(id: &str, resolved: bool) -> Operation {
    let mut op = Operation::new(Verb::Replace);
    op.at = Some(At::Comment(id.to_owned()));
    op.payload = Some(Payload::Resolved(resolved));
    op
}

fn remove_comment_op(id: &str) -> Operation {
    let mut op = Operation::new(Verb::Remove);
    op.at = Some(At::Comment(id.to_owned()));
    op
}

fn assert_valid_para_ids(bytes: &[u8]) {
    let comments = part_text(bytes, "word/comments.xml");
    let doc = Document::parse(comments.as_bytes(), &XmlLimits::default()).unwrap();
    let root = doc.root().unwrap();
    let mut seen = HashSet::new();
    for comment in doc
        .child_elements(root)
        .filter(|&n| doc.is(n, W, "comment"))
    {
        let last_p = doc
            .child_elements(comment)
            .filter(|&n| doc.is(n, W, "p"))
            .last()
            .unwrap();
        let pid = doc.attribute(last_p, Some(W14), "paraId").unwrap();
        assert_eq!(pid.len(), 8, "paraId must be 8 hex chars: {pid}");
        assert!(
            pid.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())
        );
        let parsed = u32::from_str_radix(pid, 16).unwrap();
        assert!((1..=MAX_PARA_ID).contains(&parsed), "out of bounds: {pid}");
        assert!(seen.insert(pid.to_owned()), "duplicate paraId: {pid}");
    }
}

fn assert_main_has_marks(bytes: &[u8], ids: &[&str]) {
    let main = part_text(bytes, "word/document.xml");
    for id in ids {
        assert!(main.contains(&format!(r#"commentRangeStart w:id="{id}""#)));
        assert!(main.contains(&format!(r#"commentRangeEnd w:id="{id}""#)));
        assert!(main.contains(&format!(r#"commentReference w:id="{id}""#)));
    }
}

fn build_three_level_thread(base: &[u8]) -> Vec<u8> {
    let s1 = apply_bytes(
        base,
        &[add_root_comment(
            "p1",
            Some("30 days"),
            "Alice",
            "Extend to net 60?",
        )],
        &EditOptions::default(),
    );
    assert_package_valid(&s1);
    assert_valid_para_ids(&s1);
    let ex1 = part_text(&s1, "word/commentsExtended.xml");
    assert!(
        ex1.contains(r#"w15:paraId="00000001" w15:done="0""#),
        "{ex1}"
    );

    let s2 = apply_bytes(
        &s1,
        &[reply_op("0", "Bob", "Net 45 is our ceiling.")],
        &EditOptions::default(),
    );
    assert_package_valid(&s2);
    assert_valid_para_ids(&s2);

    let s3 = apply_bytes(
        &s2,
        &[reply_op("1", "Alice", "Deal at 45 days.")],
        &EditOptions::default(),
    );
    assert_package_valid(&s3);
    assert_valid_para_ids(&s3);
    let ex3 = part_text(&s3, "word/commentsExtended.xml");
    assert!(
        ex3.contains(r#"w15:paraId="00000002" w15:paraIdParent="00000001""#),
        "{ex3}"
    );
    assert!(
        ex3.contains(r#"w15:paraId="00000003" w15:paraIdParent="00000002""#),
        "{ex3}"
    );
    assert_main_has_marks(&s3, &["0", "1", "2"]);
    s3
}

fn assert_resolve_reopen(s3: &[u8]) -> Vec<u8> {
    let s4 = apply_bytes(s3, &[resolve_op("0", true)], &EditOptions::default());
    assert_package_valid(&s4);
    let ex4 = part_text(&s4, "word/commentsExtended.xml");
    assert!(
        ex4.contains(r#"w15:paraId="00000001" w15:done="1""#),
        "{ex4}"
    );
    assert!(ex4.contains(r#"w15:paraIdParent="00000001""#), "{ex4}");

    let s5 = apply_bytes(&s4, &[resolve_op("0", false)], &EditOptions::default());
    assert_package_valid(&s5);
    assert!(
        part_text(&s5, "word/commentsExtended.xml")
            .contains(r#"w15:paraId="00000001" w15:done="0""#)
    );
    s5
}

fn assert_cascade_delete(s5: &[u8], orig_styles: &str) {
    let s6 = apply_bytes(s5, &[remove_comment_op("2")], &EditOptions::default());
    assert_package_valid(&s6);
    let c6 = part_text(&s6, "word/comments.xml");
    assert!(
        c6.contains(r#"w:id="0""#) && c6.contains(r#"w:id="1""#) && !c6.contains(r#"w:id="2""#)
    );
    assert!(!part_text(&s6, "word/document.xml").contains(r#"w:id="2""#));

    let s7 = apply_bytes(&s6, &[remove_comment_op("0")], &EditOptions::default());
    assert_package_valid(&s7);
    assert!(!part_text(&s7, "word/comments.xml").contains("<w:comment "));
    assert!(!part_text(&s7, "word/commentsExtended.xml").contains("commentEx "));
    let main7 = part_text(&s7, "word/document.xml");
    assert!(
        !main7.contains("commentRange") && !main7.contains("commentReference"),
        "{main7}"
    );
    assert_eq!(part_text(&s7, "word/styles.xml"), orig_styles);
}

#[test]
fn full_threaded_comment_lifecycle_passes_package_check() {
    let base = File::new(&format!(
        "{}{}",
        p("Payment is due within 30 days of invoice."),
        p("Governing law is Delaware.")
    ));
    let orig_styles = part_text(&base.bytes, "word/styles.xml");
    let s3 = build_three_level_thread(&base.bytes);
    let s5 = assert_resolve_reopen(&s3);
    assert_cascade_delete(&s5, &orig_styles);
}

#[test]
fn legacy_comment_gets_para_id_once_when_replied_and_resolved_in_same_batch() {
    let body = r#"<w:p><w:commentRangeStart w:id="5"/><w:r><w:t>Term</w:t></w:r><w:commentRangeEnd w:id="5"/><w:r><w:commentReference w:id="5"/></w:r></w:p>"#;
    let legacy = r#"<w:comment w:id="5" w:author="Legacy"><w:p><w:r><w:t>Old note</w:t></w:r></w:p></w:comment>"#;
    let file = File::with(body, |builder| {
        builder
            .relationship("word/document.xml", "c1", "comments", "comments.xml")
            .part(
                "word/comments.xml",
                crate::testing::word("comments", legacy),
            )
    });
    let out = apply_bytes(
        &file.bytes,
        &[reply_op("5", "Bob", "First reply"), resolve_op("5", true)],
        &EditOptions::default(),
    );
    assert_package_valid(&out);
    assert_valid_para_ids(&out);
    let ex = part_text(&out, "word/commentsExtended.xml");
    let doc = Document::parse(ex.as_bytes(), &XmlLimits::default()).unwrap();
    let entries = crate::comments::read_extended(&doc, doc.root().unwrap());
    assert_eq!(entries.len(), 2, "{ex}");
    let parent_entry = entries
        .values()
        .find(|e| e.parent_para_id.is_none())
        .unwrap();
    let reply_entry = entries
        .values()
        .find(|e| e.parent_para_id.is_some())
        .unwrap();
    assert!(parent_entry.resolved);
    assert_eq!(
        reply_entry.parent_para_id.as_deref(),
        Some(parent_entry.para_id.as_str())
    );
}

#[test]
fn para_id_allocation_avoids_collisions_across_document_and_comments() {
    let body = r#"<w:p xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="w14" w14:paraId="00000001"><w:r><w:t>Hello</w:t></w:r></w:p>"#;
    let file = File::new(body);
    let out = apply_bytes(
        &file.bytes,
        &[add_root_comment("p1", None, "Alice", "Note")],
        &EditOptions::default(),
    );
    assert_package_valid(&out);
    let comments = part_text(&out, "word/comments.xml");
    assert!(comments.contains(r#"w14:paraId="00000002""#), "{comments}");
}

#[test]
fn comment_anchored_inside_and_spanning_tracked_insertion() {
    let file = File::new(&p("Payment within 30 days."));
    let mut replace = Operation::new(Verb::Replace);
    replace.at = Some(address("p1"));
    replace.text = Some("30".to_owned());
    replace.payload = Some(Payload::Value("60".to_owned()));
    let tracked_opts = EditOptions {
        track_changes: Some(TrackChanges::new("Alice".to_owned())),
        ..EditOptions::default()
    };
    let redlined = apply_bytes(&file.bytes, &[replace], &tracked_opts);
    let commented = apply_bytes(
        &redlined,
        &[
            add_root_comment("p1", Some("60"), "Bob", "Inside w:ins"),
            add_root_comment("p1", Some("60 days"), "Carol", "Spans w:ins boundary"),
        ],
        &EditOptions::default(),
    );
    assert_package_valid(&commented);
    assert_valid_para_ids(&commented);
}

#[test]
fn deleting_comment_preserves_text_in_shared_run_and_handles_cycles() {
    let body = r#"<w:p><w:commentRangeStart w:id="1"/><w:r><w:t>Keep</w:t><w:commentReference w:id="1"/></w:r><w:commentRangeEnd w:id="1"/></w:p>"#;
    let comments = r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="w14"><w:comment w:id="1" w:author="A"><w:p w14:paraId="00000010"><w:r><w:t>one</w:t></w:r></w:p></w:comment><w:comment w:id="2" w:author="B"><w:p w14:paraId="00000020"><w:r><w:t>two</w:t></w:r></w:p></w:comment></w:comments>"#;
    let cyclic_ex = r#"<w15:commentsEx xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="w15"><w15:commentEx w15:paraId="00000010" w15:paraIdParent="00000020" w15:done="0"/><w15:commentEx w15:paraId="00000020" w15:paraIdParent="00000010" w15:done="0"/></w15:commentsEx>"#;
    let file = File::with(body, |builder| {
        builder
            .relationship("word/document.xml", "c1", "comments", "comments.xml")
            .relationship(
                "word/document.xml",
                "c2",
                "http://schemas.microsoft.com/office/2011/relationships/commentsExtended",
                "commentsExtended.xml",
            )
            .part("word/comments.xml", comments)
            .part("word/commentsExtended.xml", cyclic_ex)
    });
    let out = apply_bytes(
        &file.bytes,
        &[remove_comment_op("1")],
        &EditOptions::default(),
    );
    let main = part_text(&out, "word/document.xml");
    assert!(main.contains("<w:t>Keep</w:t>"), "{main}");
    assert!(!main.contains("commentReference"), "{main}");
    let remaining = part_text(&out, "word/comments.xml");
    assert!(!remaining.contains("<w:comment "), "{remaining}");
    let ex_out = part_text(&out, "word/commentsExtended.xml");
    assert!(!ex_out.contains("commentEx "), "{ex_out}");
    let doc = Document::parse(ex_out.as_bytes(), &XmlLimits::default()).unwrap();
    assert_eq!(
        doc.child_elements(doc.root().unwrap())
            .filter(|&n| doc.is(n, W15, "commentEx"))
            .count(),
        0
    );
}

#[test]
fn comment_operation_faults_and_overlaps() {
    let base = File::new(&p("Alpha"));
    assert_eq!(
        fault_bytes(&base.bytes, &[reply_op("99", "Bob", "Hi")]),
        (Some(0), PatchFault::NoComment("99".to_owned()))
    );
    assert_eq!(
        fault_bytes(&base.bytes, &[resolve_op("99", true)]),
        (Some(0), PatchFault::NoComment("99".to_owned()))
    );
    assert_eq!(
        fault_bytes(&base.bytes, &[remove_comment_op("99")]),
        (Some(0), PatchFault::NoComment("99".to_owned()))
    );

    let mut bad_target = Operation::new(Verb::Replace);
    bad_target.at = Some(address("p1"));
    bad_target.payload = Some(Payload::Resolved(true));
    assert_eq!(
        fault_bytes(&base.bytes, &[bad_target]),
        (Some(0), PatchFault::Shape(ShapeFault::CommentTarget))
    );

    let mut bad_fields = resolve_op("0", true);
    bad_fields.text = Some("Alpha".to_owned());
    assert_eq!(
        fault_bytes(&base.bytes, &[bad_fields]),
        (Some(0), PatchFault::Shape(ShapeFault::CommentFields))
    );

    let with_root = apply_bytes(
        &base.bytes,
        &[add_root_comment("p1", None, "Alice", "Root")],
        &EditOptions::default(),
    );
    assert_eq!(
        fault_bytes(&with_root, &[resolve_op("0", true), remove_comment_op("0")]),
        (Some(1), PatchFault::Overlap { other: 0 })
    );
}

/// A paragraph of one bold run "one two three four".
const ONE_RUN: &str = "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>one two three four</w:t></w:r></w:p>";

/// A paragraph of a bold run "one two" and a plain run " three four".
const TWO_RUNS: &str = r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>one two</w:t></w:r><w:r><w:t xml:space="preserve"> three four</w:t></w:r></w:p>"#;

/// Each list of operations on runs of a paragraph: what it does, the body of the paragraph,
/// and the list.
fn partial_run_edits() -> Vec<(&'static str, &'static str, Vec<Operation>)> {
    let comment = |text| add_root_comment("p1", Some(text), "Ann", "Note");
    vec![
        (
            "a comment on a run, then a replace in another run",
            TWO_RUNS,
            vec![comment("one two"), replace_text("p1", "four", "4")],
        ),
        (
            "a comment across two runs, then a replace in one of them",
            TWO_RUNS,
            vec![comment("two three"), replace_text("p1", "four", "4")],
        ),
        (
            "a comment on the whole paragraph, then a replace in a run",
            TWO_RUNS,
            vec![
                add_root_comment("p1", None, "Ann", "Note"),
                replace_text("p1", "four", "4"),
            ],
        ),
        (
            "a comment, then a replace of other text of the run",
            ONE_RUN,
            vec![comment("one two"), replace_text("p1", "four", "4")],
        ),
        (
            "a replace, then a comment on other text of the run",
            ONE_RUN,
            vec![replace_text("p1", "four", "4"), comment("one two")],
        ),
        (
            "a comment, then a replace of a part of its range",
            ONE_RUN,
            vec![comment("two three"), replace_text("p1", "three", "3")],
        ),
        (
            "a replace, then a comment whose range holds the replaced text",
            ONE_RUN,
            vec![replace_text("p1", "three", "3"), comment("two three")],
        ),
        (
            "a comment, then a removal of its whole range",
            ONE_RUN,
            vec![comment("two"), remove_text("p1", "two")],
        ),
        (
            "two comments whose ranges overlap",
            ONE_RUN,
            vec![comment("one two"), comment("two three")],
        ),
        (
            "a comment, then an add before its range",
            ONE_RUN,
            vec![
                comment("two"),
                add_text("p1", "two", Position::Before, "and "),
            ],
        ),
    ]
}

/// The body that the operations `operations` on the body `body` write, or their fault.
fn partial_run_outcome(body: &str, operations: &[Operation]) -> String {
    let file = File::new(body);
    let package = Package::open(&file.bytes, &Limits::default()).unwrap();
    match plan(&package, &file.blocks, operations, &EditOptions::default()) {
        Ok(planned) => body_xml(
            &write_package(&file.bytes, &planned.part_changes(), &Limits::default()).unwrap(),
        ),
        Err(error) => format!("fault of {:?}: {:?}", error.edit, error.fault),
    }
}

#[test]
fn comments_and_text_edits_of_parts_of_one_run_write_the_frozen_bodies_or_faults() {
    let expected: Vec<(&str, &str)> = vec![
        (
            "a comment on a run, then a replace in another run",
            r#"<w:p><w:commentRangeStart w:id="0"/><w:r><w:rPr><w:b/></w:rPr><w:t>one two</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r><w:r><w:t xml:space="preserve"> three 4</w:t></w:r></w:p>"#,
        ),
        (
            "a comment across two runs, then a replace in one of them",
            "fault of Some(1): Overlap { other: 0 }",
        ),
        (
            "a comment on the whole paragraph, then a replace in a run",
            r#"<w:p><w:commentRangeStart w:id="0"/><w:r><w:rPr><w:b/></w:rPr><w:t>one two</w:t></w:r><w:r><w:t xml:space="preserve"> three 4</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p>"#,
        ),
        (
            "a comment, then a replace of other text of the run",
            "fault of Some(1): Overlap { other: 0 }",
        ),
        (
            "a replace, then a comment on other text of the run",
            "fault of Some(1): Overlap { other: 0 }",
        ),
        (
            "a comment, then a replace of a part of its range",
            "fault of Some(1): Overlap { other: 0 }",
        ),
        (
            "a replace, then a comment whose range holds the replaced text",
            "fault of Some(1): Overlap { other: 0 }",
        ),
        (
            "a comment, then a removal of its whole range",
            "fault of Some(1): Overlap { other: 0 }",
        ),
        (
            "two comments whose ranges overlap",
            "fault of Some(1): Overlap { other: 0 }",
        ),
        (
            "a comment, then an add before its range",
            "fault of Some(1): Overlap { other: 0 }",
        ),
    ];
    let found: Vec<(&str, String)> = partial_run_edits()
        .into_iter()
        .map(|(name, body, operations)| (name, partial_run_outcome(body, &operations)))
        .collect();
    assert_frozen(&found, &expected);
}
