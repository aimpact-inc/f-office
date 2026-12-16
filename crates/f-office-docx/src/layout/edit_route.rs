//! Why the editable layout followed an edit as it did: why an edited paragraph did not take the
//! same-height fast path (**Fast-path bailout**), why the document's page checkpoints cannot
//! start a reflow (**Checkpoint disabled**), and why an update laid out pages again (**Reflow
//! reason**). Each is a small value that the engine keeps on its slots and its update, with no
//! allocation, so that every build reports it.

use std::fmt;

use crate::body::Content;

/// The kinds of inline content that the fast path does not lay out, as a fast-path bailout
/// names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum ContentKind {
    /// A field: its begin, code, separator or end, or a field result such as a page number.
    Field,
    /// A form field's check box or drop-down list.
    FormField,
    /// A bookmark of a document whose fields refer to bookmarks.
    Bookmark,
    /// A column break or a break that clears floating objects.
    Break,
    /// A tab that goes to a fixed place, or a fixed advance.
    PositionTab,
    /// The edge of a content control or of a removed revision, or a comment's anchor or mark.
    Mark,
    /// A ruby (phonetic guide) mark.
    Ruby,
    /// The mark of a footnote or an endnote, or a note separator.
    NoteMark,
    /// A mark of an equation.
    Math,
    /// A floating object.
    Floating,
    /// An inline picture, drawing or embedded object.
    Inline,
}

impl ContentKind {
    /// The kind of `content`, which the fast path does not lay out; `None` for the content that
    /// it lays out: text, tabs, line and page breaks, note references and the edges of
    /// hyperlinks, which show nothing and change nothing past their paragraph.
    pub(crate) const fn of(content: &Content) -> Option<Self> {
        match content {
            Content::Text(_)
            | Content::Tab
            | Content::LineBreak
            | Content::PageBreak
            | Content::FootnoteReference(..)
            | Content::EndnoteReference(..)
            | Content::HyperlinkEdge => None,
            Content::Bookmark(_) => Some(Self::Bookmark),
            Content::CheckBox(_) | Content::DropDown(_) | Content::DropDownMark(_) => {
                Some(Self::FormField)
            }
            Content::ClearingBreak | Content::ColumnBreak => Some(Self::Break),
            Content::PositionTab { .. } | Content::Advance(_) => Some(Self::PositionTab),
            Content::ControlEdge
            | Content::RemovedEdge
            | Content::CommentAnchor(_)
            | Content::CommentMark => Some(Self::Mark),
            Content::Ruby(_) => Some(Self::Ruby),
            Content::FootnoteMark
            | Content::EndnoteMark
            | Content::Separator
            | Content::ContinuationSeparator => Some(Self::NoteMark),
            Content::Floating(_) => Some(Self::Floating),
            Content::Object { .. } | Content::Drawing(_) => Some(Self::Inline),
            Content::Stack(_)
            | Content::Grown(_)
            | Content::Radical(_)
            | Content::Accent(_)
            | Content::Matrix(_)
            | Content::MathBar(_)
            | Content::MathSlash(_)
            | Content::MathLimit(_)
            | Content::MathNary(_)
            | Content::GroupChr(_)
            | Content::MathBox(_)
            | Content::Scripts(_) => Some(Self::Math),
            Content::FieldBegin
            | Content::FieldLock
            | Content::FieldCode(_)
            | Content::FieldSeparate
            | Content::FieldEnd
            | Content::FieldMark
            | Content::PageNumber
            | Content::PageCount
            | Content::Date(_)
            | Content::DocProperty(_)
            | Content::FileName(_)
            | Content::StyleRef(_)
            | Content::PageRef(_)
            | Content::NumberRef(_)
            | Content::If(_) => Some(Self::Field),
        }
    }

    /// The kind's name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Field => "Field",
            Self::FormField => "FormField",
            Self::Bookmark => "Bookmark",
            Self::Break => "Break",
            Self::PositionTab => "PositionTab",
            Self::Mark => "Mark",
            Self::Ruby => "Ruby",
            Self::NoteMark => "NoteMark",
            Self::Math => "Math",
            Self::Floating => "Floating",
            Self::Inline => "Inline",
        }
    }
}

/// Why an edited paragraph did not take the same-height fast path, which lays out the paragraph
/// alone and moves no line of another (**Fast-path bailout**). The layout records the reasons of
/// the paragraph's properties, contents and place with the paragraph; the others come from the
/// edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum FastPathBailout {
    /// The paragraph has a border.
    Borders,
    /// The paragraph has a shading.
    Shading,
    /// The paragraph is in a frame (`w:framePr`).
    Frame,
    /// The paragraph suppresses line numbers.
    SuppressLineNumbers,
    /// The paragraph belongs to an HTML division (`w:divId`).
    Div,
    /// The paragraph starts a new page away from a page's top or with space before.
    PageBreakBefore,
    /// The edit changed whether the paragraph starts a new page.
    PageBreakBeforeChanged,
    /// The edit changed the paragraph's page keeps: whether it is kept with the next block, keeps
    /// its lines together or leaves no lone line at a page's foot or top.
    PageKeepsChanged,
    /// The paragraph holds content of a kind that the fast path does not lay out.
    NonFastContent(ContentKind),
    /// The paragraph holds a page break after content of its own.
    PageBreak,
    /// A header or footer can show the paragraph's text or number: its style, the style of its
    /// mark or of one of its runs is one that a `STYLEREF` field of a header or footer names,
    /// or it is the heading of a chapter number.
    StoryText,
    /// The paragraph runs over more than one page.
    MultiPage,
    /// The paragraph's items do not keep their places among the items of the finished page: a
    /// cell's group holds some of them, or the paragraph laid out alone gave a page fill or a
    /// cell clip.
    MixedItems,
    /// The notes of the paragraph or of its page cannot be kept as they are.
    Notes,
    /// The paragraph is laid out joined with the one before it.
    JoinedParagraph,
    /// The paragraph lies in a section of more than one column.
    Columns,
    /// The paragraph lies in a section whose text is not aligned to the page's top.
    VerticalAlignment,
    /// The paragraph lies in a section whose columns are balanced.
    BalancedSection,
    /// Text wraps around a floating object on the paragraph's page.
    Wraps,
    /// A frame lies on the paragraph's page.
    Frames,
    /// The paragraph follows a table whose layout is not ended.
    TableChain,
    /// Floating items lie behind or in front of the text near the paragraph.
    FloatingItems,
    /// The paragraph shares a border with the paragraphs around it.
    HeldBorders,
    /// The fill of the paragraph before reaches this one.
    PreviousFill,
    /// The page's items do not hold the paragraph's items in the place that the layout kept.
    PagePrefix,
    /// The document holds turned text, whose lines the fast path does not place.
    TurnedText,
    /// The layout resolved no properties for the paragraph.
    Unresolved,
    /// The engine keeps no place of the paragraph, as for a paragraph that waits for its layout.
    NoSlot,
    /// The edit changed a paragraph that is not a body paragraph of its own, and not the text
    /// of the paragraphs of one table cell of a body table that holds paragraphs only: the
    /// paragraphs of more than one cell, a table in a cell, or the table's rows or properties.
    NotParagraph,
    /// The edit added or removed paragraphs.
    BlockCount,
    /// The edit moved the text of other blocks.
    BlocksMoved,
    /// The engine has no checkpoint of the paragraph's pages.
    NoCheckpoint,
    /// The paragraph lies in another section than the one in which its page starts, or its
    /// pages lie in sections of another geometry.
    SectionChanged,
    /// The edit changed the paragraph's list numbering.
    NumberingChanged,
    /// The paragraph's height changed, or it moved to another page.
    HeightChanged,
    /// A line of the paragraph got another page, top or height, on which the breaks of the chain
    /// of kept blocks that the paragraph belongs to depend.
    LineBoxesChanged,
    /// The state of the layout after the paragraph changed, such as the paragraph that the next
    /// one follows.
    StateMismatch,
    /// The edit of a paragraph in a table cell changed the widths of the table's columns.
    TableGridChanged,
}

impl FastPathBailout {
    /// The reason's name, without the kind of content of [`Self::NonFastContent`].
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::NonFastContent(_) => "NonFastContent",
            Self::Borders => "Borders",
            Self::Shading => "Shading",
            Self::Frame => "Frame",
            Self::SuppressLineNumbers => "SuppressLineNumbers",
            Self::Div => "Div",
            Self::PageBreakBefore => "PageBreakBefore",
            Self::PageBreakBeforeChanged => "PageBreakBeforeChanged",
            Self::PageKeepsChanged => "PageKeepsChanged",
            Self::PageBreak => "PageBreak",
            Self::StoryText => "StoryText",
            Self::MultiPage => "MultiPage",
            Self::MixedItems => "MixedItems",
            Self::Notes => "Notes",
            Self::JoinedParagraph => "JoinedParagraph",
            Self::Columns => "Columns",
            Self::VerticalAlignment => "VerticalAlignment",
            Self::BalancedSection => "BalancedSection",
            Self::Wraps => "Wraps",
            Self::Frames => "Frames",
            Self::TableChain => "TableChain",
            Self::FloatingItems => "FloatingItems",
            Self::HeldBorders => "HeldBorders",
            Self::PreviousFill => "PreviousFill",
            Self::PagePrefix => "PagePrefix",
            Self::TurnedText => "TurnedText",
            Self::Unresolved => "Unresolved",
            Self::NoSlot => "NoSlot",
            Self::NotParagraph => "NotParagraph",
            Self::BlockCount => "BlockCount",
            Self::BlocksMoved => "BlocksMoved",
            Self::NoCheckpoint => "NoCheckpoint",
            Self::SectionChanged => "SectionChanged",
            Self::NumberingChanged => "NumberingChanged",
            Self::HeightChanged => "HeightChanged",
            Self::LineBoxesChanged => "LineBoxesChanged",
            Self::StateMismatch => "StateMismatch",
            Self::TableGridChanged => "TableGridChanged",
        }
    }
}

impl fmt::Display for FastPathBailout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFastContent(kind) => write!(f, "NonFastContent({})", kind.name()),
            other => f.write_str(other.name()),
        }
    }
}

/// The reasons why the document's page checkpoints, or the checkpoint from which a reflow would
/// start, cannot start a reflow, or why a reflow gave way, so that the edit lays out the whole
/// document again (**Checkpoint disabled**). A set of reasons; empty when the checkpoints can
/// start a reflow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CheckpointDisabled(u16);

/// The reasons of [`CheckpointDisabled`], whose order gives each its bit.
#[derive(Clone, Copy)]
enum DisabledBit {
    Wraps,
    LaterAnchors,
    NotePlaces,
    NotesMissed,
    PagesDropped,
    HeaderStyles,
    TurnedText,
}

impl DisabledBit {
    /// The set of this one reason.
    const fn set(self) -> CheckpointDisabled {
        CheckpointDisabled(1 << self as u16)
    }
}

impl CheckpointDisabled {
    /// No reason: the checkpoints can start a reflow.
    pub const NONE: Self = Self(0);
    /// Text wraps around a floating object placed from a page or its margins, or one that reaches
    /// above its anchor, on the page of the checkpoint or a later page, which the earlier pass
    /// found; or the reflow found such a wrap, which asks for a pass after it.
    pub const WRAPS: Self = DisabledBit::Wraps.set();
    /// A floating object is anchored after the page that it lies on.
    pub const LATER_ANCHORS: Self = DisabledBit::LaterAnchors.set();
    /// A footnote or an endnote is placed on a page.
    pub const NOTE_PLACES: Self = DisabledBit::NotePlaces.set();
    /// A note did not find its place.
    pub const NOTES_MISSED: Self = DisabledBit::NotesMissed.set();
    /// The end of the body took pages away.
    pub const PAGES_DROPPED: Self = DisabledBit::PagesDropped.set();
    /// A reflow changed what a header or a footer shows of the styled text of the pages
    /// (`STYLEREF`, or the chapter of a page number): a paragraph of a style that it can show
    /// got another text or number, or stands on another page.
    pub const HEADER_STYLES: Self = DisabledBit::HeaderStyles.set();
    /// The document holds turned text.
    pub const TURNED_TEXT: Self = DisabledBit::TurnedText.set();

    /// Each reason with its name, in their order.
    const NAMED: [(Self, &'static str); 7] = [
        (Self::WRAPS, "Wraps"),
        (Self::LATER_ANCHORS, "LaterAnchors"),
        (Self::NOTE_PLACES, "NotePlaces"),
        (Self::NOTES_MISSED, "NotesMissed"),
        (Self::PAGES_DROPPED, "PagesDropped"),
        (Self::HEADER_STYLES, "HeaderStyles"),
        (Self::TURNED_TEXT, "TurnedText"),
    ];

    /// Whether the set holds no reason.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether the set holds every reason of `other`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// The reasons of both sets.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// The set with `reason` when `holds`, else the set as it is.
    #[must_use]
    pub(crate) const fn with(self, reason: Self, holds: bool) -> Self {
        if holds { self.union(reason) } else { self }
    }

    /// The names of the reasons of the set, in their order.
    pub fn names(self) -> impl Iterator<Item = &'static str> {
        Self::NAMED
            .into_iter()
            .filter(move |(reason, _)| self.contains(*reason))
            .map(|(_, name)| name)
    }
}

impl fmt::Display for CheckpointDisabled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, name) in self.names().enumerate() {
            if index > 0 {
                f.write_str("|")?;
            }
            f.write_str(name)?;
        }
        Ok(())
    }
}

/// Why an update laid out pages again past the edited paragraph (**Reflow reason**): from a page
/// checkpoint, or the whole document and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ReflowReason {
    /// The update laid out from the checkpoint of a page before the first changed block.
    Checkpoint,
    /// The update laid out from the start of the body, as after a change of the sections, whose
    /// geometry each page checkpoint holds.
    BodyStart,
    /// The document's checkpoints cannot start a reflow, for these reasons.
    CheckpointsDisabled(CheckpointDisabled),
    /// No checkpoint lies at or before the first changed block.
    NoCheckpoint,
    /// The checkpoint before the first changed block cannot start a reflow.
    CheckpointNotResumable,
    /// The edit's markup did not read as one block of the kind at its place.
    UnreadableEdit,
    /// A hyperlink runs on past the table rows that the edit changed.
    OpenLink,
    /// The document was opened or read again.
    Document,
    /// The body was read again whole.
    Body,
    /// Fonts were added.
    Fonts,
    /// The fields that show pages were brought up to date.
    DeferredFields,
}

impl ReflowReason {
    /// Whether the update laid out the whole document.
    #[must_use]
    pub const fn is_whole(self) -> bool {
        !matches!(self, Self::Checkpoint | Self::BodyStart)
    }

    /// The reason's name, without the reasons of [`Self::CheckpointsDisabled`].
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Checkpoint => "Checkpoint",
            Self::BodyStart => "BodyStart",
            Self::CheckpointsDisabled(_) => "CheckpointsDisabled",
            Self::NoCheckpoint => "NoCheckpoint",
            Self::CheckpointNotResumable => "CheckpointNotResumable",
            Self::UnreadableEdit => "UnreadableEdit",
            Self::OpenLink => "OpenLink",
            Self::Document => "Document",
            Self::Body => "Body",
            Self::Fonts => "Fonts",
            Self::DeferredFields => "DeferredFields",
        }
    }
}

impl fmt::Display for ReflowReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CheckpointsDisabled(reasons) => write!(f, "CheckpointsDisabled({reasons})"),
            other => f.write_str(other.name()),
        }
    }
}
