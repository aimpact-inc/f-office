//! The one engine of the edits of a document's source (**Transaction**). Every edit, of the
//! editor, of `foffice` or of an MCP tool, changes the XML of the document's parts through it,
//! as one transaction that either makes a new version of the source or leaves the version as it
//! was. A transaction gives its **Commit**: the versions before and after it, what it changed
//! (**Change set**), where each place of the text before it lies after it (**Position map**) and
//! the selection after it. A layout reads again only what the change set names, in its place.
//!
//! The versions share every node that they did not change, so the history keeps each version
//! for undo and redo at the cost of what its transaction changed, and an undo makes the earlier
//! version current again as it was, with the identities of its nodes. Each publication of a
//! version, by a transaction, an undo or a redo, takes the next **Publication revision**, which
//! only rises: a worker's result for an older revision never replaces a newer one.

mod history;
pub(crate) mod lower;
mod markup;
mod navigation;
mod parts;
mod positions;
pub(crate) mod staged;
pub(crate) mod styles;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use crate::patch::Inline;
use crate::revisions::MarkupMode;
use crate::sources::StoryKey;
use crate::{BorderLine, LinkTarget};

pub use crate::text_source::{Affinity, TextSourceMap};
pub use f_office_xml::{NodeKey, XmlPart};
pub use history::HistoryLimits;
pub use lower::clipboard::Fragment;
pub use lower::definitions::BuiltInStyle;
pub use lower::format::{FirstLine, FontSlot, ParagraphProperty, RunProperty, TabStopKind};
pub use lower::lists::{LevelDefinition, ListDefinition, ListPlace};
pub use lower::rich::{BreakKind, PageOrientation, SectionProperty, SectionStart};
pub use lower::table::{CellAlignment, CellBorderSides, CellProperty, NewTable};
pub use parts::ChangedPart;
pub use positions::PositionMap;

use history::{History, HistoryStep};
use lower::Work;
use lower::numbers::NextNumbers;
pub(crate) use parts::SourceParts;

mod query;
pub(crate) use query::Formats;
pub use query::format::{ListKind, SelectionFormat, TabStop, TriState};
pub use query::{FindQuery, PageSetup, WordCount};

/// A place in the text of a paragraph of a document's source (**Edit position**): the
/// paragraph's own `w:p` element, the byte of its text ([`TextSourceMap::text`]) and the side
/// that the place takes where two places of the source meet there, such as the end of a bold
/// run and the start of the run after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct EditPosition {
    /// The paragraph's own `w:p` element.
    pub paragraph: NodeKey,
    /// The byte of the paragraph's text, on a boundary of its characters.
    pub offset: usize,
    /// The side that the place takes where two places of the source meet.
    pub affinity: Affinity,
}

impl EditPosition {
    /// The place at the byte `offset` of the text of the paragraph `paragraph`, on the side
    /// `affinity`.
    #[must_use]
    pub const fn new(paragraph: NodeKey, offset: usize, affinity: Affinity) -> Self {
        Self {
            paragraph,
            offset,
            affinity,
        }
    }

    /// The place at the byte `offset` of the text of `paragraph` on the side that text typed
    /// there joins: the text before it, or at the start of the paragraph the text after it.
    #[must_use]
    pub const fn typing(paragraph: NodeKey, offset: usize) -> Self {
        let affinity = if offset == 0 {
            Affinity::After
        } else {
            Affinity::Before
        };
        Self::new(paragraph, offset, affinity)
    }
}

/// The text between two places of a document's source, the first before the second in the
/// order of the document (**Edit range**).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct EditRange {
    /// Where the range starts.
    pub start: EditPosition,
    /// Where the range ends.
    pub end: EditPosition,
}

impl EditRange {
    /// The range from `start` to `end`.
    #[must_use]
    pub const fn new(start: EditPosition, end: EditPosition) -> Self {
        Self { start, end }
    }

    /// The empty range at `at`, such as a caret.
    #[must_use]
    pub const fn caret(at: EditPosition) -> Self {
        Self { start: at, end: at }
    }

    /// Whether the range ends right at byte 0 of a later paragraph without entering its text, as
    /// triple-click, last-sentence selection and `Shift+Down` from column 0 produce: text-span
    /// edits cross the paragraph break into `end.paragraph`, whereas paragraph formatting and
    /// format readout stop before it.
    #[must_use]
    pub fn ends_at_paragraph_start(&self) -> bool {
        self.start.paragraph != self.end.paragraph && self.end.offset == 0
    }
}

/// One edit of a transaction. The places that it names are places of the version before the
/// transaction: a later edit of the same transaction finds them where the earlier edits moved
/// them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Edit {
    /// Puts `text` in place of the text of `range`, which may cross paragraphs of one
    /// container: the paragraph where the range starts stays, with the content after the range
    /// joined to it, and the paragraphs and tables between go. A tab (`\t`) is written as a tab
    /// element and a line feed (`\n`) as a break; a paragraph break is no text of an edit.
    ReplaceText {
        /// The text to replace.
        range: EditRange,
        /// The new text.
        text: String,
    },
    /// Ends the paragraph at `at` and starts a new paragraph with the content after it, as the
    /// Enter key does.
    SplitParagraph {
        /// Where the paragraph ends.
        at: EditPosition,
    },
    /// Joins the paragraph `second` to the paragraph `first` that stands right before it, as
    /// the Backspace key at the start of `second` does.
    MergeParagraphs {
        /// The paragraph that stays.
        first: NodeKey,
        /// The paragraph whose content joins `first`.
        second: NodeKey,
    },
    /// Sets or removes direct properties of the runs of `range`, in the order of
    /// `properties`, and of the mark of each paragraph whose mark the range holds: the runs
    /// are split where the range starts and ends. In an empty paragraph, an empty range sets
    /// them on the paragraph's mark, which the text typed into it takes.
    SetRunProperties {
        /// The text whose runs change.
        range: EditRange,
        /// The properties to set or remove.
        properties: Vec<RunProperty>,
    },
    /// Removes the direct properties of the runs of `range` and of the marks that it holds,
    /// except their character style and their records of tracked changes.
    ClearRunProperties {
        /// The text whose runs change.
        range: EditRange,
    },
    /// Sets or removes direct properties of each paragraph that `range` touches, in the order
    /// of `properties`.
    SetParagraphProperties {
        /// The text whose paragraphs change.
        range: EditRange,
        /// The properties to set or remove.
        properties: Vec<ParagraphProperty>,
    },
    /// Removes the direct properties of each paragraph that `range` touches, its list among
    /// them, except its style, its mark's properties, its section end and its record of
    /// earlier properties: the paragraph takes its style's properties again.
    ClearParagraphProperties {
        /// The text whose paragraphs change.
        range: EditRange,
    },
    /// Adds the definition of the built-in style `style` to the styles part when no style there
    /// has its ID, with the style that it is based on when that is missing too: the definition
    /// that Word gives a document that lacks it, which a paragraph's `ParagraphProperty::Style`,
    /// a run's `RunProperty::Style`, a hyperlink's style or a new table's style then names.
    /// Makes the styles part when the source has none.
    AddStyle {
        /// The style.
        style: BuiltInStyle,
    },
    /// Gives the runs of `to` the direct run properties of the text at `from`, as the Format
    /// Painter does, and, when `paragraphs`, gives each paragraph that `to` touches the direct
    /// paragraph properties of the paragraph of `from`.
    CopyFormatting {
        /// The text whose properties are copied: the character after the place, or the
        /// paragraph's mark at its end.
        from: EditPosition,
        /// The text that takes them.
        to: EditRange,
        /// Whether the paragraph properties are copied too.
        paragraphs: bool,
    },
    /// Puts each paragraph that `range` touches in the list `list` at its level, keeping the
    /// other children of its list reference, or takes it out of its list for `None`.
    SetList {
        /// The text whose paragraphs change.
        range: EditRange,
        /// The list and the level, or none.
        list: Option<ListPlace>,
    },
    /// Moves each paragraph of a list that `range` touches by `levels` levels, down the list
    /// for more than zero and up for less, within the nine levels of a list.
    ChangeListLevel {
        /// The text whose paragraphs change.
        range: EditRange,
        /// The levels to move by.
        levels: i8,
    },
    /// Adds the list `list` to the numbering part, with the part when the source has none,
    /// and puts each paragraph that `range` touches at its first level.
    NewList {
        /// The text whose paragraphs change.
        range: EditRange,
        /// The definition of the new list.
        list: ListDefinition,
    },
    /// Inserts the new table `table` at `at`: before the paragraph at its start, else between
    /// the halves of the paragraph that the place splits.
    InsertTable {
        /// Where the table goes.
        at: EditPosition,
        /// The table.
        table: NewTable,
    },
    /// Inserts `count` rows above or below the row of the cell `cell`, each cell with the
    /// properties of the cell of that row in its column: a new row inside a vertically merged
    /// cell continues the merged cell.
    InsertRows {
        /// A cell of the row next to which the rows go, or an element within it.
        cell: NodeKey,
        /// Whether the rows go below the row, else above it.
        below: bool,
        /// The number of rows.
        count: usize,
    },
    /// Inserts `count` columns of the table of the cell `cell` on its left or its right side,
    /// each as wide as the cell's column next to it: a cell that spans the place spans the new
    /// columns too.
    InsertColumns {
        /// A cell of the column next to which the columns go, or an element within it.
        cell: NodeKey,
        /// Whether the columns go on the right side of the cell, else on its left side.
        right: bool,
        /// The number of columns.
        count: usize,
    },
    /// Removes the rows from the row of the cell `first` to the row of the cell `last`, and
    /// the table when they are all its rows. A vertically merged cell whose first row goes
    /// starts in the first row that stays.
    DeleteRows {
        /// A cell of the first row, or an element within it.
        first: NodeKey,
        /// A cell of the last row, or an element within it.
        last: NodeKey,
    },
    /// Removes the columns of the grid from the columns of the cell `first` to those of the
    /// cell `last`, and the table when they are all its columns. A cell that also spans other
    /// columns stays, narrower.
    DeleteColumns {
        /// A cell of the first column, or an element within it.
        first: NodeKey,
        /// A cell of the last column, or an element within it.
        last: NodeKey,
    },
    /// Removes the table that holds `table`, with all that it holds.
    DeleteTable {
        /// The table, or an element within it.
        table: NodeKey,
    },
    /// Sets or removes direct properties of each cell of `cells`, in the order of
    /// `properties`.
    SetCellProperties {
        /// The cells, or elements within them.
        cells: Vec<NodeKey>,
        /// The properties to set or remove.
        properties: Vec<CellProperty>,
    },
    /// Moves the line of the table's grid on which the right side of the cell `cell` lies by
    /// `change` twips, to the right for a positive change. The column of the grid on the left
    /// of the line grows by the change and the column on its right shrinks by as much, so that
    /// the table keeps its width; at the table's right edge the last column and the table's
    /// width in twips change. Each cell with a side on the line takes the width of its columns
    /// (`w:tcW` in twips). A move that leaves a column narrower than its least width or wider
    /// than its most width, or no move, is refused. The selection stays.
    ResizeTableColumn {
        /// A cell whose right side lies on the line, or an element within it.
        cell: NodeKey,
        /// The move of the line, in twips.
        change: i32,
    },
    /// Sets the height of the row of the cell `cell` (`w:trHeight`) to `height` twips: its exact
    /// height when the row has one, else its least height. `None` removes the height, so that
    /// the row is as high as its content. The selection stays.
    ResizeTableRow {
        /// A cell of the row, or an element within it.
        cell: NodeKey,
        /// The height in twips.
        height: Option<u32>,
    },
    /// Sets the size of the block of cells from the cell `first` to the cell `last`, as the
    /// boxes of Word's cell size do. Each row of the block takes the height `height` twips
    /// (`w:trHeight`): its exact height when the row has one, else its least height. Each cell
    /// of the block's first row takes the width `width` twips: its last column of the grid
    /// changes, the other columns keep their widths, and the table's width in twips changes by
    /// as much. Each cell over a changed column takes the width of its columns (`w:tcW` in
    /// twips). `None` keeps that size. No size, a height of zero or above the most length, and
    /// a column narrower than its least width or wider than its most width are refused. The
    /// selection stays.
    SetCellSize {
        /// A cell of a corner of the block, or an element within it.
        first: NodeKey,
        /// The cell of the opposite corner, or an element within it.
        last: NodeKey,
        /// The height of each row of the block, in twips.
        height: Option<u32>,
        /// The width of each cell of the block's first row, in twips.
        width: Option<u32>,
    },
    /// Sets the borders `sides` of the block of cells from the cell `first` to the cell `last`
    /// to the line `line`, or to no line for `None` (`w:tcBorders`). Each cell beside the block
    /// takes the same line on its side that faces a side of the block that changes, so that the
    /// page shows the line whichever of the two cells' borders wins. The selection stays.
    SetCellBorders {
        /// A cell of a corner of the block, or an element within it.
        first: NodeKey,
        /// The cell of the opposite corner, or an element within it.
        last: NodeKey,
        /// The sides of the block's cells that change.
        sides: CellBorderSides,
        /// The line of those sides.
        line: Option<BorderLine>,
    },
    /// Inserts a break of the kind `kind` at `at`: a line break in the run of the place, and
    /// a page or a column break in a run of its own with the properties of the run of the
    /// place.
    InsertBreak {
        /// Where the break goes.
        at: EditPosition,
        /// The kind of break.
        kind: BreakKind,
    },
    /// Makes the text of `range`, in one paragraph, a hyperlink to `target` with the tip
    /// `tooltip`: the hyperlink that holds the whole range takes the new target, else the
    /// hyperlinks that the range touches give way to one new hyperlink of the range, whose runs
    /// take the character style `style` when it names one.
    SetHyperlink {
        /// The text of the hyperlink.
        range: EditRange,
        /// Where it goes.
        target: LinkTarget,
        /// The character style of its runs.
        style: Option<String>,
        /// The tip that the hyperlink shows when the pointer rests on it (`w:tooltip`); none
        /// for a hyperlink without a tip.
        tooltip: Option<String>,
    },
    /// Removes each hyperlink that the text of `range` touches, keeping its content, with its
    /// relationship when no other element names it; the runs lose the character style `style`
    /// when they have it.
    RemoveHyperlink {
        /// The text whose hyperlinks go.
        range: EditRange,
        /// The character style of the hyperlinks' runs.
        style: Option<String>,
    },
    /// Inserts the picture `picture` at `at`, inline in a run of its own, with its file as a
    /// new part of the package. A picture with neither a width nor a height has the image's
    /// own size: the caller, which knows the width of the place's column from its layout,
    /// gives the size that fits it.
    InsertPicture {
        /// Where the picture goes.
        at: EditPosition,
        /// The picture.
        picture: Inline,
    },
    /// Sets properties of each section that `range` touches, in the order of `properties`.
    SetSectionProperties {
        /// The text whose sections change.
        range: EditRange,
        /// The properties to set.
        properties: Vec<SectionProperty>,
    },
    // Clipboard
    /// Puts the content of `fragment` in place of `range`: the fragment's paragraphs and runs
    /// with their properties, adding referenced styles, lists and pictures to the source parts
    /// when the document lacks them, or for `text_only` the plain text with the formatting of
    /// the place.
    Paste {
        /// The text to replace.
        range: EditRange,
        /// The copied fragment.
        fragment: Fragment,
        /// Whether to paste plain text only with the formatting of the place.
        text_only: bool,
    },
    /// Turns Word's Track Changes on or off for the document, as the switch of its settings
    /// part (`w:trackRevisions`): while it is on, an edit of the content is written as a
    /// tracked change of the source's revision author
    /// ([`SourceDocument::set_revision_author`]). Makes the settings part to turn it on when
    /// the source has none.
    SetTrackRevisions {
        /// Whether the document tracks its changes.
        on: bool,
    },
}

/// A version of a document's source (**Source version**): each transaction makes a new one,
/// and an undo or a redo makes an earlier one current again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub struct VersionId(u64);

/// The number of a publication of a version of a document's source (**Publication
/// revision**): it rises with every transaction, undo and redo, also when an undo makes an
/// earlier version current again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub struct PublicationRevision(u64);

impl PublicationRevision {
    /// The number of the publication: 0 for the source as it was read, and one more for each
    /// transaction, undo and redo after it.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// What a transaction, an undo or a redo did, or a change of the composition that the source
/// shows (**Commit**).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Commit {
    /// The version before it.
    pub before: VersionId,
    /// The version after it: the version before it after a change of the composition, which
    /// makes no version.
    pub after: VersionId,
    /// Its publication revision.
    pub revision: PublicationRevision,
    /// What it changed.
    pub changes: Arc<ChangeSet>,
    /// Where each place of the text of the version before lies in the version after.
    pub positions: PositionMap,
    /// The selection after it.
    pub selection: Option<EditRange>,
}

/// What a transaction changed in a story of the source (**Change set**): the text that it
/// replaced in each paragraph, the elements of the story that it changed, added and removed,
/// each by its identity, and the other parts of the source that it changed or added.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChangeSet {
    /// The story that it changed.
    pub story: StoryKey,
    /// The text that it replaced, in order.
    pub text: Vec<TextChange>,
    /// The elements of the story that it changed, added and removed. A change of a section's
    /// properties names the section's own `w:sectPr` element.
    pub blocks: Vec<BlockChange>,
    /// The names of the parts beside the main part that it changed or added, such as the
    /// numbering part or the main part's relationships, in the order of their names.
    pub parts: Vec<String>,
}

impl ChangeSet {
    fn new() -> Self {
        Self {
            story: StoryKey::Body,
            text: Vec::new(),
            blocks: Vec::new(),
            parts: Vec::new(),
        }
    }

    /// The change set that undoes this one: what it added is removed and what it removed is
    /// added, each with its identity.
    fn inverse(&self) -> Self {
        Self {
            story: self.story,
            text: self.text.iter().rev().map(TextChange::inverse).collect(),
            blocks: self.blocks.iter().map(BlockChange::inverse).collect(),
            parts: self.parts.clone(),
        }
    }

    /// Adds the changes of `later`, made after this one's.
    fn then(&mut self, later: &Self) {
        self.text.extend(later.text.iter().cloned());
        for change in &later.blocks {
            self.record(*change);
        }
        for name in &later.parts {
            if !self.parts.contains(name) {
                self.parts.push(name.clone());
            }
        }
        self.parts.sort();
    }

    /// Records `change`: an element that the set adds and then removes leaves the set, and an
    /// element that it adds or removes is no changed element of it.
    fn record(&mut self, change: BlockChange) {
        let node = change.node();
        let had = self.blocks.iter().position(|known| known.node() == node);
        match (had.and_then(|at| self.blocks.get(at).copied()), change) {
            (None, _) => self.blocks.push(change),
            (Some(BlockChange::Inserted { .. }), BlockChange::Removed { .. }) => {
                self.blocks.retain(|known| known.node() != node);
            }
            (Some(BlockChange::Changed { .. }), BlockChange::Removed { .. }) => {
                self.blocks.retain(|known| known.node() != node);
                self.blocks.push(change);
            }
            (Some(_), _) => {}
        }
    }
}

/// Text that a transaction replaced in a paragraph.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextChange {
    /// The paragraph.
    pub paragraph: NodeKey,
    /// The bytes of the paragraph's text that it replaced, in its text at that step.
    pub range: Range<usize>,
    /// The bytes of the text that took their place.
    pub inserted: usize,
}

impl TextChange {
    fn inverse(&self) -> Self {
        Self {
            paragraph: self.paragraph,
            range: self.range.start..self.range.start + self.inserted,
            inserted: self.range.len(),
        }
    }
}

/// An element of a story that a transaction changed, added or removed: a paragraph, a table
/// or another element that holds paragraphs, such as a content control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BlockChange {
    /// The element's content or properties changed, and it keeps its identity.
    Changed {
        /// The element.
        node: NodeKey,
    },
    /// The element is new in the story.
    Inserted {
        /// The element.
        node: NodeKey,
    },
    /// The element left the story.
    Removed {
        /// The element.
        node: NodeKey,
    },
}

impl BlockChange {
    /// The element.
    #[must_use]
    pub const fn node(self) -> NodeKey {
        match self {
            Self::Changed { node } | Self::Inserted { node } | Self::Removed { node } => node,
        }
    }

    const fn inverse(&self) -> Self {
        match *self {
            Self::Changed { node } => Self::Changed { node },
            Self::Inserted { node } => Self::Removed { node },
            Self::Removed { node } => Self::Inserted { node },
        }
    }
}

/// Whether a transaction's history entry joins the one before it, such as the next letter of
/// typed text, so that one undo undoes both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HistoryMode {
    /// The transaction is an entry of its own.
    New,
    /// The transaction joins the last entry, when that entry made the current version.
    Join,
}

/// Why a transaction changed nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refusal {
    /// A place names no paragraph of the current version's text, such as a removed paragraph
    /// or a paragraph whose deleted mark joins it to the next.
    NoSuchParagraph,
    /// A place names a byte past the end of its paragraph's text or inside a character.
    OffText,
    /// A range ends before it starts.
    Backward,
    /// A range or a merge crosses the edge of the container of its paragraphs, such as a table
    /// cell or a content control.
    AcrossContainers,
    /// A structural edit names a paragraph that deleted paragraph marks join to others.
    JoinedParagraph,
    /// The edit would change content that a content control locks.
    Locked,
    /// The edit would split or change an element that holds runs and cannot be split, such as
    /// a content control or a simple field, or text that no edit writes, such as deleted text.
    NotEditable,
    /// The text holds a paragraph break, which is no text of an edit.
    ParagraphBreak,
    /// An element that the edit names is not of the kind that it needs, such as a table cell,
    /// or a list that it names is not in the numbering part.
    NoSuchElement,
    /// The source lacks a part that the edit needs to change, such as the content types part.
    NoSuchPart,
    /// A value of the edit lies outside what its property takes, such as a color that is no
    /// color, a table without rows or a picture of no format that Word reads.
    InvalidValue,
    /// The source holds the largest number of a kind that the edit gives, such as a drawing ID
    /// or the number of an annotation.
    NoFreeNumber,
    /// The document tracks its changes and the source has no revision author, whose name a
    /// tracked change records ([`SourceDocument::set_revision_author`]).
    MissingRevisionAuthor,
    /// The document tracks its changes and the edit has no tracked form: it would change the
    /// content without a record of the change.
    UntrackedEdit,
    /// The XML part refused the change.
    Xml(f_office_xml::Error),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSuchParagraph => f.write_str("the place names no paragraph of the text"),
            Self::OffText => f.write_str("the place is outside its paragraph's text"),
            Self::Backward => f.write_str("the range ends before it starts"),
            Self::AcrossContainers => f.write_str("the edit crosses the edge of a container"),
            Self::JoinedParagraph => {
                f.write_str("the paragraph is joined to others by deleted paragraph marks")
            }
            Self::Locked => f.write_str("a content control locks the content"),
            Self::NotEditable => f.write_str("the edit changes content that it cannot change"),
            Self::ParagraphBreak => f.write_str("the text holds a paragraph break"),
            Self::NoSuchElement => f.write_str("the edit names an element of another kind"),
            Self::NoSuchPart => f.write_str("the source lacks a part that the edit changes"),
            Self::InvalidValue => f.write_str("a value of the edit is outside its property"),
            Self::NoFreeNumber => {
                f.write_str("the source holds the largest number of a kind that the edit gives")
            }
            Self::MissingRevisionAuthor => {
                f.write_str("the document tracks its changes and no revision author is set")
            }
            Self::UntrackedEdit => {
                f.write_str("the document tracks its changes and the edit has no tracked form")
            }
            Self::Xml(error) => write!(f, "the XML part refused the change: {error}"),
        }
    }
}

impl std::error::Error for Refusal {}

impl From<f_office_xml::Error> for Refusal {
    fn from(error: f_office_xml::Error) -> Self {
        Self::Xml(error)
    }
}

/// What the edits of a document's source take from its other parts: the style of the paragraph
/// that follows a paragraph of each style, the default paragraph style, and the paragraph styles
/// that put their paragraphs in a list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct EditDefinitions {
    /// The style of the paragraph that follows a paragraph of each style (`w:next`), by
    /// style ID.
    pub following: HashMap<String, String>,
    /// The default paragraph style's ID.
    pub default_paragraph: Option<String>,
    /// The level of the list of each paragraph style whose properties, its own or those of
    /// the styles that it is based on, put its paragraphs in a list (`w:numPr`), by style ID.
    pub listed: HashMap<String, u8>,
}

/// What one transaction, undo or redo of a source, or a change of its composition, changed
/// (**Source step**), which [`SourceDocument::take_back`] takes back exactly, so that the source
/// is as it was before it.
#[derive(Debug)]
#[must_use]
pub(crate) struct SourceStep {
    replaced: Replaced,
    history: HistoryStep,
}

/// What a publication of a source replaced: its part version, its other parts and the
/// definitions of its edits, its version and revision, the next numbers that it gives, and the
/// composition that it showed.
#[derive(Debug)]
struct Replaced {
    root: f_office_xml::XmlRoot,
    parts: SourceParts,
    /// The definitions of the edits that the step read again, if it read them.
    definitions: Option<EditDefinitions>,
    /// The format context before the step, which reads it again when it changes the styles or
    /// the numbering.
    formats: Formats,
    version: VersionId,
    next_version: u64,
    revision: PublicationRevision,
    numbers: NextNumbers,
    composed: Option<Composed>,
}

/// The composition of an input method that a source shows over its committed version (the
/// **display document**): the main part's root and the other parts of the committed version,
/// and what the composition changed from it.
#[derive(Clone, Debug)]
struct Composed {
    root: f_office_xml::XmlRoot,
    parts: SourceParts,
    /// What the composition's edits changed in the committed version.
    changes: Arc<ChangeSet>,
    /// Where each place of the committed version's text lies in the version that shows the
    /// composition.
    positions: PositionMap,
}

/// `commit`, a step from the committed version, as a step from the version that shows `shown`,
/// the composition that the source showed before it, if any: its changes and its places take
/// the composition back first.
fn shown_before(shown: Option<&Composed>, commit: Commit) -> Commit {
    let Some(composed) = shown else {
        return commit;
    };
    let mut changes = composed.changes.inverse();
    changes.then(&commit.changes);
    let mut positions = composed.positions.inverse();
    positions.then(&commit.positions);
    Commit {
        changes: Arc::new(changes),
        positions,
        ..commit
    }
}

/// The name of the main part of a source whose parts are not known.
const MAIN_PART: &str = "word/document.xml";

/// The editable source of a document (**Source document**): its main part as XML with every
/// version of its edits, the other parts that its edits change, the history of its
/// transactions, and its publication revision.
#[derive(Debug)]
#[non_exhaustive]
pub struct SourceDocument {
    main: XmlPart,
    parts: SourceParts,
    markup_mode: MarkupMode,
    definitions: EditDefinitions,
    version: VersionId,
    next_version: u64,
    revision: PublicationRevision,
    history: History,
    /// The next drawing ID and annotation number that its edits give.
    numbers: NextNumbers,
    /// The styles, the theme, the numbering and the settings that its text's formatting is read
    /// with.
    formats: Formats,
    /// The composition of an input method that the current version shows over the committed
    /// version, while one is open.
    composed: Option<Composed>,
    /// The name that the tracked changes of its edits record, while the document tracks its
    /// changes (**Revision author**).
    author: Option<String>,
    /// Whether a version tracks its changes, as the source read the switch with its parts or a
    /// transaction last read it or set it, so that the next transaction from that version need
    /// not read the settings part again.
    tracking: Option<(VersionId, bool)>,
}

impl SourceDocument {
    /// The source of the document whose main part is `main`, whose text is read in the markup
    /// mode `markup`, whose edits take `definitions` from its other parts, with the default
    /// limits of its history. Its other parts are not known: an edit that changes one, such as
    /// a new list or a hyperlink, is refused.
    #[must_use]
    pub fn new(main: XmlPart, markup: MarkupMode, definitions: EditDefinitions) -> Self {
        let numbers = NextNumbers::of_main(&main);
        Self {
            main,
            parts: SourceParts::new(MAIN_PART, f_office_xml::Limits::default()),
            markup_mode: markup,
            definitions,
            version: VersionId(0),
            next_version: 1,
            revision: PublicationRevision(0),
            history: History::new(HistoryLimits::default()),
            numbers,
            formats: Formats::default(),
            composed: None,
            author: None,
            tracking: None,
        }
    }

    /// The source with the parts `parts` beside its main part, before any transaction: the
    /// numbers that its edits give are above those of the XML parts among them too, and whether
    /// its version tracks its changes is read from their settings part here, so that the first
    /// transaction need not read it.
    #[must_use]
    pub(crate) fn with_parts(self, parts: SourceParts) -> Self {
        let numbers = parts.xml_parts().fold(self.numbers, NextNumbers::with_part);
        let tracking = Some((self.version, lower::settings::parts_track_revisions(&parts)));
        Self {
            parts,
            numbers,
            tracking,
            ..self
        }
    }

    /// The parts beside the main part that the transactions of the current version changed or
    /// added, with their bytes, in the order of their names. The relationships part keeps the
    /// relationship of an address that an edit stopped naming, such as that of a removed
    /// hyperlink, which [`Self::write_package`] leaves out when no attribute of the main part
    /// names it.
    #[must_use]
    pub fn changed_parts(&self) -> Vec<ChangedPart> {
        self.parts.changed()
    }

    /// The name of the styles part of the current version, which the main part's first styles
    /// relationship names.
    pub(crate) fn styles_part(&self) -> Option<String> {
        self.parts.part_by_type(crate::ns::REL_STYLES)
    }

    /// The name of the numbering part of the current version, which the main part's first
    /// numbering relationship names.
    pub(crate) fn numbering_part(&self) -> Option<String> {
        self.parts.numbering_name()
    }

    /// The package `original`, from which the source was read, written with the main part and
    /// the changed parts of the committed version, the relationships part without each
    /// relationship that an edit stopped naming and no attribute of the main part names; every
    /// other part keeps its bytes. The committed version is the current version, without the
    /// composition that the source shows while one is open ([`Self::compose`]). A main part
    /// that differs from the main part as read in no node keeps its entry, so that a source
    /// that no transaction changed, or whose transactions are all undone, writes `original`
    /// byte for byte.
    ///
    /// # Errors
    ///
    /// Returns the writer's error for an original that it does not read, for parts that do
    /// not fit it, and for a package beyond the most bytes of `limits`.
    pub fn write_package(
        &self,
        original: &[u8],
        limits: &f_office_opc::Limits,
    ) -> Result<Vec<u8>, f_office_opc::WriteError> {
        let (main, parts) = self.committed();
        let main_bytes = main.is_edited().then(|| main.to_bytes());
        let written = parts.written(|| named_relationships(&main));
        let mut changes: Vec<f_office_opc::PartChange<'_>> = main_bytes
            .iter()
            .map(|data| f_office_opc::PartChange::Replace {
                name: parts.main(),
                data,
            })
            .collect();
        changes.extend(written.iter().map(staged::StagedPartChange::part_change));
        f_office_opc::write_package(original, &changes, limits)
    }

    /// Sets the limits of the history, and drops its oldest entries beyond them.
    pub fn set_history_limits(&mut self, limits: HistoryLimits) {
        self.history.set_limits(limits);
    }

    /// The main part in its current version.
    #[must_use]
    pub const fn main(&self) -> &XmlPart {
        &self.main
    }

    /// The markup mode in which the text of the paragraphs is read.
    #[must_use]
    pub const fn markup(&self) -> MarkupMode {
        self.markup_mode
    }

    /// Sets the revision author: the name that the tracked changes of the edits record while
    /// the document tracks its changes, as Word records its user's name. Without one, or with
    /// a name of white space only, an edit of the content of such a document is refused with
    /// [`Refusal::MissingRevisionAuthor`]. The author is no part of the document: an undo or a
    /// redo keeps it.
    pub fn set_revision_author(&mut self, author: Option<String>) {
        self.author = author;
    }

    /// The revision author, if one is set ([`Self::set_revision_author`]).
    #[must_use]
    pub fn revision_author(&self) -> Option<&str> {
        self.author.as_deref()
    }

    /// Whether the current version tracks its changes: its settings part turns Word's Track
    /// Changes on (`w:trackRevisions`).
    #[must_use]
    pub fn tracks_revisions(&self) -> bool {
        match self.tracking {
            Some((version, on)) if version == self.version && self.composed.is_none() => on,
            _ => lower::settings::parts_track_revisions(&self.parts),
        }
    }

    /// Whether the committed version, whose other parts are `parts`, tracks its changes: as
    /// the source last knew it of that version, else as its settings part says, which the
    /// source then keeps.
    fn committed_tracking(&mut self, parts: &SourceParts) -> bool {
        if let Some((version, on)) = self.tracking
            && version == self.version
        {
            return on;
        }
        let on = lower::settings::parts_track_revisions(parts);
        self.tracking = Some((self.version, on));
        on
    }

    /// The current version.
    #[must_use]
    pub const fn version(&self) -> VersionId {
        self.version
    }

    /// The publication revision of the current version.
    #[must_use]
    pub const fn revision(&self) -> PublicationRevision {
        self.revision
    }

    /// The text of the paragraph `paragraph` of the current version, with the map between its
    /// bytes and the places of its source.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::NoSuchParagraph`] for an element that is no paragraph of the text.
    pub fn text(&self, paragraph: NodeKey) -> Result<TextSourceMap, Refusal> {
        lower::text_map(&self.main, paragraph, self.markup_mode)
    }

    /// The entries that the undo history keeps, done and undone, each with the versions before
    /// and after its transaction.
    #[must_use]
    pub fn history_entry_count(&self) -> usize {
        self.history.entries()
    }

    /// The bytes that the entries of the undo history keep, by the estimate that
    /// [`HistoryLimits::bytes`] limits.
    #[must_use]
    pub const fn retained_history_bytes(&self) -> usize {
        self.history.bytes()
    }

    /// Whether an undo can make an earlier version current.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Whether a redo can make a later version current again.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Runs `edits` as one transaction on the committed version, with `selection` the selection
    /// before it, and publishes the new version. A composition that the source shows goes: the
    /// commit runs from the version that shows it, and its changes and places take it back
    /// first. A refused edit leaves the version, the history, the revision and the composition
    /// as they were.
    ///
    /// # Errors
    ///
    /// Returns the [`Refusal`] of the first edit that cannot be made.
    pub fn apply(
        &mut self,
        edits: &[Edit],
        selection: Option<EditRange>,
        mode: HistoryMode,
    ) -> Result<Commit, Refusal> {
        self.apply_step(edits, selection, mode)
            .map(|(commit, _)| commit)
    }

    /// [`Self::apply`], with what the transaction changed, for [`Self::take_back`].
    pub(crate) fn apply_step(
        &mut self,
        edits: &[Edit],
        selection: Option<EditRange>,
        mode: HistoryMode,
    ) -> Result<(Commit, SourceStep), Refusal> {
        let (main, committed) = self.committed();
        let tracking = self.committed_tracking(&committed);
        let mut work = Work::new(
            (main, committed),
            (self.markup_mode, &self.definitions),
            self.numbers.clone(),
            tracking,
        )
        .with_author(self.author.as_deref());
        for edit in edits {
            work.edit(edit)?;
        }
        let (part, parts, done) = work.finish();
        let mut replaced = self.replaced();
        let before = self.version;
        let (shown, before_root, before_parts) = self.leave_composition(parts);
        self.main = part;
        self.numbers = done.numbers;
        self.version = VersionId(self.next_version);
        self.next_version += 1;
        self.tracking = Some((self.version, done.tracking));
        self.revision = PublicationRevision(self.revision.0 + 1);
        let changes = Arc::new(done.changes);
        replaced.definitions = self.read_definitions_again(&before_parts, &changes);
        let history = self.history.push(
            history::Entry {
                before: (before, before_root, before_parts),
                after: (self.version, self.main.root().clone(), self.parts.clone()),
                before_selection: selection,
                after_selection: done.selection,
                changes: Arc::clone(&changes),
                positions: done.positions.clone(),
            },
            mode,
        );
        let commit = Commit {
            before,
            after: self.version,
            revision: self.revision,
            changes,
            positions: done.positions,
            selection: done.selection,
        };
        Ok((
            shown_before(shown.as_ref(), commit),
            SourceStep { replaced, history },
        ))
    }

    /// Shows `edits`, run on the committed version, as the composition of an input method, in
    /// place of the composition that the source showed, if any: the current version is then
    /// the **display document**, which shows the composition, while the source keeps the
    /// version, the revision and the history of the committed version, and
    /// [`Self::write_package`] writes the committed version. The commit runs from the version that showed the composition
    /// before, or from the committed version, to the version that shows this one, and keeps
    /// the version and the revision. [`Self::apply`], [`Self::undo`] and [`Self::redo`] take
    /// the composition back first, and [`Self::end_composition`] takes it back alone. A refused
    /// edit leaves the composition before.
    ///
    /// # Errors
    ///
    /// Returns the [`Refusal`] of the first edit that cannot be made.
    pub fn compose(&mut self, edits: &[Edit]) -> Result<Commit, Refusal> {
        self.compose_step(edits).map(|(commit, _)| commit)
    }

    /// [`Self::compose`], with what the composition changed, for [`Self::take_back`].
    pub(crate) fn compose_step(&mut self, edits: &[Edit]) -> Result<(Commit, SourceStep), Refusal> {
        let (main, committed) = self.committed();
        let tracking = self.committed_tracking(&committed);
        let mut work = Work::new(
            (main, committed),
            (self.markup_mode, &self.definitions),
            self.numbers.clone(),
            tracking,
        )
        .with_author(self.author.as_deref());
        for edit in edits {
            work.edit(edit)?;
        }
        let (part, parts, done) = work.finish();
        let replaced = self.replaced();
        let (shown, root, committed_parts) = self.leave_composition(parts);
        self.main = part;
        let composed = Composed {
            root,
            parts: committed_parts,
            changes: Arc::new(done.changes),
            positions: done.positions,
        };
        let commit = Commit {
            before: self.version,
            after: self.version,
            revision: self.revision,
            changes: Arc::clone(&composed.changes),
            positions: composed.positions.clone(),
            selection: done.selection,
        };
        self.composed = Some(composed);
        let step = SourceStep {
            replaced,
            history: HistoryStep::Kept,
        };
        Ok((shown_before(shown.as_ref(), commit), step))
    }

    /// Takes back the composition that the source shows, so that the current version is the
    /// committed version again; `None` when it shows none. The commit runs from the version
    /// that showed the composition, and keeps the version and the revision.
    pub fn end_composition(&mut self) -> Option<Commit> {
        self.end_composition_step().map(|(commit, _)| commit)
    }

    /// [`Self::end_composition`], with what ending it changed, for [`Self::take_back`].
    pub(crate) fn end_composition_step(&mut self) -> Option<(Commit, SourceStep)> {
        let replaced = self.replaced();
        let composed = self.composed.take()?;
        // The committed version's root is a version of this part, which restore takes.
        let restored = self.main.restore(composed.root.clone());
        debug_assert!(restored.is_ok());
        self.parts = composed.parts.clone();
        let commit = Commit {
            before: self.version,
            after: self.version,
            revision: self.revision,
            changes: Arc::new(ChangeSet::new()),
            positions: PositionMap::default(),
            selection: None,
        };
        let step = SourceStep {
            replaced,
            history: HistoryStep::Kept,
        };
        Some((shown_before(Some(&composed), commit), step))
    }

    /// Makes the version before the last transaction current again, as it was, and publishes it
    /// with the next revision; `None` when no transaction is left to undo. A composition that
    /// the source shows goes first, as [`Self::apply`] says.
    pub fn undo(&mut self) -> Option<Commit> {
        self.undo_step().map(|(commit, _)| commit)
    }

    /// [`Self::undo`], with what the undo changed, for [`Self::take_back`].
    pub(crate) fn undo_step(&mut self) -> Option<(Commit, SourceStep)> {
        let replaced = self.replaced();
        let entry = self.history.undo()?;
        let kept = (
            entry.before.clone(),
            Arc::new(entry.changes.inverse()),
            entry.positions.inverse(),
            entry.before_selection,
        );
        Some(self.publish(kept, (replaced, HistoryStep::Undone)))
    }

    /// Makes the version after the last undone transaction current again, and publishes it with
    /// the next revision; `None` when no undone transaction is left. A composition that the
    /// source shows goes first, as [`Self::apply`] says.
    pub fn redo(&mut self) -> Option<Commit> {
        self.redo_step().map(|(commit, _)| commit)
    }

    /// [`Self::redo`], with what the redo changed, for [`Self::take_back`].
    pub(crate) fn redo_step(&mut self) -> Option<(Commit, SourceStep)> {
        let replaced = self.replaced();
        let entry = self.history.redo()?;
        let kept = (
            entry.after.clone(),
            Arc::clone(&entry.changes),
            entry.positions.clone(),
            entry.after_selection,
        );
        Some(self.publish(kept, (replaced, HistoryStep::Redone)))
    }

    /// Takes back `step`, the last step of the source, so that its version, its other parts,
    /// the definitions of its edits, its revision, the next numbers that it gives, its
    /// composition and its history are as they were before it.
    pub(crate) fn take_back(&mut self, step: SourceStep) {
        let SourceStep { replaced, history } = step;
        // The part version that a step replaced is a version of this part, which restore takes.
        let restored = self.main.restore(replaced.root);
        debug_assert!(restored.is_ok());
        self.parts = replaced.parts;
        if let Some(definitions) = replaced.definitions {
            self.definitions = definitions;
        }
        self.formats = replaced.formats;
        self.version = replaced.version;
        self.next_version = replaced.next_version;
        self.revision = replaced.revision;
        self.numbers = replaced.numbers;
        self.composed = replaced.composed;
        self.history.take_back(history);
    }

    /// What a publication would replace now.
    fn replaced(&self) -> Replaced {
        Replaced {
            root: self.main.root().clone(),
            parts: self.parts.clone(),
            definitions: None,
            formats: self.formats.clone(),
            version: self.version,
            next_version: self.next_version,
            revision: self.revision,
            numbers: self.numbers.clone(),
            composed: self.composed.clone(),
        }
    }

    /// The main part and the other parts of the committed version: the current version, or
    /// the version under the composition that the source shows.
    fn committed(&self) -> (XmlPart, SourceParts) {
        let Some(composed) = &self.composed else {
            return (self.main.clone(), self.parts.clone());
        };
        let mut main = self.main.clone();
        // The committed version's root is a version of this part, which restore takes.
        let restored = main.restore(composed.root.clone());
        debug_assert!(restored.is_ok());
        (main, composed.parts.clone())
    }

    /// Takes the composition that the source shows, if any, and puts `parts` in place of the
    /// current other parts. Gives the composition, and the main part's root and the other parts
    /// of the committed version before the step.
    fn leave_composition(
        &mut self,
        parts: SourceParts,
    ) -> (Option<Composed>, f_office_xml::XmlRoot, SourceParts) {
        let current = std::mem::replace(&mut self.parts, parts);
        match self.composed.take() {
            Some(composed) => {
                let (root, parts) = (composed.root.clone(), composed.parts.clone());
                (Some(composed), root, parts)
            }
            None => (None, self.main.root().clone(), current),
        }
    }

    /// Makes the kept version `(id, root, parts)` current and publishes it, with what the step
    /// to it changed, how it moved the places of the text, and the selection after it, as the
    /// step `history` of the history that replaced `replaced`. A composition that the source
    /// shows goes first, as [`Self::apply`] says.
    fn publish(
        &mut self,
        ((id, root, parts), changes, positions, selection): (
            history::Kept,
            Arc<ChangeSet>,
            PositionMap,
            Option<EditRange>,
        ),
        (mut replaced, history): (Replaced, HistoryStep),
    ) -> (Commit, SourceStep) {
        let before = self.version;
        let (shown, _, before_parts) = self.leave_composition(parts);
        // A kept version is a version of this part, which restore takes.
        let restored = self.main.restore(root);
        debug_assert!(restored.is_ok());
        self.version = id;
        self.revision = PublicationRevision(self.revision.0 + 1);
        replaced.definitions = self.read_definitions_again(&before_parts, &changes);
        let commit = Commit {
            before,
            after: id,
            revision: self.revision,
            changes,
            positions,
            selection,
        };
        (
            shown_before(shown.as_ref(), commit),
            SourceStep { replaced, history },
        )
    }

    /// Reads the definitions that the edits take from the styles part again when `changes`,
    /// the step from the parts `before` to the current parts, changed, added or removed the
    /// styles part: none when the current version has no styles part that reads. Returns the
    /// definitions that it replaced.
    fn read_definitions_again(
        &mut self,
        before: &SourceParts,
        changes: &ChangeSet,
    ) -> Option<EditDefinitions> {
        if changes.parts.is_empty() {
            return None;
        }
        self.formats = self.formats.again((before, &self.parts), changes);
        let styles_changed = [before, &self.parts]
            .into_iter()
            .filter_map(|parts| parts.part_by_type(crate::ns::REL_STYLES))
            .any(|name| {
                let name = name.trim_start_matches('/');
                changes
                    .parts
                    .iter()
                    .any(|part| part.eq_ignore_ascii_case(name))
            });
        styles_changed.then(|| {
            let definitions = self
                .parts
                .styles()
                .map_or_else(EditDefinitions::default, |styles| styles::read(&styles));
            std::mem::replace(&mut self.definitions, definitions)
        })
    }
}

/// The IDs that the attributes of `part` in the namespace of relationships name.
fn named_relationships(part: &XmlPart) -> BTreeSet<String> {
    let mut named = BTreeSet::new();
    for node in markup::elements(part) {
        named.extend(
            part.attributes(node)
                .into_iter()
                .filter(|attribute| attribute.name.namespace == Some(crate::ns::R))
                .map(|attribute| attribute.value.to_string()),
        );
    }
    named
}
