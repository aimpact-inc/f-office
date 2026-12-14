//! Tests of the package check: the findings of the layers, in order, with the severities that
//! each target's open outcomes give them.

use std::collections::BTreeMap;

use crate::configuration::Target;
use crate::profile::{OpenOutcome, OpenOutcomes};
use crate::testing::{
    Builder, CONTENT_TYPES, CONTENT_TYPES_PART, DOCUMENT, WordParts as _, docx, package,
};
use f_office_opc::Limits;

use super::{
    Finding, FindingKind, PackageCheck, PackageFindingKind, ReferenceFindingKind,
    SchemaFindingKind, Severity, severity,
};

/// A document whose paragraph has the style `style`, with a styles part that defines
/// `Heading1`, and the content types part when `typed`.
fn document(style: &str, typed: bool) -> Builder {
    let body = format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr></w:p>"#);
    let builder = docx(&body).word_part(
        "s",
        "styles",
        "styles.xml",
        "styles",
        r#"<w:style w:type="paragraph" w:styleId="Heading1"/>"#,
    );
    if typed {
        builder.part(CONTENT_TYPES_PART, CONTENT_TYPES)
    } else {
        builder
    }
}

/// The findings of the package check of `builder`'s package for `target`.
fn findings(builder: Builder, target: Target) -> Vec<Finding> {
    let check = PackageCheck::of(target).unwrap();
    check
        .check(&builder.zip().unwrap(), &Limits::default())
        .unwrap()
}

#[test]
fn a_valid_document_has_no_finding() {
    for target in Target::all() {
        assert_eq!(findings(document("Heading1", true), target), [], "{target}");
    }
}

#[test]
fn gives_the_findings_of_the_package_layer_then_those_of_the_reference_layer() {
    for target in Target::all() {
        let found = findings(document("Missing", false), target);
        let kinds: Vec<(FindingKind, Severity)> = (found.iter())
            .map(|finding| (finding.kind, finding.severity))
            .collect();
        assert_eq!(
            kinds,
            [
                (
                    FindingKind::Package(PackageFindingKind::ContentTypesMissing),
                    Severity::Error
                ),
                (
                    FindingKind::Reference(ReferenceFindingKind::NoSuchStyle),
                    Severity::Warning
                ),
            ],
            "{target}"
        );
        let style = found.last().unwrap();
        assert_eq!(style.part, DOCUMENT);
        assert_eq!(
            style.path.as_deref(),
            Some("w:document/w:body/w:p/w:pPr/w:pStyle")
        );
        assert_eq!(
            style.to_string(),
            format!(
                "warning[no-such-style] {DOCUMENT} w:document/w:body/w:p/w:pPr/w:pStyle: {}",
                style.message
            )
        );
        assert!(
            style.message.starts_with(
                "w:pStyle names the style Missing, which word/styles.xml does not define: "
            ),
            "{}",
            style.message
        );
    }
}

#[test]
fn gives_a_finding_the_outcome_of_its_subject_else_that_of_its_kind() {
    let outcomes = OpenOutcomes {
        kinds: BTreeMap::from([
            ("child-order".to_owned(), OpenOutcome::Opens),
            ("target-missing".to_owned(), OpenOutcome::Refuses),
        ]),
        subjects: BTreeMap::from([(
            "child-order".to_owned(),
            BTreeMap::from([("w:pPr/w:jc".to_owned(), OpenOutcome::Refuses)]),
        )]),
    };
    let order = FindingKind::Schema(SchemaFindingKind::ChildOrder);
    let missing = FindingKind::Package(PackageFindingKind::TargetMissing);
    let style = FindingKind::Reference(ReferenceFindingKind::NoSuchStyle);
    let cases = [
        (order, Some("w:pPr/w:jc"), Severity::Error),
        (order, Some("w:pPr/w:spacing"), Severity::Warning),
        (order, None, Severity::Warning),
        (missing, Some("thumbnail"), Severity::Error),
        (style, None, Severity::Error),
    ];
    for (kind, subject, expected) in cases {
        assert_eq!(
            severity(&outcomes, kind, subject),
            expected,
            "{kind:?} {subject:?}"
        );
    }
    assert_eq!(Severity::Warning.name(), "warning");
    assert_eq!(order.name(), "child-order");
}

#[test]
fn the_open_outcomes_of_each_target_name_kinds_of_the_check() {
    let package = [
        PackageFindingKind::ContentTypesMissing,
        PackageFindingKind::NotXml,
        PackageFindingKind::NoContentType,
        PackageFindingKind::DuplicateContentType,
        PackageFindingKind::NoMainDocument,
        PackageFindingKind::TargetMissing,
        PackageFindingKind::DuplicateRelationshipId,
        PackageFindingKind::TargetTypeMismatch,
    ]
    .map(FindingKind::Package);
    let schema = [
        SchemaFindingKind::ChildMissing,
        SchemaFindingKind::ChildOrder,
        SchemaFindingKind::ChildRepeated,
        SchemaFindingKind::ChildUnexpected,
        SchemaFindingKind::TextUnexpected,
        SchemaFindingKind::AttributeMissing,
        SchemaFindingKind::AttributeUnknown,
        SchemaFindingKind::ValueInvalid,
        SchemaFindingKind::NamespaceUnknown,
        SchemaFindingKind::PrefixUndeclared,
        SchemaFindingKind::AlternateContent,
    ]
    .map(FindingKind::Schema);
    let reference = [
        ReferenceFindingKind::NotXml,
        ReferenceFindingKind::NoSuchRelationship,
        ReferenceFindingKind::RelationshipTypeMismatch,
        ReferenceFindingKind::NoSuchComment,
        ReferenceFindingKind::CommentRangeUnpaired,
        ReferenceFindingKind::NoSuchNumbering,
        ReferenceFindingKind::NoSuchStyle,
        ReferenceFindingKind::DuplicateDrawingId,
        ReferenceFindingKind::DuplicateBookmarkId,
    ]
    .map(FindingKind::Reference);
    let names: Vec<&str> = (package.iter().chain(&schema).chain(&reference))
        .map(|kind| kind.name())
        .collect();
    for target in Target::all() {
        let outcomes = crate::profile::open_outcomes(target).unwrap();
        for kind in outcomes.kinds.keys().chain(outcomes.subjects.keys()) {
            assert!(names.contains(&kind.as_str()), "{target}: {kind}");
        }
    }
}

/// Run content that stands in a paragraph without a run is an unexpected child whose subject
/// names the paragraph and the content, so that a target's open outcomes can tell them apart.
#[test]
fn run_content_without_a_run_is_an_unexpected_child_of_its_own_subject() {
    for target in Target::all() {
        for content in ["br", "tab", "cr"] {
            let body = format!(
                "<w:p><w:r><w:t>One</w:t></w:r><w:{content}/><w:r><w:t>two</w:t></w:r></w:p>"
            );
            let builder = docx(&body).part(CONTENT_TYPES_PART, CONTENT_TYPES);
            let found: Vec<(FindingKind, Option<String>)> = (findings(builder, target).iter())
                .map(|finding| (finding.kind, finding.subject.clone()))
                .collect();
            assert_eq!(
                found,
                [(
                    FindingKind::Schema(SchemaFindingKind::ChildUnexpected),
                    Some(format!("w:p/w:{content}"))
                )],
                "{target} {content}"
            );
        }
    }
}

/// Word reads each Strict namespace as its Transitional twin, in a document of either form, also
/// where the two are mixed: the check reads an element of a Strict namespace in a Transitional
/// document as the same element in the Transitional namespace, and checks a Strict document as
/// the same document in the Transitional namespaces.
#[test]
fn reads_each_strict_namespace_as_its_transitional_twin() {
    let strict = "http://purl.oclc.org/ooxml/wordprocessingml/main";
    let mixed = format!(
        r#"<w:p><w:r><w:t>One</w:t></w:r><s:r xmlns:s="{strict}"><s:t>two</s:t></s:r></w:p>"#
    );
    let strict_document = |body: &str| {
        package(format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{strict}" w:conformance="strict"><w:body>{body}</w:body></w:document>"#
        ))
        .part(CONTENT_TYPES_PART, CONTENT_TYPES)
    };
    for target in Target::all() {
        let builder = docx(&mixed).part(CONTENT_TYPES_PART, CONTENT_TYPES);
        assert_eq!(findings(builder, target), [], "{target}");
        let valid = strict_document("<w:p><w:r><w:t>One</w:t></w:r></w:p>");
        assert_eq!(findings(valid, target), [], "{target}");
        let found: Vec<(FindingKind, Option<String>)> =
            (findings(strict_document("<w:p><w:cr/></w:p>"), target).iter())
                .map(|finding| (finding.kind, finding.subject.clone()))
                .collect();
        assert_eq!(
            found,
            [(
                FindingKind::Schema(SchemaFindingKind::ChildUnexpected),
                Some("w:p/w:cr".to_owned())
            )],
            "{target}"
        );
    }
}

#[test]
fn fails_on_bytes_that_are_no_package() {
    for target in Target::all() {
        let check = PackageCheck::of(target).unwrap();
        let failed = check.check(b"not a package", &Limits::default());
        assert!(failed.is_err(), "{target}: {failed:?}");
    }
}

fn nested_table_body(depth: usize) -> String {
    let mut inner = "<w:p><w:r><w:t>leaf</w:t></w:r></w:p>".to_owned();
    for _ in 0..depth {
        inner = format!(
            r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc>{inner}<w:p/></w:tc></w:tr></w:tbl>"#
        );
    }
    inner
}

#[test]
fn catches_xml_control_chars_page_size_ceiling_and_deep_table_nesting() {
    let target = Target::default();
    let ctrl_text =
        docx("<w:p><w:r><w:t>a&#x0B;b</w:t></w:r></w:p>").part(CONTENT_TYPES_PART, CONTENT_TYPES);
    let found = findings(ctrl_text, target);
    assert!(found.iter().any(|f| {
        f.kind == FindingKind::Schema(SchemaFindingKind::ValueInvalid)
            && f.subject.as_deref() == Some("xml:control-char")
            && f.severity == Severity::Error
    }));

    let ctrl_attr = docx(
        r#"<w:p><w:bookmarkStart w:id="1" w:name="bm&#x08;1"/><w:bookmarkEnd w:id="1"/></w:p>"#,
    )
    .part(CONTENT_TYPES_PART, CONTENT_TYPES);
    assert!(findings(ctrl_attr, target).iter().any(|f| {
        f.subject.as_deref() == Some("xml:control-char") && f.severity == Severity::Error
    }));

    let ok_size = docx(r#"<w:p/><w:sectPr><w:pgSz w:w="31680" w:h="31680"/></w:sectPr>"#)
        .part(CONTENT_TYPES_PART, CONTENT_TYPES);
    assert_eq!(findings(ok_size, target), []);

    let over_size = docx(r#"<w:p/><w:sectPr><w:pgSz w:w="31681" w:h="31681"/></w:sectPr>"#)
        .part(CONTENT_TYPES_PART, CONTENT_TYPES);
    let size_found = findings(over_size, target);
    assert_eq!(size_found.len(), 2);
    assert!(
        size_found
            .iter()
            .all(|f| f.kind == FindingKind::Schema(SchemaFindingKind::ValueInvalid))
    );

    let nest_ok = docx(&nested_table_body(20)).part(CONTENT_TYPES_PART, CONTENT_TYPES);
    assert_eq!(findings(nest_ok, target), []);

    let nest_over = docx(&nested_table_body(21)).part(CONTENT_TYPES_PART, CONTENT_TYPES);
    assert!(findings(nest_over, target).iter().any(|f| {
        f.kind == FindingKind::Schema(SchemaFindingKind::ChildUnexpected)
            && f.subject.as_deref() == Some("w:tbl/nesting")
            && f.severity == Severity::Error
    }));
}

#[test]
fn catches_missing_main_content_type_override_and_dangling_note_references() {
    let target = Target::default();
    let generic_ct = concat!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
        r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
        r#"<Default Extension="xml" ContentType="application/xml"/>"#,
        "</Types>",
    );
    let no_override = docx("<w:p/>").part(CONTENT_TYPES_PART, generic_ct);
    assert!(findings(no_override, target).iter().any(|f| {
        f.kind == FindingKind::Package(PackageFindingKind::TargetTypeMismatch)
            && f.severity == Severity::Error
    }));

    let bad_fn = docx(r#"<w:p><w:r><w:footnoteReference w:id="99"/></w:r></w:p>"#)
        .part(CONTENT_TYPES_PART, CONTENT_TYPES);
    assert!(findings(bad_fn, target).iter().any(|f| {
        f.kind == FindingKind::Reference(ReferenceFindingKind::NoSuchNote)
            && f.subject.as_deref() == Some("w:footnoteReference")
            && f.severity == Severity::Error
    }));

    let ok_fn = docx(r#"<w:p><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#)
        .word_part(
            "fn",
            "footnotes",
            "footnotes.xml",
            "footnotes",
            r#"<w:footnote w:id="1"><w:p><w:r><w:t>ok</w:t></w:r></w:p></w:footnote>"#,
        )
        .part(CONTENT_TYPES_PART, CONTENT_TYPES);
    assert_eq!(findings(ok_fn, target), []);
}
