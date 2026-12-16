//! Tests of the comments of a redline. The pairs of
//! `redline_holds_the_comments_of_both_documents_as_word_does` are pairs that Word for
//! Windows compared with the Compare Documents dialog's defaults; each expected layout is the
//! one of Word's comparison.

use std::fmt::Write as _;

use f_office_docx::testing::{self, MAIN, WordParts as _, changed_parts, frozen_listing};
use f_office_opc::{Limits, Package};
use f_office_xml::{Document as XmlDoc, NodeId};

use super::super::redline;
use super::super::tests::{apply_review, assert_package_valid};
use crate::edit::{EditLimits, TrackChanges, Verb};

const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";
const TYPES: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

const MONDAY: &str = "We meet on Monday.";
const TUESDAY: &str = "We meet on Tuesday.";
const PLAN: &str = "Read the plan.";

fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn plain(text: &str) -> String {
    format!("<w:p>{}</w:p>", run(text))
}

fn start(id: &str) -> String {
    format!(r#"<w:commentRangeStart w:id="{id}"/>"#)
}

fn end(id: &str) -> String {
    format!(r#"<w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r>"#)
}

/// A paragraph with the comment `id` on `word`.
fn commented(id: &str, before: &str, word: &str, after: &str) -> String {
    format!(
        "<w:p>{}{}{}{}{}</w:p>",
        run(before),
        start(id),
        run(word),
        end(id),
        run(after)
    )
}

/// A comment of the author Gamma, whose one paragraph has the ID `paragraph` when given.
fn comment(id: &str, text: &str, paragraph: Option<&str>) -> String {
    let paragraph = paragraph.map_or_else(String::new, |paragraph| {
        format!(r#" xmlns:w14="{W14}" w14:paraId="{paragraph}""#)
    });
    format!(
        r#"<w:comment w:id="{id}" w:author="Gamma" w:initials="G"><w:p{paragraph}>{}</w:p></w:comment>"#,
        run(text)
    )
}

/// A DOCX package with the paragraphs `body`, a comments part with `comments` when it holds
/// some, and a part that links replies with the entries `extended` when it holds some.
fn document(body: &[String], comments: &[String], extended: &[String]) -> Vec<u8> {
    let mut overrides = format!(
        r#"<Override PartName="/word/document.xml" ContentType="{TYPES}.document.main+xml"/>"#
    );
    let mut builder = testing::docx(&body.concat());
    if !comments.is_empty() {
        builder = builder.word_part(
            "rIdComments",
            "comments",
            "comments.xml",
            "comments",
            &comments.concat(),
        );
        let _ = write!(
            overrides,
            r#"<Override PartName="/word/comments.xml" ContentType="{TYPES}.comments+xml"/>"#
        );
    }
    if !extended.is_empty() {
        builder = builder
            .relationship(
                testing::DOCUMENT,
                "rIdExtended",
                "commentsExtended",
                "commentsExtended.xml",
            )
            .part(
                "word/commentsExtended.xml",
                format!(
                    r#"<w15:commentsEx xmlns:w15="{W15}">{}</w15:commentsEx>"#,
                    extended.concat()
                ),
            );
        let _ = write!(
            overrides,
            r#"<Override PartName="/word/commentsExtended.xml" ContentType="{TYPES}.commentsExtended+xml"/>"#
        );
    }
    builder
        .part("[Content_Types].xml", content_types(&overrides))
        .zip()
        .unwrap()
}

fn content_types(overrides: &str) -> String {
    format!(
        concat!(
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
            r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
            r#"<Default Extension="xml" ContentType="application/xml"/>{}</Types>"#,
        ),
        overrides
    )
}

/// The redline of `original` and `revised` by the author `Reviewer`, which the package
/// check finds no error in, with every change accepted or rejected too.
fn redlined(original: &[u8], revised: &[u8]) -> Vec<u8> {
    let track = TrackChanges::new("Reviewer".to_owned());
    let docx = redline(original, revised, &track, EditLimits::default())
        .unwrap()
        .value
        .docx;
    assert_package_valid(&docx);
    assert_package_valid(&apply_review(&docx, Verb::Accept));
    assert_package_valid(&apply_review(&docx, Verb::Reject));
    docx
}

/// The XML of the part that the main part of `docx` names by a relationship whose type ends
/// with `suffix`, and the part's name.
fn related(docx: &[u8], suffix: &str) -> Option<(String, String)> {
    let package = Package::open(docx, &Limits::default()).unwrap();
    let rel = (package
        .relationships(testing::DOCUMENT)
        .unwrap()
        .relationships
        .iter())
    .find(|rel| rel.rel_type.ends_with(suffix))?
    .clone();
    let xml = String::from_utf8(package.read_part(&rel.target).unwrap()?).unwrap();
    Some((rel.target, xml))
}

fn parse(xml: &str) -> XmlDoc {
    XmlDoc::parse(xml.as_bytes(), &f_office_xml::Limits::default()).unwrap()
}

/// The elements of `doc` named `local` in the namespace `namespace`, in document order.
fn elements(doc: &XmlDoc, namespace: &str, local: &str) -> Vec<NodeId> {
    let mut stack = vec![doc.root().unwrap()];
    let mut found = Vec::new();
    while let Some(node) = stack.pop() {
        if doc.is(node, namespace, local) {
            found.push(node);
        }
        stack.extend(
            doc.child_elements(node)
                .collect::<Vec<_>>()
                .into_iter()
                .rev(),
        );
    }
    found
}

/// The IDs and texts of the comments of `docx`, in the order of its comments part.
fn comments(docx: &[u8]) -> Vec<(String, String)> {
    let Some((_, xml)) = related(docx, "/comments") else {
        return Vec::new();
    };
    let doc = parse(&xml);
    (elements(&doc, MAIN, "comment").into_iter())
        .map(|node| {
            let id = doc.attribute(node, Some(MAIN), "id").unwrap().to_owned();
            (id, doc.text_content(node))
        })
        .collect()
}

/// Each paragraph of the main part of `docx` with a comment anchor or a change mark, as its
/// text with `[+...]` around inserted and `[-...]` around deleted content, and `{S1}`, `{E1}`
/// and `{R1}` for the range start, range end and reference of the comments part's first
/// comment, and so on.
fn layout(docx: &[u8]) -> Vec<String> {
    let order: Vec<String> = comments(docx).into_iter().map(|(id, _)| id).collect();
    let package = Package::open(docx, &Limits::default()).unwrap();
    let xml = String::from_utf8(package.read_part(testing::DOCUMENT).unwrap().unwrap()).unwrap();
    let doc = parse(&xml);
    let mut paragraphs = Vec::new();
    for paragraph in elements(&doc, MAIN, "p") {
        let mut out = String::new();
        let mut marked = false;
        tokens(&doc, paragraph, &order, &mut out, &mut marked);
        if marked {
            paragraphs.push(out);
        }
    }
    paragraphs
}

fn tokens(doc: &XmlDoc, node: NodeId, order: &[String], out: &mut String, marked: &mut bool) {
    for child in doc.child_elements(node) {
        let local = doc.element(child).unwrap().name.local;
        let letter = match local {
            "commentRangeStart" => Some('S'),
            "commentRangeEnd" => Some('E'),
            "commentReference" => Some('R'),
            _ => None,
        };
        match local {
            "pPr" | "rPr" | "p" => {}
            "t" | "delText" => out.push_str(&doc.text_content(child)),
            "ins" | "del" => {
                *marked = true;
                out.push_str(if local == "ins" { "[+" } else { "[-" });
                tokens(doc, child, order, out, marked);
                out.push(']');
            }
            _ if letter.is_some() => {
                *marked = true;
                let id = doc.attribute(child, Some(MAIN), "id").unwrap_or_default();
                let number = order
                    .iter()
                    .position(|one| one == id)
                    .map_or(0, |at| at + 1);
                let _ = write!(out, "{{{}{number}}}", letter.unwrap_or_default());
            }
            _ => tokens(doc, child, order, out, marked),
        }
    }
}

/// The texts of the paragraphs of the main part of `docx` that hold text.
fn texts(docx: &[u8]) -> Vec<String> {
    let package = Package::open(docx, &Limits::default()).unwrap();
    let xml = String::from_utf8(package.read_part(testing::DOCUMENT).unwrap().unwrap()).unwrap();
    let doc = parse(&xml);
    (elements(&doc, MAIN, "p").into_iter())
        .map(|paragraph| {
            (elements_below(&doc, paragraph, "t").into_iter())
                .map(|text| doc.text_content(text))
                .collect::<String>()
        })
        .filter(|text| !text.is_empty())
        .collect()
}

fn elements_below(doc: &XmlDoc, node: NodeId, local: &str) -> Vec<NodeId> {
    let mut stack: Vec<NodeId> = doc
        .child_elements(node)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let mut found = Vec::new();
    while let Some(next) = stack.pop() {
        if doc.is(next, MAIN, local) {
            found.push(next);
        }
        stack.extend(
            doc.child_elements(next)
                .collect::<Vec<_>>()
                .into_iter()
                .rev(),
        );
    }
    found
}

/// The paragraphs and comments of one document.
type Document = (Vec<String>, Vec<String>);

/// A pair that Word compared: its name, the original, the revised document, and the layout
/// and comment texts of Word's comparison.
struct Case {
    name: &'static str,
    original: Document,
    revised: Document,
    layout: Vec<&'static str>,
    comments: Vec<&'static str>,
}

fn case(
    name: &'static str,
    (original, revised): (Document, Document),
    layout: &[&'static str],
    comments: &[&'static str],
) -> Case {
    Case {
        name,
        original,
        revised,
        layout: layout.to_vec(),
        comments: comments.to_vec(),
    }
}

/// "Read the plan." with a comment on "plan", then `day`.
fn plan(text: &str, day: &str) -> Document {
    (
        vec![commented("0", "Read the ", "plan", "."), plain(day)],
        vec![comment("0", text, None)],
    )
}

/// "We meet on ... ." with the comment `text` on `words`.
fn meet(words: &str, text: &str) -> Document {
    (
        vec![commented("0", "We meet on ", words, ".")],
        vec![comment("0", text, None)],
    )
}

fn bare(paragraphs: &[&str]) -> Document {
    (
        paragraphs.iter().map(|text| plain(text)).collect(),
        Vec::new(),
    )
}

/// A comment from "plan" in the first paragraph to "meet" in the second.
fn across() -> Document {
    let first = format!(
        "<w:p>{}{}{}{}</w:p>",
        run("Read the "),
        start("0"),
        run("plan"),
        run(".")
    );
    let second = format!(
        "<w:p>{}{}{}{}</w:p>",
        run("We "),
        run("meet"),
        end("0"),
        run(" on Tuesday.")
    );
    (vec![first, second], vec![comment("0", "Check both.", None)])
}

fn cases() -> Vec<Case> {
    let both = "Read the {S2}{S1}plan{E1}{R1}{E2}{R2}.";
    let changed = "We meet on [-Monday][+Tuesday].";
    let check = "Check the plan.";
    vec![
        case(
            "added",
            (bare(&[MONDAY]), meet("Tuesday", "Check the day.")),
            &["We meet on [-Monday]{S1}[+Tuesday{E1}{R1}]."],
            &["Check the day."],
        ),
        case(
            "kept",
            (plan(check, MONDAY), plan(check, TUESDAY)),
            &[both, changed],
            &[check, check],
        ),
        case(
            "removed",
            (plan(check, MONDAY), bare(&[PLAN, TUESDAY])),
            &["Read the {S1}plan{E1}{R1}.", changed],
            &[check],
        ),
        case(
            "on a deleted word",
            (meet("Monday", "Check the day."), bare(&[TUESDAY])),
            &["We meet on {S1}[-Monday{E1}{R1}][+Tuesday]."],
            &["Check the day."],
        ),
        case(
            "text changed",
            (plan(check, MONDAY), plan("Check the whole plan.", TUESDAY)),
            &[both, changed],
            &[check, "Check the whole plan."],
        ),
        case(
            "only a comment",
            (bare(&[PLAN, MONDAY]), plan(check, MONDAY)),
            &["Read the {S1}plan{E1}{R1}."],
            &[check],
        ),
        case(
            "both equal",
            (plan(check, MONDAY), plan(check, MONDAY)),
            &[both],
            &[check, check],
        ),
        case(
            "across paragraphs",
            (bare(&[PLAN, MONDAY]), across()),
            &[
                "Read the {S1}plan.",
                "We meet{E1}{R1} on [-Monday][+Tuesday].",
            ],
            &["Check both."],
        ),
        case(
            "overlapping",
            (
                meet("Monday morning", "Check the time."),
                meet("Tuesday morning", "Check the time."),
            ),
            &["We meet on {S2}[-Monday]{S1}[+Tuesday] morning{E1}{R1}{E2}{R2}."],
            &["Check the time.", "Check the time."],
        ),
    ]
}

/// The original and the revised document of `case`, and their redline.
fn redline_of(case: &Case) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let original = document(&case.original.0, &case.original.1, &[]);
    let revised = document(&case.revised.0, &case.revised.1, &[]);
    let docx = redlined(&original, &revised);
    (original, revised, docx)
}

#[test]
fn redline_holds_the_comments_of_both_documents_as_word_does() {
    for case in cases() {
        let name = case.name;
        let (original, revised, docx) = redline_of(&case);
        assert_eq!(layout(&docx), case.layout, "{name}");
        let texts_of: Vec<String> = comments(&docx).into_iter().map(|(_, text)| text).collect();
        assert_eq!(texts_of, case.comments, "{name}");
        let accepted = apply_review(&docx, Verb::Accept);
        assert_eq!(texts(&accepted), texts(&revised), "{name}");
        let rejected = apply_review(&docx, Verb::Reject);
        assert_eq!(texts(&rejected), texts(&original), "{name}");
    }
}

#[test]
fn redline_gives_a_copied_comment_new_paragraph_ids_and_keeps_its_replies_linked() {
    let first = Some("1A2B3C4D");
    let entry = |paragraph: &str, parent: Option<&str>| {
        let parent = parent.map_or_else(String::new, |parent| {
            format!(r#" w15:paraIdParent="{parent}""#)
        });
        format!(r#"<w15:commentEx w15:paraId="{paragraph}"{parent} w15:done="0"/>"#)
    };
    let original = document(
        &[commented("0", "Read the ", "plan", "."), plain(MONDAY)],
        &[comment("0", "Check the plan.", first)],
        &[entry("1A2B3C4D", None)],
    );
    let revised = document(
        &[
            format!(
                "<w:p>{}{}{}{}{}{}{}</w:p>",
                run("Read the "),
                start("0"),
                start("1"),
                run("plan"),
                end("1"),
                end("0"),
                run(".")
            ),
            plain(TUESDAY),
        ],
        &[
            comment("0", "Check the plan.", first),
            comment("1", "It is checked.", Some("5E6F7A8B")),
        ],
        &[entry("1A2B3C4D", None), entry("5E6F7A8B", Some("1A2B3C4D"))],
    );
    let docx = redlined(&original, &revised);
    let (_, xml) = related(&docx, "/comments").unwrap();
    let doc = parse(&xml);
    let paragraphs: Vec<String> = (elements(&doc, MAIN, "p").into_iter())
        .map(|node| doc.attribute(node, Some(W14), "paraId").unwrap().to_owned())
        .collect();
    assert_eq!(paragraphs.len(), 3);
    let mut unique = paragraphs.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 3, "{paragraphs:?}");
    let ids: Vec<String> = comments(&docx).into_iter().map(|(id, _)| id).collect();
    let mut unique_ids = ids.clone();
    unique_ids.sort();
    unique_ids.dedup();
    assert_eq!(unique_ids.len(), 3, "{ids:?}");
    let (_, extended) = related(&docx, "/commentsExtended").unwrap();
    let doc = parse(&extended);
    let links: Vec<(String, Option<String>)> = (elements(&doc, W15, "commentEx").into_iter())
        .map(|node| {
            (
                doc.attribute(node, Some(W15), "paraId").unwrap().to_owned(),
                doc.attribute(node, Some(W15), "paraIdParent")
                    .map(str::to_owned),
            )
        })
        .collect();
    assert_eq!(links.len(), 3, "{links:?}");
    let copy = links
        .iter()
        .find(|(paragraph, parent)| parent.is_none() && paragraph != "1A2B3C4D")
        .unwrap();
    assert!(
        links.contains(&("5E6F7A8B".to_owned(), Some(copy.0.clone()))),
        "{links:?}"
    );
}

#[test]
fn redline_brings_a_comments_part_and_the_relationships_of_its_comments() {
    let original = document(&[plain(PLAN), plain(MONDAY)], &[], &[]);
    let note = r#"<w:comment w:id="0" w:author="Gamma"><w:p><w:hyperlink r:id="rIdLink"><w:r><w:t>guide</w:t></w:r></w:hyperlink></w:p></w:comment>"#;
    let types = format!(
        r#"<Override PartName="/word/document.xml" ContentType="{TYPES}.document.main+xml"/><Override PartName="/word/comments.xml" ContentType="{TYPES}.comments+xml"/>"#
    );
    let revised =
        testing::docx(&[commented("0", "Read the ", "plan", "."), plain(TUESDAY)].concat())
            .word_part("rIdComments", "comments", "comments.xml", "comments", note)
            .external_relationship(
                "word/comments.xml",
                "rIdLink",
                "hyperlink",
                "https://example.com/guide",
            )
            .part("[Content_Types].xml", content_types(&types))
            .zip()
            .unwrap();
    let docx = redlined(&original, &revised);
    assert_eq!(layout(&docx)[0], "Read the {S1}plan{E1}{R1}.");
    let (name, xml) = related(&docx, "/comments").unwrap();
    let doc = parse(&xml);
    let link = elements(&doc, MAIN, "hyperlink")[0];
    let id = doc
        .attribute(
            link,
            Some("http://schemas.openxmlformats.org/officeDocument/2006/relationships"),
            "id",
        )
        .unwrap();
    let package = Package::open(&docx, &Limits::default()).unwrap();
    let rel = (package.relationships(&name).unwrap().relationships.iter())
        .find(|rel| rel.id == id)
        .unwrap()
        .clone();
    assert!(rel.external);
    assert_eq!(rel.target, "https://example.com/guide");
}

/// Freezes every part that the redline of each case changes, with the anchors of the comments
/// in the main part as the redline writes them itself, so that a writer that takes its place
/// writes the same. No rendering of Word checked these bytes. The frozen listing stands in
/// `frozen_parts.txt` beside this file, as `frozen_listing` writes it, because the cases share
/// long runs of markup.
#[test]
fn the_redline_writes_the_frozen_parts_of_the_comments_of_both_documents() {
    let found: Vec<(&str, String)> = cases()
        .into_iter()
        .map(|case| {
            let (original, _, docx) = redline_of(&case);
            (case.name, changed_parts(&original, &docx).unwrap())
        })
        .collect();
    let listing = frozen_listing(&found);
    assert!(
        listing.trim() == include_str!("frozen_parts.txt").trim(),
        "{listing}"
    );
}
