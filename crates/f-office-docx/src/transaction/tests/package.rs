//! The packages of the tests of the edits of formatting, lists, tables, breaks, hyperlinks,
//! pictures and sections: a document as Word writes it, with its styles, whose source makes the
//! edits; the package written again with the source's version, which the package check of each
//! target finds no fault in and a fresh reader opens; and undo and redo, which make each
//! version and its parts current again byte for byte.

use std::fmt::Write as _;

use f_office_opc::{Limits, Package};
use f_office_xml::NodeKey;

use super::super::{Affinity, Commit, Edit, EditPosition, EditRange, HistoryMode, SourceDocument};
use crate::package_check::PackageCheck;
use crate::testing::{self, Builder, CONTENT_TYPES_PART, DOCUMENT, WordParts};
use crate::{Options, PreparedDocx, Target, TextBlockKind};

/// The content types of the tests' packages, before their overrides: of the relationships and
/// of other XML.
const CONTENT_TYPES: &str = concat!(
    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
    r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
    r#"<Default Extension="xml" ContentType="application/xml"/>"#,
);

/// The parts of WordprocessingML that a test package may hold, each with its content type.
const PART_TYPES: [(&str, &str); 4] = [
    (
        "word/document.xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
    ),
    (
        "word/styles.xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml",
    ),
    (
        "word/numbering.xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml",
    ),
    (
        "word/settings.xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml",
    ),
];

/// The styles of the tests' documents: the default paragraph and character styles, a heading,
/// two character styles and a table style.
const STYLES: &str = concat!(
    "<w:docDefaults><w:rPrDefault/><w:pPrDefault/></w:docDefaults>",
    r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#,
    r#"<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/></w:style>"#,
    r#"<w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>"#,
    r#"<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>"#,
    r#"<w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/></w:style>"#,
);

/// A package whose main document, as Word 2013 and later write it, holds `body` before its
/// section, with the styles part of [`STYLES`] and what `more` adds.
pub(super) fn word_package(body: &str, more: impl FnOnce(Builder) -> Builder) -> Vec<u8> {
    word_package_styled(body, STYLES, more)
}

/// A package whose main document, as Word 2013 and later write it, holds `body` before its
/// section, with a styles part that holds `styles` and what `more` adds.
pub(super) fn word_package_styled(
    body: &str,
    styles: &str,
    more: impl FnOnce(Builder) -> Builder,
) -> Vec<u8> {
    let builder = testing::package(testing::word_2013_document(body)).word_part(
        "rIdStyles",
        "styles",
        "styles.xml",
        "styles",
        styles,
    );
    zipped(more(builder))
}

/// A package whose main document, as Word 2013 and later write it, holds `body` before its
/// section, without a styles part.
pub(super) fn word_package_unstyled(body: &str) -> Vec<u8> {
    zipped(testing::package(testing::word_2013_document(body)))
}

/// The package of the parts of `builder`, with the content types of its parts.
fn zipped(builder: Builder) -> Vec<u8> {
    let mut entries = builder.entries();
    let mut types = CONTENT_TYPES.to_owned();
    for (name, content_type) in PART_TYPES {
        if entries.iter().any(|(entry, _)| entry == name) {
            let _ = write!(
                types,
                r#"<Override PartName="/{name}" ContentType="{content_type}"/>"#
            );
        }
    }
    types.push_str("</Types>");
    entries.insert(0, (CONTENT_TYPES_PART.to_owned(), types.into_bytes()));
    testing::zip(entries).unwrap()
}

/// The source of the package `bytes`, as a prepared document gives it.
pub(super) fn open(bytes: &[u8]) -> SourceDocument {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    PreparedDocx::open(package, &Options::base())
        .unwrap()
        .source_document()
        .unwrap()
}

/// `package` with the option flag of maximum compression (APPNOTE.TXT, 4.4.4, bit 1) on the
/// entry of the part `name`, in its local header and in its central record, as some writers of
/// packages set it; a writer that writes the part again keeps no such flag.
fn with_option_flag(mut package: Vec<u8>, name: &str) -> Vec<u8> {
    let u16_at =
        |bytes: &[u8], at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    let u32_at = |bytes: &[u8], at: usize| {
        usize::try_from(u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())).unwrap()
    };
    // The end record without a comment, with the count of the entries and the central
    // directory's offset.
    let end = package.len() - 22;
    let mut record = u32_at(&package, end + 16);
    for _ in 0..u16_at(&package, end + 10) {
        let name_len = u16_at(&package, record + 28);
        let skip = 46 + name_len + u16_at(&package, record + 30) + u16_at(&package, record + 32);
        if &package[record + 46..record + 46 + name_len] == name.as_bytes() {
            let local = u32_at(&package, record + 42);
            package[record + 8] |= 2;
            package[local + 6] |= 2;
            return package;
        }
        record += skip;
    }
    panic!("the package has no entry {name}");
}

/// A source that no transaction changed, or whose transactions are all undone, writes the
/// package that it was read from, byte for byte, also when its writer flagged the main part's
/// entry otherwise than F-Office's writer does; a transaction and its redo write the main part
/// again.
#[test]
fn an_untouched_source_writes_the_package_as_read() {
    let original = with_option_flag(
        word_package("<w:p><w:r><w:t>one</w:t></w:r></w:p>", |builder| builder),
        DOCUMENT,
    );
    let mut source = open(&original);
    assert_eq!(written(&original, &source), original);
    let end = EditPosition::new(source.paragraphs()[0], 3, Affinity::Before);
    let typed = Edit::ReplaceText {
        range: EditRange::caret(end),
        text: " two".to_owned(),
    };
    source.apply(&[typed], None, HistoryMode::New).unwrap();
    assert_ne!(written(&original, &source), original);
    source.undo().unwrap();
    assert_eq!(written(&original, &source), original);
    source.redo().unwrap();
    assert_eq!(
        open(&written(&original, &source)).plain_text(None),
        "one two"
    );
}

/// The package `original` written with the main part and the changed parts of the current
/// version of `source`.
pub(super) fn written(original: &[u8], source: &SourceDocument) -> Vec<u8> {
    source.write_package(original, &Limits::default()).unwrap()
}

#[test]
fn a_source_writes_its_main_part_under_the_name_that_the_package_gives_it() {
    const MAIN_PART: &str = "word/main.xml";
    let document = testing::word_2013_document("<w:p><w:r><w:t>one</w:t></w:r></w:p>");
    let types = format!(
        r#"{CONTENT_TYPES}<Override PartName="/{MAIN_PART}" ContentType="{}"/></Types>"#,
        PART_TYPES[0].1
    );
    let mut entries = Builder::default()
        .relationship("", "main", "officeDocument", MAIN_PART)
        .part(MAIN_PART, document)
        .entries();
    entries.insert(0, (CONTENT_TYPES_PART.to_owned(), types.into_bytes()));
    let original = testing::zip(entries).unwrap();
    let mut source = open(&original);
    let paragraph = source.paragraphs()[0];
    let end = EditPosition::new(paragraph, 3, Affinity::Before);
    source
        .apply(
            &[Edit::ReplaceText {
                range: EditRange::caret(end),
                text: " two".to_owned(),
            }],
            None,
            HistoryMode::New,
        )
        .unwrap();
    let bytes = written(&original, &source);
    let package = Package::open(&bytes, &Limits::default()).unwrap();
    assert_eq!(package.read_part(DOCUMENT).unwrap(), None);
    assert_eq!(open(&bytes).main().to_bytes(), source.main().to_bytes());
    assert_eq!(open(&bytes).plain_text(None), "one two");
}

/// The text of the part `name` of the package `bytes`.
pub(super) fn part_text(bytes: &[u8], name: &str) -> Option<String> {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    package
        .read_part(name)
        .unwrap()
        .map(|part| String::from_utf8(part).unwrap())
}

/// The markup of the body of the current version of `source`, without its section.
pub(super) fn body(source: &SourceDocument) -> String {
    let xml = String::from_utf8(source.main().to_bytes()).unwrap();
    let start = xml.find("<w:body>").unwrap() + "<w:body>".len();
    let end = xml
        .rfind("<w:sectPr w:rsidR=")
        .unwrap_or_else(|| xml.rfind("</w:body>").unwrap());
    xml[start..end].to_owned()
}

/// The markup of the section of the body of the current version of `source`.
pub(super) fn section(source: &SourceDocument) -> String {
    let xml = String::from_utf8(source.main().to_bytes()).unwrap();
    let start = xml.rfind("<w:sectPr").unwrap();
    let end = xml.rfind("</w:body>").unwrap();
    xml[start..end].to_owned()
}

/// The paragraphs of the body of the current version of `source`, in the order of the
/// document, within tables too.
pub(super) fn all_paragraphs(source: &SourceDocument) -> Vec<NodeKey> {
    let part = source.main();
    let mut found = Vec::new();
    let mut stack = vec![part.root_element().unwrap()];
    while let Some(node) = stack.pop() {
        if part.is(node, crate::ns::W, "p") {
            found.push(node);
            continue;
        }
        let mut children: Vec<NodeKey> = part.children(node).collect();
        children.reverse();
        stack.extend(children);
    }
    found
}

/// The texts of the paragraphs of the body, those of the cells of its tables among them, that a
/// fresh reader reads from the package `bytes`.
pub(super) fn read_texts(bytes: &[u8]) -> Vec<String> {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    PreparedDocx::open(package, &Options::base())
        .unwrap()
        .text_blocks()
        .into_iter()
        .filter_map(|block| match block.kind {
            TextBlockKind::Paragraph { text, .. } => Some(text),
            TextBlockKind::Table { .. } => None,
        })
        .collect()
}

/// Checks that the package check of each target finds no fault in the package `bytes`.
pub(super) fn assert_valid(bytes: &[u8]) {
    for target in Target::all() {
        let findings = PackageCheck::of(target)
            .unwrap()
            .check(bytes, &Limits::default())
            .unwrap();
        assert!(findings.is_empty(), "{target:?}: {findings:#?}");
    }
}

/// What a checked transaction gives a test: the package written with its version, the source
/// in that version, and the commit.
pub(super) struct Applied {
    pub(super) bytes: Vec<u8>,
    pub(super) source: SourceDocument,
    pub(super) commit: Commit,
}

/// Makes the edits that `edits` gives for the source of the package `original` as one
/// transaction, and checks it: the package written with the new version has no fault for any
/// target, a fresh reader opens it and its source holds the same main part, undo makes the
/// main part and the other parts as they were byte for byte, and redo makes the new version
/// current again byte for byte.
pub(super) fn apply_checked(
    original: &[u8],
    edits: impl FnOnce(&SourceDocument) -> Vec<Edit>,
) -> Applied {
    apply_checked_by(original, None, edits)
}

/// Makes and checks the edits that `edits` gives as [`apply_checked`] does, by a source whose
/// revision author is `author`.
pub(super) fn apply_checked_by(
    original: &[u8],
    author: Option<&str>,
    edits: impl FnOnce(&SourceDocument) -> Vec<Edit>,
) -> Applied {
    let mut source = open(original);
    source.set_revision_author(author.map(str::to_owned));
    let before = source.main().to_bytes();
    let edits = edits(&source);
    let commit = source.apply(&edits, None, HistoryMode::New).unwrap();
    let bytes = written(original, &source);
    assert_valid(&bytes);
    let main = source.main().to_bytes();
    assert_eq!(open(&bytes).main().to_bytes(), main);
    let parts = source.changed_parts();
    source.undo().unwrap();
    assert_eq!(source.main().to_bytes(), before);
    assert_eq!(source.changed_parts(), []);
    assert_eq!(
        written(original, &source),
        written(original, &open(original))
    );
    source.redo().unwrap();
    assert_eq!(source.main().to_bytes(), main);
    assert_eq!(source.changed_parts(), parts);
    Applied {
        bytes,
        source,
        commit,
    }
}

#[test]
fn a_split_tracked_change_takes_a_number_above_those_of_every_part() {
    let original = word_package(
        r#"<w:p><w:ins w:id="1" w:author="a"><w:r><w:t>abcd</w:t></w:r></w:ins></w:p>"#,
        |builder| {
            builder.word_part(
                "rIdHeader",
                "header",
                "header1.xml",
                "hdr",
                r#"<w:p><w:bookmarkStart w:id="9" w:name="h"/><w:bookmarkEnd w:id="9"/></w:p>"#,
            )
        },
    );
    let mut source = open(&original);
    let paragraph = super::paragraphs(source.main())[0];
    source
        .apply(
            &[Edit::SplitParagraph {
                at: EditPosition::new(paragraph, 2, Affinity::Before),
            }],
            None,
            HistoryMode::New,
        )
        .unwrap();
    let body = super::body(&source);
    assert!(body.contains(r#"<w:ins w:id="1" w:author="a">"#), "{body}");
    assert!(body.contains(r#"<w:ins w:id="10" w:author="a">"#), "{body}");
}
