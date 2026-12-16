//! The patch of a DOCX file: an edit list of operations after XML Patch (RFC 5261), `add`,
//! `replace` and `remove`, each on a node of an XML part (an element, an attribute or the text
//! of an element), on a range of text of a paragraph, or on a whole part of the package, with
//! the typed payloads `comment` and `inline` for the jobs that raw XML makes hard.
//!
//! An operation names its node by a path in its part ([`Path`]) or, in the main document part,
//! by the address of a text block ([`TextBlock`]), whose element the planner finds by the
//! block's source span. Every target names the file as it was before the list. Each operation
//! becomes new bytes in place of a span of its part's bytes, and keeps every other byte; an
//! operation that changes a node conflicts with every other operation on that node or inside
//! it, and several additions at one place keep the order of the list. A new part comes with its
//! content type and the relationship that the operation gives, and a removed part takes its
//! content type and the relationships to it along. [`plan`] gives the new bytes of each part
//! that the list changes, all or none, and the text blocks that the new file must have when
//! the list's operations say what they do to them ([`ExpectedBlocks`]).

mod build;
mod comment;
mod comments_ops;
mod expected;
mod fields;
pub(crate) mod image;
mod names;
mod node;
mod parts;
mod path;
mod revisions;
mod styles;
#[cfg(test)]
mod tests;
mod text;
mod toc;
mod tree;

pub use expected::{ExpectedBlocks, Mismatch};
pub use fields::{FieldRefreshPlan, FieldRefreshReport, plan_field_refresh};
pub use image::ImageFile;
pub use names::ElementPaths;
pub use path::{Path, PathError};
pub use toc::{TocLayout, TocRefreshPlan, has_unlocked_toc, plan_toc_refresh};

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use f_office_opc::{Limits, Package, PartChange};
use f_office_units::Length;
use f_office_xml::{Document, Error as XmlError, Limits as XmlLimits, NodeId, XmlPart, escaped};

use crate::body::{ParagraphIds, first_column_width};
use crate::kinds;
use crate::ns::{self, A, PIC, R, W, WP};
use crate::part_names::key;
use crate::reader::PartReader;
use crate::table::cell_nodes;
use crate::text_blocks::{Address, PICTURE_MARKER, TextBlock, TextBlockKind};
use crate::transaction::lower::review::{self, ReviewFault};
use crate::transaction::lower::revisions::{RevisionStamp, TrackFault, track_attrs};
use crate::transaction::lower::rewrite::{self, Place, Rewrite, Side};
use crate::transaction::staged::StagedPartChange;
use expected::Outcome;
use image::{Drawing, DrawingNamespaces};
use parts::Additions;
use path::Selected;
use styles::Styles;
use tree::{Target, Tree};

/// One patch operation of an edit list: its verb, its target (`part`, `at`, `text`, `pos`) and
/// its payload, with `expect` and, for a new part, `rel`. The fields are those of the list's
/// JSON form; which of them an operation takes depends on its verb and its target, and
/// [`plan`] refuses an operation whose fields do not fit ([`ShapeFault`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Operation {
    /// The verb.
    pub verb: Verb,
    /// The part, by its name in the package; the main document part when none.
    pub part: Option<String>,
    /// The node: the address of a block of the main document part or a path in the part;
    /// none for the whole part.
    pub at: Option<At>,
    /// The text that narrows `at`, a paragraph, to the one range of its text that equals it.
    pub text: Option<String>,
    /// Where an `add` puts its content, next to or inside the element at `at`.
    pub pos: Option<Position>,
    /// The new content.
    pub payload: Option<Payload>,
    /// What must be at `at` now: the element by namespace, or an attribute's value or an
    /// element's text exactly.
    pub expect: Option<String>,
    /// The relationship that names a new part.
    pub rel: Option<NewRelationship>,
}

impl Operation {
    /// An operation with the verb `verb` and no other field, whose fields the caller sets.
    #[must_use]
    pub const fn new(verb: Verb) -> Self {
        Self {
            verb,
            part: None,
            at: None,
            text: None,
            pos: None,
            payload: None,
            expect: None,
            rel: None,
        }
    }
}

/// The verb of a patch operation, after XML Patch (RFC 5261), plus review actions for tracked
/// changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Verb {
    /// Adds content: next to or inside an element, an attribute, text next to a range of text,
    /// a comment, a picture, or a part.
    Add,
    /// Replaces a node, a range of text or a part.
    Replace,
    /// Removes a node, a range of text or a part.
    Remove,
    /// Accepts a tracked revision (`At::Revision`) or all tracked revisions (`At::AllRevisions`).
    Accept,
    /// Rejects a tracked revision (`At::Revision`) or all tracked revisions (`At::AllRevisions`).
    Reject,
}

impl Verb {
    /// The verb's name in the edit list.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Replace => "replace",
            Self::Remove => "remove",
            Self::Accept => "accept",
            Self::Reject => "reject",
        }
    }
}

/// Orthogonal tracked-change authoring settings layered over `Add`, `Replace`, and `Remove`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrackChanges {
    /// Author recorded on `w:author` (must be non-empty).
    pub author: String,
    /// Optional ISO-8601 UTC timestamp recorded on `w:date`, e.g. `2026-12-07T09:00:00Z`.
    pub date: Option<String>,
    /// When true, ensures `<w:trackRevisions/>` is present in `word/settings.xml`.
    pub enable_in_settings: bool,
}

impl TrackChanges {
    /// The author and the date that the tracked changes of the list carry.
    pub(crate) fn stamp(&self) -> RevisionStamp<'_> {
        RevisionStamp {
            author: &self.author,
            date: self.date.as_deref(),
        }
    }

    /// Creates tracked-change settings for `author` without a date and without modifying
    /// `word/settings.xml`.
    #[must_use]
    pub const fn new(author: String) -> Self {
        Self {
            author,
            date: None,
            enable_in_settings: false,
        }
    }
}

/// The limits of an edit list. Start from [`EditLimits::default`] and set the limits that
/// differ, so that a new limit breaks no caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct EditLimits {
    /// The largest edit list that the JSON parser reads, in bytes.
    pub max_list_bytes: usize,
    /// The most operations of one list.
    pub max_edits: usize,
    /// The largest `value`, `expect` or `text` of one operation, in bytes.
    pub max_xml_bytes: usize,
    /// The largest file of one operation, a part's bytes or a picture, in bytes.
    pub max_file_bytes: usize,
    /// The limits of the package and of its XML parts.
    pub package: Limits,
}

impl Default for EditLimits {
    fn default() -> Self {
        Self {
            max_list_bytes: crate::params::DEFAULT_EDIT_MAX_LIST_BYTES,
            max_edits: crate::params::DEFAULT_EDIT_MAX_EDITS,
            max_xml_bytes: crate::params::DEFAULT_EDIT_MAX_XML_BYTES,
            max_file_bytes: crate::params::DEFAULT_EDIT_MAX_FILE_BYTES,
            package: Limits::default(),
        }
    }
}

/// Options for planning and applying edits: orthogonal tracked-change authoring settings and
/// size limits. Start from [`EditOptions::default`] so new fields break no caller.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct EditOptions {
    /// When `Some`, content edits (`Add`, `Replace`, `Remove`) emit OOXML tracked changes.
    /// When `None`, edits apply directly.
    pub track_changes: Option<TrackChanges>,
    /// Size and count limits for the edit list and package.
    pub limits: EditLimits,
}

impl EditOptions {
    /// Creates edit options with `limits` and direct (non-tracked) authoring.
    #[must_use]
    pub const fn with_limits(limits: EditLimits) -> Self {
        Self {
            track_changes: None,
            limits,
        }
    }
}

/// Where an `add` puts its content, after XML Patch (RFC 5261).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Position {
    /// Before the element, as its sibling; before a range of text.
    Before,
    /// After the element, as its sibling; after a range of text.
    After,
    /// First in the element's content.
    Prepend,
    /// Last in the element's content.
    Append,
}

impl Position {
    /// The position's name in the edit list.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::After => "after",
            Self::Prepend => "prepend",
            Self::Append => "append",
        }
    }
}

/// The node or review target that an operation names in its part.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum At {
    /// The element of a block of the main document part: a paragraph, a table, a row or a
    /// cell.
    Address(Address),
    /// A node of the part by its path.
    Path(Path),
    /// A tracked revision in the part by its `w:id` (`revision:<id>`).
    Revision(String),
    /// Every tracked revision in the part (`revisions`).
    AllRevisions,
    /// A comment in the comments part by its `w:id` (`comment:<id>`).
    Comment(String),
}

impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Address(address) => address.fmt(f),
            Self::Path(path) => path.fmt(f),
            Self::Revision(id) => write!(f, "revision:{id}"),
            Self::AllRevisions => f.write_str("revisions"),
            Self::Comment(id) => write!(f, "comment:{id}"),
        }
    }
}

/// The new content of an operation.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Payload {
    /// XML for an element or a part, plain text for an attribute, the text of an element or a
    /// range of text.
    Value(String),
    /// The bytes of a binary part, such as a picture.
    File(Vec<u8>),
    /// A comment (`w:comment`) on a paragraph or on a range of its text, or a reply on `At::Comment`.
    Comment(Comment),
    /// A picture in line with the text (`wp:inline`).
    Inline(Inline),
    /// Whether a comment thread is marked resolved (`w15:done` in `word/commentsExtended.xml`).
    Resolved(bool),
}

/// The typed payload `comment`: a comment of the comments part (ECMA-376 Part 1, 17.13.4.2),
/// with its marks around a paragraph's content or around a range of its text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Comment {
    /// The author (`w:author`), not empty.
    pub author: String,
    /// The author's initials (`w:initials`).
    pub initials: Option<String>,
    /// The date (`w:date`), as the file writes it, such as `2026-12-04T10:00:00Z`.
    pub date: Option<String>,
    /// The comment's text, in which a tab becomes a tab and no other control character may
    /// stand.
    pub value: String,
}

impl Comment {
    /// A comment by `author` with the text `value`, without initials or a date.
    #[must_use]
    pub const fn new(author: String, value: String) -> Self {
        Self {
            author,
            initials: None,
            date: None,
            value,
        }
    }
}

/// The typed payload `inline`: one picture in line with the text (ECMA-376 Part 1, 20.4.2.8),
/// with its image part.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Inline {
    /// The image.
    pub file: ImageFile,
    /// The text that describes the image (`wp:docPr/@descr`), not empty.
    pub descr: String,
    /// The drawing's width (`wp:extent/@cx`); with one of the width and the height, the other
    /// follows the image's aspect, and with neither, the image has its own size, made no wider
    /// than the first text column of its section.
    pub cx: Option<Length>,
    /// The drawing's height (`wp:extent/@cy`).
    pub cy: Option<Length>,
}

impl Inline {
    /// A picture of `file` described by `descr`, at its own size.
    #[must_use]
    pub const fn new(file: ImageFile, descr: String) -> Self {
        Self {
            file,
            descr,
            cx: None,
            cy: None,
        }
    }
}

/// The relationship that names a new part: the part that it comes from, or the package for an
/// empty name, and its ID, by which that part names the new part.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewRelationship {
    /// The part that the relationship comes from, such as `word/document.xml`; empty for the
    /// package.
    pub from: String,
    /// The relationship's ID, such as `rId20`, which no relationship of that part has.
    pub id: String,
}

impl NewRelationship {
    /// The relationship `id` from the part `from`.
    #[must_use]
    pub const fn new(from: String, id: String) -> Self {
        Self { from, id }
    }
}

/// What the operations of a list make: the new bytes of each part that they change.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Plan {
    /// The changes of the parts, one for each part.
    changes: Vec<StagedPartChange>,
    /// The text blocks that the new file must have, when the operations say what they do to
    /// them: none when no operation changes a block in a known way, or when an operation
    /// changes the main document part's XML in a way that the planner does not know.
    pub expected: Option<ExpectedBlocks>,
    /// Whether a removed element holds the reference of a footnote or an endnote, whose note
    /// stays in its part.
    pub notes_kept: bool,
}

impl Plan {
    /// The changes of the parts, one for each part, which the package writer makes.
    #[must_use]
    pub fn part_changes(&self) -> Vec<PartChange<'_>> {
        self.changes
            .iter()
            .map(StagedPartChange::part_change)
            .collect()
    }
}

/// Why the operations of a list could not be made: the fault, with the index of the operation
/// that has it, from 0, when one has it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PatchError {
    /// The index of the operation, or none for a fault of the whole file.
    pub edit: Option<usize>,
    /// The fault.
    pub fault: PatchFault,
}

/// Which fields of an operation do not fit together. Each message names the fix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShapeFault {
    /// The operation has neither `at` nor `part`.
    NoTarget,
    /// The operation has `text` without `at`.
    TextWithoutAt,
    /// An `add` to an element, or of a picture, has no `pos`.
    NoPos,
    /// The operation has `pos`, which its verb or its target does not take.
    PosNotTaken,
    /// An `add` next to a range of text has a `pos` other than `before` and `after`.
    PosForText,
    /// An `add` or a `replace` has no content.
    NoContent,
    /// A `remove` has content.
    ContentOnRemove,
    /// A `replace` or a `remove` of an element has no `expect`.
    NoExpect,
    /// The operation has `expect`, which its verb or its target does not take.
    ExpectNotTaken,
    /// A `file` stands with a target other than a whole part.
    FileNotForNode,
    /// A typed payload stands with a verb other than `add`, or with no `at`.
    TypedPayload,
    /// A picture has `text`.
    TextNotTaken,
    /// The operation has `rel`, which only an `add` of a whole part takes.
    RelNotTaken,
    /// An `add` names the text of an element (`text()`), which `replace` sets.
    AddToText,
    /// An `accept` or `reject` operation needs `at` set to `revision:<id>` or `revisions`, and
    /// conversely those targets only go with `accept` or `reject`.
    ReviewTarget,
    /// An `accept` or `reject` operation does not take `text`, `pos`, `payload`, `expect`, or
    /// `rel`.
    ReviewFields,
    /// `comment:<id>` only goes with `add` (`comment` reply), `replace` (`resolved`), or `remove`,
    /// and `resolved` only goes with `replace` and `at` set to `comment:<id>`.
    CommentTarget,
    /// A `comment:<id>` operation does not take `part`, `text`, `pos`, `expect`, or `rel`.
    CommentFields,
}

impl fmt::Display for ShapeFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoTarget => {
                "the operation names nothing: give at, or part for a whole part"
            }
            Self::TextWithoutAt => "text narrows at: give at, the paragraph that holds the text",
            Self::NoPos => {
                "an add to an element needs pos: before, after, prepend or append"
            }
            Self::PosNotTaken => {
                "pos is for an add to an element or next to a range of text: remove it"
            }
            Self::PosForText => "an add next to a range of text takes pos before or after",
            Self::NoContent => "the operation needs its content: give value, or file for a whole part",
            Self::ContentOnRemove => "a remove takes no content: remove value",
            Self::NoExpect => {
                "a replace or a remove of an element needs expect: the element as read gives it"
            }
            Self::ExpectNotTaken => {
                "expect is for a replace or a remove of a node: remove it"
            }
            Self::FileNotForNode => {
                "file is the content of a whole part: remove at, or give value"
            }
            Self::TypedPayload => {
                "comment and inline go with add and at"
            }
            Self::TextNotTaken => {
                "a picture goes before, after or into a paragraph, not at a range of text: remove text"
            }
            Self::RelNotTaken => "rel is for an add of a whole part: remove it",
            Self::AddToText => {
                "add does not take text(): set the text with replace, or add XML to the element"
            }
            Self::ReviewTarget => {
                "accept and reject require at set to revision:<id> or revisions"
            }
            Self::ReviewFields => {
                "accept and reject take only at and optional part: remove other fields"
            }
            Self::CommentTarget => {
                "comment:<id> supports add with comment, replace with resolved, or remove"
            }
            Self::CommentFields => {
                "comment:<id> operations take no part, text, pos, expect, or rel: remove them"
            }
        })
    }
}

/// What is wrong with an operation, or with the file for all of them. Each message names the
/// fix.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PatchFault {
    /// The fields of the operation do not fit together.
    Shape(ShapeFault),
    /// The package has no main document part, or it does not parse.
    MainPart(String),
    /// The package holds no part of this name.
    NoSuchPart(String),
    /// The part does not parse as XML.
    PartNotXml(XmlError),
    /// The part is not in UTF-8, so its nodes have no spans; it names this encoding.
    PartNotUtf8(String),
    /// The path uses a prefix that the part's root element does not declare.
    UndeclaredPathPrefix(String),
    /// The first step of the path does not match the part's root element, which has this name
    /// as the part writes it.
    NoRoot(String),
    /// The path names the part's root element, and the operation would add a second root
    /// element or leave none.
    RootElement,
    /// A step of the path, from 1, matches no element.
    NoMatch {
        /// The step.
        step: usize,
    },
    /// A step of the path, from 1, matches more than one element and has no test.
    Ambiguous {
        /// The step.
        step: usize,
        /// The number of elements that it matches.
        count: usize,
    },
    /// An address stands with a part other than the main document part.
    AddressOutsideMain,
    /// The file has no block at the address.
    NoBlock(Address),
    /// The address names an element of a header, a footer, a note or a text box.
    OutsideBody(Address),
    /// The target is of a kind that the operation does not take.
    WrongKind {
        /// What the operation needs.
        needs: &'static str,
    },
    /// The block was not read from an element of the main document part: F-Office made it, or
    /// the blocks are of another file.
    BlockWithoutElement(Address),
    /// The part declares no prefix for WordprocessingML, so the operation cannot name its
    /// elements.
    NoPrefix,
    /// The `expect` value does not parse at the element.
    ExpectNotXml(XmlError),
    /// The `expect` value holds no element, or more than one node besides white space.
    ExpectNotOneElement,
    /// The node differs from the `expect` value.
    ExpectDiffers,
    /// The `value` does not parse at its place, such as for a prefix that is declared neither
    /// there nor in it.
    XmlNotValid(XmlError),
    /// The `value` of a `replace` of an element holds no node.
    EmptyValue,
    /// An `add` names an attribute that the element has.
    AttributeExists,
    /// A `replace` or a `remove` names an attribute that the element does not have.
    NoAttribute,
    /// The element whose text the path names holds elements.
    NotTextOnly,
    /// The attribute's prefix is bound to another namespace at the element than at the root.
    AttributePrefix(String),
    /// The node of this operation and the node of another operation of the list overlap, and
    /// one of them changes it. The index of the other operation.
    Overlap {
        /// The index of the other operation.
        other: usize,
    },
    /// The part with the new content of its operations does not parse; this operation is the
    /// first of them.
    PartBroken(XmlError),
    /// The range of text does not fit the paragraph.
    Text(TextFault),
    /// The whole part does not fit the package.
    WholePart(WholePartFault),
    /// The new text holds a character that the operation cannot write.
    BadCharacter(char),
    /// The new XML of a typed payload does not parse at its place, such as for a prefix that
    /// the copied properties use and that is declared on the block itself.
    NewXml(XmlError),
    /// The comment or tracked change has no author.
    EmptyAuthor,
    /// A tracked-change or comment `date` is not a valid `xsd:dateTime` (ISO-8601 date-time).
    InvalidDate(String),
    /// The picture has no text that describes it.
    EmptyDescr,
    /// The width or the height of the picture's drawing is not more than zero, or lies beyond
    /// the largest length of a file.
    ImageSize,
    /// The file uses the largest ID of this kind, such as `comment`.
    NoFreeId(&'static str),
    /// A part besides the main document part that the operation changes does not read.
    Part {
        /// The part's name.
        part: String,
        /// Why it does not read.
        why: String,
    },
    /// No tracked revision with this `w:id` exists in the part.
    NoRevision(String),
    /// No comment with this `w:id` exists in the comments part.
    NoComment(String),
    /// Tracked revision nesting depth exceeded the safety limit.
    TrackChangesDepth {
        /// Maximum nesting depth allowed.
        limit: usize,
    },
}

/// What is wrong with the range of text of an operation (`text`) in its paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextFault {
    /// The `text` is empty.
    Empty,
    /// The paragraph's text does not hold the `text`.
    NotFound,
    /// The paragraph's text outside its equations does not hold the `text`, which its text
    /// block shows inside an equation.
    NotFoundOutsideEquations,
    /// The paragraph's text holds the `text` more than once.
    Ambiguous {
        /// How often it occurs.
        count: usize,
    },
    /// The range of text crosses an element that has no text of its own, such as `w:tab`.
    CrossesElement {
        /// The element's name, such as `w:tab`.
        element: &'static str,
    },
    /// The range of text crosses the edge of an element that holds runs, such as
    /// `w:hyperlink`.
    CrossesEdge {
        /// The element's name, such as `w:hyperlink`.
        element: &'static str,
    },
}

/// What is wrong with an operation on a whole part: its name, its value or its relationship.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WholePartFault {
    /// An `add` names a part that the package holds, or that another operation adds.
    Exists(String),
    /// The name of a new part is not a part name.
    Name(String),
    /// The `value` of a whole part does not parse as XML.
    ValueNotXml(XmlError),
    /// The relationship of a new part comes from a part that the package does not hold.
    NoRelationshipSource(String),
    /// The relationship ID of a new part is empty, or one that its part takes.
    RelationshipIdTaken(String),
    /// A new part with a relationship is of a kind whose relationship type F-Office does not
    /// know.
    UnknownKind(String),
}

impl fmt::Display for TextFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("text is empty: give the text of the range"),
            Self::NotFound => f.write_str("the paragraph's text does not hold text"),
            Self::NotFoundOutsideEquations => f.write_str(
                "the paragraph's text outside its equations does not hold text; a range of text does not take equation text: change an equation's XML",
            ),
            Self::Ambiguous { count } => write!(
                f,
                "text occurs {count} times in the paragraph: make it longer, so that it occurs once"
            ),
            Self::CrossesElement { element } => write!(
                f,
                "the range of text crosses a {element} element, which has no text: make text smaller, or change the XML"
            ),
            Self::CrossesEdge { element } => write!(
                f,
                "the range of text crosses the edge of a {element} element: make text smaller, or change the XML"
            ),
        }
    }
}

impl fmt::Display for WholePartFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exists(name) => write!(
                f,
                "the package has a part {name}: replace it, or add the part under another name"
            ),
            Self::Name(name) => write!(
                f,
                "{name} is not a part name: give a name such as word/header1.xml, without .. and without a / at its end"
            ),
            Self::ValueNotXml(_) => f.write_str(
                "the value of the part does not parse as XML: give the whole part's XML, or file for a binary part",
            ),
            Self::NoRelationshipSource(name) => write!(
                f,
                "the package has no part {name} for the relationship to come from: give a part that it holds, or an empty from for the package"
            ),
            Self::RelationshipIdTaken(id) => write!(
                f,
                "the relationship ID {id} is empty or taken by its part: give another ID"
            ),
            Self::UnknownKind(name) => write!(
                f,
                "F-Office does not know the kind of the part {name}, so it cannot write its relationship: add the part without rel, and add its relationship and its content type with add operations"
            ),
        }
    }
}

impl std::error::Error for WholePartFault {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::ValueNotXml(error) => Some(error),
            _ => None,
        }
    }
}

impl PatchFault {
    /// Writes the message of a fault of a path: a prefix, a root element or a step that does not
    /// fit the part, or the root element as the node of an operation that would break the part.
    fn path_message(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UndeclaredPathPrefix(prefix) => write!(
                f,
                "the path uses the prefix {prefix}, which the part's root element does not declare: use a prefix that it declares"
            ),
            Self::NoRoot(root) => write!(
                f,
                "step 1 of the path does not match the root element of the part, {root}: start the path with {root}/"
            ),
            Self::RootElement => f.write_str(
                "the path names the root element of the part, which only an add with pos prepend or append changes: to change the whole part, give part and no at",
            ),
            Self::NoMatch { step } => {
                write!(f, "step {step} of the path matches no element in the part")
            }
            Self::Ambiguous { step, count } => write!(
                f,
                "step {step} of the path matches {count} elements: add [N], from 1, or [@name='value'] to the step"
            ),
            _ => Ok(()),
        }
    }
}

impl fmt::Display for PatchFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shape(fault) => fault.fmt(f),
            Self::Text(fault) => fault.fmt(f),
            Self::WholePart(fault) => fault.fmt(f),
            Self::MainPart(why) => write!(f, "the main document part does not read: {why}"),
            Self::NoSuchPart(name) => write!(
                f,
                "the package has no part {name}: name a part as the package names it, such as word/document.xml"
            ),
            Self::PartNotXml(_) => f.write_str("the part does not parse as XML"),
            Self::PartNotUtf8(encoding) => write!(
                f,
                "the part is in {encoding}, not in UTF-8, so its nodes cannot change: replace the whole part"
            ),
            Self::UndeclaredPathPrefix(_)
            | Self::NoRoot(_)
            | Self::RootElement
            | Self::NoMatch { .. }
            | Self::Ambiguous { .. } => self.path_message(f),
            Self::AddressOutsideMain => f.write_str(
                "an address names a block of the main document part: give a path in the other part",
            ),
            Self::NoBlock(at) => write!(f, "the file has no block at {at}"),
            Self::OutsideBody(at) => write!(
                f,
                "{at} lies in a header, a footer, a note or a text box: give its part and a path"
            ),
            Self::WrongKind { needs } => write!(f, "at must name {needs}"),
            Self::BlockWithoutElement(at) => write!(
                f,
                "the block at {at} has no element in the main document part: give a path"
            ),
            Self::NoPrefix => f.write_str(
                "the part declares no prefix for WordprocessingML: change its XML with a path",
            ),
            Self::ExpectNotXml(_) => f.write_str("the expect value does not parse at the element"),
            Self::ExpectNotOneElement => f.write_str(
                "the expect value must hold the one element that at names, and nothing besides white space",
            ),
            Self::ExpectDiffers => f.write_str(
                "the node differs from the expect value: read the current XML at that place and expect that",
            ),
            Self::XmlNotValid(_) => f.write_str(
                "the value does not parse at its place: declare each prefix that it uses there or in it",
            ),
            Self::EmptyValue => f.write_str(
                "the value of a replace holds no node: give the new XML, or remove the element",
            ),
            Self::AttributeExists => f.write_str(
                "the element has the attribute: replace it",
            ),
            Self::NoAttribute => f.write_str(
                "the element does not have the attribute: add it",
            ),
            Self::NotTextOnly => f.write_str(
                "the element holds elements, so text() does not name its content: name an element that holds text only, such as w:t",
            ),
            Self::AttributePrefix(prefix) => write!(
                f,
                "the prefix {prefix} is bound to another namespace at the element than at the root: replace the element"
            ),
            Self::Overlap { other } => write!(
                f,
                "its target and the target of operation {other} overlap, and one of them changes it: make one operation of them"
            ),
            Self::PartBroken(_) => f.write_str("the part with the new content does not parse"),
            Self::BadCharacter(character) => write!(
                f,
                "the text holds U+{:04X}, which this operation cannot write: remove it, or change the XML",
                u32::from(*character)
            ),
            Self::NewXml(_) => f.write_str(
                "the new XML does not parse at its place, because the copied properties use a prefix that the block itself declares: change the XML",
            ),
            Self::EmptyAuthor => f.write_str(
                "a comment or tracked change needs an author: supply a non-empty author",
            ),
            Self::InvalidDate(value) => write!(
                f,
                "invalid date '{value}': expected an ISO-8601 xsd:dateTime timestamp such as 2026-12-07T09:00:00Z"
            ),
            Self::EmptyDescr => f.write_str(
                "a picture needs a text that describes it: give a descr that is not empty",
            ),
            Self::ImageSize => f.write_str(
                "the width or the height of the picture is not more than zero, or too large for a file: give another cx or cy",
            ),
            Self::NoFreeId(kind) => write!(f, "the file uses the largest {kind} ID: change the XML"),
            Self::Part { part, why } => write!(f, "the part {part} does not read: {why}"),
            Self::NoRevision(id) => write!(f, "the part holds no tracked revision with id {id}"),
            Self::NoComment(id) => write!(f, "the comments part holds no comment with id {id}"),
            Self::TrackChangesDepth { limit } => {
                write!(f, "tracked revision nesting depth exceeds {limit}")
            }
        }
    }
}

impl From<TrackFault> for PatchFault {
    fn from(fault: TrackFault) -> Self {
        match fault {
            TrackFault::Depth { limit } => Self::TrackChangesDepth { limit },
            TrackFault::NoPrefix => Self::NoPrefix,
            TrackFault::NotInRun => Self::WrongKind {
                needs: "a range of text in runs",
            },
        }
    }
}

impl std::error::Error for PatchFault {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::PartNotXml(error)
            | Self::ExpectNotXml(error)
            | Self::XmlNotValid(error)
            | Self::PartBroken(error)
            | Self::NewXml(error) => Some(error),
            Self::WholePart(fault) => fault.source(),
            _ => None,
        }
    }
}

/// New bytes in place of a range of a part's bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Splice {
    /// The index of the operation in its list, from 0.
    edit: usize,
    /// The range of the part's bytes that the new bytes replace; empty for an addition.
    range: Range<usize>,
    /// The new bytes.
    xml: String,
    /// Where an addition stands among the additions at its place.
    side: Side,
}

impl Splice {
    /// New bytes `xml` of the operation `edit` in place of `range`, inside its element.
    const fn new(edit: usize, range: Range<usize>, xml: String) -> Self {
        Self {
            edit,
            range,
            xml,
            side: Side::Inside,
        }
    }
}

/// An operation in the form that the planner makes: its fields checked against its verb and
/// its target.
enum Shape<'o> {
    /// A whole part.
    Part {
        name: &'o str,
        change: PartShape<'o>,
    },
    /// A node of a part.
    Node {
        part: Option<&'o str>,
        at: &'o At,
        change: NodeShape<'o>,
    },
    /// A range of text of a paragraph.
    Text {
        part: Option<&'o str>,
        at: &'o At,
        text: &'o str,
        change: TextShape<'o>,
    },
    /// A comment on a paragraph or on a range of its text.
    Comment {
        part: Option<&'o str>,
        at: &'o At,
        text: Option<&'o str>,
        comment: &'o Comment,
    },
    /// A picture next to a block or inside a paragraph.
    Inline {
        part: Option<&'o str>,
        at: &'o At,
        pos: Position,
        inline: &'o Inline,
    },
    /// Accept or reject one revision or all revisions in a part.
    Review {
        part: Option<&'o str>,
        target_id: Option<&'o str>,
        accept: bool,
    },
    /// Reply to an existing comment thread (`Add` on `At::Comment`).
    CommentReply {
        parent_id: &'o str,
        comment: &'o Comment,
    },
    /// Resolve or reopen an existing comment (`Replace` on `At::Comment` with `Payload::Resolved`).
    CommentResolve { id: &'o str, resolved: bool },
    /// Delete an existing comment and its descendant replies (`Remove` on `At::Comment`).
    CommentRemove { id: &'o str },
}

impl Shape<'_> {
    /// The part that the operation names by its `part`, if it names one and its target lies
    /// in it.
    fn named_part(&self) -> Option<&str> {
        match self {
            Self::Part { .. }
            | Self::CommentReply { .. }
            | Self::CommentResolve { .. }
            | Self::CommentRemove { .. } => None,
            Self::Node { part, .. }
            | Self::Text { part, .. }
            | Self::Comment { part, .. }
            | Self::Inline { part, .. }
            | Self::Review { part, .. } => *part,
        }
    }
}

/// The change of a whole part.
enum PartShape<'o> {
    Add {
        content: Content<'o>,
        rel: Option<&'o NewRelationship>,
    },
    Replace {
        content: Content<'o>,
    },
    Remove,
}

/// The content of a whole part.
#[derive(Clone, Copy)]
enum Content<'o> {
    Xml(&'o str),
    File(&'o [u8]),
}

/// The change of a node.
enum NodeShape<'o> {
    Add {
        pos: Option<Position>,
        value: &'o str,
    },
    Replace {
        value: &'o str,
        expect: Option<&'o str>,
    },
    Remove {
        expect: Option<&'o str>,
    },
}

/// The change of a range of text.
#[derive(Clone, Copy)]
enum TextShape<'o> {
    Replace(&'o str),
    Before(&'o str),
    After(&'o str),
    Remove,
}

/// The form of `operation`, or the fault of its fields.
fn shape(operation: &Operation) -> Result<Shape<'_>, ShapeFault> {
    if matches!(operation.verb, Verb::Accept | Verb::Reject) {
        return review_shape(operation);
    }
    if matches!(operation.at, Some(At::Comment(_)))
        || matches!(operation.payload, Some(Payload::Resolved(_)))
    {
        return comment_target_shape(operation);
    }
    let Some(at) = &operation.at else {
        return part_shape(operation);
    };
    if matches!(at, At::Revision(_) | At::AllRevisions) {
        return Err(ShapeFault::ReviewTarget);
    }
    if operation.rel.is_some() {
        return Err(ShapeFault::RelNotTaken);
    }
    let value = match &operation.payload {
        Some(Payload::File(_)) => return Err(ShapeFault::FileNotForNode),
        Some(Payload::Comment(comment)) => return comment_shape(operation, at, comment),
        Some(Payload::Inline(inline)) => return inline_shape(operation, at, inline),
        Some(Payload::Resolved(_)) => return Err(ShapeFault::CommentTarget),
        Some(Payload::Value(value)) => Some(value.as_str()),
        None => None,
    };
    if operation.verb != Verb::Add && operation.pos.is_some() {
        return Err(ShapeFault::PosNotTaken);
    }
    match operation.text.as_deref() {
        Some(text) => text_shape(operation, at, text, value),
        None => node_shape(operation, at, value),
    }
}

/// The form of an operation targeting `At::Comment(id)` or carrying `Payload::Resolved`.
fn comment_target_shape(operation: &Operation) -> Result<Shape<'_>, ShapeFault> {
    if operation.part.is_some()
        || operation.text.is_some()
        || operation.pos.is_some()
        || operation.expect.is_some()
        || operation.rel.is_some()
    {
        return Err(ShapeFault::CommentFields);
    }
    let Some(At::Comment(id)) = operation.at.as_ref() else {
        return Err(ShapeFault::CommentTarget);
    };
    if id.is_empty() {
        return Err(ShapeFault::CommentTarget);
    }
    match (operation.verb, operation.payload.as_ref()) {
        (Verb::Add, Some(Payload::Comment(comment))) => Ok(Shape::CommentReply {
            parent_id: id,
            comment,
        }),
        (Verb::Replace, Some(Payload::Resolved(resolved))) => Ok(Shape::CommentResolve {
            id,
            resolved: *resolved,
        }),
        (Verb::Remove, None) => Ok(Shape::CommentRemove { id }),
        (Verb::Remove, Some(_)) => Err(ShapeFault::ContentOnRemove),
        (Verb::Add | Verb::Replace, None) => Err(ShapeFault::NoContent),
        _ => Err(ShapeFault::CommentTarget),
    }
}

/// The form of a `Verb::Accept` or `Verb::Reject` operation.
fn review_shape(operation: &Operation) -> Result<Shape<'_>, ShapeFault> {
    if operation.text.is_some()
        || operation.pos.is_some()
        || operation.payload.is_some()
        || operation.expect.is_some()
        || operation.rel.is_some()
    {
        return Err(ShapeFault::ReviewFields);
    }
    let target_id = match operation.at.as_ref() {
        Some(At::Revision(id)) if !id.is_empty() => Some(id.as_str()),
        Some(At::AllRevisions) => None,
        _ => return Err(ShapeFault::ReviewTarget),
    };
    Ok(Shape::Review {
        part: operation.part.as_deref(),
        target_id,
        accept: operation.verb == Verb::Accept,
    })
}

/// The form of `operation` on a whole part, which has no `at`.
fn part_shape(operation: &Operation) -> Result<Shape<'_>, ShapeFault> {
    let name = operation.part.as_deref().ok_or(ShapeFault::NoTarget)?;
    if operation.text.is_some() {
        return Err(ShapeFault::TextWithoutAt);
    }
    if operation.pos.is_some() {
        return Err(ShapeFault::PosNotTaken);
    }
    if operation.expect.is_some() {
        return Err(ShapeFault::ExpectNotTaken);
    }
    if operation.rel.is_some() && operation.verb != Verb::Add {
        return Err(ShapeFault::RelNotTaken);
    }
    let change = match (operation.verb, part_content(operation.payload.as_ref())?) {
        (Verb::Add, Some(content)) => PartShape::Add {
            content,
            rel: operation.rel.as_ref(),
        },
        (Verb::Replace, Some(content)) => PartShape::Replace { content },
        (Verb::Remove, None) => PartShape::Remove,
        (Verb::Remove, Some(_)) => return Err(ShapeFault::ContentOnRemove),
        (Verb::Add | Verb::Replace, None) => return Err(ShapeFault::NoContent),
        (Verb::Accept | Verb::Reject, _) => return Err(ShapeFault::ReviewTarget),
    };
    Ok(Shape::Part { name, change })
}

/// The content of a whole part that `payload` gives: XML, a file, or none.
fn part_content(payload: Option<&Payload>) -> Result<Option<Content<'_>>, ShapeFault> {
    match payload {
        Some(Payload::Value(xml)) => Ok(Some(Content::Xml(xml))),
        Some(Payload::File(data)) => Ok(Some(Content::File(data))),
        Some(Payload::Comment(_) | Payload::Inline(_) | Payload::Resolved(_)) => {
            Err(ShapeFault::TypedPayload)
        }
        None => Ok(None),
    }
}

/// The form of `operation`, which adds the comment `comment` at `at`.
fn comment_shape<'o>(
    operation: &'o Operation,
    at: &'o At,
    comment: &'o Comment,
) -> Result<Shape<'o>, ShapeFault> {
    if operation.verb != Verb::Add {
        return Err(ShapeFault::TypedPayload);
    }
    if operation.pos.is_some() {
        return Err(ShapeFault::PosNotTaken);
    }
    if operation.expect.is_some() {
        return Err(ShapeFault::ExpectNotTaken);
    }
    Ok(Shape::Comment {
        part: operation.part.as_deref(),
        at,
        text: operation.text.as_deref(),
        comment,
    })
}

/// The form of `operation`, which adds the picture `inline` at `at`.
fn inline_shape<'o>(
    operation: &'o Operation,
    at: &'o At,
    inline: &'o Inline,
) -> Result<Shape<'o>, ShapeFault> {
    if operation.verb != Verb::Add {
        return Err(ShapeFault::TypedPayload);
    }
    if operation.text.is_some() {
        return Err(ShapeFault::TextNotTaken);
    }
    if operation.expect.is_some() {
        return Err(ShapeFault::ExpectNotTaken);
    }
    Ok(Shape::Inline {
        part: operation.part.as_deref(),
        at,
        pos: operation.pos.ok_or(ShapeFault::NoPos)?,
        inline,
    })
}

/// The form of `operation` on the range `text` of the paragraph at `at`, with the new text
/// `value`.
fn text_shape<'o>(
    operation: &'o Operation,
    at: &'o At,
    text: &'o str,
    value: Option<&'o str>,
) -> Result<Shape<'o>, ShapeFault> {
    if operation.expect.is_some() {
        return Err(ShapeFault::ExpectNotTaken);
    }
    let change = match (operation.verb, value, operation.pos) {
        (Verb::Replace, Some(value), _) => TextShape::Replace(value),
        (Verb::Add, Some(value), Some(Position::Before)) => TextShape::Before(value),
        (Verb::Add, Some(value), Some(Position::After)) => TextShape::After(value),
        (Verb::Add, Some(_), _) => return Err(ShapeFault::PosForText),
        (Verb::Remove, None, _) => TextShape::Remove,
        (Verb::Remove, Some(_), _) => return Err(ShapeFault::ContentOnRemove),
        (Verb::Add | Verb::Replace, None, _) => return Err(ShapeFault::NoContent),
        (Verb::Accept | Verb::Reject, _, _) => return Err(ShapeFault::ReviewTarget),
    };
    Ok(Shape::Text {
        part: operation.part.as_deref(),
        at,
        text,
        change,
    })
}

/// The form of `operation` on the node at `at`, with the new XML `value`.
fn node_shape<'o>(
    operation: &'o Operation,
    at: &'o At,
    value: Option<&'o str>,
) -> Result<Shape<'o>, ShapeFault> {
    let expect = operation.expect.as_deref();
    let change = match (operation.verb, value) {
        (Verb::Add, Some(_)) if expect.is_some() => return Err(ShapeFault::ExpectNotTaken),
        (Verb::Add, Some(value)) => NodeShape::Add {
            pos: operation.pos,
            value,
        },
        (Verb::Replace, Some(value)) => NodeShape::Replace { value, expect },
        (Verb::Remove, None) => NodeShape::Remove { expect },
        (Verb::Remove, Some(_)) => return Err(ShapeFault::ContentOnRemove),
        (Verb::Add | Verb::Replace, None) => return Err(ShapeFault::NoContent),
        (Verb::Accept | Verb::Reject, _) => return Err(ShapeFault::ReviewTarget),
    };
    Ok(Shape::Node {
        part: operation.part.as_deref(),
        at,
        change,
    })
}

/// Maps a [`PatchFault`] into a [`PatchError`] attributed to operation `edit`.
pub(super) fn at_edit(edit: usize) -> impl Fn(PatchFault) -> PatchError + Copy {
    move |fault| PatchError {
        edit: Some(edit),
        fault,
    }
}

/// Plans the operations `operations` of a list on the DOCX package `package`, whose text
/// blocks are `blocks` (the [`TextBlock`]s of a layout of it), with `options` (including optional
/// tracked-change authoring and XML limits), and gives the new bytes of each part that they
/// change.
///
/// # Errors
///
/// Returns the first fault, with the index of its operation.
pub fn plan(
    package: &Package,
    blocks: &[TextBlock],
    operations: &[Operation],
    options: &EditOptions,
) -> Result<Plan, PatchError> {
    let track_changes = options.track_changes.as_ref();
    let limits = &options.limits.package.xml;
    let whole = |fault| PatchError { edit: None, fault };
    if let Some(track) = track_changes {
        validate_track_changes(track).map_err(whole)?;
    }
    let shapes = parse_shapes(operations)?;
    let main_name = package
        .main_document()
        .map_err(|error| whole(PatchFault::MainPart(error.to_string())))?;
    let main_bytes = package.part(&main_name).ok_or_else(|| {
        whole(PatchFault::MainPart(format!(
            "the package has no part {main_name}"
        )))
    })?;
    let main_part = match XmlPart::parse(Arc::from(main_bytes), limits, ns::STRICT_ALIASES) {
        Ok(part) => Some(part),
        Err(error) if needs_main(&shapes) => {
            return Err(whole(PatchFault::MainPart(error.to_string())));
        }
        Err(_) => None,
    };
    let main = main_part.as_ref().map(|part| Tree::new(part, blocks));
    let parts = parse_extra_parts(package, &main_name, &shapes, limits);
    let trees: BTreeMap<String, Result<Tree<'_>, PatchFault>> = parts
        .iter()
        .map(|(name, parsed)| {
            let tree = parsed
                .as_ref()
                .map(|part| Tree::new(part, &[]))
                .map_err(Clone::clone);
            (name.clone(), tree)
        })
        .collect();
    let ids = ParagraphIds::default();
    let mut planner = Planner {
        package,
        limits,
        blocks,
        track_changes,
        main_name: &main_name,
        main: main.as_ref(),
        reader: main_part
            .as_ref()
            .map(|part| PartReader::of_part(part.original(), &main_name, &ids)),
        trees: &trees,
        styles: None,
        additions: Additions::new(package, &main_name, limits),
        splices: Vec::new(),
        rewrites: Vec::new(),
        cuts: Vec::new(),
        whole: Vec::new(),
        outcomes: Vec::new(),
        main_changed: false,
        notes_kept: false,
    };
    if track_changes.is_some_and(|track| track.enable_in_settings) {
        planner.additions.enable_track_revisions(0).map_err(whole)?;
    }
    planner.apply_shapes(&shapes)?;
    planner.finish()
}

fn validate_track_changes(track: &TrackChanges) -> Result<(), PatchFault> {
    if track.author.trim().is_empty() {
        return Err(PatchFault::EmptyAuthor);
    }
    text::check_characters(&track.author, false)?;
    if let Some(date) = &track.date {
        validate_xsd_datetime(date)?;
    }
    Ok(())
}

fn validate_comment_fields(comment: &Comment) -> Result<(), PatchFault> {
    if comment.author.trim().is_empty() {
        return Err(PatchFault::EmptyAuthor);
    }
    for field in [Some(&comment.author), comment.initials.as_ref()]
        .into_iter()
        .flatten()
    {
        text::check_characters(field, false)?;
    }
    if let Some(date) = &comment.date {
        validate_xsd_datetime(date)?;
    }
    text::check_characters(&comment.value, true)?;
    Ok(())
}

/// Validates an OOXML `w:date` (`xsd:dateTime`) timestamp via [`crate::dates::is_valid_xsd_datetime`].
fn validate_xsd_datetime(value: &str) -> Result<(), PatchFault> {
    if !crate::dates::is_valid_xsd_datetime(value) {
        return Err(PatchFault::InvalidDate(value.to_owned()));
    }
    Ok(())
}

fn parse_shapes(operations: &[Operation]) -> Result<Vec<Shape<'_>>, PatchError> {
    operations
        .iter()
        .enumerate()
        .map(|(index, operation)| {
            shape(operation).map_err(|fault| PatchError {
                edit: Some(index),
                fault: PatchFault::Shape(fault),
            })
        })
        .collect()
}

fn parse_extra_parts(
    package: &Package,
    main_name: &str,
    shapes: &[Shape<'_>],
    limits: &XmlLimits,
) -> BTreeMap<String, Result<XmlPart, PatchFault>> {
    let mut documents = BTreeMap::new();
    for part in shapes.iter().filter_map(Shape::named_part) {
        let Some(held) = package.part_name(part) else {
            continue;
        };
        if held != main_name && !documents.contains_key(held) {
            let parsed = package
                .part(held)
                .ok_or_else(|| PatchFault::NoSuchPart(held.to_owned()))
                .and_then(|bytes| parse_part(bytes, limits));
            documents.insert(held.to_owned(), parsed);
        }
    }
    documents
}

/// Whether one of `shapes` reads the main document part's tree: every one but a whole part
/// and a node or review of another part.
fn needs_main(shapes: &[Shape<'_>]) -> bool {
    shapes.iter().any(|shape| match shape {
        Shape::Part { .. } => false,
        Shape::Node { part, at, .. } => part.is_none() || matches!(at, At::Address(_)),
        Shape::Review { part, .. } => part.is_none(),
        Shape::Text { .. }
        | Shape::Comment { .. }
        | Shape::Inline { .. }
        | Shape::CommentReply { .. }
        | Shape::CommentResolve { .. }
        | Shape::CommentRemove { .. } => true,
    })
}

/// One node of a part that a path matches, as a search of `read` gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct NodeText {
    /// The node's own path, which a patch operation takes: from the root element, with `[N]`
    /// only where the parent holds more than one element of the name ([`ElementPaths`]), and
    /// the last step of the path that found it for an attribute or a text. None when an
    /// element on the way is in a namespace that the root element declares no prefix for.
    pub path: Option<String>,
    /// The node: the XML of an element as the part holds its bytes, the value of an attribute,
    /// or the text of an element.
    pub text: String,
}

/// Each node of the part `part` of `package` that `at` matches, in the order of the part: every
/// element that each step matches, so that a step without a test, or a descendant step, finds
/// several, and of those, with a last step `@name` the elements that have the attribute and
/// with `text()` the elements that hold text only.
///
/// # Errors
///
/// Returns the fault: a part that the package does not hold or that is not XML in UTF-8, or a
/// path that matches no node.
pub fn node_texts(
    package: &Package,
    part: &str,
    at: &Path,
    limits: &XmlLimits,
) -> Result<Vec<NodeText>, PatchFault> {
    let held = package
        .part_name(part)
        .ok_or_else(|| PatchFault::NoSuchPart(part.to_owned()))?;
    let bytes = package
        .part(held)
        .ok_or_else(|| PatchFault::NoSuchPart(part.to_owned()))?;
    let part = parse_part(bytes, limits)?;
    let tree = Tree::new(&part, &[]);
    let doc = tree.doc;
    let root = doc.root().map_err(PatchFault::PartNotXml)?;
    let mut paths = ElementPaths::new(doc, root);
    let last = at.last_text();
    (at.select_all(doc)?.iter())
        .map(|selected| {
            let span = tree.checked_span(selected.node())?;
            let path = (doc.steps_to(span.start))
                .and_then(|steps| paths.path(&steps))
                .map(|path| format!("{path}{last}"));
            let text = match selected {
                Selected::Element { .. } => tree.text(span),
                Selected::Attribute {
                    node,
                    name,
                    namespace,
                } => (doc.attribute(*node, namespace.as_deref(), &name.local))
                    .ok_or(PatchFault::NoAttribute)?
                    .to_owned(),
                Selected::Text { node } => doc.text_content(*node),
            };
            Ok(NodeText { path, text })
        })
        .collect()
}

/// The part `bytes`, parsed with the Strict namespaces read as those of Transitional, which
/// must be in UTF-8 for its nodes to have spans.
fn parse_part(bytes: &[u8], limits: &XmlLimits) -> Result<XmlPart, PatchFault> {
    let part =
        XmlPart::parse(Arc::from(bytes), limits, ns::STRICT_ALIASES).map_err(
            |error| match error {
                XmlError::NotUtf8(encoding) => PatchFault::PartNotUtf8(encoding),
                other => PatchFault::PartNotXml(other),
            },
        )?;
    part.root_element().map_err(PatchFault::PartNotXml)?;
    Ok(part)
}

/// A part that a list changes as a whole, with the index of its operation.
struct WholeChange {
    edit: usize,
    /// The part's name: as the package holds it for a replace and a remove.
    name: String,
    change: WholeKind,
}

/// What happens to a whole part.
enum WholeKind {
    Add(Vec<u8>),
    Replace(Vec<u8>),
    Remove,
}

/// The cut of a range of text: the paragraph, the index of the operation and the change.
struct Cut<'o> {
    part: String,
    paragraph: NodeId,
    edit: usize,
    text: &'o str,
    change: TextShape<'o>,
}

/// The plan of a list as it grows.
struct Planner<'p, 'o> {
    package: &'p Package,
    limits: &'p XmlLimits,
    blocks: &'p [TextBlock],
    track_changes: Option<&'o TrackChanges>,
    main_name: &'p str,
    /// The main document part's tree, when it parses.
    main: Option<&'p Tree<'p>>,
    /// The reader of the main document part, for its cells and its sections.
    reader: Option<PartReader<'p>>,
    /// The trees of the other parts that the list names, by their names as the package holds
    /// them, or why one does not parse.
    trees: &'p BTreeMap<String, Result<Tree<'p>, PatchFault>>,
    styles: Option<Styles>,
    /// What comments, pictures and new parts add to other parts.
    additions: Additions<'p>,
    /// The splices of the parts, each with its part's name as the package holds it.
    splices: Vec<(String, Splice)>,
    /// The rewrites of the parts, each with its part's name as the package holds it.
    rewrites: Vec<(String, Rewrite)>,
    cuts: Vec<Cut<'o>>,
    whole: Vec<WholeChange>,
    outcomes: Vec<Outcome>,
    /// Whether an operation changes the main document part in a way that the outcomes do not
    /// say.
    main_changed: bool,
    notes_kept: bool,
}

impl<'p, 'o> Planner<'p, 'o> {
    fn w_id_source<'a>(
        &'a mut self,
        main_doc: &'a Document,
        extra: Option<&'a Document>,
    ) -> impl FnMut() -> Result<i64, PatchFault> + 'a {
        move || self.additions.next_w_id(main_doc, extra)
    }

    fn apply_shapes(&mut self, shapes: &'o [Shape<'o>]) -> Result<(), PatchError> {
        for (index, shape) in shapes.iter().enumerate() {
            if let Shape::Part { name, change } = shape {
                self.part(index, name, change).map_err(|fault| PatchError {
                    edit: Some(index),
                    fault,
                })?;
            }
        }
        for (index, shape) in shapes.iter().enumerate() {
            self.add(index, shape).map_err(|fault| PatchError {
                edit: Some(index),
                fault,
            })?;
        }
        Ok(())
    }

    /// Plans the whole part `name` of the operation `index`.
    fn part(&mut self, index: usize, name: &str, change: &PartShape<'o>) -> Result<(), PatchFault> {
        match change {
            PartShape::Add { content, rel } => {
                let name = part_name(name)?;
                if self.package.part_name(&name).is_some()
                    || self
                        .whole
                        .iter()
                        .any(|whole| whole.name.eq_ignore_ascii_case(&name))
                {
                    return Err(PatchFault::WholePart(WholePartFault::Exists(name)));
                }
                let (data, kind) = match content {
                    Content::Xml(xml) => {
                        let doc = Document::parse_with_aliases(
                            xml.as_bytes(),
                            self.limits,
                            ns::STRICT_ALIASES,
                        )
                        .map_err(|error| {
                            PatchFault::WholePart(WholePartFault::ValueNotXml(error))
                        })?;
                        (xml.as_bytes().to_vec(), kinds::of_xml(&doc))
                    }
                    Content::File(data) => (data.to_vec(), kinds::of_file(data)),
                };
                self.additions.reserve_name(&name);
                if let Some(kind) = kind {
                    self.additions.content_type(index, &name, kind)?;
                }
                if let Some(rel) = rel {
                    let kind = kind.ok_or_else(|| {
                        PatchFault::WholePart(WholePartFault::UnknownKind(name.clone()))
                    })?;
                    self.additions
                        .relationship_of_part(index, rel, kind.relationship, &name)?;
                }
                self.whole.push(WholeChange {
                    edit: index,
                    name,
                    change: WholeKind::Add(data),
                });
            }
            PartShape::Replace { content } => {
                let held = self.held(name)?;
                let data = match content {
                    Content::Xml(xml) => {
                        Document::parse(xml.as_bytes(), self.limits).map_err(|error| {
                            PatchFault::WholePart(WholePartFault::ValueNotXml(error))
                        })?;
                        xml.as_bytes().to_vec()
                    }
                    Content::File(data) => data.to_vec(),
                };
                self.main_changed |= held == self.main_name;
                self.whole.push(WholeChange {
                    edit: index,
                    name: held,
                    change: WholeKind::Replace(data),
                });
            }
            PartShape::Remove => {
                let held = self.held(name)?;
                self.main_changed |= held == self.main_name;
                self.whole.push(WholeChange {
                    edit: index,
                    name: held,
                    change: WholeKind::Remove,
                });
            }
        }
        Ok(())
    }

    /// The name under which the package holds the part `name`.
    fn held(&self, name: &str) -> Result<String, PatchFault> {
        self.package
            .part_name(name)
            .map(str::to_owned)
            .ok_or_else(|| PatchFault::NoSuchPart(name.to_owned()))
    }

    /// Plans the operation `index` of the form `shape`, unless it changes a whole part, which
    /// [`Planner::part`] planned.
    fn add(&mut self, index: usize, shape: &'o Shape<'o>) -> Result<(), PatchFault> {
        match shape {
            Shape::Part { .. } => Ok(()),
            Shape::Node { part, at, change } => self.node(index, *part, at, change),
            Shape::Text {
                part,
                at,
                text,
                change,
            } => self.text(index, (*part, at), text, *change),
            Shape::Comment {
                part,
                at,
                text,
                comment,
            } => self.comment(index, (*part, at), *text, comment),
            Shape::Inline {
                part,
                at,
                pos,
                inline,
            } => self.inline(index, (*part, at), *pos, inline),
            Shape::Review {
                part,
                target_id,
                accept,
            } => self.review(index, *part, *target_id, *accept),
            Shape::CommentReply { parent_id, comment } => {
                self.reply_comment(index, parent_id, comment)
            }
            Shape::CommentResolve { id, resolved } => self.resolve_comment(index, id, *resolved),
            Shape::CommentRemove { id } => self.remove_comment(index, id),
        }
    }

    /// Plans a reply to existing comment `parent_id`.
    fn reply_comment(
        &mut self,
        index: usize,
        parent_id: &str,
        comment: &Comment,
    ) -> Result<(), PatchFault> {
        validate_comment_fields(comment)?;
        let main = self.main()?;
        let reply_id = self
            .additions
            .reply_comment(index, main.doc, parent_id, comment)?;
        let splices = comments_ops::reply_anchor_splices(main, index, parent_id, reply_id)?;
        if !splices.is_empty() {
            self.main_changed = true;
            self.splices
                .extend(splices.into_iter().map(|s| (self.main_name.to_owned(), s)));
        }
        Ok(())
    }

    /// Plans resolving or reopening existing comment `id`.
    fn resolve_comment(
        &mut self,
        index: usize,
        id: &str,
        resolved: bool,
    ) -> Result<(), PatchFault> {
        let main = self.main()?;
        self.additions
            .resolve_comment(index, main.doc, id, resolved)
    }

    /// Plans cascading deletion of existing comment `id` and all its replies.
    fn remove_comment(&mut self, index: usize, id: &str) -> Result<(), PatchFault> {
        let deleted_ids = self.additions.delete_comment(index, id)?;
        let main = self.main()?;
        let splices = comments_ops::delete_main_splices(main, index, &deleted_ids);
        if !splices.is_empty() {
            self.main_changed = true;
            self.splices
                .extend(splices.into_iter().map(|s| (self.main_name.to_owned(), s)));
        }
        Ok(())
    }

    /// Plans an accept or reject review action on one revision or all revisions of `part`.
    fn review(
        &mut self,
        index: usize,
        part: Option<&str>,
        target_id: Option<&str>,
        accept: bool,
    ) -> Result<(), PatchFault> {
        let name = self.part_of(part)?;
        let xml = self.tree(&name)?.part;
        let rewrites =
            review::review(xml, index, target_id, accept).map_err(|fault| match fault {
                ReviewFault::NoRoot(error) => PatchFault::PartNotXml(error),
                ReviewFault::NoRevision(id) => PatchFault::NoRevision(id),
            })?;
        if name == self.main_name {
            self.main_changed = true;
        }
        self.rewrites
            .extend(rewrites.into_iter().map(|rewrite| (name.clone(), rewrite)));
        Ok(())
    }

    /// The main document part's tree.
    fn main(&self) -> Result<&'p Tree<'p>, PatchFault> {
        self.main
            .ok_or_else(|| PatchFault::MainPart("the main document part does not parse".to_owned()))
    }

    /// The name of the part that `part` names, as the package holds it: the main document part
    /// when it is none.
    fn part_of(&self, part: Option<&str>) -> Result<String, PatchFault> {
        match part {
            None => Ok(self.main_name.to_owned()),
            Some(name) => self.held(name),
        }
    }

    /// Plans the change `change` of the node at `at` of the part `part`.
    fn node(
        &mut self,
        index: usize,
        part: Option<&str>,
        at: &At,
        change: &NodeShape<'_>,
    ) -> Result<(), PatchFault> {
        let name = self.part_of(part)?;
        let is_main = name == self.main_name;
        let selected = match at {
            At::Address(address) => {
                if !is_main {
                    return Err(PatchFault::AddressOutsideMain);
                }
                let (node, parent) = self.address_node(address)?;
                Selected::Element {
                    node,
                    parent: Some(parent),
                }
            }
            At::Path(path) => path.select(self.tree(&name)?.doc)?,
            At::Revision(_) | At::AllRevisions => {
                return Err(PatchFault::Shape(ShapeFault::ReviewTarget));
            }
            At::Comment(_) => {
                return Err(PatchFault::Shape(ShapeFault::CommentTarget));
            }
        };
        let tree = self.tree(&name)?;
        let rewrites = if let Some(track) = self.track_changes {
            let main_doc = self.main()?.doc;
            let extra = (!is_main).then_some(tree.doc);
            let limits = self.limits;
            let mut next_id = self.w_id_source(main_doc, extra);
            revisions::tracked_node_rewrites(
                tree,
                index,
                &selected,
                change,
                track,
                limits,
                &mut next_id,
            )?
        } else {
            node::rewrites(tree, index, &selected, change, self.limits)?
        };
        if is_main {
            self.main_changed = true;
            if let (
                Selected::Element { node, .. },
                NodeShape::Remove { .. } | NodeShape::Replace { .. },
            ) = (&selected, change)
            {
                self.notes_kept |= build::holds_note_reference(tree.doc, *node);
            }
        }
        self.rewrites
            .extend(rewrites.into_iter().map(|rewrite| (name.clone(), rewrite)));
        Ok(())
    }

    /// The tree of the part `name`, as the package holds it.
    fn tree(&self, name: &str) -> Result<&'p Tree<'p>, PatchFault> {
        if name == self.main_name {
            return self.main();
        }
        match self.trees.get(name) {
            Some(Ok(tree)) => Ok(tree),
            Some(Err(fault)) => Err(fault.clone()),
            None => Err(PatchFault::NoSuchPart(name.to_owned())),
        }
    }

    /// The element of the block or the row at `address`, or of the cell, with its parent.
    fn address_node(&mut self, address: &Address) -> Result<(NodeId, NodeId), PatchFault> {
        let main = self.main()?;
        if !address.in_body() {
            return Err(PatchFault::OutsideBody(address.clone()));
        }
        let node = if let Some((row, number)) = address.row_of_cell() {
            let Target::Row { node: row, .. } = main.target(&row)? else {
                return Err(PatchFault::NoBlock(address.clone()));
            };
            let reader = self.reader.as_mut().ok_or_else(|| {
                PatchFault::MainPart("the main document part does not parse".to_owned())
            })?;
            cell_nodes(reader, row)
                .get(number.get() - 1)
                .copied()
                .ok_or_else(|| PatchFault::NoBlock(address.clone()))?
        } else {
            match main.target(address)? {
                Target::Paragraph(node) | Target::Table(node) | Target::Row { node, .. } => node,
            }
        };
        let parent = main
            .parent(node)
            .ok_or_else(|| PatchFault::BlockWithoutElement(address.clone()))?;
        Ok((node, parent))
    }

    /// The paragraph at `at` of the part `part`, with its part's name, after the check that
    /// the main document part holds no tracked changes when it is that part.
    fn paragraph(
        &mut self,
        (part, at): (Option<&str>, &At),
    ) -> Result<(String, NodeId), PatchFault> {
        let name = self.part_of(part)?;
        let node = match at {
            At::Address(address) => {
                if name != self.main_name {
                    return Err(PatchFault::AddressOutsideMain);
                }
                self.address_node(address)?.0
            }
            At::Path(path) => match path.select(self.tree(&name)?.doc)? {
                Selected::Element { node, .. } => node,
                Selected::Attribute { .. } | Selected::Text { .. } => {
                    return Err(PatchFault::WrongKind {
                        needs: "a paragraph",
                    });
                }
            },
            At::Revision(_) | At::AllRevisions => {
                return Err(PatchFault::Shape(ShapeFault::ReviewTarget));
            }
            At::Comment(_) => {
                return Err(PatchFault::Shape(ShapeFault::CommentTarget));
            }
        };
        let tree = self.tree(&name)?;
        if !tree.doc.is(node, W, "p") {
            return Err(PatchFault::WrongKind {
                needs: "a paragraph",
            });
        }
        Ok((name, node))
    }

    /// The address of the text block of the paragraph `node` of the part `name`, if it is a
    /// block of the main document part.
    fn block_address(&self, name: &str, node: NodeId) -> Option<Address> {
        let main = self.main?;
        if name != self.main_name {
            return None;
        }
        let span = main.doc.span(node).ok()?;
        self.blocks
            .iter()
            .find(|block| block.source.as_ref() == Some(&span))
            .map(|block| block.address.clone())
    }

    /// Plans the change `change` of the range `text` of the paragraph at `at`.
    fn text(
        &mut self,
        index: usize,
        target: (Option<&str>, &At),
        text: &'o str,
        change: TextShape<'o>,
    ) -> Result<(), PatchFault> {
        if text.is_empty() {
            return Err(PatchFault::Text(TextFault::Empty));
        }
        if let TextShape::Replace(value) | TextShape::Before(value) | TextShape::After(value) =
            change
        {
            text::check_characters(value, false)?;
        }
        let (name, paragraph) = self.paragraph(target)?;
        // The new text of a block is known once all the ranges of its paragraph are
        // ([`Planner::finish`]); a paragraph of the main part that is no block changes the main
        // part in a way that no outcome says.
        if name == self.main_name && self.block_address(&name, paragraph).is_none() {
            self.main_changed = true;
        }
        self.cuts.push(Cut {
            part: name,
            paragraph,
            edit: index,
            text,
            change,
        });
        Ok(())
    }

    /// Plans the comment `comment` on the paragraph at `at`, or on its range `text`.
    fn comment(
        &mut self,
        index: usize,
        target: (Option<&str>, &At),
        text: Option<&str>,
        comment: &Comment,
    ) -> Result<(), PatchFault> {
        validate_comment_fields(comment)?;
        if text.is_some_and(str::is_empty) {
            return Err(PatchFault::Text(TextFault::Empty));
        }
        let (name, paragraph) = self.paragraph(target)?;
        if name != self.main_name {
            return Err(PatchFault::WrongKind {
                needs: "a paragraph of the main document part",
            });
        }
        let main = self.main()?;
        let id = self.additions.comment(index, main.doc, comment)?;
        for (range, xml) in comment::marks(main, paragraph, id, text)? {
            build::check_content(main, paragraph, &xml)?;
            self.splices
                .push((name.clone(), Splice::new(index, range, xml)));
        }
        Ok(())
    }

    /// Plans the picture `inline` at `pos` of the paragraph or the table at `at`.
    fn inline(
        &mut self,
        index: usize,
        (part, at): (Option<&str>, &At),
        pos: Position,
        inline: &Inline,
    ) -> Result<(), PatchFault> {
        if inline.descr.trim().is_empty() {
            return Err(PatchFault::EmptyDescr);
        }
        text::check_characters(&inline.descr, false)?;
        let node = self.inline_target((part, at), pos)?;
        let main = self.main()?;
        let column = main.section_of(node).and_then(|section| {
            self.reader
                .as_mut()
                .and_then(|reader| first_column_width(reader, section))
        });
        let size = image::drawn_size(&inline.file, (inline.cx, inline.cy), column)?;
        let (relationship, svg_relationship, id, file) =
            self.additions.picture(index, main.doc, &inline.file)?;
        let namespaces = DrawingNamespaces {
            wp: self.additions.namespace(WP),
            a: self.additions.namespace(A),
            pic: self.additions.namespace(PIC),
            r: self.additions.namespace(R),
        };
        let drawing = Drawing {
            id,
            relationship: &relationship,
            svg_relationship: svg_relationship.as_deref(),
            file: &file,
            alt: &inline.descr,
            size,
        };
        let picture = |w: &str| image::drawing(w, &namespaces, &drawing);
        let address = self.block_address(self.main_name, node);
        if matches!(pos, Position::Prepend | Position::Append) {
            self.picture_run(index, node, pos, &picture)?;
            self.expect_block(address, |at| Outcome::Join {
                at,
                start: pos == Position::Prepend,
                text: PICTURE_MARKER.to_owned(),
            });
        } else {
            let style = self.picture_paragraph(index, node, pos, &picture)?;
            self.expect_block(address, |at| Outcome::Insert {
                at,
                place: pos,
                text: PICTURE_MARKER.to_owned(),
                style,
            });
        }
        Ok(())
    }

    /// The node at `at` of the part `part` that takes a picture at `pos`: a paragraph of the
    /// main document part for a picture inside it, or a paragraph or a table for a picture
    /// next to it.
    fn inline_target(
        &mut self,
        (part, at): (Option<&str>, &At),
        pos: Position,
    ) -> Result<NodeId, PatchFault> {
        if self.part_of(part)? != self.main_name {
            return Err(PatchFault::WrongKind {
                needs: "a paragraph or a table of the main document part",
            });
        }
        let main = self.main()?;
        let node = match at {
            At::Address(address) => self.address_node(address)?.0,
            At::Path(path) => match path.select(main.doc)? {
                Selected::Element { node, .. } => node,
                Selected::Attribute { .. } | Selected::Text { .. } => {
                    return Err(PatchFault::WrongKind {
                        needs: "a paragraph or a table",
                    });
                }
            },
            At::Revision(_) | At::AllRevisions => {
                return Err(PatchFault::Shape(ShapeFault::ReviewTarget));
            }
            At::Comment(_) => {
                return Err(PatchFault::Shape(ShapeFault::CommentTarget));
            }
        };
        let inside = matches!(pos, Position::Prepend | Position::Append);
        if main.doc.is(node, W, "p") || (!inside && main.doc.is(node, W, "tbl")) {
            return Ok(node);
        }
        Err(PatchFault::WrongKind {
            needs: if inside {
                "a paragraph"
            } else {
                "a paragraph or a table"
            },
        })
    }

    /// Plans a run with the picture that `picture` draws at the start or at the end (`pos`) of
    /// the paragraph `node` of the main document part.
    fn picture_run(
        &mut self,
        index: usize,
        node: NodeId,
        pos: Position,
        picture: &dyn Fn(&str) -> String,
    ) -> Result<(), PatchFault> {
        let main = self.main()?;
        let w = build::prefix(main.doc, node)?;
        let run = if let Some(track) = self.track_changes {
            let id = self.additions.next_w_id(main.doc, None)?;
            let attrs = track_attrs(&w, id, track.stamp());
            format!("<{w}:ins {attrs}><{w}:r>{}</{w}:r></{w}:ins>", picture(&w))
        } else {
            format!("<{w}:r>{}</{w}:r>", picture(&w))
        };
        build::check_content(main, node, &run)?;
        // A run put first goes after the paragraph's properties.
        let place = match main.doc.child(node, W, "pPr") {
            Some(properties) if pos == Position::Prepend => Place::After(main.key(properties)),
            None if pos == Position::Prepend => Place::First(main.key(node)),
            _ => Place::Last(main.key(node)),
        };
        self.rewrites
            .push((self.main_name.to_owned(), Rewrite::new(index, place, run)));
        Ok(())
    }

    /// Plans a new paragraph with the picture that `picture` draws before or after (`pos`) the
    /// paragraph or the table `node` of the main document part, and gives the new paragraph's
    /// style.
    fn picture_paragraph(
        &mut self,
        index: usize,
        node: NodeId,
        pos: Position,
        picture: &dyn Fn(&str) -> String,
    ) -> Result<Option<String>, PatchFault> {
        let main = self.main()?;
        if self.styles.is_none() {
            self.styles = Some(Styles::of(self.package, self.main_name, self.limits));
        }
        let styles = self.styles.as_ref().ok_or(PatchFault::NoPrefix)?;
        let built = build::paragraph(main, styles, (node, main.doc.is(node, W, "p")), picture)?;
        let xml = if let Some(track) = self.track_changes {
            let scope = main
                .parent(node)
                .map_or_else(Vec::new, |p| main.doc.namespaces_in_scope(p));
            let mut next_id = || self.additions.next_w_id(main.doc, None);
            revisions::wrap_inserted_paragraph_xml(
                &built.xml,
                &scope,
                track,
                self.limits,
                &mut next_id,
            )?
        } else {
            built.xml
        };
        build::check_fragment(main, node, &xml)?;
        let key = main.key(node);
        let (place, side) = if pos == Position::Before {
            (Place::Before(key), Side::Before)
        } else {
            (Place::After(key), Side::After)
        };
        self.rewrites.push((
            self.main_name.to_owned(),
            Rewrite::new(index, place, xml).on(side),
        ));
        Ok(built.style)
    }

    /// Records what an operation does to the block at `address` of the expected blocks, or,
    /// when the node has no block, that the expected blocks cannot be known.
    fn expect_block(&mut self, address: Option<Address>, outcome: impl FnOnce(Address) -> Outcome) {
        match address {
            Some(at) => self.outcomes.push(outcome(at)),
            None => self.main_changed = true,
        }
    }

    /// The plan: the splices of the ranges of text and of the other parts, the bytes of each
    /// changed part, and the expected blocks.
    fn finish(mut self) -> Result<Plan, PatchError> {
        self.text_cuts()?;
        let mut writes: BTreeMap<String, PartWrites> = BTreeMap::new();
        for (name, rewrite) in std::mem::take(&mut self.rewrites) {
            writes.entry(name).or_default().rewrites.push(rewrite);
        }
        let related = self.additions.finish()?;
        for (name, splice) in std::mem::take(&mut self.splices).into_iter().chain(related) {
            writes.entry(name).or_default().splices.push(splice);
        }
        let changes = self.part_changes(writes)?;
        let expected = (!self.main_changed && !self.outcomes.is_empty())
            .then(|| ExpectedBlocks::new(self.blocks, &self.outcomes));
        Ok(Plan {
            changes,
            expected,
            notes_kept: self.notes_kept,
        })
    }

    /// The changes of the parts: the new bytes of each part that `writes` change, what the
    /// related parts take, and the whole parts of the list. Two operations on one whole part,
    /// or on a whole part and a node of it or a change of it that another operation makes,
    /// overlap.
    fn part_changes(
        &mut self,
        writes: BTreeMap<String, PartWrites>,
    ) -> Result<Vec<StagedPartChange>, PatchError> {
        let whole = std::mem::take(&mut self.whole);
        let whole_names = self.whole_names(&whole, &writes)?;
        for change in &whole {
            if matches!(change.change, WholeKind::Remove) {
                self.remove_part(change, &whole_names)?;
            }
        }
        for (name, part_writes) in writes {
            self.write_part(&name, part_writes)?;
        }
        for change in whole {
            if let WholeKind::Add(data) | WholeKind::Replace(data) = change.change {
                self.additions.put_part(&change.name, data);
            }
        }
        Ok(self.additions.changes())
    }

    /// Removes the whole part of `change` with its relationships and its content type: the
    /// overlap of the removal with another whole part of the list, `whole_names`, that it
    /// changes.
    fn remove_part(
        &mut self,
        change: &WholeChange,
        whole_names: &BTreeMap<String, usize>,
    ) -> Result<(), PatchError> {
        let removed = self.additions.remove_part(change.edit, &change.name);
        for name in removed.map_err(at_edit(change.edit))? {
            match whole_names.get(&name) {
                Some(&other) if other != change.edit => return Err(overlap(change.edit, other)),
                _ => {}
            }
        }
        Ok(())
    }

    /// The names of the whole parts of the list, in ASCII lower case, with their operations:
    /// the overlap of two of them on one part, of one with a part that `writes` change, or of
    /// one with a related part that another operation changed.
    fn whole_names(
        &self,
        whole: &[WholeChange],
        writes: &BTreeMap<String, PartWrites>,
    ) -> Result<BTreeMap<String, usize>, PatchError> {
        let mut names: BTreeMap<String, usize> = BTreeMap::new();
        for change in whole {
            if let Some(other) = names.insert(key(&change.name), change.edit) {
                return Err(overlap(change.edit, other));
            }
        }
        for change in whole {
            if let Some(other) = self.additions.changed_by_other(&change.name, change.edit) {
                return Err(overlap(other, change.edit));
            }
        }
        for (name, part_writes) in writes {
            if let Some(&other) = names.get(&key(name)) {
                return Err(overlap(part_writes.first_edit().unwrap_or(other), other));
            }
        }
        Ok(names)
    }

    /// Writes `writes` into the part `name`: its rewrites into the related part that the list
    /// changes there, or into a copy of its editable part, or, while the comments give splices
    /// of it, every change as a splice of its bytes.
    fn write_part(&mut self, name: &str, writes: PartWrites) -> Result<(), PatchError> {
        let PartWrites {
            rewrites,
            mut splices,
        } = writes;
        if splices.is_empty() {
            let first = rewrites.iter().map(|rewrite| rewrite.edit).min();
            if let Some(part) = self.additions.staged_part(name) {
                write_rewrites(part, rewrites, self.limits)?;
                return Ok(());
            }
            let tree = self
                .tree(name)
                .map_err(|fault| PatchError { edit: first, fault })?;
            let mut part = tree.part.clone();
            let bytes = write_rewrites(&mut part, rewrites, self.limits)?;
            self.additions.put_part(name, bytes);
            return Ok(());
        }
        for rewrite in rewrites {
            let edit = rewrite.edit;
            let splice = self
                .tree(name)
                .and_then(|tree| splice_of(tree.part, rewrite))
                .map_err(at_edit(edit))?;
            splices.push(splice);
        }
        let bytes = self.package.part(name).ok_or_else(|| PatchError {
            edit: splices.iter().map(|splice| splice.edit).min(),
            fault: PatchFault::NoSuchPart(name.to_owned()),
        })?;
        let bytes = spliced(bytes, splices, self.limits)?;
        self.additions.put_part(name, bytes);
        Ok(())
    }

    /// Plans the ranges of text of each paragraph together: their splices, and the new text of
    /// the paragraph's block.
    fn text_cuts(&mut self) -> Result<(), PatchError> {
        let mut by_paragraph: Vec<((String, NodeId), Vec<text::TextCut<'o>>)> = Vec::new();
        for cut in std::mem::take(&mut self.cuts) {
            let key = (cut.part, cut.paragraph);
            let one = text::TextCut {
                edit: cut.edit,
                text: cut.text,
                change: cut.change,
            };
            match by_paragraph.iter_mut().find(|(held, _)| *held == key) {
                Some((_, cuts)) => cuts.push(one),
                None => by_paragraph.push((key, vec![one])),
            }
        }
        for ((name, paragraph), cuts) in by_paragraph {
            let tree = self.tree(&name).map_err(|fault| PatchError {
                edit: cuts.first().map(|cut| cut.edit),
                fault,
            })?;
            let rewrites = if let Some(track) = self.track_changes {
                let main_doc = self
                    .main()
                    .map_err(|fault| PatchError {
                        edit: cuts.first().map(|cut| cut.edit),
                        fault,
                    })?
                    .doc;
                let extra = (name != self.main_name).then_some(tree.doc);
                let mut next_id = self.w_id_source(main_doc, extra);
                revisions::tracked_text_rewrites(tree, paragraph, &cuts, track, &mut next_id)?
            } else {
                text::rewrites(tree, paragraph, &cuts)?
            };
            self.rewrites
                .extend(rewrites.into_iter().map(|rewrite| (name.clone(), rewrite)));
            if let Some(at) = self.block_address(&name, paragraph) {
                match self.new_paragraph_text(&at, &cuts) {
                    Some((find, with)) => self.outcomes.push(Outcome::Replace { at, find, with }),
                    None => self.main_changed = true,
                }
            }
        }
        Ok(())
    }

    /// The text of the paragraph block at `at` and its text after the ranges `cuts`, or none
    /// when the block is no paragraph or the new text cannot be known.
    fn new_paragraph_text(
        &self,
        at: &Address,
        cuts: &[text::TextCut<'_>],
    ) -> Option<(String, String)> {
        let block = self.blocks.iter().find(|block| block.address == *at)?;
        match &block.kind {
            TextBlockKind::Paragraph { text, .. } => {
                text::new_text(text, cuts).map(|with| (text.clone(), with))
            }
            TextBlockKind::Table { .. } => None,
        }
    }
}

/// The fault of the operation `edit`, whose target overlaps the target of the operation
/// `other`: the later of the two carries it.
fn overlap(edit: usize, other: usize) -> PatchError {
    PatchError {
        edit: Some(edit.max(other)),
        fault: PatchFault::Overlap {
            other: edit.min(other),
        },
    }
}

/// What a list changes in one part: the rewrites of its nodes, and the splices of its bytes that
/// the comments, the fields, the TOC and the related parts give.
#[derive(Default)]
struct PartWrites {
    rewrites: Vec<Rewrite>,
    splices: Vec<Splice>,
}

impl PartWrites {
    /// The index of the first operation that changes the part.
    fn first_edit(&self) -> Option<usize> {
        let rewrites = self.rewrites.iter().map(|rewrite| rewrite.edit);
        rewrites
            .chain(self.splices.iter().map(|splice| splice.edit))
            .min()
    }
}

/// Writes `rewrites` into the editable part `part`, and gives its new bytes: the rewrites must
/// not overlap where one of them replaces bytes, and the part must parse after them.
fn write_rewrites(
    part: &mut XmlPart,
    rewrites: Vec<Rewrite>,
    limits: &XmlLimits,
) -> Result<Vec<u8>, PatchError> {
    let mut reaches = Vec::with_capacity(rewrites.len());
    for rewrite in &rewrites {
        let range = rewrite
            .footprint(part)
            .ok_or_else(|| at_edit(rewrite.edit)(PatchFault::PartNotXml(XmlError::NoSuchNode)))?;
        reaches.push((range, rewrite.side, rewrite.edit));
    }
    reaches.sort_by_key(|(range, side, edit)| (range.start, !range.is_empty(), *side, *edit));
    check_reach(reaches.iter().map(|(range, _, edit)| (range, *edit)))?;
    let first = rewrites.iter().map(|rewrite| rewrite.edit).min();
    let broken = |error| PatchError {
        edit: first,
        fault: PatchFault::PartBroken(error),
    };
    rewrite::apply(part, rewrites).map_err(|fault| broken(fault.fault))?;
    let bytes = part.to_bytes();
    Document::parse(&bytes, limits).map_err(broken)?;
    Ok(bytes)
}

/// Whether the changes of one part, each a range of the part's bytes as read with its
/// operation, in the order of their starts, leave every range that one of them replaces to it
/// alone: else the overlap of the later operation with the earlier one.
fn check_reach<'r>(
    sorted: impl Iterator<Item = (&'r Range<usize>, usize)>,
) -> Result<(), PatchError> {
    let mut reach: Option<(usize, usize)> = None;
    for (range, edit) in sorted {
        if let Some((end, other)) = reach
            && range.start < end
        {
            return Err(PatchError {
                edit: Some(edit.max(other)),
                fault: PatchFault::Overlap {
                    other: edit.min(other),
                },
            });
        }
        if !range.is_empty() && reach.is_none_or(|(end, _)| range.end > end) {
            reach = Some((range.end, edit));
        }
    }
    Ok(())
}

/// The part name `name` of a new part: without a leading `/`, and with segments that are
/// neither empty nor `.` or `..`.
fn part_name(name: &str) -> Result<String, PatchFault> {
    let name = name.strip_prefix('/').unwrap_or(name);
    let valid = !name.is_empty()
        && name
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
        && !name.contains('\\');
    if valid {
        Ok(name.to_owned())
    } else {
        Err(PatchFault::WholePart(WholePartFault::Name(name.to_owned())))
    }
}

/// The splice of the bytes of `part` as read that `rewrite` makes: its new XML in place of its
/// footprint, an attribute's value escaped for either quotation mark or a new attribute written
/// whole, and an addition inside an element written as one empty tag written as a start tag and
/// an end tag around the new XML.
fn splice_of(part: &XmlPart, rewrite: Rewrite) -> Result<Splice, PatchFault> {
    let range = rewrite
        .footprint(part)
        .ok_or(PatchFault::PartNotXml(XmlError::NoSuchNode))?;
    let mut splice = Splice {
        edit: rewrite.edit,
        range,
        xml: rewrite.xml,
        side: rewrite.side,
    };
    match &rewrite.place {
        Place::Attribute(element, name) => {
            let written = part
                .original_node(*element)
                .and_then(|id| rewrite::written_attribute(part, id, name));
            splice.xml = match written {
                Some(_) => escaped(&splice.xml).replace('\'', "&apos;"),
                None => format!(r#" {}="{}""#, name.written, escaped(&splice.xml)),
            };
        }
        Place::First(element) | Place::Last(element) | Place::Content(element)
            if part.source_span(*element).as_ref() == Some(&splice.range) =>
        {
            if let Some(wrapped) =
                build::wrap_empty(part.original_bytes(), &splice.range, &splice.xml)
            {
                splice.xml = wrapped;
                splice.side = Side::Inside;
            }
        }
        _ => {}
    }
    Ok(splice)
}

/// The bytes `bytes` of a part with the splices `splices` in place, which must not overlap
/// where one of them changes bytes, and which must parse.
fn spliced(
    bytes: &[u8],
    mut splices: Vec<Splice>,
    limits: &XmlLimits,
) -> Result<Vec<u8>, PatchError> {
    // An addition sorts before a change that starts at its place, so that new XML before an
    // element stays before that element's new XML; additions at one place sort by their side
    // and then by the list.
    splices.sort_by_key(|splice| {
        (
            splice.range.start,
            !splice.range.is_empty(),
            splice.side,
            splice.edit,
        )
    });
    check_reach(splices.iter().map(|splice| (&splice.range, splice.edit)))?;
    let mut out = Vec::with_capacity(bytes.len());
    let mut cursor = 0;
    for splice in &splices {
        out.extend_from_slice(bytes.get(cursor..splice.range.start).unwrap_or_default());
        out.extend_from_slice(splice.xml.as_bytes());
        cursor = cursor.max(splice.range.end);
    }
    out.extend_from_slice(bytes.get(cursor..).unwrap_or_default());
    if let Err(error) = Document::parse(&out, limits) {
        return Err(PatchError {
            edit: splices.iter().map(|splice| splice.edit).min(),
            fault: PatchFault::PartBroken(error),
        });
    }
    Ok(out)
}
