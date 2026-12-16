//! The next numbers that a source gives to the elements that its edits add: the ID of a drawing
//! (`wp:docPr/@id`), the number of an annotation (`w:id`) and the ID of a paragraph
//! (`w14:paraId`). The source finds the numbers that its main part and every XML part beside it
//! hold when it reads them, so that an edit takes a number without a walk of a part. Each
//! drawing ID and annotation number that it gives after is one above the last, and each
//! paragraph ID the lowest that is free, so that no number that the version held is given
//! again.

use std::collections::BTreeSet;
use std::sync::Arc;

use f_office_xml::{NodeKey, XmlPart};

use super::super::markup::elements;
use crate::ns::{W, W14, W15, WP};
use crate::params::{HEX_RADIX, MAX_PARA_ID};

/// The attributes that hold a paragraph ID: the ID of a paragraph, and the ID and the parent
/// of a comment's paragraph in the comments' extended part.
const PARAGRAPH_IDS: [(&str, &str); 3] = [(W14, "paraId"), (W15, "paraId"), (W15, "paraIdParent")];

/// The next numbers of a source: above those of the parts that it read, and above those that
/// it gave or reserved since.
#[derive(Clone, Debug)]
pub(in crate::transaction) struct NextNumbers {
    /// The next drawing ID: above those of every part read, or 1 when none holds one.
    drawing: u64,
    /// The next annotation number: above those of every part read, or 0 when none holds one.
    annotation: u64,
    /// The paragraph IDs that the parts hold, or that the numbers gave or reserved.
    paragraphs: Arc<BTreeSet<u32>>,
    /// The paragraph ID from which the next free one is looked for.
    paragraph: u32,
}

impl NextNumbers {
    /// The numbers above those of the main part `main`.
    pub(in crate::transaction) fn of_main(main: &XmlPart) -> Self {
        let numbers = Self {
            drawing: 1,
            annotation: 0,
            paragraphs: Arc::default(),
            paragraph: 1,
        };
        numbers.with_part(main)
    }

    /// The numbers above those of the XML part `part` too.
    pub(in crate::transaction) fn with_part(mut self, part: &XmlPart) -> Self {
        let paragraphs = Arc::make_mut(&mut self.paragraphs);
        for node in elements(part) {
            if let Some(id) = drawing_id(part, node) {
                self.drawing = self.drawing.max(id.saturating_add(1));
            }
            if let Some(number) = annotation_number(part, node) {
                self.annotation = self.annotation.max(number.saturating_add(1));
            }
            paragraphs.extend(paragraph_ids(part, node));
        }
        self
    }

    /// The next drawing ID, which the numbers then give no more.
    pub(super) const fn take_drawing(&mut self) -> u64 {
        let next = self.drawing;
        self.drawing = next.saturating_add(1);
        next
    }

    /// The next annotation number, which the numbers then give no more.
    pub(super) const fn take_annotation(&mut self) -> u64 {
        let next = self.annotation;
        self.annotation = next.saturating_add(1);
        next
    }

    /// The lowest paragraph ID from 1 that no part holds and the numbers did not give or
    /// reserve, above the last that they gave, as eight hexadecimal digits in upper case; the
    /// numbers then give it no more. None when every ID up to the largest is taken.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the comments of the planner of package changes take their IDs here next"
        )
    )]
    pub(super) fn take_paragraph_id(&mut self) -> Option<String> {
        let free =
            (self.paragraph.max(1)..=MAX_PARA_ID).find(|id| !self.paragraphs.contains(id))?;
        Arc::make_mut(&mut self.paragraphs).insert(free);
        self.paragraph = free.saturating_add(1);
        Some(format!("{free:08X}"))
    }

    /// Reserves the paragraph ID `id`, in hexadecimal digits, such as the ID of a comment that
    /// an edit brings into the source: the numbers give it no more. Says whether the ID was
    /// free: no part held it, and the numbers had not given or reserved it.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the comments of the planner of package changes reserve their IDs here next"
        )
    )]
    pub(super) fn reserve_paragraph_id(&mut self, id: &str) -> bool {
        let Ok(id) = u32::from_str_radix(id.trim(), HEX_RADIX) else {
            return false;
        };
        Arc::make_mut(&mut self.paragraphs).insert(id)
    }
}

/// The ID of the drawing whose properties are `node` (`wp:docPr/@id`); none for another node.
fn drawing_id(part: &XmlPart, node: NodeKey) -> Option<u64> {
    if !part.is(node, WP, "docPr") {
        return None;
    }
    part.attribute(node, None, "id")
        .and_then(|id| id.trim().parse().ok())
}

/// The annotation number of the element `node` (`w:id`), if it has one.
fn annotation_number(part: &XmlPart, node: NodeKey) -> Option<u64> {
    part.attribute(node, Some(W), "id")
        .and_then(|id| id.trim().parse().ok())
}

/// The paragraph IDs of the element `node` of `part`.
fn paragraph_ids(part: &XmlPart, node: NodeKey) -> impl Iterator<Item = u32> + '_ {
    PARAGRAPH_IDS.iter().filter_map(move |(namespace, local)| {
        part.attribute(node, Some(namespace), local)
            .and_then(|id| u32::from_str_radix(id.trim(), HEX_RADIX).ok())
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use f_office_opc::{Limits, Package};
    use f_office_xml::XmlPart;

    use super::NextNumbers;
    use crate::transaction::SourceParts;

    /// The namespaces of the tests' parts.
    const NAMESPACES: &str = concat!(
        r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
        r#"xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" "#,
        r#"xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" "#,
        r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing""#,
    );

    /// A part whose root element `w:{root}` holds `content`.
    fn part(root: &str, content: &str) -> String {
        format!("<w:{root} {NAMESPACES}>{content}</w:{root}>")
    }

    /// The main part that holds `content` in its body, and the parts of a package whose main
    /// part names a header that holds `header` and a comments' extended part that holds
    /// `extended`.
    fn source(content: &str, header: &str, extended: &str) -> (XmlPart, SourceParts) {
        let document = part("document", &format!("<w:body>{content}</w:body>"));
        let bytes = crate::testing::package(document.clone())
            .part(
                crate::testing::CONTENT_TYPES_PART,
                crate::testing::CONTENT_TYPES,
            )
            .part("word/header1.xml", part("hdr", header))
            .part("word/commentsExtended.xml", part("commentsEx", extended))
            .relationship(crate::testing::DOCUMENT, "rId1", "header", "header1.xml")
            .zip()
            .unwrap();
        let package = Package::open(&bytes, &Limits::default()).unwrap();
        let mut parts = SourceParts::new(crate::testing::DOCUMENT, f_office_xml::Limits::default())
            .with_names(package.part_names());
        parts.read_from(&package, "word/header1.xml");
        parts.read_from(&package, "word/commentsExtended.xml");
        let main = XmlPart::parse(
            Arc::from(document.into_bytes()),
            &f_office_xml::Limits::default(),
            &[],
        )
        .unwrap();
        (main, parts)
    }

    /// The numbers of the main part `main` and of the XML parts of `parts`, as a source finds
    /// them when it reads its parts.
    fn numbers_of((main, parts): &(XmlPart, SourceParts)) -> NextNumbers {
        parts
            .xml_parts()
            .fold(NextNumbers::of_main(main), NextNumbers::with_part)
    }

    #[test]
    fn gives_annotation_numbers_above_those_of_every_part_read_without_spaces() {
        let mut numbers = numbers_of(&source(
            r#"<w:p><w:bookmarkStart w:id=" 2 " w:name="a"/></w:p>"#,
            r#"<w:p><w:bookmarkStart w:id="9 " w:name="b"/></w:p>"#,
            "",
        ));
        assert_eq!(numbers.take_annotation(), 10);
        assert_eq!(numbers.take_annotation(), 11);
    }

    #[test]
    fn gives_the_first_annotation_number_0_and_the_first_drawing_id_1() {
        let mut numbers = numbers_of(&source("<w:p/>", "<w:p/>", ""));
        assert_eq!(numbers.take_annotation(), 0);
        assert_eq!(numbers.take_drawing(), 1);
    }

    #[test]
    fn gives_drawing_ids_above_those_of_every_part() {
        let mut numbers = numbers_of(&source(
            r#"<w:p><wp:docPr id="3" name="a"/></w:p>"#,
            r#"<w:p><wp:docPr id=" 12" name="b"/></w:p>"#,
            "",
        ));
        assert_eq!(numbers.take_drawing(), 13);
        assert_eq!(numbers.take_drawing(), 14);
    }

    #[test]
    fn gives_numbers_above_those_of_the_parts_that_it_was_given_only() {
        let (main, parts) = source(
            r#"<w:p><w:bookmarkStart w:id="4" w:name="a"/></w:p>"#,
            r#"<w:p><w:bookmarkStart w:id="40" w:name="b"/></w:p>"#,
            "",
        );
        assert_eq!(NextNumbers::of_main(&main).take_annotation(), 5);
        assert_eq!(numbers_of(&(main, parts)).take_annotation(), 41);
    }

    #[test]
    fn gives_the_lowest_free_paragraph_id_after_parents_and_reserved_ids() {
        let mut numbers = numbers_of(&source(
            r#"<w:p w14:paraId="00000001"/><w:p w14:paraId="00000003"/>"#,
            "",
            r#"<w15:commentEx w15:paraId="00000002" w15:paraIdParent="00000004" w15:done="0"/>"#,
        ));
        assert_eq!(numbers.take_paragraph_id().as_deref(), Some("00000005"));
        assert!(numbers.reserve_paragraph_id("00000006"));
        assert!(!numbers.reserve_paragraph_id("00000001"));
        assert!(!numbers.reserve_paragraph_id("not hexadecimal"));
        assert_eq!(numbers.take_paragraph_id().as_deref(), Some("00000007"));
    }
}
