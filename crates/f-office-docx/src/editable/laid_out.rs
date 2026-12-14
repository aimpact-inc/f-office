//! Where the layout's story text shows the blocks of an editable document: the blocks that hold
//! the paragraph of the text at each address, and the places in that paragraph's text of the
//! places of the editable paragraphs that it shows.

use std::collections::HashMap;

use super::nodes::{BlockNode, BreakKind, DocPosition, InlineNode, NodeId, OpaqueKind, TableNode};
use super::{EditableDoc, NodeLoc, ParagraphNode, StoryId};
use crate::body::BlockSteps;
use crate::text_blocks::{Address, AddressStep};
use crate::text_map::{BreakText, ParagraphHead};

/// What the layout's reader makes of a top-level block of a story once it has taken the story's
/// tracked changes as its settings say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockReading {
    /// The block holds these steps of the addresses of the story's text.
    Steps(BlockSteps),
    /// The paragraph is a **Joined paragraph**: its mark goes, and its text shows at the start of
    /// the text of the next paragraph, at that paragraph's step.
    Joins,
}

/// The readings of the top-level blocks of a story whose reading is not one paragraph step, by
/// block: every opaque block, and each paragraph that joins the next or that the reader reads
/// as no paragraph. A block that is not in it, such as a block that an edit made, takes the
/// reading of its kind: a paragraph one paragraph step, an editable table one table step, and
/// an opaque block none.
pub(crate) type BlockReadings = HashMap<NodeId, BlockReading>;

/// The steps of `address` past the story step of a header or a footer, which the editable
/// document's story names.
fn story_steps(address: &Address) -> &[AddressStep] {
    match address.steps().split_first() {
        Some((AddressStep::Header(_) | AddressStep::Footer(_), rest)) => rest,
        _ => address.steps(),
    }
}

/// The paragraph of the editable table `table` that the steps `inner` below the table's step
/// name: a row, a cell and a paragraph of that cell, each counted from 1.
fn cell_paragraph<'a>(table: &'a TableNode, inner: &[AddressStep]) -> Option<&'a ParagraphNode> {
    let [
        AddressStep::Row(row),
        AddressStep::Cell(cell),
        AddressStep::Paragraph(paragraph),
    ] = inner
    else {
        return None;
    };
    table
        .rows
        .get(row.get() - 1)?
        .cells
        .get(cell.get() - 1)?
        .paragraphs
        .get(paragraph.get() - 1)
}

/// The steps that a top-level block of a story takes among the steps that begin the addresses
/// of the story's text, and the paragraph and table steps that the blocks before it take.
#[derive(Clone, Copy, Debug)]
struct BlockPlace {
    /// The paragraph and table steps of the blocks before it.
    before: (usize, usize),
    /// Its own reading.
    own: BlockReading,
    /// Whether it is an editable paragraph, which holds its own paragraph and none of the
    /// paragraphs of the text boxes in it.
    paragraph: bool,
}

impl BlockPlace {
    /// Whether the block holds the paragraph at `address`, past the story step of a header or a
    /// footer. A joined paragraph holds the paragraph of the next paragraph step.
    fn holds(&self, address: &Address) -> bool {
        let Some((&first, inner)) = story_steps(address).split_first() else {
            return false;
        };
        let (paragraphs, tables) = self.before;
        let own = match self.own {
            BlockReading::Steps(own) => own,
            BlockReading::Joins => {
                return matches!(first, AddressStep::Paragraph(number)
                    if number.get() == paragraphs + 1 && inner.is_empty());
            }
        };
        match first {
            AddressStep::Paragraph(number) => {
                // A paragraph holds no address below its own paragraph step.
                (!self.paragraph || inner.is_empty())
                    && (paragraphs + 1..=paragraphs + own.paragraphs).contains(&number.get())
            }
            AddressStep::Table(number) => {
                (tables + 1..=tables + own.tables).contains(&number.get())
            }
            AddressStep::Footnote(number) | AddressStep::Endnote(number) => {
                own.note == Some(number)
            }
            _ => false,
        }
    }
}

/// Each of `blocks`, the top-level blocks of a story, with its [`BlockPlace`] by the story's
/// `readings`.
fn block_places<'a>(
    blocks: &'a [BlockNode],
    readings: &'a BlockReadings,
) -> impl Iterator<Item = (&'a BlockNode, BlockPlace)> {
    blocks.iter().scan((0, 0), move |before, block| {
        let paragraph = matches!(block, BlockNode::Paragraph(_));
        let own = readings.get(&block.id()).copied().unwrap_or_else(|| {
            BlockReading::Steps(BlockSteps {
                paragraphs: usize::from(paragraph),
                tables: usize::from(matches!(block, BlockNode::Table(_))),
                ..BlockSteps::default()
            })
        });
        let place = BlockPlace {
            before: *before,
            own,
            paragraph,
        };
        if let BlockReading::Steps(own) = own {
            before.0 += own.paragraphs;
            before.1 += own.tables;
        }
        Some((block, place))
    })
}

/// The breaks of the paragraphs `parts`, which one paragraph of the layout's text shows in
/// order, that its text does not show, by part, as `breaks` says the paragraph's text shows
/// them: every page and column break where they do nothing; none where they end their lines as
/// text-wrapping breaks do; and in the body's flow the page break that ends the text when
/// `drops_end_page_break`, where the layout keeps no line for the paragraph mark after such a
/// break, and, unless `column_break_line_has_room`, each column break that starts a line, after
/// the start of the text or after another break with no node that shows text between them,
/// since the layout gives a line that holds only a column break no room and no text then.
fn hidden_breaks(
    parts: &[&ParagraphNode],
    breaks: BreakText,
    (drops_end_page_break, column_break_line_has_room): (bool, bool),
) -> Vec<Vec<usize>> {
    let indexes = |keep: &dyn Fn(&InlineNode) -> bool| -> Vec<Vec<usize>> {
        parts
            .iter()
            .map(|paragraph| {
                (0..paragraph.children.len())
                    .filter(|&index| paragraph.children.get(index).is_some_and(keep))
                    .collect()
            })
            .collect()
    };
    match breaks {
        BreakText::Nothing => {
            return indexes(&|child| {
                matches!(
                    child,
                    InlineNode::Break {
                        kind: BreakKind::Page | BreakKind::Column,
                        ..
                    }
                )
            });
        }
        BreakText::LineEnd => return indexes(&|_| false),
        BreakText::Flow => {}
    }
    let mut hidden = indexes(&|_| false);
    if !column_break_line_has_room {
        let mut line_start = true;
        for (own, paragraph) in hidden.iter_mut().zip(parts) {
            for (index, child) in paragraph.children.iter().enumerate() {
                match child {
                    InlineNode::Break {
                        kind: BreakKind::Column,
                        ..
                    } => {
                        if line_start {
                            own.push(index);
                        }
                        line_start = true;
                    }
                    InlineNode::Break {
                        kind: BreakKind::Line | BreakKind::Page,
                        ..
                    } => line_start = true,
                    other => line_start &= !other.shows_text(),
                }
            }
        }
    }
    if drops_end_page_break {
        let end = parts.iter().enumerate().rev().find_map(|(at, paragraph)| {
            let index = paragraph.last_shown()?;
            Some((at, index, paragraph.children.get(index)?))
        });
        if let Some((
            at,
            index,
            InlineNode::Break {
                kind: BreakKind::Page,
                ..
            },
        )) = end
            && let Some(own) = hidden.get_mut(at)
        {
            own.push(index);
        }
    }
    hidden
}

/// The editable paragraphs that one paragraph of the layout's story text shows: the joined
/// paragraphs, in order, and then the paragraph whose step it is, whose properties and list
/// label it takes.
struct LaidOutParagraph<'a> {
    /// The paragraphs, the one whose step it is last.
    parts: Vec<&'a ParagraphNode>,
    /// The byte length of the list label that starts its text.
    label: usize,
    /// For each part, the indexes among its inline nodes of the breaks that the text does not
    /// show (see [`hidden_breaks`]).
    hidden: Vec<Vec<usize>>,
}

impl LaidOutParagraph<'_> {
    /// The indexes of the breaks that the text does not show among the inline nodes of the part
    /// `part`.
    fn hidden_in(&self, part: usize) -> &[usize] {
        self.hidden.get(part).map_or(&[], Vec::as_slice)
    }

    /// The byte length of the text that the part `part` shows.
    fn shown_len(&self, part: usize) -> usize {
        self.parts.get(part).map_or(0, |paragraph| {
            paragraph.doc_offset_to_viewer_offset(paragraph.text_len(), self.hidden_in(part))
        })
    }
}

impl EditableDoc {
    /// The top-level blocks of `story` that hold the paragraph of the layout's story text at
    /// `address` (**Address**), in order: the joined paragraphs whose text it shows first, and
    /// last the paragraph that the address's first block step names, or the opaque block, such
    /// as a table, a content control or a note, whose steps hold that step. The story step of a
    /// header or a footer is passed over, since `story` names the part; the step of a note names
    /// a note of a notes story. Empty when no block holds the step, or when the address names a
    /// text box in a paragraph, whose text is a story of its own.
    fn blocks_at_address(&self, story: StoryId, address: &Address) -> Vec<&BlockNode> {
        let Some(tree) = self.stories.get(&story) else {
            return Vec::new();
        };
        block_places(&tree.blocks, &tree.readings)
            .filter(|(_, place)| place.holds(address))
            .map(|(block, _)| block)
            .collect()
    }

    /// The top-level block of `story` that holds the paragraph of the layout's story text at
    /// `address` (**Address**) as its own: the paragraph that the address's first block step
    /// names, or the opaque block, such as a table, a content control or a note, whose steps
    /// hold that step; not a joined paragraph, whose text the paragraph shows before that of
    /// the block. The story step of a header or a footer is passed over, since `story` names the
    /// part; the step of a note names a note of a notes story. None when no block holds the
    /// step, or when the address names a text box in a paragraph, whose text is a story of its
    /// own.
    #[must_use]
    pub fn block_at_address(&self, story: StoryId, address: &Address) -> Option<&BlockNode> {
        self.blocks_at_address(story, address).pop()
    }

    /// The address (**Address**) of the paragraph of the layout's text of the body that the
    /// body's top-level paragraph `id` lays out as its own: the paragraph step after the
    /// paragraph steps of the blocks before it, which counts no table. None when the body has no
    /// such top-level paragraph, or the reader joins it to the next paragraph (**Joined
    /// paragraph**) or reads it as no paragraph.
    #[must_use]
    pub fn body_paragraph_address(&self, id: NodeId) -> Option<Address> {
        let tree = self.stories.get(&StoryId::Body)?;
        let (_, place) =
            block_places(&tree.blocks, &tree.readings).find(|(block, _)| block.id() == id)?;
        match place.own {
            BlockReading::Steps(own) if place.paragraph && own.paragraphs == 1 => {
                Some(Address::top(AddressStep::Paragraph(
                    crate::text_blocks::number(place.before.0 + 1),
                )))
            }
            BlockReading::Steps(_) | BlockReading::Joins => None,
        }
    }

    /// The index of the first paragraph of the layout's text of `story` that the top-level block
    /// or the paragraph of an editable table's cell `id` holds, among `heads`, the heads of the
    /// paragraphs of that text in its order (**Paragraph head**); as [`Self::block_at_address`]
    /// reads an address, and for a joined paragraph the paragraph that shows its text. None when
    /// the story has no such block or paragraph, or the text holds no paragraph of it.
    #[must_use]
    pub fn story_paragraph_index(
        &self,
        story: StoryId,
        id: NodeId,
        heads: &[ParagraphHead],
    ) -> Option<usize> {
        let addresses = heads.iter().map(|head| head.address.as_ref());
        let tree = self.stories.get(&story)?;
        let loc = tree.node_loc(id)?;
        let block = tree.blocks.get(loc.block_idx())?.id();
        let (_, place) =
            block_places(&tree.blocks, &tree.readings).find(|(own, _)| own.id() == block)?;
        let NodeLoc::Cell {
            row, col, para_idx, ..
        } = loc
        else {
            return addresses
                .clone()
                .position(|address| address.is_some_and(|address| place.holds(address)));
        };
        let in_cell = [
            AddressStep::Table(crate::text_blocks::number(place.before.1 + 1)),
            AddressStep::Row(crate::text_blocks::number(row + 1)),
            AddressStep::Cell(crate::text_blocks::number(col + 1)),
            AddressStep::Paragraph(crate::text_blocks::number(para_idx + 1)),
        ];
        addresses
            .clone()
            .position(|address| address.is_some_and(|address| story_steps(address) == in_cell))
    }

    /// The editable paragraphs that the paragraph of the layout's text of `story` with the head
    /// `head` shows; none when it has no address or the block whose step it is is no paragraph.
    fn laid_out_paragraph(
        &self,
        story: StoryId,
        head: &ParagraphHead,
    ) -> Option<LaidOutParagraph<'_>> {
        let address = head.address.as_ref()?;
        let blocks = self.blocks_at_address(story, address);
        let in_cell = matches!(blocks.as_slice(), [.., BlockNode::Table(_)]);
        let parts: Vec<&ParagraphNode> = match blocks.as_slice() {
            [.., BlockNode::Table(table)] => {
                let (_, inner) = story_steps(address).split_first()?;
                vec![cell_paragraph(table, inner)?]
            }
            _ => blocks
                .into_iter()
                .map(|block| match block {
                    BlockNode::Paragraph(paragraph) => Some(paragraph),
                    BlockNode::Table(_) | BlockNode::Opaque(_) => None,
                })
                .collect::<Option<_>>()?,
        };
        if parts.is_empty() {
            return None;
        }
        let label = usize::try_from(head.label_len).ok()?;
        let hidden = hidden_breaks(
            &parts,
            head.breaks,
            (
                self.style_context.page_break_mark == crate::lines::PageBreakMark::Dropped,
                in_cell || self.style_context.mode_rules.column_break_line_has_height(),
            ),
        );
        Some(LaidOutParagraph {
            parts,
            label,
            hidden,
        })
    }

    /// The text that the editable document gives the paragraph of the layout's text of `story`
    /// with the head `head`, past its list label: the text that each paragraph that it shows
    /// shows, in order, with each opaque inline node's rendered text, and without the page and
    /// column breaks that the layout's text does not show.
    /// None when it has no address or the block whose step it is is no paragraph.
    #[must_use]
    pub fn laid_out_text(&self, story: StoryId, head: &ParagraphHead) -> Option<String> {
        let laid_out = self.laid_out_paragraph(story, head)?;
        Some(
            laid_out
                .parts
                .iter()
                .enumerate()
                .map(|(at, paragraph)| paragraph.shown_text(laid_out.hidden_in(at)))
                .collect(),
        )
    }

    /// The byte offset, in the text of the paragraph of the layout's text of `story` with the
    /// head `head`, of the place `offset` of the editable paragraph `id` that it shows: past its
    /// list label, the text of the paragraphs that it shows before `id`, and the text that `id`
    /// shows before `offset`. None when that paragraph does not show `id`.
    #[must_use]
    pub fn laid_out_offset(
        &self,
        story: StoryId,
        head: &ParagraphHead,
        (id, offset): (NodeId, usize),
    ) -> Option<usize> {
        let laid_out = self.laid_out_paragraph(story, head)?;
        let at = laid_out
            .parts
            .iter()
            .position(|paragraph| paragraph.id == id)?;
        let before: usize = (0..at).map(|part| laid_out.shown_len(part)).sum();
        let paragraph = laid_out.parts.get(at)?;
        let own = paragraph.doc_offset_to_viewer_offset(offset, laid_out.hidden_in(at));
        Some(laid_out.label + before + own)
    }

    /// The position of the editable document that the byte `offset` of the text of the
    /// paragraph of the layout's text of `story` with the head `head` shows: in the paragraph
    /// that it shows whose text holds the offset past the list label, a place between two of
    /// them at the start of the later one; the start of an opaque block that is no table. None
    /// in a table, whose text the editable document keeps as one block, or when the head has no
    /// address or no block holds it.
    #[must_use]
    pub fn position_at_laid_out(
        &self,
        story: StoryId,
        head: &ParagraphHead,
        offset: usize,
    ) -> Option<DocPosition> {
        let Some(laid_out) = self.laid_out_paragraph(story, head) else {
            return match self.block_at_address(story, head.address.as_ref()?)? {
                BlockNode::Opaque(opaque) if opaque.kind != OpaqueKind::Table => {
                    Some(DocPosition::new(story, opaque.id, 0))
                }
                _ => None,
            };
        };
        let mut rest = offset.saturating_sub(laid_out.label);
        let last = laid_out.parts.len().saturating_sub(1);
        for (at, paragraph) in laid_out.parts.iter().enumerate() {
            let len = laid_out.shown_len(at);
            if at == last || rest < len {
                let own = paragraph.viewer_offset_to_doc_offset(rest, laid_out.hidden_in(at));
                return Some(DocPosition::new(story, paragraph.id, own));
            }
            rest -= len;
        }
        None
    }
}
