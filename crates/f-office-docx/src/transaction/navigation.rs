//! The order of the paragraphs of the body of a source document and the table cells that hold
//! them, through which an editor moves its caret and its selection, and what a paragraph's own
//! properties say of its list and its indents, which the editor's keys read.

use std::cmp::Ordering;

use f_office_xml::{NodeKey, XmlPart};

use super::lower::joins_next_in;
use super::markup::w_child;
use super::{EditPosition, EditRange, FirstLine, ListPlace, SourceDocument};
use crate::ns::W;
use crate::text_source::{Affinity, is_other_story};

impl SourceDocument {
    /// The paragraphs of the body in reading order, those of the cells of its tables among
    /// them, as the text of each reads: without the paragraphs of other stories, such as those
    /// of text boxes, and without a paragraph whose deleted mark joins it to the next one in the
    /// markup mode, whose text the next one reads.
    #[must_use]
    pub fn paragraphs(&self) -> Vec<NodeKey> {
        let part = self.main();
        part.root_element()
            .ok()
            .and_then(|root| part.children(root).find(|child| part.is(*child, W, "body")))
            .map_or_else(Vec::new, |body| self.paragraphs_in(body))
    }

    /// The paragraphs within `node` in reading order, as [`Self::paragraphs`] gives those of
    /// the body.
    fn paragraphs_in(&self, node: NodeKey) -> Vec<NodeKey> {
        let part = self.main();
        let mut found = Vec::new();
        let mut stack: Vec<NodeKey> = part.children(node).collect();
        stack.reverse();
        while let Some(node) = stack.pop() {
            if part.name(node).is_none() || is_other_story(part, node) {
                continue;
            }
            if part.is(node, W, "p") {
                if !joins_next_in(part, node, self.markup()) {
                    found.push(node);
                }
                continue;
            }
            let mut children: Vec<NodeKey> = part.children(node).collect();
            children.reverse();
            stack.extend(children);
        }
        found
    }

    /// The table cell (`w:tc`) that holds `paragraph` most closely, if any.
    #[must_use]
    pub fn cell_of(&self, paragraph: NodeKey) -> Option<NodeKey> {
        let part = self.main();
        let mut node = part.parent(paragraph)?;
        loop {
            if is_other_story(part, node) || part.is(node, W, "body") {
                return None;
            }
            if part.is(node, W, "tc") {
                return Some(node);
            }
            node = part.parent(node)?;
        }
    }

    /// The table (`w:tbl`) whose row holds the cell `cell`, if `cell` is a cell of a row.
    #[must_use]
    pub fn table_of(&self, cell: NodeKey) -> Option<NodeKey> {
        let part = self.main();
        let row = part.parent(cell).filter(|row| part.is(*row, W, "tr"))?;
        part.parent(row).filter(|table| part.is(*table, W, "tbl"))
    }

    /// The place of the cell `cell` in its table: the index of its row among the table's rows
    /// and its own index among the cells of its row, each from 0; none when `cell` is not a
    /// cell of a row of a table.
    #[must_use]
    pub fn cell_index(&self, cell: NodeKey) -> Option<(usize, usize)> {
        let part = self.main();
        let row = part.parent(cell).filter(|row| part.is(*row, W, "tr"))?;
        let table = part.parent(row).filter(|table| part.is(*table, W, "tbl"))?;
        let index = |parent: NodeKey, node: NodeKey, local: &str| {
            part.children(parent)
                .filter(|child| part.is(*child, W, local))
                .position(|child| child == node)
        };
        Some((index(table, row, "tr")?, index(row, cell, "tc")?))
    }

    /// The order of the places `first` and `second` in the text: by the order of their
    /// paragraphs in the part, and in one paragraph by their bytes and then their sides.
    #[must_use]
    pub fn order(&self, first: EditPosition, second: EditPosition) -> Ordering {
        if first.paragraph != second.paragraph {
            let part = self.main();
            return path(part, first.paragraph).cmp(&path(part, second.paragraph));
        }
        let side = |affinity: Affinity| matches!(affinity, Affinity::After);
        first
            .offset
            .cmp(&second.offset)
            .then(side(first.affinity).cmp(&side(second.affinity)))
    }

    /// The range between the places `anchor` and `focus`, in either order.
    #[must_use]
    pub fn range_between(&self, anchor: EditPosition, focus: EditPosition) -> EditRange {
        if self.order(anchor, focus) == Ordering::Greater {
            EditRange::new(focus, anchor)
        } else {
            EditRange::new(anchor, focus)
        }
    }

    /// The place at the start of the text of the body's first paragraph.
    #[must_use]
    pub fn start(&self) -> Option<EditPosition> {
        let first = *self.paragraphs().first()?;
        Some(EditPosition::new(first, 0, Affinity::After))
    }

    /// The range of the whole text of the body, from the start of its first paragraph to the
    /// end of its last.
    #[must_use]
    pub fn whole(&self) -> Option<EditRange> {
        let paragraphs = self.paragraphs();
        self.span_of(&paragraphs)
    }

    /// The range from the start of the first of `paragraphs` to the end of the last.
    fn span_of(&self, paragraphs: &[NodeKey]) -> Option<EditRange> {
        let (first, last) = (*paragraphs.first()?, *paragraphs.last()?);
        let end = self.text(last).ok()?.text().len();
        Some(EditRange::new(
            EditPosition::new(first, 0, Affinity::After),
            EditPosition::new(last, end, Affinity::Before),
        ))
    }

    /// The paragraph whose text the body reads right before that of `paragraph`, in the same
    /// container: none for the first paragraph of the body or of a table cell, and for a
    /// paragraph right after a table.
    #[must_use]
    pub fn paragraph_before(&self, paragraph: NodeKey) -> Option<NodeKey> {
        let paragraphs = self.paragraphs();
        let at = paragraphs.iter().position(|own| *own == paragraph)?;
        let before = *paragraphs.get(at.checked_sub(1)?)?;
        self.adjacent(before, paragraph).then_some(before)
    }

    /// The paragraph whose text the body reads right after that of `paragraph`, in the same
    /// container: none for the last paragraph of the body or of a table cell, and for a
    /// paragraph right before a table.
    #[must_use]
    pub fn paragraph_after(&self, paragraph: NodeKey) -> Option<NodeKey> {
        let paragraphs = self.paragraphs();
        let at = paragraphs.iter().position(|own| *own == paragraph)?;
        let after = *paragraphs.get(at + 1)?;
        self.adjacent(paragraph, after).then_some(after)
    }

    /// Whether the paragraphs `first` and `second`, one right after the other in reading order,
    /// stand in one container: a table between them would put its own paragraphs between them.
    fn adjacent(&self, first: NodeKey, second: NodeKey) -> bool {
        self.cell_of(first) == self.cell_of(second)
    }

    /// The range of the whole text of the table cell `cell`, from the start of its first
    /// paragraph to the end of its last.
    #[must_use]
    pub fn cell_contents(&self, cell: NodeKey) -> Option<EditRange> {
        let paragraphs = self.paragraphs_in(cell);
        self.span_of(&paragraphs)
    }

    /// The cell after `cell` in its table, in the order of its rows, as the Tab key moves:
    /// none in the table's last cell.
    #[must_use]
    pub fn next_cell(&self, cell: NodeKey) -> Option<NodeKey> {
        let cells = self.cells_beside(cell)?;
        let at = cells.iter().position(|own| *own == cell)?;
        cells.get(at + 1).copied()
    }

    /// The cell before `cell` in its table, as Shift+Tab moves: none in the table's first cell.
    #[must_use]
    pub fn previous_cell(&self, cell: NodeKey) -> Option<NodeKey> {
        let cells = self.cells_beside(cell)?;
        let at = cells.iter().position(|own| *own == cell)?;
        cells.get(at.checked_sub(1)?).copied()
    }

    /// The cells of the table of `cell`, row after row, without those of tables within them.
    fn cells_beside(&self, cell: NodeKey) -> Option<Vec<NodeKey>> {
        let part = self.main();
        let row = part.parent(cell)?;
        let table = part.parent(row)?;
        Some(
            part.children(table)
                .filter(|row| part.is(*row, W, "tr"))
                .flat_map(|row| part.children(row).filter(|cell| part.is(*cell, W, "tc")))
                .collect(),
        )
    }

    /// The list of the paragraph's own list reference (`w:pPr/w:numPr`) at its level: none
    /// when it has none or names the list `0`, which takes it out of a list.
    #[must_use]
    pub fn own_list(&self, paragraph: NodeKey) -> Option<ListPlace> {
        let part = self.main();
        let reference =
            own_properties(part, paragraph).and_then(|pr| w_child(part, pr, "numPr"))?;
        let value = |local: &str| {
            w_child(part, reference, local)
                .and_then(|child| part.attribute(child, Some(W), "val"))
                .and_then(|value| value.trim().parse::<u32>().ok())
        };
        let list = value("numId").filter(|list| *list != 0)?;
        let level = value("ilvl").and_then(|level| u8::try_from(level).ok());
        Some(ListPlace::new(list, level.unwrap_or(0)))
    }

    /// The paragraph's own indent of its start side in twips, and of its first line
    /// (`w:pPr/w:ind`), each none when the paragraph does not set it.
    #[must_use]
    pub fn own_indents(&self, paragraph: NodeKey) -> (Option<i32>, Option<FirstLine>) {
        let part = self.main();
        let Some(indent) = own_properties(part, paragraph).and_then(|pr| w_child(part, pr, "ind"))
        else {
            return (None, None);
        };
        let twips = |local: &str| {
            part.attribute(indent, Some(W), local)
                .and_then(|value| value.trim().parse::<i32>().ok())
        };
        let start = twips("start").or_else(|| twips("left"));
        let unsigned = |local: &str| twips(local).and_then(|value| u32::try_from(value).ok());
        let first = unsigned("hanging")
            .map(FirstLine::Hanging)
            .or_else(|| unsigned("firstLine").map(FirstLine::Indent));
        (start, first)
    }
}

/// The paragraph's own properties (`w:pPr`).
fn own_properties(part: &XmlPart, paragraph: NodeKey) -> Option<NodeKey> {
    w_child(part, paragraph, "pPr")
}

/// The place of `node` in the part's tree: the index of each element from the top among its
/// siblings, which orders nodes as the document does.
fn path(part: &XmlPart, node: NodeKey) -> Vec<usize> {
    let mut indexes = Vec::new();
    let mut at = node;
    while let Some(parent) = part.parent(at) {
        indexes.push(
            part.children(parent)
                .position(|child| child == at)
                .unwrap_or(0),
        );
        at = parent;
    }
    indexes.reverse();
    indexes
}
