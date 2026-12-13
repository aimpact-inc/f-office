//! The check after a patch: the text blocks that the new file must have, made from the text
//! blocks of the file before and what each operation whose effect the planner knows does, and
//! their comparison with the text blocks of the new file.

use std::fmt;

use super::Position;
use crate::text_blocks::{Address, AddressStep, TextBlock, TextBlockKind};

/// What one operation does to the text blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// The paragraph's text with `find` replaced by `with`.
    Replace {
        at: Address,
        find: String,
        with: String,
    },
    /// A new paragraph with `text` and `style` before or after the block.
    Insert {
        at: Address,
        place: Position,
        text: String,
        style: Option<String>,
    },
    /// The paragraph's text with `text` at its start or at its end.
    Join {
        at: Address,
        start: bool,
        text: String,
    },
}

/// A block of the expected tree: what the new file must have where the block was, or a new
/// block.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    Paragraph {
        from: Option<Address>,
        style: Option<String>,
        /// The text, or none when the check cannot know it.
        text: Option<String>,
        before: Vec<Node>,
        after: Vec<Node>,
    },
    Table {
        from: Option<Address>,
        rows: Vec<Row>,
        before: Vec<Node>,
        after: Vec<Node>,
    },
}

/// A row of the expected tree: its cells, each with its blocks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Row {
    cells: Vec<Vec<Node>>,
}

/// The text blocks that the new file must have after a list's operations, in order: each with
/// its address, its kind, and for a paragraph its style and its text, which is none where the
/// check cannot know it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpectedBlocks {
    blocks: Vec<(Address, Expected)>,
}

/// One expected block.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Expected {
    Paragraph {
        style: Option<String>,
        text: Option<String>,
    },
    Table {
        rows: usize,
    },
}

/// How the new file's text blocks differ from the expected ones: the first difference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatch {
    /// The address where they differ.
    pub at: String,
    /// What the edits expect there.
    pub expected: String,
    /// What the new file has there.
    pub found: String,
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "at {} the new file has {}, and the edits expect {}",
            self.at, self.found, self.expected
        )
    }
}

impl std::error::Error for Mismatch {}

impl ExpectedBlocks {
    /// The text blocks that `outcomes` make of `blocks`.
    pub(super) fn new(blocks: &[TextBlock], outcomes: &[Outcome]) -> Self {
        let mut body = tree(blocks);
        for outcome in outcomes {
            apply(&mut body, outcome);
        }
        let mut flat = Vec::new();
        flatten(&body, None, &mut flat);
        Self { blocks: flat }
    }

    /// Builds expected blocks for a set of paragraph text replacements `(address, find, with)`.
    #[must_use]
    pub fn from_text_replacements(
        blocks: &[TextBlock],
        replacements: &[(Address, String, String)],
    ) -> Self {
        let outcomes: Vec<Outcome> = replacements
            .iter()
            .map(|(at, find, with)| Outcome::Replace {
                at: at.clone(),
                find: find.clone(),
                with: with.clone(),
            })
            .collect();
        Self::new(blocks, &outcomes)
    }

    /// Compares the text blocks of the new file with the expected ones.
    ///
    /// # Errors
    ///
    /// Returns the first difference.
    pub fn compare(&self, after: &[TextBlock]) -> Result<(), Mismatch> {
        for index in 0..self.blocks.len().max(after.len()) {
            let expected = self.blocks.get(index);
            let found = after.get(index);
            let same = match (expected, found) {
                (Some((address, expected)), Some(block)) => {
                    *address == block.address && expected.matches(&block.kind)
                }
                _ => false,
            };
            if !same {
                return Err(Mismatch {
                    at: expected
                        .map(|(address, _)| address.to_string())
                        .or_else(|| found.map(|block| block.address.to_string()))
                        .unwrap_or_default(),
                    expected: expected
                        .map_or_else(|| "no block".to_owned(), |(a, e)| e.describe(a)),
                    found: found.map_or_else(|| "no block".to_owned(), describe_block),
                });
            }
        }
        Ok(())
    }
}

impl Expected {
    fn matches(&self, kind: &TextBlockKind) -> bool {
        match (self, kind) {
            (
                Self::Paragraph { style, text },
                TextBlockKind::Paragraph {
                    style: found_style,
                    text: found_text,
                },
            ) => style == found_style && text.as_ref().is_none_or(|text| text == found_text),
            (Self::Table { rows }, TextBlockKind::Table { rows: found }) => rows == found,
            _ => false,
        }
    }

    fn describe(&self, address: &Address) -> String {
        match self {
            Self::Paragraph { style, text } => format!(
                "the paragraph {address} with the style {} and the text {}",
                style.as_deref().unwrap_or("of the default"),
                text.as_ref().map_or_else(
                    || "that the edits do not know".to_owned(),
                    |text| format!("{text:?}")
                )
            ),
            Self::Table { rows } => format!("the table {address} of {rows} rows"),
        }
    }
}

/// A text block of the new file, for a message.
fn describe_block(block: &TextBlock) -> String {
    match &block.kind {
        TextBlockKind::Paragraph { style, text } => format!(
            "the paragraph {} with the style {} and the text {text:?}",
            block.address,
            style.as_deref().unwrap_or("of the default")
        ),
        TextBlockKind::Table { rows } => format!("the table {} of {rows} rows", block.address),
    }
}

/// The tree of the text blocks `blocks`, which come in the order of the document, a table
/// before the blocks of its cells.
fn tree(blocks: &[TextBlock]) -> Vec<Node> {
    let mut body = Vec::new();
    for block in blocks {
        let node = match &block.kind {
            TextBlockKind::Paragraph { style, text } => Node::Paragraph {
                from: Some(block.address.clone()),
                style: style.clone(),
                text: Some(text.clone()),
                before: Vec::new(),
                after: Vec::new(),
            },
            TextBlockKind::Table { rows } => Node::Table {
                from: Some(block.address.clone()),
                rows: vec![Row::default(); *rows],
                before: Vec::new(),
                after: Vec::new(),
            },
        };
        if let Some(container) = container(&mut body, block.address.container()) {
            container.push(node);
        }
    }
    body
}

/// The blocks of the cell or the body that `steps` name, in the tree `body`, as the blocks of
/// the file before number them.
fn container<'t>(body: &'t mut Vec<Node>, steps: &[AddressStep]) -> Option<&'t mut Vec<Node>> {
    let [
        AddressStep::Table(table),
        AddressStep::Row(row),
        AddressStep::Cell(cell),
        rest @ ..,
    ] = steps
    else {
        return steps.is_empty().then_some(body);
    };
    let Node::Table { rows, .. } = body
        .iter_mut()
        .filter(|node| matches!(node, Node::Table { .. }))
        .nth(table.get() - 1)?
    else {
        return None;
    };
    let row = rows.get_mut(row.get() - 1)?;
    if row.cells.len() < cell.get() {
        row.cells.resize_with(cell.get(), Vec::new);
    }
    container(row.cells.get_mut(cell.get() - 1)?, rest)
}

/// The block of the file before at `at` in the tree `nodes`.
fn node<'t>(nodes: &'t mut [Node], at: &Address) -> Option<&'t mut Node> {
    for node in nodes {
        if node.from() == Some(at) {
            return Some(node);
        }
        if let Node::Table { rows, .. } = node {
            for cell in rows.iter_mut().flat_map(|row| row.cells.iter_mut()) {
                if let Some(found) = self::node(cell, at) {
                    return Some(found);
                }
            }
        }
    }
    None
}

impl Node {
    /// A new paragraph with `style` and `text`.
    const fn new_paragraph(style: Option<String>, text: String) -> Self {
        Self::Paragraph {
            from: None,
            style,
            text: Some(text),
            before: Vec::new(),
            after: Vec::new(),
        }
    }

    /// The address of the block of the file before, or none for a new block.
    fn from(&self) -> Option<&Address> {
        match self {
            Self::Paragraph { from, .. } | Self::Table { from, .. } => from.as_ref(),
        }
    }
}

/// Makes `outcome` in the tree `body`.
fn apply(body: &mut [Node], outcome: &Outcome) {
    match outcome {
        Outcome::Replace { at, find, with } => {
            if let Some(Node::Paragraph { text, .. }) = node(body, at) {
                *text = text
                    .take()
                    .filter(|text| text.matches(find.as_str()).count() == 1)
                    .map(|text| text.replacen(find.as_str(), with, 1));
            }
        }
        Outcome::Insert {
            at,
            place,
            text,
            style,
        } => {
            let new = Node::new_paragraph(style.clone(), text.clone());
            if let Some(Node::Paragraph { before, after, .. } | Node::Table { before, after, .. }) =
                node(body, at)
            {
                if *place == Position::Before {
                    before.push(new);
                } else {
                    after.push(new);
                }
            }
        }
        Outcome::Join {
            at,
            start,
            text: joined,
        } => {
            if let Some(Node::Paragraph { text, .. }) = node(body, at) {
                *text = text.take().map(|text| {
                    if *start {
                        format!("{joined}{text}")
                    } else {
                        format!("{text}{joined}")
                    }
                });
            }
        }
    }
}

/// The expected blocks of `nodes`, the blocks of the body when `within` is none, or else of the
/// cell at that address, numbered as the new file numbers them.
fn flatten(nodes: &[Node], within: Option<&Address>, out: &mut Vec<(Address, Expected)>) {
    let (mut paragraphs, mut tables) = (0, 0);
    let mut emit = |node: &Node, out: &mut Vec<(Address, Expected)>| match node {
        Node::Paragraph { style, text, .. } => {
            paragraphs += 1;
            let step = AddressStep::Paragraph(number(paragraphs));
            out.push((
                Address::within(within, step),
                Expected::Paragraph {
                    style: style.clone(),
                    text: text.clone(),
                },
            ));
        }
        Node::Table { rows, .. } => {
            tables += 1;
            let table = Address::within(within, AddressStep::Table(number(tables)));
            out.push((table.clone(), Expected::Table { rows: rows.len() }));
            for (row_index, row) in rows.iter().enumerate() {
                let row_address = table.then(AddressStep::Row(number(row_index + 1)));
                for (cell_index, cell) in row.cells.iter().enumerate() {
                    let cell_address = row_address.then(AddressStep::Cell(number(cell_index + 1)));
                    flatten(cell, Some(&cell_address), out);
                }
            }
        }
    };
    for node in nodes {
        let (Node::Paragraph { before, after, .. } | Node::Table { before, after, .. }) = node;
        for new in before {
            emit(new, out);
        }
        emit(node, out);
        for new in after {
            emit(new, out);
        }
    }
}

/// The number, from 1, of the block, row or cell that `count` ends.
fn number(count: usize) -> std::num::NonZeroUsize {
    std::num::NonZeroUsize::MIN.saturating_add(count.saturating_sub(1))
}
