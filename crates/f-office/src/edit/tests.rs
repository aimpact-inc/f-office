//! Tests of [`super::apply`] and [`super::node_texts`] on small generated packages: operations on
//! nodes by their paths, the limits of a list, the warnings, and operations by address next to
//! operations by path in one list (the patch's own tests are in `f_office_docx::patch`).

use f_office_docx::testing::{self, MAIN, WordParts as _};
use f_office_opc::{Limits, Package};
use f_office_xml::Error as XmlError;

use super::{
    At, Comment, EditError, EditFault, EditLimits, Inline, Operation, PatchFault, Path, PathError,
    Payload, Position, Verb, node_texts,
};
use crate::test_fonts::carlito;
use crate::{Document, Options, Target, TextBlock, TextBlockKind, Warned, Warning};

#[cfg(feature = "json")]
mod comments;
mod equivalence;
#[cfg(feature = "json")]
mod revisions;

/// [`super::apply`] of a list without addresses, which needs no text blocks: the new file's
/// bytes.
fn apply(
    docx: &[u8],
    operations: &[Operation],
    limits: &EditLimits,
) -> Result<Warned<Vec<u8>>, EditError> {
    super::apply(
        docx,
        &[],
        operations,
        Target::default(),
        &super::EditOptions::with_limits(*limits),
    )
    .map(|edited| edited.map(|value| value.docx))
}

/// The body of the test document: three paragraphs, the second of them in a table's cell.
const BODY: &str = r#"<w:p><w:r><w:t>one</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p w:rsidR="00AB"><w:r><w:t xml:space="preserve">two </w:t></w:r></w:p>"#;

fn docx() -> Vec<u8> {
    testing::docx(BODY).plain_styles().zip().unwrap()
}

/// The target `at`: an address when it has the form of one, else a path.
fn target(at: &str) -> At {
    match at.parse() {
        Ok(address) if !at.contains(':') => At::Address(address),
        _ => At::Path(at.parse().unwrap()),
    }
}

/// A replace of the node at `at` of `part`, which must be `expect`, with `value`.
fn replace(part: &str, at: &str, expect: &str, value: &str) -> Operation {
    let mut operation = Operation::new(Verb::Replace);
    operation.part = Some(part.to_owned());
    operation.at = Some(target(at));
    operation.expect = Some(expect.to_owned());
    operation.payload = Some(Payload::Value(value.to_owned()));
    operation
}

/// A replace of the node at `at` of the main document part, which must be `expect`, with
/// `value`, or a remove of it when `value` is empty.
fn body(at: &str, expect: &str, value: &str) -> Operation {
    if value.is_empty() {
        let mut operation = Operation::new(Verb::Remove);
        operation.at = Some(target(at));
        operation.expect = Some(expect.to_owned());
        operation
    } else {
        let mut operation = replace("word/document.xml", at, expect, value);
        operation.part = None;
        operation
    }
}

fn fault(docx: &[u8], operations: &[Operation]) -> (Option<usize>, EditFault) {
    let EditError { edit, fault } = apply(docx, operations, &EditLimits::default()).unwrap_err();
    (edit, fault)
}

fn patch_fault(fault: PatchFault) -> EditFault {
    EditFault::Patch(fault)
}

fn part(docx: &[u8], name: &str) -> Vec<u8> {
    Package::open(docx, &Limits::default())
        .unwrap()
        .part(name)
        .unwrap()
        .to_vec()
}

/// The text of the one node of `part` of `docx` at the path `at`.
fn read(docx: &[u8], part: &str, at: &str) -> Result<String, EditError> {
    let found = node_texts(docx, part, &at.parse().unwrap(), &EditLimits::default())?;
    assert_eq!(found.len(), 1, "{found:?}");
    Ok(found.into_iter().map(|node| node.text).collect())
}

const SECOND: &str = r#"<w:p w:rsidR="00AB"><w:r><w:t xml:space="preserve">two </w:t></w:r></w:p>"#;

#[test]
fn replaces_one_element_and_keeps_every_other_byte() {
    let original = docx();
    let edited = apply(
        &original,
        &[body(
            "w:document/w:body/w:p[2]",
            SECOND,
            "<w:p><w:r><w:t>new</w:t></w:r></w:p>",
        )],
        &EditLimits::default(),
    )
    .unwrap();
    assert!(edited.warnings.is_empty());
    let before = String::from_utf8(part(&original, "word/document.xml")).unwrap();
    let after = String::from_utf8(part(&edited.value, "word/document.xml")).unwrap();
    assert_eq!(
        after,
        before.replace(SECOND, "<w:p><w:r><w:t>new</w:t></w:r></w:p>")
    );
    assert_eq!(
        part(&edited.value, "word/styles.xml"),
        part(&original, "word/styles.xml")
    );
    assert_eq!(
        apply(&original, &[], &EditLimits::default()).unwrap().value,
        original
    );
}

#[test]
fn reads_a_node_by_its_position_among_the_siblings_of_the_steps_name_only() {
    let original = docx();
    // The table between the two paragraphs does not count: w:p[2] is the paragraph after it.
    assert_eq!(
        read(&original, "/WORD/document.xml", "w:document/w:body/w:p[2]").unwrap(),
        SECOND
    );
    assert_eq!(
        read(
            &original,
            "word/document.xml",
            "w:document/w:body/w:tbl/w:tr/w:tc/w:p"
        )
        .unwrap(),
        "<w:p><w:r><w:t>cell</w:t></w:r></w:p>"
    );
    assert_eq!(
        read(
            &original,
            "word/document.xml",
            "w:document/w:body/w:p[2]/@w:rsidR"
        )
        .unwrap(),
        "00AB"
    );
    assert_eq!(
        read(
            &original,
            "word/document.xml",
            "w:document/w:body/w:p[2]/w:r/w:t/text()"
        )
        .unwrap(),
        "two "
    );
}

#[test]
fn finds_an_element_by_an_attribute_and_by_the_uri_of_another_prefix() {
    let styles = format!(
        r#"<s:styles xmlns:s="{MAIN}"><s:style s:styleId="Normal"/><s:style s:styleId="Heading1"><s:name s:val="heading 1"/></s:style></s:styles>"#
    );
    let original = testing::docx(BODY)
        .relationship(testing::DOCUMENT, "styles", "styles", "styles.xml")
        .part("word/styles.xml", styles)
        .zip()
        .unwrap();
    // The path's prefix w resolves with the root's declarations, which name the URI s.
    assert_eq!(
        read(
            &original,
            "word/styles.xml",
            r#"w:styles/w:style[@w:styleId="Heading1"]/w:name"#
        ),
        Err(EditError {
            edit: None,
            fault: patch_fault(PatchFault::UndeclaredPathPrefix("w".to_owned()))
        })
    );
    let edited = apply(
        &original,
        &[replace(
            "word/styles.xml",
            r#"s:styles/s:style[@s:styleId="Heading1"]/s:name"#,
            &format!(r#"<w:name xmlns:w="{MAIN}" w:val='heading 1' />"#),
            r#"<s:name s:val="Title"/>"#,
        )],
        &EditLimits::default(),
    )
    .unwrap();
    let after = String::from_utf8(part(&edited.value, "word/styles.xml")).unwrap();
    assert!(after.contains(r#"<s:name s:val="Title"/>"#), "{after}");
}

#[test]
fn says_which_step_matches_no_element_or_too_many() {
    let original = docx();
    assert_eq!(
        fault(&original, &[body("w:document/w:body/w:p", SECOND, "")]),
        (
            Some(0),
            patch_fault(PatchFault::Ambiguous { step: 3, count: 2 })
        )
    );
    assert_eq!(
        fault(&original, &[body("w:document/w:body/w:p[3]", SECOND, "")]),
        (Some(0), patch_fault(PatchFault::NoMatch { step: 3 }))
    );
    assert_eq!(
        fault(&original, &[body("w:document/w:body/w:sectPr", SECOND, "")]),
        (Some(0), patch_fault(PatchFault::NoMatch { step: 3 }))
    );
    let mut missing = body("w:a", "<w:a/>", "");
    missing.part = Some("word/missing.xml".to_owned());
    assert_eq!(
        fault(&original, &[missing]),
        (
            Some(0),
            patch_fault(PatchFault::NoSuchPart("word/missing.xml".to_owned()))
        )
    );
}

#[test]
fn compares_expect_by_namespace_and_text_exactly() {
    let original = docx();
    let respelled = format!(
        r#"<v:p xmlns:v="{MAIN}" v:rsidR='00AB'><v:r><v:t xml:space="preserve">two </v:t></v:r></v:p>"#
    );
    assert!(
        apply(
            &original,
            &[body(
                "w:document/w:body/w:p[2]",
                &format!("\n  {respelled}\n"),
                ""
            )],
            &EditLimits::default()
        )
        .is_ok()
    );
    let trimmed = r#"<w:p w:rsidR="00AB"><w:r><w:t xml:space="preserve">two</w:t></w:r></w:p>"#;
    assert_eq!(
        fault(&original, &[body("w:document/w:body/w:p[2]", trimmed, "")]),
        (Some(0), patch_fault(PatchFault::ExpectDiffers))
    );
    assert_eq!(
        fault(&original, &[body("w:document/w:body/w:p[2]", "text", "")]),
        (Some(0), patch_fault(PatchFault::ExpectNotOneElement))
    );
}

#[test]
fn refuses_new_xml_with_a_prefix_that_its_place_does_not_declare() {
    let original = docx();
    assert_eq!(
        fault(
            &original,
            &[body("w:document/w:body/w:p[2]", SECOND, "<w14:p/>")]
        ),
        (
            Some(0),
            patch_fault(PatchFault::XmlNotValid(XmlError::UndeclaredPrefix(
                "w14".to_owned()
            )))
        )
    );
    let declared = r#"<w14:p xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"/>"#;
    assert!(
        apply(
            &original,
            &[body("w:document/w:body/w:p[2]", SECOND, declared)],
            &EditLimits::default()
        )
        .is_ok()
    );
}

#[test]
fn refuses_two_operations_on_one_element_or_on_an_element_and_its_child() {
    let original = docx();
    let run = r#"<w:r><w:t xml:space="preserve">two </w:t></w:r>"#;
    assert_eq!(
        fault(
            &original,
            &[
                body("w:document/w:body/w:p[2]", SECOND, ""),
                body("w:document/w:body/w:p[2]/w:r", run, "")
            ]
        ),
        (Some(1), patch_fault(PatchFault::Overlap { other: 0 }))
    );
    assert_eq!(
        fault(
            &original,
            &[
                body("w:document/w:body/w:p[2]", SECOND, ""),
                body("w:document/w:body/w:p[2]", SECOND, "<w:p/>")
            ]
        ),
        (Some(1), patch_fault(PatchFault::Overlap { other: 0 }))
    );
}

#[test]
fn keeps_to_the_limits_of_a_list() {
    let original = docx();
    let mut small = EditLimits::default();
    small.max_edits = 1;
    small.max_xml_bytes = 8;
    small.max_file_bytes = 2;
    let operation = body("w:document/w:body/w:p[2]", SECOND, "");
    assert_eq!(
        apply(&original, &[operation.clone(), operation.clone()], &small),
        Err(EditError {
            edit: None,
            fault: EditFault::TooManyEdits { limit: 1 }
        })
    );
    assert_eq!(
        apply(&original, &[operation], &small),
        Err(EditError {
            edit: Some(0),
            fault: EditFault::XmlTooLarge { limit: 8 }
        })
    );
    let mut file = Operation::new(Verb::Add);
    file.part = Some("word/media/a.bin".to_owned());
    file.payload = Some(Payload::File(b"abc".to_vec()));
    assert_eq!(
        apply(&original, &[file], &small),
        Err(EditError {
            edit: Some(0),
            fault: EditFault::FileTooLarge { limit: 2 }
        })
    );
}

/// The first paragraph of [`BODY`].
const FIRST: &str = "<w:p><w:r><w:t>one</w:t></w:r></w:p>";

#[test]
fn makes_each_operation_of_a_list_on_the_file_as_it_was_before_the_list() {
    let original = docx();
    // w:p[2] names the second paragraph of the original, also after the first is removed.
    let operations = [
        body("w:document/w:body/w:p[1]", FIRST, ""),
        body("w:document/w:body/w:p[2]", SECOND, "<w:p/><w:p/>"),
    ];
    let edited = apply(&original, &operations, &EditLimits::default()).unwrap();
    let before = String::from_utf8(part(&original, "word/document.xml")).unwrap();
    let after = String::from_utf8(part(&edited.value, "word/document.xml")).unwrap();
    assert_eq!(
        after,
        before.replace(FIRST, "").replace(SECOND, "<w:p/><w:p/>")
    );
}

#[test]
fn refuses_new_xml_that_parses_alone_but_not_in_its_part() {
    let original = docx();
    // The deepest element of the original is at depth 8 (w:document/w:body/w:tbl/w:tr/w:tc/
    // w:p/w:r/w:t), and the new XML is 9 deep alone and 11 deep in its place.
    let mut limits = EditLimits::default();
    limits.package.xml.max_depth = 10;
    let deep = format!("{}{}", "<w:p>".repeat(9), "</w:p>".repeat(9));
    let operations = [body("w:document/w:body/w:p[2]", SECOND, &deep)];
    assert_eq!(
        apply(&original, &operations, &limits),
        Err(EditError {
            edit: Some(0),
            fault: patch_fault(PatchFault::PartBroken(XmlError::TooDeep))
        })
    );
}

#[test]
fn warns_that_an_operation_on_a_signed_package_breaks_its_signature() {
    let original = testing::docx(BODY)
        .part("_xmlsignatures/sig1.xml", "<Signature/>")
        .zip()
        .unwrap();
    let edited = apply(
        &original,
        &[body("w:document/w:body/w:p[2]", SECOND, "")],
        &EditLimits::default(),
    )
    .unwrap();
    let warnings: Vec<&Warning> = edited.warnings.iter().map(|(warning, _)| warning).collect();
    assert_eq!(warnings, [&Warning::SignatureBroken]);
}

#[test]
fn reads_a_path_with_a_slash_and_a_bracket_in_a_quoted_value() {
    for text in [
        "w:styles/w:style[@w:styleId='a/b]c']/w:name",
        "w:document//w:tbl//w:p[2]/@w:rsidR",
    ] {
        assert_eq!(text.parse::<Path>().unwrap().to_string(), text);
    }
}

#[test]
fn refuses_text_that_is_no_path() {
    let cases = [
        ("", PathError::Empty),
        ("/w:body", PathError::LeadingSlash),
        ("@w:val", PathError::NoElement),
        ("text()", PathError::NoElement),
        ("w:body///w:p", PathError::Name { step: 2 }),
        ("w:body//", PathError::Name { step: 2 }),
        ("w:body//@w:val", PathError::Name { step: 2 }),
        ("w:body/w:p[0]", PathError::Zero { step: 2 }),
        ("w:p[x]", PathError::Test { step: 1 }),
        ("w:p[@w:a='b\"]", PathError::Test { step: 1 }),
        ("w:p/@w:a/w:r", PathError::NotLast { step: 2 }),
    ];
    for (text, error) in cases {
        assert_eq!(text.parse::<Path>(), Err(error), "{text}");
    }
}

#[cfg(feature = "json")]
mod json {
    use f_office_paint::ImageFormat;
    use f_office_units::Length;
    use serde_json::Value;

    use super::super::json::{EntryFault, FIELDS, Field, FieldType};
    use super::super::{
        EditLimits, ImageError, ListContext, ListError, NewRelationship, list_schema, parse,
    };
    use super::*;

    /// The fault of the first entry of `json`, read with `context`.
    fn entry_with(json: &str, context: &ListContext<'_>) -> EntryFault {
        match parse(json.as_bytes(), &EditLimits::default(), context) {
            Err(ListError::Entry { index: 0, fault }) => fault,
            other => panic!("{other:?}"),
        }
    }

    /// The fault of the first entry of `json`, read without a context.
    fn entry(json: &str) -> EntryFault {
        entry_with(json, &ListContext::default())
    }

    #[test]
    fn reads_operations_on_nodes_ranges_and_parts_from_json() {
        let list = r#"[
            {"op": "remove", "at": "w:document/w:body/w:p[2]", "expect": "<w:p/>"},
            {"op": "replace", "at": "p2", "text": "30 days", "value": "45 days"},
            {"op": "add", "at": "t1/r1/c1/p1", "pos": "after", "value": "<w:p/>"},
            {"op": "replace", "part": "word/styles.xml", "at": "w:styles/w:style[@w:styleId='Quote']/w:name/@w:val", "value": "Quote 2"},
            {"op": "add", "part": "word/header1.xml", "value": "<w:hdr/>", "rel": {"from": "word/document.xml", "id": "rIdH1"}}
        ]"#;
        let operations = parse(
            list.as_bytes(),
            &EditLimits::default(),
            &ListContext::default(),
        )
        .unwrap()
        .operations;
        assert_eq!(
            operations[0],
            body("w:document/w:body/w:p[2]", "<w:p/>", "")
        );
        let mut text = Operation::new(Verb::Replace);
        text.at = Some(target("p2"));
        text.text = Some("30 days".to_owned());
        text.payload = Some(Payload::Value("45 days".to_owned()));
        assert_eq!(operations[1], text);
        assert_eq!(
            (&operations[2].at, operations[2].pos),
            (&Some(target("t1/r1/c1/p1")), Some(Position::After))
        );
        assert!(matches!(operations[3].at, Some(At::Path(_))));
        assert_eq!(
            (&operations[4].at, &operations[4].rel),
            (
                &None,
                &Some(NewRelationship::new(
                    "word/document.xml".to_owned(),
                    "rIdH1".to_owned()
                ))
            )
        );
    }

    #[test]
    fn refuses_what_is_no_operation() {
        let cases = [
            ("[1]", EntryFault::NotAnObject { field: None }),
            (r#"[{"at": "p1"}]"#, EntryFault::NoOperation),
            (
                r#"[{"op": "move"}]"#,
                EntryFault::UnknownOperation("move".to_owned()),
            ),
            (
                r#"[{"op": "add", "at": "p1", "pos": "inside"}]"#,
                EntryFault::Position("inside".to_owned()),
            ),
            (
                r#"[{"op": "add", "at": "p1", "value": "a", "comment": {"value": "b"}}]"#,
                EntryFault::TwoPayloads,
            ),
            (
                r#"[{"op": "remove", "at": "/w:body"}]"#,
                EntryFault::Path(PathError::LeadingSlash),
            ),
            (
                r#"[{"op": "remove", "at": "p1", "expected": ""}]"#,
                EntryFault::UnknownField {
                    object: None,
                    field: "expected".to_owned(),
                },
            ),
            (
                r#"[{"op": "add", "at": "p1", "comment": {"value": "a", "text": "b"}}]"#,
                EntryFault::UnknownField {
                    object: Some("comment"),
                    field: "text".to_owned(),
                },
            ),
            (
                r#"[{"op": "add", "at": "p1", "comment": "a"}]"#,
                EntryFault::NotAnObject {
                    field: Some("comment"),
                },
            ),
            (
                r#"[{"op": "add", "at": "p1", "value": 1}]"#,
                EntryFault::Field {
                    object: None,
                    field: "value",
                },
            ),
        ];
        for (json, fault) in cases {
            assert_eq!(entry(json), fault, "{json}");
        }
        assert!(matches!(
            entry(r#"[{"op": "remove", "at": "p0"}]"#),
            EntryFault::Address(_)
        ));
    }

    #[test]
    fn refuses_lists_that_are_no_list_or_beyond_the_limit() {
        let limits = EditLimits::default();
        assert_eq!(
            parse(b"{}", &limits, &ListContext::default()),
            Err(ListError::NotAList)
        );
        assert!(matches!(
            parse(b"[", &limits, &ListContext::default()),
            Err(ListError::Json(_))
        ));
        let mut small = EditLimits::default();
        small.max_list_bytes = 4;
        assert_eq!(
            parse(b"[{}, {}]", &small, &ListContext::default()),
            Err(ListError::TooLarge { limit: 4 })
        );
    }

    #[test]
    fn reads_comments_pictures_and_files_from_json() {
        let list = r#"[
            {"op": "add", "at": "p2", "text": "30 days", "comment": {"value": "Check."}},
            {"op": "add", "at": "p3", "comment": {"author": "Reviewer", "initials": "R", "date": "2026-12-04T10:00:00Z", "value": "Fine."}},
            {"op": "add", "at": "p1", "pos": "after", "inline": {"file": "chart.png", "descr": "A chart", "cx": "2in"}},
            {"op": "add", "part": "word/media/logo.png", "file": "chart.png"}
        ]"#;
        let png = png_file(192, 96);
        let read = |path: &str| {
            assert_eq!(path, "chart.png");
            Ok(png.clone())
        };
        let context = ListContext {
            author: Some("Editor"),
            date: None,
            read_file: &read,
        };
        let operations = parse(list.as_bytes(), &EditLimits::default(), &context)
            .unwrap()
            .operations;
        assert_eq!(
            operations[0].payload,
            Some(Payload::Comment(Comment::new(
                "Editor".to_owned(),
                "Check.".to_owned()
            )))
        );
        let mut reviewed = Comment::new("Reviewer".to_owned(), "Fine.".to_owned());
        reviewed.initials = Some("R".to_owned());
        reviewed.date = Some("2026-12-04T10:00:00Z".to_owned());
        assert_eq!(operations[1].payload, Some(Payload::Comment(reviewed)));
        let Some(Payload::Inline(Inline {
            file,
            descr,
            cx,
            cy,
            ..
        })) = &operations[2].payload
        else {
            panic!("{:?}", operations[2]);
        };
        assert_eq!((descr.as_str(), file.data()), ("A chart", png.as_slice()));
        assert_eq!((*cx, *cy), (Length::from_emus(2 * 914_400), None));
        assert_eq!(operations[3].payload, Some(Payload::File(png.clone())));
    }

    #[test]
    fn refuses_comments_without_an_author_and_files_that_do_not_read() {
        assert_eq!(
            entry(r#"[{"op": "add", "at": "p1", "comment": {"value": "a"}}]"#),
            EntryFault::NoAuthor
        );
        assert_eq!(
            entry(
                r#"[{"op": "add", "at": "p1", "pos": "after", "inline": {"file": "a.png", "descr": "a", "cx": "12px"}}]"#
            ),
            EntryFault::Length("cx")
        );
        assert!(matches!(
            entry(
                r#"[{"op": "add", "at": "p1", "pos": "after", "inline": {"file": "a.png", "descr": "a"}}]"#
            ),
            EntryFault::File {
                field: "inline.file",
                ..
            }
        ));
        assert_eq!(
            entry(r#"[{"op": "add", "at": "p1", "pos": "after", "inline": {"file": "a.png"}}]"#),
            EntryFault::Field {
                object: Some("inline"),
                field: "descr"
            }
        );
        let large = |_: &str| Ok(vec![0; 3]);
        let mut small = EditLimits::default();
        small.max_file_bytes = 2;
        assert_eq!(
            parse(
                br#"[{"op": "add", "part": "word/media/a.bin", "file": "a.bin"}]"#,
                &small,
                &ListContext {
                    author: None,
                    date: None,
                    read_file: &large,
                }
            ),
            Err(ListError::Entry {
                index: 0,
                fault: EntryFault::FileTooLarge { limit: 2 }
            })
        );
    }

    #[test]
    fn refuses_a_picture_file_by_its_first_bytes() {
        let bmp = |_: &str| Ok(b"BM........".to_vec());
        let context = ListContext {
            author: None,
            date: None,
            read_file: &bmp,
        };
        assert_eq!(
            entry_with(
                r#"[{"op": "add", "at": "p1", "pos": "after", "inline": {"file": "a.bmp", "descr": "a"}}]"#,
                &context
            ),
            EntryFault::Image(ImageError::Format(ImageFormat::Bmp))
        );
    }

    /// An edit list in which each field of the table, and of each object in it, stands in at
    /// least one entry, and each entry has one payload at most.
    const EVERY_FIELD: &str = r#"[
        {"op": "replace", "part": "word/document.xml", "at": "p2", "text": "30 days", "value": "45 days"},
        {"op": "remove", "at": "w:document/w:body/w:p[2]", "expect": "<w:p/>"},
        {"op": "add", "at": "p2", "pos": "after", "inline": {"file": "chart.png", "descr": "A chart", "cx": "8cm", "cy": "4cm"}},
        {"op": "add", "at": "p2", "text": "45 days", "comment": {"author": "Reviewer", "initials": "R", "date": "2026-12-04T10:00:00Z", "value": "Check."}},
        {"op": "replace", "at": "comment:0", "resolved": true},
        {"op": "add", "part": "word/media/logo.png", "file": "chart.png", "rel": {"from": "word/document.xml", "id": "rIdLogo"}}
    ]"#;

    /// The keywords of JSON Schema that the edit list's schema uses, which [`matches_schema`]
    /// reads.
    const KEYWORDS: [&str; 10] = [
        "$schema",
        "title",
        "description",
        "type",
        "items",
        "enum",
        "properties",
        "required",
        "additionalProperties",
        "oneOf",
    ];

    /// Whether `value` matches `schema`, which uses only the keywords of [`KEYWORDS`].
    fn matches_schema(value: &Value, schema: &Value) -> bool {
        let schema = schema.as_object().unwrap();
        for keyword in schema.keys() {
            assert!(KEYWORDS.contains(&keyword.as_str()), "{keyword}");
        }
        if let Some(one_of) = schema.get("oneOf") {
            return one_of
                .as_array()
                .unwrap()
                .iter()
                .filter(|variant| matches_schema(value, variant))
                .count()
                == 1;
        }
        if schema
            .get("enum")
            .is_some_and(|words| !words.as_array().unwrap().contains(value))
        {
            return false;
        }
        let typed = match schema.get("type").map(|kind| kind.as_str().unwrap()) {
            None => true,
            Some("string") => value.is_string(),
            Some("boolean") => value.is_boolean(),
            Some("array") => value.is_array(),
            Some("object") => value.is_object(),
            Some(other) => panic!("the type {other}"),
        };
        if !typed {
            return false;
        }
        if let Some(items) = schema.get("items")
            && !value
                .as_array()
                .unwrap()
                .iter()
                .all(|item| matches_schema(item, items))
        {
            return false;
        }
        let Some(properties) = schema.get("properties") else {
            return true;
        };
        let properties = properties.as_object().unwrap();
        let fields = value.as_object().unwrap();
        let required = schema.get("required").unwrap().as_array().unwrap();
        assert_eq!(
            schema.get("additionalProperties"),
            Some(&Value::Bool(false))
        );
        required
            .iter()
            .all(|name| fields.contains_key(name.as_str().unwrap()))
            && fields.iter().all(|(name, field)| {
                properties
                    .get(name)
                    .is_some_and(|it| matches_schema(field, it))
            })
    }

    /// The context of [`EVERY_FIELD`]: an author, and a PNG file for each file.
    fn with_context<T>(then: impl FnOnce(&ListContext<'_>) -> T) -> T {
        let png = png_file(192, 96);
        let read = |_: &str| Ok(png.clone());
        then(&ListContext {
            author: Some("Editor"),
            date: None,
            read_file: &read,
        })
    }

    /// Checks the schema of an object of `fields` against the table.
    fn check_object(fields: &[Field], schema: &Value) {
        let properties = schema["properties"].as_object().unwrap();
        assert_eq!(properties.len(), fields.len());
        let required: Vec<&str> = fields
            .iter()
            .filter(|field| field.required)
            .map(|field| field.name)
            .collect();
        assert_eq!(schema["required"], serde_json::json!(required));
        assert_eq!(schema["additionalProperties"], Value::Bool(false));
        for field in fields {
            check_field(field, &properties[field.name]);
        }
    }

    /// Checks the schema `property` of the field `field` against the table.
    fn check_field(field: &Field, property: &Value) {
        assert!(!field.meaning.is_empty(), "{}", field.name);
        assert_eq!(property["description"], field.meaning, "{}", field.name);
        match field.value {
            FieldType::Text => assert_eq!(property["type"], "string", "{}", field.name),
            FieldType::Bool => assert_eq!(property["type"], "boolean", "{}", field.name),
            FieldType::Word(words) => {
                assert_eq!(property["enum"], serde_json::json!(words), "{}", field.name);
            }
            FieldType::Object(inner) => {
                assert_eq!(property["type"], "object", "{}", field.name);
                check_object(inner, property);
            }
        }
    }

    /// The names of the fields of `fields`, and of the objects in them as `object.field`.
    fn field_names(fields: &[Field], object: Option<&str>) -> Vec<String> {
        fields
            .iter()
            .flat_map(|field| {
                let name = object.map_or_else(
                    || field.name.to_owned(),
                    |object| format!("{object}.{}", field.name),
                );
                let inner = match field.value {
                    FieldType::Object(inner) => field_names(inner, Some(field.name)),
                    FieldType::Text | FieldType::Bool | FieldType::Word(_) => Vec::new(),
                };
                std::iter::once(name).chain(inner)
            })
            .collect()
    }

    #[test]
    fn the_schema_has_each_field_of_the_table() {
        let schema = list_schema();
        assert_eq!(
            schema["$schema"],
            "https://json-schema.org/draft/2020-12/schema"
        );
        let variants = schema["oneOf"].as_array().unwrap();
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[0]["type"], "array");
        assert_eq!(variants[1]["type"], "object");
        assert!(
            schema["description"]
                .as_str()
                .is_some_and(|it| !it.is_empty())
        );
        check_object(FIELDS, &variants[0]["items"]);
        let mut names = field_names(FIELDS, None);
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn a_list_with_every_field_parses_and_matches_the_schema() {
        let list: Value = serde_json::from_str(EVERY_FIELD).unwrap();
        let entries = list.as_array().unwrap();
        for name in field_names(FIELDS, None) {
            let has = entries.iter().any(|entry| {
                let mut value = Some(entry);
                for step in name.split('.') {
                    value = value.and_then(|it| it.get(step));
                }
                value.is_some()
            });
            assert!(has, "{name}");
        }
        let operations =
            with_context(|context| parse(EVERY_FIELD.as_bytes(), &EditLimits::default(), context))
                .unwrap()
                .operations;
        assert_eq!(operations.len(), entries.len());
        assert!(matches_schema(&list, &list_schema()));
    }

    #[test]
    fn the_parser_and_the_schema_refuse_and_take_the_same_entries() {
        let list: Value = serde_json::from_str(EVERY_FIELD).unwrap();
        let schema = list_schema();
        for entry in list.as_array().unwrap() {
            check_changes(&schema, entry, &[], FIELDS);
        }
    }

    /// Whether the parser and `schema` take the list of the one entry `entry`.
    fn both(schema: &Value, entry: Value) -> (bool, bool) {
        let list = Value::Array(vec![entry]);
        let parsed = with_context(|context| {
            parse(
                &serde_json::to_vec(&list).unwrap(),
                &EditLimits::default(),
                context,
            )
        });
        (parsed.is_ok(), matches_schema(&list, schema))
    }

    /// The value at `place` of `value`, a list of field names.
    fn at_place<'v>(value: &'v mut Value, place: &[&str]) -> &'v mut Value {
        place.iter().fold(value, |value, step| &mut value[*step])
    }

    /// Checks that the parser and `schema` refuse and take the same changes of the object at
    /// `place` of `entry`, whose fields are `fields`: without each field, with a number for
    /// it, and with one more field.
    fn check_changes(schema: &Value, entry: &Value, place: &[&str], fields: &[Field]) {
        let object = place.iter().fold(entry, |value, step| &value[*step]);
        for (name, value) in object.as_object().unwrap() {
            let inner_place = [place, &[name.as_str()]].concat();
            let label = inner_place.join(".");
            let field = fields.iter().find(|field| field.name == name).unwrap();
            let mut without = entry.clone();
            at_place(&mut without, place)
                .as_object_mut()
                .unwrap()
                .remove(name);
            let kept = !field.required;
            assert_eq!(both(schema, without), (kept, kept), "{label}");
            let mut number = entry.clone();
            *at_place(&mut number, &inner_place) = Value::from(1);
            assert_eq!(both(schema, number), (false, false), "{label}");
            if value.is_object() {
                let FieldType::Object(inner) = field.value else {
                    panic!("{label}");
                };
                check_changes(schema, entry, &inner_place, inner);
            }
        }
        let mut other = entry.clone();
        at_place(&mut other, place)["other"] = Value::from("a");
        assert_eq!(both(schema, other), (false, false), "{place:?} and other");
    }

    #[test]
    fn names_the_verbs_in_its_messages() {
        assert_eq!(
            EntryFault::NoOperation.to_string(),
            "the edit has no \"op\" text: give one of add, replace, remove, accept, reject"
        );
        assert_eq!(
            EntryFault::UnknownOperation("move".to_owned()).to_string(),
            "move is not a verb: give one of add, replace, remove, accept, reject"
        );
    }
}

/// The text blocks of the layout of `docx`.
fn blocks_of(docx: &[u8]) -> Vec<TextBlock> {
    Document::open(docx, &carlito(), &Options::base())
        .unwrap()
        .value
        .text_blocks()
        .to_vec()
}

/// The texts of the paragraphs of `blocks`.
fn texts(blocks: &[TextBlock]) -> Vec<String> {
    blocks
        .iter()
        .filter_map(|block| match &block.kind {
            TextBlockKind::Paragraph { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// A PNG file of `width` by `height` pixels without a resolution.
fn png_file(width: u32, height: u32) -> Vec<u8> {
    let mut png = Vec::new();
    image::RgbImage::new(width, height)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png
}

/// A replace of the range `text` of the paragraph at `address` with `value`.
fn replace_text(address: &str, text: &str, value: &str) -> Operation {
    let mut operation = Operation::new(Verb::Replace);
    operation.at = Some(target(address));
    operation.text = Some(text.to_owned());
    operation.payload = Some(Payload::Value(value.to_owned()));
    operation
}

#[test]
fn changes_ranges_of_text_with_an_operation_on_another_part_and_gives_the_blocks_to_check() {
    let original = docx();
    let blocks = blocks_of(&original);
    let operations = [
        replace(
            "word/styles.xml",
            "w:styles/w:docDefaults/w:pPrDefault",
            "<w:pPrDefault/>",
            "<w:pPrDefault/>",
        ),
        replace_text("t1/r1/c1/p1", "cell", "box"),
        replace_text("p2", "two", "2"),
    ];
    let edited = super::apply(
        &original,
        &blocks,
        &operations,
        Target::default(),
        &super::EditOptions::default(),
    )
    .unwrap();
    let after = blocks_of(&edited.value.docx);
    assert_eq!(texts(&after), ["one", "box", "2 "]);
    let expected = edited.value.expected.unwrap();
    assert_eq!(expected.compare(&after), Ok(()));
    assert!(expected.compare(&blocks).is_err());
}

#[test]
fn an_operation_on_the_main_part_as_xml_leaves_the_blocks_unchecked() {
    let original = docx();
    let blocks = blocks_of(&original);
    let mut before = Operation::new(Verb::Add);
    before.at = Some(target("p2"));
    before.pos = Some(Position::Before);
    before.payload = Some(Payload::Value(
        "<w:p><w:r><w:t>before</w:t></w:r></w:p>".to_owned(),
    ));
    let operations = [before, replace_text("p1", "one", "1")];
    let edited = super::apply(
        &original,
        &blocks,
        &operations,
        Target::default(),
        &super::EditOptions::default(),
    )
    .unwrap();
    assert_eq!(edited.value.expected, None);
    assert_eq!(
        texts(&blocks_of(&edited.value.docx)),
        ["1", "cell", "before", "two "]
    );
}

#[test]
fn refuses_a_range_of_text_inside_an_element_that_another_operation_replaces() {
    let original = docx();
    let blocks = blocks_of(&original);
    let operations = [
        body("w:document/w:body/w:p[2]", SECOND, "<w:p/>"),
        replace_text("p2", "two", "2"),
    ];
    let EditError { edit, fault } = super::apply(
        &original,
        &blocks,
        &operations,
        Target::default(),
        &super::EditOptions::default(),
    )
    .unwrap_err();
    assert_eq!(
        (edit, fault),
        (Some(1), patch_fault(PatchFault::Overlap { other: 0 }))
    );
    let EditError { edit, fault } = super::apply(
        &original,
        &[],
        &operations[1..],
        Target::default(),
        &super::EditOptions::default(),
    )
    .unwrap_err();
    assert_eq!(edit, Some(0));
    assert!(
        matches!(fault, EditFault::Patch(PatchFault::NoBlock(_))),
        "{fault:?}"
    );
}

#[test]
fn refuses_an_address_of_a_header_a_note_or_a_text_box() {
    let original = docx();
    let blocks = blocks_of(&original);
    for at in ["h1/p1", "n2/p1", "p1/b1/p1"] {
        let mut operation = Operation::new(Verb::Remove);
        operation.at = Some(At::Address(at.parse().unwrap()));
        operation.expect = Some("<w:p/>".to_owned());
        let EditError { fault, .. } = super::apply(
            &original,
            &blocks,
            &[operation],
            Target::default(),
            &super::EditOptions::default(),
        )
        .unwrap_err();
        let EditFault::Patch(PatchFault::OutsideBody(refused)) = &fault else {
            panic!("{at}: {fault:?}");
        };
        assert_eq!(refused.to_string(), at);
        assert!(
            fault.to_string().contains("give its part and a path"),
            "{fault}"
        );
    }
}

#[test]
fn adds_a_comment_and_a_picture_with_the_parts_that_they_change_and_add() {
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>"#;
    let original = testing::docx(BODY)
        .plain_styles()
        .part("[Content_Types].xml", types)
        .zip()
        .unwrap();
    let blocks = blocks_of(&original);
    let image = super::image_file(png_file(192, 96), &EditLimits::default()).unwrap();
    let mut comment = Operation::new(Verb::Add);
    comment.at = Some(target("p2"));
    comment.text = Some("two".to_owned());
    comment.payload = Some(Payload::Comment(Comment::new(
        "Ann".to_owned(),
        "Why?".to_owned(),
    )));
    let mut picture = Operation::new(Verb::Add);
    picture.at = Some(target("p1"));
    picture.pos = Some(Position::After);
    picture.payload = Some(Payload::Inline(Inline::new(image, "A chart".to_owned())));
    let edited = super::apply(
        &original,
        &blocks,
        &[comment, picture],
        Target::default(),
        &super::EditOptions::default(),
    )
    .unwrap();
    let after = blocks_of(&edited.value.docx);
    assert_eq!(texts(&after), ["one", "{PICTURE}", "cell", "two "]);
    assert_eq!(edited.value.expected.unwrap().compare(&after), Ok(()));
    let package = Package::open(&edited.value.docx, &Limits::default()).unwrap();
    let mut names: Vec<&str> = package.part_names().collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/_rels/document.xml.rels",
            "word/comments.xml",
            "word/commentsExtended.xml",
            "word/document.xml",
            "word/media/image1.png",
            "word/styles.xml"
        ]
    );
    assert_eq!(
        package.part("word/media/image1.png"),
        Some(png_file(192, 96).as_slice())
    );
    assert_eq!(
        package.part("word/styles.xml"),
        Some(part(&original, "word/styles.xml").as_slice())
    );
    let comments = String::from_utf8(part(&edited.value.docx, "word/comments.xml")).unwrap();
    assert!(comments.contains(r#"w:author="Ann""#), "{comments}");
}

#[test]
fn says_that_the_note_of_a_removed_reference_stays() {
    let noted = r#"<w:p><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;
    let original = testing::docx(&format!("{noted}<w:p><w:r><w:t>end</w:t></w:r></w:p>"))
        .plain_styles()
        .zip()
        .unwrap();
    let edited = apply(
        &original,
        &[body("w:document/w:body/w:p[1]", noted, "")],
        &EditLimits::default(),
    )
    .unwrap();
    let warnings: Vec<&Warning> = edited.warnings.iter().map(|(warning, _)| warning).collect();
    assert_eq!(warnings, [&Warning::NoteKept]);
    assert_eq!(Warning::NoteKept.kind(), "note-kept");
}

/// A paragraph with the reference of the comment 9, which no comments part holds: an error of
/// the package check.
const DANGLING: &str = r#"<w:p><w:r><w:commentReference w:id="9"/></w:r></w:p>"#;

#[test]
fn refuses_a_list_that_adds_an_error_of_the_package_check_but_not_one_that_adds_a_warning() {
    let original = docx();
    let (edit, fault) = fault(
        &original,
        &[body("w:document/w:body/w:p[2]", SECOND, DANGLING)],
    );
    assert_eq!(edit, None);
    let EditFault::AddsErrors(findings) = &fault else {
        panic!("{fault:?}");
    };
    let kinds: Vec<(&str, &str)> = findings
        .iter()
        .map(|finding| (finding.kind.name(), finding.part.as_str()))
        .collect();
    assert_eq!(kinds, [("no-such-comment", "word/document.xml")]);
    let message = fault.to_string();
    assert!(
        message.starts_with(
            "the edits add errors that the package check finds: error[no-such-comment] word/document.xml w:document/w:body/w:p[2]/w:r/w:commentReference: "
        ) && message.ends_with(": change the operations so that they add none"),
        "{message}"
    );
    let styled = r#"<w:p><w:pPr><w:pStyle w:val="Missing"/></w:pPr></w:p>"#;
    let made = apply(
        &original,
        &[body("w:document/w:body/w:p[2]", SECOND, styled)],
        &EditLimits::default(),
    );
    assert!(made.is_ok(), "{made:?}");
}

#[test]
fn refuses_a_list_that_adds_a_fault_of_the_schemas() {
    // Word does not open a file whose justification has a value that its type lacks.
    let original = docx();
    let unknown = r#"<w:p><w:pPr><w:jc w:val="middle"/></w:pPr></w:p>"#;
    let (edit, fault) = fault(
        &original,
        &[body("w:document/w:body/w:p[2]", SECOND, unknown)],
    );
    assert_eq!(edit, None);
    let EditFault::AddsErrors(findings) = &fault else {
        panic!("{fault:?}");
    };
    let found: Vec<(&str, Option<&str>, Option<&str>)> = (findings.iter())
        .map(|f| (f.kind.name(), f.path.as_deref(), f.subject.as_deref()))
        .collect();
    let path = Some("w:document/w:body/w:p[2]/w:pPr/w:jc");
    assert_eq!(found, [("value-invalid", path, Some("w:jc/@w:val"))]);
}

#[test]
fn refuses_a_list_whose_raw_edit_and_new_picture_both_add_a_content_type_of_its_extension() {
    // Word does not open a file whose content types give the extension png two defaults: the
    // raw edit adds one, and the picture adds one, since the file before the list has none.
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>"#;
    let original = testing::docx(BODY)
        .plain_styles()
        .part("[Content_Types].xml", types)
        .zip()
        .unwrap();
    let mut default = Operation::new(Verb::Add);
    default.part = Some("[Content_Types].xml".to_owned());
    default.at = Some(target("Types/Default[2]"));
    default.pos = Some(Position::After);
    default.payload = Some(Payload::Value(
        r#"<Default xmlns="http://schemas.openxmlformats.org/package/2006/content-types" Extension="png" ContentType="image/png"/>"#.to_owned(),
    ));
    let image = super::image_file(png_file(8, 8), &EditLimits::default()).unwrap();
    let mut picture = Operation::new(Verb::Add);
    picture.at = Some(target("p1"));
    picture.pos = Some(Position::After);
    picture.payload = Some(Payload::Inline(Inline::new(image, "A seal".to_owned())));
    let blocks = blocks_of(&original);
    let EditError { edit, fault } = super::apply(
        &original,
        &blocks,
        &[default, picture],
        Target::default(),
        &super::EditOptions::default(),
    )
    .unwrap_err();
    assert_eq!(edit, None);
    let EditFault::AddsErrors(findings) = &fault else {
        panic!("{fault:?}");
    };
    let found: Vec<(&str, &str, Option<&str>)> = (findings.iter())
        .map(|f| (f.kind.name(), f.part.as_str(), f.path.as_deref()))
        .collect();
    assert_eq!(
        found,
        [(
            "duplicate-content-type",
            "[Content_Types].xml",
            Some("Types/Default[4]")
        )]
    );
}

#[test]
fn makes_a_list_that_adds_only_a_fault_that_files_which_word_opens_have() {
    // Files that Word opens and prints have `w:pStyle` after another child of `w:pPr`, so that
    // fault is a warning, and an edit may add it.
    let original = docx();
    let misplaced = r#"<w:p><w:pPr><w:jc w:val="center"/><w:pStyle w:val="Normal"/></w:pPr></w:p>"#;
    let made = apply(
        &original,
        &[body("w:document/w:body/w:p[2]", SECOND, misplaced)],
        &EditLimits::default(),
    );
    assert!(made.is_ok(), "{made:?}");
}

#[test]
fn makes_a_list_in_a_file_with_an_old_error_when_it_adds_no_error_of_its_kind_and_part() {
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>"#;
    let original = testing::docx(&format!("{DANGLING}{BODY}"))
        .plain_styles()
        .part("[Content_Types].xml", types)
        .zip()
        .unwrap();
    let mut paragraph = Operation::new(Verb::Add);
    paragraph.at = Some(target("w:document/w:body/w:p[1]"));
    paragraph.pos = Some(Position::After);
    paragraph.payload = Some(Payload::Value(
        "<w:p><w:r><w:t>new</w:t></w:r></w:p>".to_owned(),
    ));
    let made = apply(&original, &[paragraph], &EditLimits::default());
    assert!(made.is_ok(), "{made:?}");
    // The comment adds the comments part, which changes the message of the old finding, from a
    // document without a comments part to a part without the comment, but not its kind or part.
    let mut comment = Operation::new(Verb::Add);
    comment.at = Some(target("p2"));
    comment.payload = Some(Payload::Comment(Comment::new(
        "Ann".to_owned(),
        "Why?".to_owned(),
    )));
    let made = super::apply(
        &original,
        &blocks_of(&original),
        &[comment],
        Target::default(),
        &super::EditOptions::default(),
    );
    assert!(made.is_ok(), "{made:?}");
}

fn complex_field_xml(instr: &str, cached: &str, rpr: &str, lock: &str) -> String {
    format!(
        concat!(
            r#"<w:r><w:fldChar w:fldCharType="begin"{lock}/></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve"> {instr} </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r>{rpr}<w:t xml:space="preserve">{cached}</w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        ),
        lock = lock,
        instr = instr,
        rpr = rpr,
        cached = cached,
    )
}

fn field_refresh_sample_docx() -> Vec<u8> {
    let body = format!(
        concat!(
            r#"<w:tbl>"#,
            r#"<w:tr><w:tc><w:p><w:r><w:t>10</w:t></w:r></w:p></w:tc></w:tr>"#,
            r#"<w:tr><w:tc><w:p><w:r><w:t>20</w:t></w:r></w:p></w:tc></w:tr>"#,
            r#"<w:tr><w:tc><w:p>{total}</w:p></w:tc></w:tr>"#,
            r#"</w:tbl>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Locked: </w:t></w:r>{locked}</w:p>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Fig </w:t></w:r>{fig1}</w:p>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Fig </w:t></w:r>{fig2}</w:p>"#,
            r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Ch1</w:t></w:r></w:p>"#,
            r#"<w:p>{sec1}</w:p>"#,
            r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Ch2</w:t></w:r></w:p>"#,
            r#"<w:p>{sec2}</w:p>"#,
        ),
        total = complex_field_xml(
            r#"=SUM(ABOVE) \# "$#,##0.00""#,
            "$999.00",
            "<w:rPr><w:b/></w:rPr>",
            "",
        ),
        locked = complex_field_xml("=1+1", "STALE", "", r#" w:fldLock="true""#),
        fig1 = complex_field_xml("SEQ Fig", "9", "", ""),
        fig2 = complex_field_xml("SEQ Fig", "9", "", ""),
        sec1 = complex_field_xml(r"SEQ Sec \s 1", "9", "", ""),
        sec2 = complex_field_xml(r"SEQ Sec \s 1", "9", "", ""),
    );
    testing::docx(&body).plain_styles().zip().unwrap()
}

fn paragraph_texts(docx: &[u8]) -> Vec<String> {
    Document::open(docx, &carlito(), &Options::default())
        .unwrap()
        .value
        .text_blocks()
        .iter()
        .filter_map(|b| match &b.kind {
            TextBlockKind::Paragraph { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn assert_refreshed_xml(refreshed: &super::RefreshedFields, styles_before: &[u8]) {
    let r = refreshed.report;
    assert_eq!(
        (
            r.updated_formulas,
            r.updated_seq,
            r.updated_tocs,
            r.formula_cycles,
            r.formula_errors
        ),
        (1, 4, 0, 0, 0)
    );
    let pkg_after = Package::open(&refreshed.docx, &Limits::default()).unwrap();
    assert_eq!(pkg_after.part("word/styles.xml").unwrap(), styles_before);
    let main_xml = std::str::from_utf8(pkg_after.part("word/document.xml").unwrap()).unwrap();
    assert!(main_xml.contains(r#"<w:rPr><w:b/></w:rPr><w:t xml:space="preserve">$60.00</w:t>"#));
    assert!(main_xml.contains("STALE"));
}

fn assert_refreshed_texts(docx: &[u8]) {
    let after_texts = paragraph_texts(docx);
    assert!(after_texts.iter().any(|t| t.contains("$60.00")));
    assert!(after_texts.iter().any(|t| t == "Fig 1"));
    assert!(after_texts.iter().any(|t| t == "Fig 2"));
    assert_eq!(after_texts.iter().filter(|t| t.as_str() == "1").count(), 2);
}

#[test]
fn refresh_fields_updates_table_formulas_and_seq_preserving_formatting_and_purity() {
    let original = field_refresh_sample_docx();
    let opts = crate::Options::default();
    let fonts = carlito();

    // Read/render purity: Document::open keeps Word's cached values untouched.
    let before_texts = paragraph_texts(&original);
    assert!(before_texts.iter().any(|t| t.contains("$999.00")));
    assert!(before_texts.iter().any(|t| t.contains("STALE")));

    // Edit row 2 cell from 20 -> 50, then explicitly refresh fields.
    let edit_cell = body(
        "w:document/w:body/w:tbl[1]/w:tr[2]/w:tc[1]/w:p[1]/w:r[1]/w:t[1]",
        "<w:t>20</w:t>",
        "<w:t>50</w:t>",
    );
    let edited = apply(&original, &[edit_cell], &EditLimits::default()).unwrap();

    let pkg_before = Package::open(&edited.value, &Limits::default()).unwrap();
    let styles_before = pkg_before.part("word/styles.xml").unwrap().to_vec();

    let refreshed = crate::Document::refresh_fields(&edited.value, &fonts, &opts).unwrap();
    assert_refreshed_xml(&refreshed.value, &styles_before);
    assert_refreshed_texts(&refreshed.value.docx);

    // Second refresh is an exact no-op.
    let again = crate::Document::refresh_fields(&refreshed.value.docx, &fonts, &opts).unwrap();
    assert_eq!(again.value.report.total_updated(), 0);
    assert_eq!(again.value.docx, refreshed.value.docx);
}

fn toc_tof_sample_docx() -> Vec<u8> {
    let body = format!(
        concat!(
            // Multi-paragraph stale TOC (\o "1-2" \h \z \u)
            r#"<w:p>"#,
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve"> TOC \o "1-2" \h \z \u </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r><w:t>Old Heading</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
            // Single-paragraph stale TOF (\c "Figure" \h)
            r#"<w:p>{tof}</w:p>"#,
            // Page 1 heading + caption
            r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Introduction</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Figure </w:t></w:r>{fig1}<w:r><w:t xml:space="preserve">: Architecture</w:t></w:r></w:p>"#,
            // Page break -> Page 2 headings + caption
            r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Design</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:outlineLvl w:val="1"/></w:pPr><w:r><w:t>Details</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:outlineLvl w:val="2"/></w:pPr><w:r><w:t>Excluded Deep</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Figure </w:t></w:r>{fig2}<w:r><w:t xml:space="preserve">: Benchmarks</w:t></w:r></w:p>"#,
        ),
        tof = complex_field_xml(r#"TOC \c "Figure" \h"#, "Old Figure", "", ""),
        fig1 = complex_field_xml("SEQ Figure", "9", "", ""),
        fig2 = complex_field_xml("SEQ Figure", "9", "", ""),
    );
    testing::docx(&body).plain_styles().zip().unwrap()
}

fn assert_toc_tof_rebuilt(docx: &[u8]) {
    let pkg = Package::open(docx, &Limits::default()).unwrap();
    let xml = std::str::from_utf8(pkg.part("word/document.xml").unwrap()).unwrap();
    for forbidden in ["Old Heading", "Old Figure"] {
        assert!(!xml.contains(forbidden), "stale text kept: {forbidden}");
    }
    for required in [
        r#"w:pStyle w:val="TOC1""#,
        r#"w:pStyle w:val="TOC2""#,
        r#"w:pStyle w:val="TableofFigures""#,
        "PAGEREF _Toc",
    ] {
        assert!(xml.contains(required), "missing XML fragment: {required}");
    }

    let texts = paragraph_texts(docx);
    for expected in [
        "Introduction\t1",
        "Design\t2",
        "Details\t2",
        "Figure 1: Architecture\t1",
        "Figure 2: Benchmarks\t2",
    ] {
        assert!(
            texts.iter().any(|t| t == expected),
            "missing entry {expected:?} in {texts:?}"
        );
    }
    assert!(!texts.iter().any(|t| t.starts_with("Excluded Deep\t")));
}

#[test]
fn toc_and_tof_two_pass_rebuild_resolves_pages_and_converges() {
    let original = toc_tof_sample_docx();
    let opts = crate::Options::default();
    let fonts = carlito();

    // Default Document::open preserves stale cached TOC untouched.
    let before_texts = paragraph_texts(&original);
    assert!(before_texts.iter().any(|t| t == "Old Heading"));

    let refreshed = crate::Document::refresh_fields(&original, &fonts, &opts).unwrap();
    assert_eq!(refreshed.value.report.updated_seq, 2);
    assert_eq!(refreshed.value.report.updated_tocs, 2);
    assert_toc_tof_rebuilt(&refreshed.value.docx);

    // Second pass is an exact fixed-point no-op.
    let again = crate::Document::refresh_fields(&refreshed.value.docx, &fonts, &opts).unwrap();
    assert_eq!(again.value.report.total_updated(), 0);
    assert_eq!(again.value.docx, refreshed.value.docx);
}

#[test]
fn refresh_fields_without_fonts_keeps_toc_bytes_untouched() {
    let toc_xml = concat!(
        r#"<w:p>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> TOC \o "1-2" \h </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        r#"<w:r><w:t>Chapter One</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>2</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Chapter Two</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>3</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
    );
    let body = format!(
        concat!(
            "{toc}",
            r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Chapter Two</w:t></w:r></w:p>"#,
            r#"<w:p>{seq}</w:p>"#,
        ),
        toc = toc_xml,
        seq = complex_field_xml("SEQ Item", "99", "", ""),
    );
    let original = testing::docx(&body).plain_styles().zip().unwrap();

    let refreshed = super::refresh_fields(
        &original,
        crate::Target::default(),
        &super::RefreshFieldsOptions::default(),
    )
    .unwrap();
    assert_eq!(refreshed.value.report.updated_seq, 1);
    assert_eq!(refreshed.value.report.updated_tocs, 0);

    let pkg = Package::open(&refreshed.value.docx, &Limits::default()).unwrap();
    let main_xml = std::str::from_utf8(pkg.part("word/document.xml").unwrap()).unwrap();
    assert!(main_xml.contains(toc_xml), "TOC XML bytes were modified");
    assert!(!main_xml.contains("_Toc"), "unexpected _Toc bookmark added");
}

#[test]
fn refresh_fields_with_fonts_fails_on_layout_error_instead_of_writing_page_one() {
    let original = toc_tof_sample_docx();
    let mut bad_opts = crate::Options::default();
    bad_opts.configuration.target = None;
    let err = super::refresh_fields_with_fonts(&original, &carlito(), &bad_opts).unwrap_err();
    assert!(
        matches!(err.fault, EditFault::Layout(crate::Error::Configuration(_))),
        "expected EditFault::Layout(Configuration), got {err:?}"
    );
}

#[test]
fn toc_rebuild_supports_a_switch_and_t_only_switch() {
    let styles_inner = concat!(
        r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="CustomId"><w:name w:val="Custom Display"/></w:style>"#,
    );
    let body = format!(
        concat!(
            r#"<w:p>{tof_a}</w:p>"#,
            r#"<w:p>{toc_t}</w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Main Heading</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="CustomId"/></w:pPr><w:r><w:t>Custom Entry</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Figure </w:t></w:r>{fig}<w:r><w:t xml:space="preserve"> Architecture</w:t></w:r></w:p>"#,
        ),
        tof_a = complex_field_xml(r#"TOC \a "Figure" \h"#, "Stale TOF", "", ""),
        toc_t = complex_field_xml(r#"TOC \t "Custom Display,1" \h"#, "Stale T", "", ""),
        fig = complex_field_xml("SEQ Figure", "9", "", ""),
    );
    let docx = testing::docx(&body)
        .word_part("styles", "styles", "styles.xml", "styles", styles_inner)
        .zip()
        .unwrap();
    let refreshed =
        crate::Document::refresh_fields(&docx, &carlito(), &crate::Options::default()).unwrap();
    let texts = paragraph_texts(&refreshed.value.docx);
    assert!(texts.iter().any(|t| t == "Architecture\t1"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Custom Entry\t1"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.starts_with("Main Heading\t")));
    assert!(
        !texts
            .iter()
            .any(|t| t.starts_with("Figure 1") && t.contains('\t'))
    );
}

#[test]
fn toc_and_seq_respect_body_text_outline_level_nine_override() {
    let styles_inner = concat!(
        r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="BodyFromH1"><w:name w:val="Body From H1"/><w:basedOn w:val="Heading1"/><w:pPr><w:outlineLvl w:val="9"/></w:pPr></w:style>"#,
    );
    let body = format!(
        concat!(
            r#"<w:p>{toc}</w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Kept Heading</w:t></w:r></w:p>"#,
            r#"<w:p>{s1}</w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:outlineLvl w:val="9"/></w:pPr><w:r><w:t>Direct Body Text</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="BodyFromH1"/></w:pPr><w:r><w:t>Style Body Text</w:t></w:r></w:p>"#,
            r#"<w:p>{s2}</w:p>"#,
        ),
        toc = complex_field_xml(r#"TOC \o "1-3" \h"#, "Stale", "", ""),
        s1 = complex_field_xml(r"SEQ Sec \s 1", "0", "", ""),
        s2 = complex_field_xml(r"SEQ Sec \s 1", "0", "", ""),
    );
    let docx = testing::docx(&body)
        .word_part("styles", "styles", "styles.xml", "styles", styles_inner)
        .zip()
        .unwrap();
    let refreshed =
        crate::Document::refresh_fields(&docx, &carlito(), &crate::Options::default()).unwrap();
    let texts = paragraph_texts(&refreshed.value.docx);
    assert!(texts.iter().any(|t| t == "Kept Heading\t1"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.starts_with("Direct Body Text\t")));
    assert!(!texts.iter().any(|t| t.starts_with("Style Body Text\t")));
    // Neither outlineLvl=9 paragraph resets SEQ Sec \s 1, so s1=1 and s2=2.
    assert!(
        texts.iter().any(|t| t == "2"),
        "SEQ reset unexpectedly: {texts:?}"
    );
}

#[test]
fn toc_rebuild_uses_section_page_number_restarts_and_formats() {
    let body = format!(
        concat!(
            r#"<w:p>{toc}</w:p>"#,
            r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Preface</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:sectPr><w:pgNumType w:fmt="lowerRoman" w:start="1"/></w:sectPr></w:pPr></w:p>"#,
            r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>"#,
            r#"<w:sectPr><w:pgNumType w:fmt="decimal" w:start="5"/></w:sectPr>"#,
        ),
        toc = complex_field_xml(r#"TOC \o "1-2" \h"#, "Stale", "", ""),
    );
    let docx = testing::docx(&body).plain_styles().zip().unwrap();
    let refreshed =
        crate::Document::refresh_fields(&docx, &carlito(), &crate::Options::default()).unwrap();
    let texts = paragraph_texts(&refreshed.value.docx);
    assert!(texts.iter().any(|t| t == "Preface\ti"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Chapter One\t5"), "{texts:?}");
}

#[test]
fn toc_bookmarks_take_numbers_above_every_story_part_after_the_paragraph_properties() {
    let body = concat!(
        r#"<w:p>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> TOC \o "1-1" </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        r#"<w:r><w:t>Old</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Alpha</w:t></w:r></w:p>"#,
        r#"<w:p><w:bookmarkStart w:id="3" w:name="x"/><w:r><w:t>Body</w:t></w:r><w:bookmarkEnd w:id="3"/></w:p>"#,
    );
    let header = r#"<w:p><w:bookmarkStart w:id="40" w:name="h"/><w:bookmarkEnd w:id="40"/></w:p>"#;
    let original = testing::docx(body)
        .plain_styles()
        .word_part("rIdHeader", "header", "header1.xml", "hdr", header)
        .zip()
        .unwrap();

    let refreshed =
        crate::Document::refresh_fields(&original, &carlito(), &crate::Options::default()).unwrap();
    assert_eq!(refreshed.value.report.updated_tocs, 1);
    let pkg = Package::open(&refreshed.value.docx, &Limits::default()).unwrap();
    let xml = std::str::from_utf8(pkg.part("word/document.xml").unwrap()).unwrap();
    assert!(
        xml.contains(concat!(
            r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr>"#,
            r#"<w:bookmarkStart w:id="41" w:name="_Toc1000001"/>"#,
            r#"<w:r><w:t>Alpha</w:t></w:r><w:bookmarkEnd w:id="41"/></w:p>"#,
        )),
        "{xml}"
    );
    assert!(xml.contains("PAGEREF _Toc1000001"), "{xml}");
    assert!(!xml.contains("Old"), "{xml}");
    let before = Package::open(&original, &Limits::default()).unwrap();
    assert_eq!(
        pkg.part("word/header1.xml"),
        before.part("word/header1.xml"),
        "the refresh changed the header"
    );
}

#[test]
fn refresh_fields_and_toc_rebuild_work_on_strict_ooxml_package() {
    let w = "http://purl.oclc.org/ooxml/wordprocessingml/main";
    let main_xml = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<w:document xmlns:w="{w}"><w:body>"#,
            r#"<w:p>{toc}</w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Strict Heading</w:t></w:r></w:p>"#,
            r#"<w:p>{seq}</w:p>"#,
            r#"<w:sectPr/>"#,
            r#"</w:body></w:document>"#,
        ),
        w = w,
        toc = complex_field_xml(r#"TOC \o "1-2" \h"#, "Stale", "", ""),
        seq = complex_field_xml("SEQ Fig", "9", "", ""),
    );
    let styles_xml = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<w:styles xmlns:w="{w}">"#,
            r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#,
            r#"</w:styles>"#,
        ),
        w = w,
    );
    let docx = testing::package(main_xml)
        .relationship(testing::DOCUMENT, "styles", "styles", "styles.xml")
        .part("word/styles.xml", styles_xml)
        .zip()
        .unwrap();
    let refreshed =
        crate::Document::refresh_fields(&docx, &carlito(), &crate::Options::default()).unwrap();
    assert_eq!(refreshed.value.report.updated_seq, 1);
    assert_eq!(refreshed.value.report.updated_tocs, 1);
    let texts = paragraph_texts(&refreshed.value.docx);
    assert!(texts.iter().any(|t| t == "Strict Heading\t1"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "1"), "{texts:?}");
}

/// The name of the main document part.
const MAIN_PART: &str = "word/document.xml";

/// The body of the preservation tests: paragraphs whose text lies next to markup that a second
/// reader of the paragraph would lose or change. The first holds a bookmark, a comment's range
/// and reference, and a hidden run with theme fonts, East Asian and complex script fonts, a font
/// hint, a white highlight and three languages; the second a dot leader tab, an indent with both
/// a first line and a hanging value, a paragraph's section properties and a highlight of `none`;
/// the third a footnote reference and a column break; the fourth custom paragraph and run
/// formatting; the fifth explicit fonts of each script and a run direction; the sixth a tab
/// between two runs; the seventh, which no edit names, a bookmark around a hidden run.
const MARKED_BODY: &str = concat!(
    r#"<w:p><w:bookmarkStart w:id="0" w:name="_Toc9"/><w:commentRangeStart w:id="3"/>"#,
    r#"<w:r><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi" w:eastAsia="MS Mincho" w:cs="Tahoma" w:hint="eastAsia"/>"#,
    r#"<w:vanish/><w:highlight w:val="white"/><w:lang w:val="en-US" w:eastAsia="ja-JP" w:bidi="ar-SA"/></w:rPr>"#,
    r#"<w:t>OldTitle</w:t></w:r><w:commentRangeEnd w:id="3"/><w:r><w:commentReference w:id="3"/></w:r>"#,
    r#"<w:bookmarkEnd w:id="0"/></w:p>"#,
    r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:leader="dot" w:pos="9000"/></w:tabs>"#,
    r#"<w:ind w:firstLine="240" w:hanging="480"/><w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:pPr>"#,
    r#"<w:r><w:rPr><w:highlight w:val="none"/></w:rPr><w:t>OldSec</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t>OldNote</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr>"#,
    r#"<w:footnoteReference w:id="1"/></w:r><w:r><w:br w:type="column"/></w:r></w:p>"#,
    r#"<w:p><w:pPr><w:spacing w:before="120" w:after="240" w:line="276" w:lineRule="auto"/><w:jc w:val="both"/></w:pPr>"#,
    r#"<w:r><w:rPr><w:b/><w:i/><w:color w:val="C00000" w:themeColor="accent2"/><w:spacing w:val="10"/>"#,
    r#"<w:kern w:val="16"/><w:sz w:val="28"/><w:szCs w:val="28"/><w:u w:val="double"/></w:rPr>"#,
    r#"<w:t>Keep the rest</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:eastAsia="SimSun" w:cs="Arial"/><w:rtl w:val="0"/></w:rPr>"#,
    r#"<w:t>Plain</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t>Tail</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>Page</w:t></w:r></w:p>"#,
    r#"<w:p><w:bookmarkStart w:id="1" w:name="Kept"/><w:r><w:rPr><w:vanish/></w:rPr><w:t>Hidden</w:t></w:r>"#,
    r#"<w:bookmarkEnd w:id="1"/></w:p>"#,
);

/// An operation `verb` at `position` on the range `text` of the paragraph at `address`, with
/// the text `value` when it is not empty.
fn text_operation(
    verb: Verb,
    position: Option<Position>,
    address: &str,
    text: &str,
    value: &str,
) -> Operation {
    let mut operation = Operation::new(verb);
    operation.pos = position;
    operation.at = Some(target(address));
    operation.text = Some(text.to_owned());
    operation.payload = (!value.is_empty()).then(|| Payload::Value(value.to_owned()));
    operation
}

/// Asserts that `after` holds the same parts as `before`, each with the same bytes, except the
/// main document part.
fn assert_other_parts_kept(before: &[u8], after: &[u8]) {
    let open = |docx| Package::open(docx, &Limits::default()).unwrap();
    let (old, new) = (open(before), open(after));
    let names = |package: &Package| {
        let mut names: Vec<String> = package.part_names().map(str::to_owned).collect();
        names.sort();
        names
    };
    assert_eq!(names(&old), names(&new));
    for name in names(&old).iter().filter(|name| name.as_str() != MAIN_PART) {
        assert!(old.part(name) == new.part(name), "the part {name} changed");
    }
}

/// The bytes of `before` that `after` does not keep at its start or its end: the range of
/// `before` that an edit changed.
fn changed_range(before: &str, after: &str) -> std::ops::Range<usize> {
    let start = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(old, new)| old == new)
        .count();
    let same_end = before
        .bytes()
        .rev()
        .zip(after.bytes().rev())
        .take_while(|(old, new)| old == new)
        .count();
    let end = before.len().saturating_sub(same_end).max(start);
    start..end
}

/// Applies `operations` to `original` as one list and asserts that the new main document part
/// is the old one with each `w:t` element of `rewritten` written again, from its old to its new
/// bytes, that every other part keeps its bytes, and that the new file has the text blocks that
/// the edit expects.
fn assert_only_text_rewritten(
    original: &[u8],
    operations: &[Operation],
    rewritten: &[(&str, &str)],
) {
    let edited = super::apply(
        original,
        &blocks_of(original),
        operations,
        Target::default(),
        &super::EditOptions::default(),
    )
    .unwrap()
    .value;
    let mut expected = String::from_utf8(part(original, MAIN_PART)).unwrap();
    for (old, new) in rewritten {
        assert_eq!(expected.matches(old).count(), 1, "{old}");
        expected = expected.replacen(old, new, 1);
    }
    assert_eq!(
        String::from_utf8(part(&edited.docx, MAIN_PART)).unwrap(),
        expected,
        "{operations:?}"
    );
    assert_other_parts_kept(original, &edited.docx);
    let after = blocks_of(&edited.docx);
    assert_eq!(edited.expected.unwrap().compare(&after), Ok(()));
}

#[test]
fn text_edits_rewrite_only_their_text_and_keep_every_other_byte_of_the_file() {
    let original = testing::docx(MARKED_BODY).plain_styles().zip().unwrap();
    // Each edit writes again the one `w:t` element that holds its range, and nothing else,
    // alone and in one list with the others.
    let cases = [
        (
            text_operation(Verb::Replace, None, "p1", "OldTitle", "NewTitle"),
            ("<w:t>OldTitle</w:t>", "<w:t>NewTitle</w:t>"),
        ),
        (
            text_operation(Verb::Replace, None, "p2", "OldSec", "NewSec"),
            ("<w:t>OldSec</w:t>", "<w:t>NewSec</w:t>"),
        ),
        (
            text_operation(Verb::Replace, None, "p3", "OldNote", "NewNote"),
            ("<w:t>OldNote</w:t>", "<w:t>NewNote</w:t>"),
        ),
        (
            text_operation(Verb::Remove, None, "p4", "the ", ""),
            ("<w:t>Keep the rest</w:t>", "<w:t>Keep rest</w:t>"),
        ),
        (
            text_operation(Verb::Add, Some(Position::Before), "p5", "Plain", "Very "),
            ("<w:t>Plain</w:t>", "<w:t>Very Plain</w:t>"),
        ),
        (
            text_operation(Verb::Add, Some(Position::After), "p6", "Tail", " end"),
            ("<w:t>Tail</w:t>", "<w:t>Tail end</w:t>"),
        ),
    ];
    for (operation, rewritten) in &cases {
        assert_only_text_rewritten(&original, std::slice::from_ref(operation), &[*rewritten]);
    }
    let (operations, rewritten): (Vec<Operation>, Vec<(&str, &str)>) = cases.into_iter().unzip();
    assert_only_text_rewritten(&original, &operations, &rewritten);
}

#[test]
fn a_tracked_text_edit_changes_only_the_run_that_holds_its_range() {
    let original = testing::docx(MARKED_BODY).plain_styles().zip().unwrap();
    let mut track = super::TrackChanges::new("Reviewer".to_owned());
    track.date = Some("2026-12-15T10:00:00Z".to_owned());
    let mut options = super::EditOptions::default();
    options.track_changes = Some(track);
    let edited = super::apply(
        &original,
        &blocks_of(&original),
        &[text_operation(
            Verb::Replace,
            None,
            "p1",
            "OldTitle",
            "NewTitle",
        )],
        Target::default(),
        &options,
    )
    .unwrap()
    .value;

    let before = String::from_utf8(part(&original, MAIN_PART)).unwrap();
    let after = String::from_utf8(part(&edited.docx, MAIN_PART)).unwrap();
    let run_start = before.find("<w:r><w:rPr><w:rFonts").unwrap();
    let run_end = before.find("<w:commentRangeEnd").unwrap();
    let changed = changed_range(&before, &after);
    assert!(
        run_start <= changed.start && changed.end <= run_end,
        "the edit changed {changed:?}, outside the run at {run_start}..{run_end}"
    );
    // The deleted and the inserted run each keep the run's properties.
    let properties = before.get(run_start + "<w:r>".len()..).unwrap();
    let properties = &properties[..properties.find("</w:rPr>").unwrap() + "</w:rPr>".len()];
    assert_eq!(after.matches(properties).count(), 2, "{after}");
    assert_eq!(
        (
            after.matches("<w:del ").count(),
            after.matches("<w:ins ").count()
        ),
        (1, 1),
        "{after}"
    );
    assert_other_parts_kept(&original, &edited.docx);
}
