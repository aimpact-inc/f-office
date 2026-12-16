//! Small DOCX packages for the tests of the crates that lay out DOCX files, behind the feature
//! `testing`, on the package builder of `f-office-opc`: the namespace of WordprocessingML, the
//! root of a part, the main document and the parts that it names, and the main document, a
//! paragraph and a table as Word 2013 and later write them, written once. Beside them, the
//! parts that an edit of a package changed and an assert of frozen outcomes, for the tests that
//! freeze what an edit writes.

use std::fmt::Write as _;

use f_office_opc::{Limits, Package};

pub use f_office_opc::CONTENT_TYPES_PART;
pub use f_office_opc::testing::{Builder, RELATIONSHIPS, zip};

/// Minimal valid WordprocessingML `[Content_Types].xml` declaring the main document override
/// (Microsoft Word refuses a main document that falls back to generic `application/xml`).
pub const CONTENT_TYPES: &str = concat!(
    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
    r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
    r#"<Default Extension="xml" ContentType="application/xml"/>"#,
    r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
    "</Types>",
);

/// The source of paragraph IDs, for a test that builds a placed line
/// ([`PlacedLine`](crate::PlacedLine)) without a layout.
pub use crate::body::ParagraphIds;

/// The namespace of the elements of WordprocessingML (ECMA-376 Part 1, 17).
pub const MAIN: &str = crate::ns::W;

/// The main document part of a DOCX package.
pub const DOCUMENT: &str = "word/document.xml";

/// The content of a styles part whose document defaults are empty, so that text keeps the
/// defaults of ECMA-376 and not those of Word's template.
pub const PLAIN_STYLES: &str = "<w:docDefaults><w:rPrDefault/><w:pPrDefault/></w:docDefaults>";

/// The root element `w:{root}` of a WordprocessingML part, which holds `content` and declares
/// the prefixes `w` and `r`.
#[must_use]
pub fn word(root: &str, content: &str) -> String {
    format!(r#"<w:{root} xmlns:w="{MAIN}" xmlns:r="{RELATIONSHIPS}">{content}</w:{root}>"#)
}

/// A DOCX package with the main document `document` and the package's relationship to it.
#[must_use]
pub fn package(document: impl Into<Vec<u8>>) -> Builder {
    Builder::default()
        .relationship("", "main", "officeDocument", DOCUMENT)
        .part(DOCUMENT, document)
}

/// A DOCX package whose main document holds `body` in its `w:body`.
#[must_use]
pub fn docx(body: &str) -> Builder {
    package(word("document", &format!("<w:body>{body}</w:body>")))
}

/// The prefixes that Word 2013 and later declare on the root of the main document, each with its
/// namespace, in Word's order.
const WORD_2013_PREFIXES: [(&str, &str); 15] = [
    ("wpc", crate::ns::WPC),
    ("mc", crate::ns::MC),
    ("o", crate::ns::O),
    ("r", crate::ns::R),
    ("m", crate::ns::M),
    ("v", crate::ns::V),
    ("wp14", crate::ns::WP14),
    ("wp", crate::ns::WP),
    ("w10", crate::ns::W10),
    ("w", crate::ns::W),
    ("w14", crate::ns::W14),
    ("w15", crate::ns::W15),
    ("wps", crate::ns::WPS),
    ("a", crate::ns::A),
    ("pic", crate::ns::PIC),
];

/// The main document as Word 2013 and later write it: its root declares Word's prefixes and lets
/// a reader ignore `w14`, `w15` and `wp14`, and its body holds `body` before the section of a
/// Letter page with margins of one inch.
#[must_use]
pub fn word_2013_document(body: &str) -> String {
    let prefixes =
        WORD_2013_PREFIXES
            .iter()
            .fold(String::new(), |mut prefixes, (prefix, namespace)| {
                let _ = write!(prefixes, r#" xmlns:{prefix}="{namespace}""#);
                prefixes
            });
    format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<w:document{prefixes} mc:Ignorable="w14 w15 wp14"><w:body>{body}"#,
            r#"<w:sectPr w:rsidR="00A1B2C3"><w:pgSz w:w="12240" w:h="15840"/>"#,
            r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
            r#"</w:sectPr></w:body></w:document>"#
        ),
        prefixes = prefixes,
        body = body
    )
}

/// A paragraph of one run of `text` as Word 2013 and later write it, whose paragraph and text
/// identifiers are `id`.
#[must_use]
pub fn word_2013_paragraph(id: u32, text: &str) -> String {
    format!(
        r#"<w:p w14:paraId="{id:08X}" w14:textId="{id:08X}" w:rsidR="00A1B2C3" w:rsidRDefault="00A1B2C3"><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
    )
}

/// A table of one row as Word 2013 and later write it, whose row identifiers are `row_id` and
/// whose cells, each 4,675 twips wide, hold `cells`.
#[must_use]
pub fn word_2013_table(row_id: u32, cells: &[String]) -> String {
    let grid: String = cells.iter().map(|_| r#"<w:gridCol w:w="4675"/>"#).collect();
    let cells = cells.iter().fold(String::new(), |mut cells, cell| {
        let _ = write!(
            cells,
            r#"<w:tc><w:tcPr><w:tcW w:w="4675" w:type="dxa"/></w:tcPr>{cell}</w:tc>"#
        );
        cells
    });
    format!(
        concat!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="0" w:type="auto"/>"#,
            r#"<w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="1" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/>"#,
            r#"</w:tblPr><w:tblGrid>{grid}</w:tblGrid>"#,
            r#"<w:tr w:rsidR="00A1B2C3" w14:paraId="{row_id:08X}" w14:textId="{row_id:08X}">{cells}</w:tr></w:tbl>"#
        ),
        grid = grid,
        row_id = row_id,
        cells = cells
    )
}

/// The parts of a DOCX package that its main document names.
pub trait WordParts {
    /// Adds the part `word/{target}`, whose root `w:{root}` holds `content`, and the main
    /// document's relationship of the type `kind` to it under the ID `id`.
    #[must_use]
    fn word_part(self, id: &str, kind: &str, target: &str, root: &str, content: &str) -> Self;

    /// Adds a styles part of [`PLAIN_STYLES`] and the main document's relationship to it.
    #[must_use]
    fn plain_styles(self) -> Self;
}

impl WordParts for Builder {
    fn word_part(self, id: &str, kind: &str, target: &str, root: &str, content: &str) -> Self {
        self.relationship(DOCUMENT, id, kind, target)
            .part(&format!("word/{target}"), word(root, content))
    }

    fn plain_styles(self) -> Self {
        self.word_part(
            "plainStyles",
            "styles",
            "styles.xml",
            "styles",
            PLAIN_STYLES,
        )
    }
}

/// Edits of the XML text of a test that fail the test when the text that they change is not
/// there, so that a test never passes on XML that it did not change.
pub trait Replaced {
    /// The text with its one `from` replaced by `to`.
    ///
    /// # Panics
    ///
    /// When the text holds `from` other than once.
    #[must_use]
    fn replaced(&self, from: &str, to: &str) -> String;

    /// The text with each `from` replaced by `to`.
    ///
    /// # Panics
    ///
    /// When the text does not hold `from`.
    #[must_use]
    fn replaced_all(&self, from: &str, to: &str) -> String;
}

impl Replaced for str {
    #[track_caller]
    fn replaced(&self, from: &str, to: &str) -> String {
        let count = self.matches(from).count();
        assert_eq!(count, 1, "the XML holds {from:?} {count} times, not once");
        self.replacen(from, to, 1)
    }

    #[track_caller]
    fn replaced_all(&self, from: &str, to: &str) -> String {
        assert!(self.contains(from), "the XML does not hold {from:?}");
        self.replace(from, to)
    }
}

/// The parts of the DOCX file `after` that differ from those of `before`, in the order of the
/// package: each added or changed part as its name and its text, or its length in bytes when it
/// is not text, and then each removed part as its name after a minus sign, one to a line after
/// the first, each line indented.
///
/// # Errors
///
/// When `before` or `after` is not a package.
pub fn changed_parts(before: &[u8], after: &[u8]) -> Result<String, f_office_opc::Error> {
    let before = Package::open(before, &Limits::default())?;
    let after = Package::open(after, &Limits::default())?;
    let changed = after
        .part_names()
        .filter(|name| before.part(name) != after.part(name))
        .map(|name| {
            let bytes = after.part(name).unwrap_or_default();
            match std::str::from_utf8(bytes) {
                Ok(text) => format!("{name} = {text}"),
                Err(_) => format!("{name} = {} bytes", bytes.len()),
            }
        });
    let removed = before
        .part_names()
        .filter(|name| after.part(name).is_none())
        .map(|name| format!("-{name}"));
    Ok(changed.chain(removed).collect::<Vec<_>>().join("\n  "))
}

/// The listing of the named outcomes `found`: each name on a line, and its outcome on the next
/// line, indented, from which a frozen list is written.
#[must_use]
pub fn frozen_listing(found: &[(&str, String)]) -> String {
    found
        .iter()
        .flat_map(|(name, outcome)| ["\n", name, "\n  ", outcome.as_str()])
        .collect()
}

/// Asserts that the named outcomes `found` are the frozen outcomes `expected`, and gives their
/// [`frozen_listing`] when they differ, from which the frozen list is written again.
///
/// # Panics
///
/// When an outcome differs from its frozen outcome.
#[track_caller]
pub fn assert_frozen(found: &[(&str, String)], expected: &[(&str, &str)]) {
    let listing = frozen_listing(found);
    let found: Vec<(&str, &str)> = found
        .iter()
        .map(|(name, outcome)| (*name, outcome.as_str()))
        .collect();
    assert_eq!(found, expected, "{listing}");
}

#[cfg(test)]
mod tests;
