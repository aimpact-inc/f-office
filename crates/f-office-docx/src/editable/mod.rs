//! Pure-Rust OOXML-shaped editable document model ([`EditableDoc`]).
//!
//! [`EditableDoc`] parses a WordprocessingML package into typed editable nodes (paragraphs, runs,
//! breaks, hyperlinks, lists, formatting, tracked changes, page setup, headers, footers) while
//! keeping every unsupported or locked construct (tables, equations, locked SDTs, complex fields,
//! charts, SmartArt, drawings, untouched parts) as verbatim opaque XML kept in place.
//!
//! On export ([`EditableDoc::to_docx_bytes`]), untouched paragraphs and untouched ZIP entries stay
//! byte-for-byte identical, and transient revision IDs (`w:id`) are minted only at serialization
//! time.

pub mod nodes;
mod ops;
mod parse;
mod query;
mod serialize;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use f_office_opc::{Limits, write_new_package};

use crate::blank::{BlankDocument, BlankError};

pub use nodes::{
    Alignment, BlockNode, BreakKind, BuiltInStyle, BulletChoice, ClipboardPayload, DocPosition,
    DocRange, EditRefusal, FindMatch, FindQuery, HighlightColor, HyperlinkNode, InlineNode,
    LineSpacing, ListKind, NodeId, NumberingChoice, OpaqueBlockNode, OpaqueInlineNode, OpaqueKind,
    PageOrientation, PageSetup, PaginationFlag, ParagraphNode, ParagraphProps, PropertyChange,
    RunNode, RunProps, SelectionFormat, StoryId, TabKind, TabStop, TrackedRunNode, TriState,
    VerticalAlign, WordCount,
};

/// Errors produced when opening, creating, or saving an [`EditableDoc`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditableError {
    /// Failed to read the ZIP/OPC package.
    Package(f_office_opc::Error),
    /// Failed to parse an XML part.
    Xml(f_office_xml::Error),
    /// Failed to splice the updated ZIP package.
    Write(f_office_opc::WriteError),
    /// Required package part is missing.
    MissingPart(String),
    /// `word/document.xml` lacks a `<w:body>` element.
    NoBody,
    /// Blank document template construction failed.
    Blank(BlankError),
}

impl fmt::Display for EditableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Package(err) => write!(f, "package error: {err}"),
            Self::Xml(err) => write!(f, "XML error: {err}"),
            Self::Write(err) => write!(f, "package write error: {err}"),
            Self::MissingPart(part) => write!(f, "missing package part: {part}"),
            Self::NoBody => f.write_str("document part has no <w:body>"),
            Self::Blank(err) => write!(f, "blank document error: {err}"),
        }
    }
}

impl std::error::Error for EditableError {}

/// Author metadata attached to tracked insertions, deletions, and property changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackingAuthor {
    /// Author display name written to `w:author`.
    pub author: String,
    /// ISO-8601 UTC timestamp written to `w:date` (e.g. `"2026-12-14T00:00:00Z"`).
    pub date: String,
}

/// One parsed WordprocessingML story (`Body`, `Header(i)`, `Footer(i)`, `Footnotes`, etc.).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoryTree {
    /// Story identifier.
    pub story: StoryId,
    /// Package part path (e.g. `"word/document.xml"`).
    pub part_name: String,
    /// Exact XML bytes preceding the story's child blocks.
    pub(crate) prefix_xml: String,
    /// Exact XML bytes following the story's child blocks (and `<w:sectPr>` for `Body`).
    pub(crate) suffix_xml: String,
    /// Ordered top-level blocks inside the story.
    pub blocks: Vec<BlockNode>,
    /// Whether this story's block list or any child paragraph has been mutated.
    pub dirty: bool,
    pub(crate) is_main_body: bool,
    pub(crate) rels_part_name: Option<String>,
    pub(crate) raw_rels_xml: Option<String>,
    pub(crate) existing_rel_ids: Vec<String>,
}

impl StoryTree {
    /// Whether this story or any paragraph inside it has been modified.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty || self.blocks.iter().any(BlockNode::is_dirty)
    }

    /// Returns the first editable paragraph position in this story, if any.
    #[must_use]
    pub fn start_position(&self) -> Option<DocPosition> {
        self.blocks.iter().find_map(|block| match block {
            BlockNode::Paragraph(p) => Some(DocPosition::new(self.story, p.id, 0)),
            BlockNode::Opaque(_) => None,
        })
    }

    /// Returns the end position of the last editable paragraph in this story, if any.
    #[must_use]
    pub fn end_position(&self) -> Option<DocPosition> {
        self.blocks.iter().rev().find_map(|block| match block {
            BlockNode::Paragraph(p) => Some(DocPosition::new(self.story, p.id, p.text_len())),
            BlockNode::Opaque(_) => None,
        })
    }
}

/// Run-level defaults (font family and size) captured from `<w:rPr>` in `styles.xml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StyleRunDefaults {
    pub(crate) font_family: Option<String>,
    pub(crate) font_size_half_pt: Option<u32>,
}

/// Paragraph spacing values captured from `<w:spacing>` inside `styles.xml` or `docDefaults`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParagraphSpacing {
    pub(crate) line_spacing: Option<LineSpacing>,
    pub(crate) space_before_twips: Option<u32>,
    pub(crate) space_after_twips: Option<u32>,
}

/// One paragraph style entry in `word/styles.xml` for spacing and run-default inheritance.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StyleSpacingEntry {
    pub(crate) based_on: Option<String>,
    pub(crate) spacing: ParagraphSpacing,
    pub(crate) run_defaults: StyleRunDefaults,
}

/// Resolved effective paragraph spacing (direct -> style chain -> `docDefaults` -> OOXML default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedParagraphSpacing {
    pub(crate) line_spacing: LineSpacing,
    pub(crate) space_before_twips: u32,
    pub(crate) space_after_twips: u32,
}

/// Parsed paragraph-spacing and run-default inheritance table from `word/styles.xml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StyleSpacingTable {
    pub(crate) default_para_style: Option<String>,
    pub(crate) doc_defaults: ParagraphSpacing,
    pub(crate) doc_defaults_run: StyleRunDefaults,
    pub(crate) styles: BTreeMap<String, StyleSpacingEntry>,
}

impl StyleSpacingTable {
    /// Resolves effective `(line_spacing, space_before_twips, space_after_twips)` for `para`.
    pub(crate) fn resolve(&self, para: &ParagraphProps) -> ResolvedParagraphSpacing {
        let mut line = para.line_spacing;
        let mut before = para.space_before_twips;
        let mut after = para.space_after_twips;

        let mut current = para
            .style_id
            .as_deref()
            .or(self.default_para_style.as_deref());
        let mut depth = 0usize;
        while let Some(id) = current {
            if depth >= crate::params::MAX_STYLE_CHAIN {
                break;
            }
            depth += 1;
            let Some(entry) = self.styles.get(id) else {
                break;
            };
            line = line.or(entry.spacing.line_spacing);
            before = before.or(entry.spacing.space_before_twips);
            after = after.or(entry.spacing.space_after_twips);
            current = entry.based_on.as_deref();
        }

        let single_240 = u32::try_from(
            crate::params::SPACING_LINE_UNIT.units() / f_office_units::Length::UNITS_PER_TWIP,
        )
        .unwrap_or(0);
        ResolvedParagraphSpacing {
            line_spacing: line
                .or(self.doc_defaults.line_spacing)
                .unwrap_or(LineSpacing::Auto {
                    lines_240: single_240,
                }),
            space_before_twips: before.or(self.doc_defaults.space_before_twips).unwrap_or(0),
            space_after_twips: after.or(self.doc_defaults.space_after_twips).unwrap_or(0),
        }
    }

    /// Resolves effective `(font_family, font_size_half_pt)` for `run` inside `para` by walking
    /// direct run props -> paragraph style `basedOn` chain -> `docDefaults/rPrDefault`.
    pub(crate) fn resolve_run(
        &self,
        para: &ParagraphProps,
        run: &RunProps,
    ) -> (Option<String>, Option<u32>) {
        let mut family = run.font_family.as_deref();
        let mut size = run.font_size_half_pt;

        let mut current = para
            .style_id
            .as_deref()
            .or(self.default_para_style.as_deref());
        let mut depth = 0usize;
        while let Some(id) = current {
            if depth >= crate::params::MAX_STYLE_CHAIN || (family.is_some() && size.is_some()) {
                break;
            }
            depth += 1;
            let Some(entry) = self.styles.get(id) else {
                break;
            };
            family = family.or(entry.run_defaults.font_family.as_deref());
            size = size.or(entry.run_defaults.font_size_half_pt);
            current = entry.based_on.as_deref();
        }

        let resolved_family = family
            .or(self.doc_defaults_run.font_family.as_deref())
            .map(str::to_owned);
        let resolved_size = size.or(self.doc_defaults_run.font_size_half_pt);
        (resolved_family, resolved_size)
    }
}

/// Pure-Rust, OOXML-shaped editable document with lossless selective serialization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditableDoc {
    pub(crate) original_bytes: Arc<[u8]>,
    pub(crate) stories: BTreeMap<StoryId, StoryTree>,
    pub(crate) page_setup: PageSetup,
    pub(crate) style_spacing: Arc<StyleSpacingTable>,
    pub(crate) numbering_xml: Option<Arc<[u8]>>,
    pub(crate) section_dirty: bool,
    pub(crate) next_node_id: u64,
    pub(crate) revision: u64,
    pub(crate) track_changes: Option<TrackingAuthor>,
}

impl EditableDoc {
    /// Opens an existing DOCX archive into an [`EditableDoc`].
    ///
    /// # Errors
    ///
    /// Returns [`EditableError`] if the archive or any required XML part is malformed.
    pub fn from_docx_bytes(bytes: &[u8]) -> Result<Self, EditableError> {
        parse::parse_docx(bytes)
    }

    /// Creates a new blank editable DOCX document using F-Office's default blank template.
    ///
    /// # Errors
    ///
    /// Returns [`EditableError`] if the template package cannot be assembled or parsed.
    pub fn blank() -> Result<Self, EditableError> {
        let parts = BlankDocument::default()
            .parts()
            .map_err(EditableError::Blank)?;
        let slices: Vec<(&str, &[u8])> = parts
            .iter()
            .map(|(name, xml)| (*name, xml.as_bytes()))
            .collect();
        let bytes = write_new_package(&slices, &Limits::default()).map_err(EditableError::Write)?;
        Self::from_docx_bytes(&bytes)
    }

    /// Serializes the document back to DOCX bytes with selective lossless XML and ZIP passthrough.
    ///
    /// If no edits were made, returns the exact original bytes unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`EditableError::Write`] if ZIP splicing fails.
    pub fn to_docx_bytes(&self) -> Result<Vec<u8>, EditableError> {
        serialize::serialize_docx(self)
    }

    /// Current monotonically increasing document revision counter.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether any story or section setup has been mutated since opening.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.section_dirty || self.stories.values().any(StoryTree::is_dirty)
    }

    /// Returns the requested story tree, if present in the document.
    #[must_use]
    pub fn story(&self, story: StoryId) -> Option<&StoryTree> {
        self.stories.get(&story)
    }

    /// All stories loaded from the document package.
    #[must_use]
    pub const fn stories(&self) -> &BTreeMap<StoryId, StoryTree> {
        &self.stories
    }

    /// Current section page setup (`w:sectPr`).
    #[must_use]
    pub const fn page_setup(&self) -> &PageSetup {
        &self.page_setup
    }

    /// Active tracked-changes author metadata, or `None` when tracking is off.
    #[must_use]
    pub const fn track_changes(&self) -> Option<&TrackingAuthor> {
        self.track_changes.as_ref()
    }

    /// Enables or disables tracked changes (`w:ins`, `w:del`, `w:rPrChange`, `w:pPrChange`).
    pub fn set_track_changes(&mut self, author: Option<TrackingAuthor>) {
        self.track_changes = author;
    }

    /// Returns the first editable position in `story`.
    #[must_use]
    pub fn start_position(&self, story: StoryId) -> Option<DocPosition> {
        self.stories.get(&story).and_then(StoryTree::start_position)
    }

    /// Returns the end position of the last editable paragraph in `story`.
    #[must_use]
    pub fn end_position(&self, story: StoryId) -> Option<DocPosition> {
        self.stories.get(&story).and_then(StoryTree::end_position)
    }

    /// Returns a [`DocRange`] spanning the entire editable content of `story`.
    #[must_use]
    pub fn story_range(&self, story: StoryId) -> Option<DocRange> {
        Some(DocRange::new(
            self.start_position(story)?,
            self.end_position(story)?,
        ))
    }

    /// Looks up a block node by `(story, id)`.
    #[must_use]
    pub fn block(&self, story: StoryId, id: NodeId) -> Option<&BlockNode> {
        self.stories
            .get(&story)?
            .blocks
            .iter()
            .find(|b| b.id() == id)
    }

    /// Looks up an editable paragraph by `(story, id)`.
    #[must_use]
    pub fn paragraph(&self, story: StoryId, id: NodeId) -> Option<&ParagraphNode> {
        match self.block(story, id)? {
            BlockNode::Paragraph(p) => Some(p),
            BlockNode::Opaque(_) => None,
        }
    }

    /// Joins the plain text of all editable paragraphs in `story` with `\n`.
    #[must_use]
    pub fn plain_text(&self, story: StoryId) -> String {
        let Some(tree) = self.stories.get(&story) else {
            return String::new();
        };
        let lines: Vec<String> = tree
            .blocks
            .iter()
            .filter_map(|b| match b {
                BlockNode::Paragraph(p) => Some(p.plain_text()),
                BlockNode::Opaque(_) => None,
            })
            .collect();
        lines.join("\n")
    }

    /// Parses an OOXML paragraph fragment (`<w:p>...</w:p>`) into typed paragraphs.
    #[must_use]
    pub fn parse_ooxml_fragment(xml: &str) -> Vec<ParagraphNode> {
        parse::parse_ooxml_fragment(xml)
    }

    /// Serializes paragraphs into an OOXML fragment (`<w:p>...</w:p>`).
    #[must_use]
    pub fn serialize_ooxml_fragment(paragraphs: &[ParagraphNode]) -> String {
        serialize::serialize_ooxml_fragment(paragraphs)
    }

    /// Serializes a single paragraph (`<w:p>...</w:p>`) in `story` without rebuilding the ZIP.
    #[must_use]
    pub fn serialize_paragraph_xml(&self, story: StoryId, id: NodeId) -> Option<String> {
        let tree = self.stories.get(&story)?;
        let para = tree.blocks.iter().find_map(|b| match b {
            BlockNode::Paragraph(p) if p.id == id => Some(p),
            _ => None,
        })?;
        Some(serialize::serialize_single_paragraph(tree, para))
    }

    /// Returns the 0-based top-level block index of `id` in the main body story, if present.
    #[must_use]
    pub fn body_block_index(&self, id: NodeId) -> Option<usize> {
        self.stories
            .get(&StoryId::Body)?
            .blocks
            .iter()
            .position(|b| b.id() == id)
    }

    /// Number of top-level blocks in the main body story.
    #[must_use]
    pub fn body_block_count(&self) -> usize {
        self.stories
            .get(&StoryId::Body)
            .map_or(0, |tree| tree.blocks.len())
    }

    /// Maps a block `(story, id)` to its 0-based paragraph index in `Document::story_text` order
    /// (accounting for paragraphs inside opaque tables and SDTs).
    #[must_use]
    pub fn story_paragraph_index(&self, story: StoryId, id: NodeId) -> Option<usize> {
        let tree = self.stories.get(&story)?;
        let mut para_idx = 0usize;
        for block in &tree.blocks {
            match block {
                BlockNode::Paragraph(p) => {
                    if p.id == id {
                        return Some(para_idx);
                    }
                    para_idx += 1;
                }
                BlockNode::Opaque(o) => {
                    if o.id == id {
                        return Some(para_idx);
                    }
                    para_idx += query::count_opaque_story_paragraphs(o);
                }
            }
        }
        None
    }

    /// Resolves a 0-based `Document::story_text` paragraph index in `story` back to its owning
    /// top-level [`BlockNode`] (either an editable paragraph or an opaque block such as a table
    /// or block-level locked SDT).
    #[must_use]
    pub fn block_at_story_index(&self, story: StoryId, para_index: usize) -> Option<&BlockNode> {
        let tree = self.stories.get(&story)?;
        let mut cursor = 0usize;
        for block in &tree.blocks {
            match block {
                BlockNode::Paragraph(_) => {
                    if cursor == para_index {
                        return Some(block);
                    }
                    cursor += 1;
                }
                BlockNode::Opaque(o) => {
                    let count = query::count_opaque_story_paragraphs(o);
                    if para_index < cursor + count {
                        return Some(block);
                    }
                    cursor += count;
                }
            }
        }
        None
    }

    /// Resolves a 0-based `Document::story_text` paragraph index in `story` back to its editable
    /// [`ParagraphNode`], returning `None` if `para_index` lies inside an opaque table/block.
    #[must_use]
    pub fn paragraph_at_story_index(
        &self,
        story: StoryId,
        para_index: usize,
    ) -> Option<&ParagraphNode> {
        match self.block_at_story_index(story, para_index)? {
            BlockNode::Paragraph(p) => Some(p),
            BlockNode::Opaque(_) => None,
        }
    }
}
