//! The elements of an editable part that the reader read each paragraph, table, row, cell and
//! run of the body from (**Source index**), so that an edit finds the element of what the
//! layout shows by identity, never by counting blocks. Each paragraph knows its element, the
//! paragraphs whose content it joined, the containers around it, its address and the element of
//! each of its runs.

use std::collections::HashMap;

use f_office_xml::{NodeKey, XmlPart};

use crate::body::{Block, Content, Paragraph, ParagraphId};
use crate::floating::Floating;
use crate::ns::{MC, W};
use crate::revisions::MarkupMode;
use crate::table::Table;
use crate::text_addresses::body_addresses;
use crate::text_blocks::Address;
use crate::text_source::TextSourceMap;

#[cfg(test)]
mod tests;

/// The story of the document that a paragraph belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StoryKey {
    /// The body of the main document part, with the text boxes of its paragraphs.
    Body,
}

/// What an element that holds a paragraph is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ContainerKind {
    /// A content control (`w:sdt`).
    ContentControl,
    /// The content of a content control (`w:sdtContent`).
    ContentControlContent,
    /// Custom XML (`w:customXml`).
    CustomXml,
    /// A smart tag (`w:smartTag`).
    SmartTag,
    /// Alternate content (`mc:AlternateContent`).
    AlternateContent,
    /// A choice of alternate content (`mc:Choice`).
    Choice,
    /// The fallback of alternate content (`mc:Fallback`).
    Fallback,
    /// A table (`w:tbl`).
    Table,
    /// A table row (`w:tr`).
    Row,
    /// A table cell (`w:tc`).
    Cell,
    /// The content of a text box (`w:txbxContent`).
    TextBox,
    /// A paragraph (`w:p`), such as the paragraph that holds a text box.
    Paragraph,
    /// A run (`w:r`).
    Run,
    /// Another element, such as a drawing's elements around a text box.
    Other,
}

impl ContainerKind {
    /// The kind of the element `node` of `part`.
    fn of(part: &XmlPart, node: NodeKey) -> Self {
        const KINDS: [(&str, &str, ContainerKind); 13] = [
            (W, "sdt", ContainerKind::ContentControl),
            (W, "sdtContent", ContainerKind::ContentControlContent),
            (W, "customXml", ContainerKind::CustomXml),
            (W, "smartTag", ContainerKind::SmartTag),
            (MC, "AlternateContent", ContainerKind::AlternateContent),
            (MC, "Choice", ContainerKind::Choice),
            (MC, "Fallback", ContainerKind::Fallback),
            (W, "tbl", ContainerKind::Table),
            (W, "tr", ContainerKind::Row),
            (W, "tc", ContainerKind::Cell),
            (W, "txbxContent", ContainerKind::TextBox),
            (W, "p", ContainerKind::Paragraph),
            (W, "r", ContainerKind::Run),
        ];
        KINDS
            .iter()
            .find(|(namespace, local, _)| part.is(node, namespace, local))
            .map_or(Self::Other, |(_, _, kind)| *kind)
    }
}

/// An element that holds a paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Container {
    /// The element.
    pub node: NodeKey,
    /// What it is.
    pub kind: ContainerKind,
}

/// The elements between the element of a paragraph's story, such as `w:body`, and the
/// paragraph, from the outermost, at any depth (**Container path**).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ContainerPath(Vec<Container>);

impl ContainerPath {
    /// The path of `node` of `part`: its ancestors below the story's element, from the
    /// outermost.
    fn of(part: &XmlPart, node: NodeKey) -> Self {
        let mut path = Vec::new();
        let mut at = part.parent(node);
        while let Some(key) = at {
            if part.is(key, W, "body") {
                break;
            }
            path.push(Container {
                node: key,
                kind: ContainerKind::of(part, key),
            });
            at = part.parent(key);
        }
        path.reverse();
        Self(path)
    }

    /// The containers, from the outermost.
    #[must_use]
    pub fn as_slice(&self) -> &[Container] {
        &self.0
    }

    /// The kinds of the containers, from the outermost.
    pub fn kinds(&self) -> impl Iterator<Item = ContainerKind> + '_ {
        self.0.iter().map(|container| container.kind)
    }
}

/// Where the reader read a paragraph of the layout from (**Paragraph source**).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParagraphSource {
    /// The paragraph.
    pub id: ParagraphId,
    /// Its element: the `w:p` whose mark ends it.
    pub node: NodeKey,
    /// The paragraphs whose content it shows, in order: those whose deleted marks joined them
    /// to it, then its own element.
    pub segments: Vec<NodeKey>,
    /// Its story.
    pub story: StoryKey,
    /// Its address, as the text blocks and the text map give it.
    pub address: Option<Address>,
    /// The elements that hold it.
    pub containers: ContainerPath,
    /// The element (`w:r`) of each run of the paragraph as read, in order; none for a run that
    /// F-Office made itself, such as the value of a field that it computes.
    pub runs: Vec<Option<NodeKey>>,
}

impl ParagraphSource {
    /// The text of its segments in the current version of `part`, with the map between that
    /// text and the places of its source, which holds the content of its tracked changes that
    /// the reader shows in `markup`.
    #[must_use]
    pub fn text(&self, part: &XmlPart, markup: MarkupMode) -> TextSourceMap {
        TextSourceMap::of_segments(part, &self.segments, markup)
            .unwrap_or_else(|| TextSourceMap::of(part, self.node, markup))
    }
}

/// Where the reader read a table of the layout from.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TableSource {
    /// Its element (`w:tbl`).
    pub node: NodeKey,
    /// The elements that hold it.
    pub containers: ContainerPath,
    /// Its rows, in order.
    pub rows: Vec<RowSource>,
}

/// Where the reader read a row of a table from.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RowSource {
    /// Its element (`w:tr`), if the reader read it from one.
    pub node: Option<NodeKey>,
    /// The element (`w:tc`) of each of its cells, in order.
    pub cells: Vec<Option<NodeKey>>,
}

/// The sources of the paragraphs and tables of a story (**Source index**).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct SourceIndex {
    paragraphs: Vec<ParagraphSource>,
    by_id: HashMap<ParagraphId, usize>,
    by_node: HashMap<NodeKey, usize>,
    by_address: HashMap<Address, usize>,
    tables: Vec<TableSource>,
    by_table: HashMap<NodeKey, usize>,
    made: Vec<ParagraphId>,
    markup_mode: MarkupMode,
}

impl SourceIndex {
    /// The sources of the body's `blocks`, which the reader read from the version of the main
    /// part that `part` holds as its original, or from versions of it that it made
    /// ([`XmlPart::document_of`]).
    /// The reader read the tracked changes in `markup`.
    pub(crate) fn of_body(part: &XmlPart, blocks: &[Block], markup: MarkupMode) -> Self {
        let mut index = Self {
            markup_mode: markup,
            ..Self::default()
        };
        let mut walk = Walk {
            part,
            addresses: body_addresses(blocks, (0, 0)),
            index: &mut index,
        };
        walk.blocks(blocks);
        index
    }

    /// The paragraphs, in the order of the story, each text box's after the paragraph that
    /// holds it.
    #[must_use]
    pub fn paragraphs(&self) -> &[ParagraphSource] {
        &self.paragraphs
    }

    /// The source of the paragraph `id`.
    #[must_use]
    pub fn paragraph(&self, id: ParagraphId) -> Option<&ParagraphSource> {
        self.by_id.get(&id).and_then(|at| self.paragraphs.get(*at))
    }

    /// The source of the paragraph whose content the element `node` (a `w:p`) gives.
    #[must_use]
    pub fn paragraph_of(&self, node: NodeKey) -> Option<&ParagraphSource> {
        self.by_node
            .get(&node)
            .and_then(|at| self.paragraphs.get(*at))
    }

    /// The source of the paragraph at `address`.
    #[must_use]
    pub fn paragraph_at(&self, address: &Address) -> Option<&ParagraphSource> {
        self.by_address
            .get(address)
            .and_then(|at| self.paragraphs.get(*at))
    }

    /// The tables, in the order of the story, each nested table after the table that holds it.
    #[must_use]
    pub fn tables(&self) -> &[TableSource] {
        &self.tables
    }

    /// The source of the table whose element is `node`.
    #[must_use]
    pub fn table_of(&self, node: NodeKey) -> Option<&TableSource> {
        self.by_table.get(&node).and_then(|at| self.tables.get(*at))
    }

    /// The markup mode in which the reader read the tracked changes, which the text of each
    /// paragraph follows ([`ParagraphSource::text`]).
    #[must_use]
    pub const fn markup(&self) -> MarkupMode {
        self.markup_mode
    }

    /// The text of the paragraph `source` of this index in the current version of `part`, as
    /// the reader read it ([`ParagraphSource::text`] in [`Self::markup`]).
    #[must_use]
    pub fn text(&self, part: &XmlPart, source: &ParagraphSource) -> TextSourceMap {
        source.text(part, self.markup_mode)
    }

    /// The paragraphs that F-Office made itself, which have no element.
    #[must_use]
    pub fn made(&self) -> &[ParagraphId] {
        &self.made
    }
}

/// The walk of the blocks of a story that fills a [`SourceIndex`].
struct Walk<'w> {
    part: &'w XmlPart,
    addresses: HashMap<ParagraphId, Address>,
    index: &'w mut SourceIndex,
}

impl Walk<'_> {
    fn blocks(&mut self, blocks: &[Block]) {
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => {
                    self.paragraph(paragraph);
                    self.text_boxes(paragraph);
                }
                Block::Table(table) => self.table(table),
            }
        }
    }

    fn paragraph(&mut self, paragraph: &Paragraph) {
        let part = self.part;
        let Some(node) = paragraph.source.key(part) else {
            self.index.made.push(paragraph.id);
            return;
        };
        let source = ParagraphSource {
            id: paragraph.id,
            node,
            segments: paragraph.source.segments(part),
            story: StoryKey::Body,
            address: self.addresses.remove(&paragraph.id),
            containers: ContainerPath::of(part, node),
            runs: paragraph
                .runs
                .iter()
                .map(|run| run.source.key(part))
                .collect(),
        };
        let at = self.index.paragraphs.len();
        self.index.by_id.insert(source.id, at);
        for segment in &source.segments {
            self.index.by_node.insert(*segment, at);
        }
        if let Some(address) = &source.address {
            self.index.by_address.insert(address.clone(), at);
        }
        self.index.paragraphs.push(source);
    }

    /// The paragraphs of the text boxes of `paragraph`, in its order: each floating or inline
    /// drawing's text box and then those of the parts of its group.
    fn text_boxes(&mut self, paragraph: &Paragraph) {
        for content in paragraph.runs.iter().flat_map(|run| &run.content) {
            match content {
                Content::Floating(floating) => self.drawing(floating),
                Content::Drawing(drawing) => self.drawing(&drawing.shape),
                _ => {}
            }
        }
    }

    fn drawing(&mut self, drawing: &Floating) {
        self.blocks(&drawing.blocks);
        for (_, _, part) in &drawing.parts {
            self.drawing(part);
        }
    }

    fn table(&mut self, table: &Table) {
        let part = self.part;
        if let Some(node) = table.source.key(part) {
            let rows = table
                .rows
                .iter()
                .map(|row| RowSource {
                    node: row.source.key(part),
                    cells: row.cells.iter().map(|cell| cell.source.key(part)).collect(),
                })
                .collect();
            self.index.by_table.insert(node, self.index.tables.len());
            self.index.tables.push(TableSource {
                node,
                containers: ContainerPath::of(part, node),
                rows,
            });
        }
        for cell in table.rows.iter().flat_map(|row| &row.cells) {
            self.blocks(&cell.blocks);
        }
    }
}
