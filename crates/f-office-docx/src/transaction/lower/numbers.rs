//! The next numbers that a source gives to the elements that its edits add: the ID of a drawing
//! (`wp:docPr/@id`) and the number of an annotation (`w:id`). The source finds the largest of
//! each once, when it is read, and each number that it gives after is one above the last, so
//! that an edit takes a number without a walk of the document, and no number that a version
//! held is given again.

use f_office_xml::{NodeKey, XmlPart};

use super::super::markup::elements;
use crate::ns::{W, WP};

/// The next drawing ID and annotation number of a source: the drawing ID above those of every
/// XML part that it read, and the annotation number above those of its main part, each above
/// every number that it gave since.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::transaction) struct NextNumbers {
    drawing: u64,
    annotation: u64,
}

impl NextNumbers {
    /// The numbers above the drawing IDs and the annotation numbers of the main part `main`.
    pub(in crate::transaction) fn of_main(main: &XmlPart) -> Self {
        let mut numbers = Self {
            drawing: 1,
            annotation: 1,
        };
        for node in elements(main) {
            numbers.drawing = numbers.drawing.max(above(drawing_id(main, node)));
            numbers.annotation = numbers.annotation.max(above(annotation_number(main, node)));
        }
        numbers
    }

    /// The numbers with a drawing ID above those of the part `part` too.
    pub(in crate::transaction) fn with_drawings_of(mut self, part: &XmlPart) -> Self {
        for node in elements(part) {
            self.drawing = self.drawing.max(above(drawing_id(part, node)));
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
}

/// The number one above `number`, or 1 for none.
fn above(number: Option<u64>) -> u64 {
    number.map_or(1, |number| number.saturating_add(1))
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
        .and_then(|id| id.parse().ok())
}
