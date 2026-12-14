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

mod defs;
pub mod nodes;
mod ops;
mod parse;
mod query;
mod serialize;
#[cfg(test)]
mod tests;
mod undo;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use f_office_opc::{Limits, write_new_package};

use crate::blank::{BlankDocument, BlankError};

pub use nodes::{
    Alignment, BlockNode, BreakKind, BuiltInStyle, BulletChoice, ClipboardPayload, DocPosition,
    DocRange, EditRefusal, FindMatch, FindQuery, HighlightColor, HyperlinkNode, InlineNode,
    LineSpacing, ListKind, NodeId, NumberingChoice, OpaqueBlockNode, OpaqueInlineNode, OpaqueKind,
    PageOrientation, PageSetup, PaginationFlag, ParagraphNode, ParagraphProps, PropertyChange,
    RunNode, RunProps, SelectionFormat, StoryId, TabKind, TabStop, TableCellNode, TableNode,
    TableRowNode, TrackedRunNode, TriState, VerticalAlign, WordCount,
};
pub use undo::{DocUndoDraft, DocUndoPatch};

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

/// Exact structural location of a [`NodeId`] within a [`StoryTree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NodeLoc {
    /// Top-level block at `block_idx` in [`StoryTree::blocks`].
    Top(usize),
    /// Editable paragraph inside `BlockNode::Table` at `(block_idx, row, col, para_idx)`.
    Cell {
        block_idx: usize,
        row: usize,
        col: usize,
        para_idx: usize,
    },
}

impl NodeLoc {
    /// Owning top-level block index in [`StoryTree::blocks`].
    pub(crate) const fn block_idx(self) -> usize {
        match self {
            Self::Top(idx) | Self::Cell { block_idx: idx, .. } => idx,
        }
    }

    /// Document reading-order key across top-level blocks and table cell paragraphs.
    pub(crate) const fn order_key(self) -> (usize, usize, usize, usize) {
        match self {
            Self::Top(block_idx) => (block_idx, 0, 0, 0),
            Self::Cell {
                block_idx,
                row,
                col,
                para_idx,
            } => (block_idx, row, col, para_idx),
        }
    }
}

/// One parsed WordprocessingML story (`Body`, `Header(i)`, `Footer(i)`, `Footnotes`, etc.).
#[derive(Clone, Debug)]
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
    pub(crate) id_index: HashMap<NodeId, NodeLoc>,
}

impl PartialEq for StoryTree {
    fn eq(&self, other: &Self) -> bool {
        self.story == other.story
            && self.part_name == other.part_name
            && self.prefix_xml == other.prefix_xml
            && self.suffix_xml == other.suffix_xml
            && self.blocks == other.blocks
            && self.dirty == other.dirty
            && self.is_main_body == other.is_main_body
            && self.rels_part_name == other.rels_part_name
            && self.raw_rels_xml == other.raw_rels_xml
            && self.existing_rel_ids == other.existing_rel_ids
    }
}

impl Eq for StoryTree {}

fn index_block(map: &mut HashMap<NodeId, NodeLoc>, block_idx: usize, block: &BlockNode) {
    map.insert(block.id(), NodeLoc::Top(block_idx));
    if let BlockNode::Table(table) = block {
        for (row, tr) in table.rows.iter().enumerate() {
            for (col, tc) in tr.cells.iter().enumerate() {
                for (para_idx, para) in tc.paragraphs.iter().enumerate() {
                    map.insert(
                        para.id,
                        NodeLoc::Cell {
                            block_idx,
                            row,
                            col,
                            para_idx,
                        },
                    );
                }
            }
        }
    }
}

fn unindex_block(map: &mut HashMap<NodeId, NodeLoc>, block: &BlockNode) {
    map.remove(&block.id());
    if let BlockNode::Table(table) = block {
        for para in table.paragraphs() {
            map.remove(&para.id);
        }
    }
}

impl StoryTree {
    pub(crate) fn build_id_index(blocks: &[BlockNode]) -> HashMap<NodeId, NodeLoc> {
        let mut map = HashMap::with_capacity(blocks.len());
        for (idx, block) in blocks.iter().enumerate() {
            index_block(&mut map, idx, block);
        }
        map
    }

    /// Resolves `id` to its exact [`NodeLoc`] (top-level block or table cell paragraph).
    pub(crate) fn node_loc(&self, id: NodeId) -> Option<NodeLoc> {
        if let Some(&loc) = self.id_index.get(&id)
            && self.node_id_at_loc(loc) == Some(id)
        {
            return Some(loc);
        }
        for (block_idx, block) in self.blocks.iter().enumerate() {
            if block.id() == id {
                return Some(NodeLoc::Top(block_idx));
            }
            if let BlockNode::Table(table) = block {
                for (row, tr) in table.rows.iter().enumerate() {
                    for (col, tc) in tr.cells.iter().enumerate() {
                        for (para_idx, para) in tc.paragraphs.iter().enumerate() {
                            if para.id == id {
                                return Some(NodeLoc::Cell {
                                    block_idx,
                                    row,
                                    col,
                                    para_idx,
                                });
                            }
                        }
                    }
                }
            }
        }
        None
    }

    pub(crate) fn node_id_at_loc(&self, loc: NodeLoc) -> Option<NodeId> {
        match loc {
            NodeLoc::Top(idx) => self.blocks.get(idx).map(BlockNode::id),
            NodeLoc::Cell {
                block_idx,
                row,
                col,
                para_idx,
            } => {
                let BlockNode::Table(table) = self.blocks.get(block_idx)? else {
                    return None;
                };
                table
                    .rows
                    .get(row)?
                    .cells
                    .get(col)?
                    .paragraphs
                    .get(para_idx)
                    .map(|p| p.id)
            }
        }
    }

    /// Owning top-level block index for any top-level block or table cell paragraph `id`.
    pub(crate) fn block_index(&self, id: NodeId) -> Option<usize> {
        self.node_loc(id).map(NodeLoc::block_idx)
    }

    /// Top-level block index only when `id` names a top-level block (returns `None` for cell
    /// paragraphs inside tables).
    pub(crate) fn top_block_index(&self, id: NodeId) -> Option<usize> {
        match self.node_loc(id)? {
            NodeLoc::Top(idx) => Some(idx),
            NodeLoc::Cell { .. } => None,
        }
    }

    pub(crate) fn reindex_from(&mut self, start_idx: usize) {
        if let Some(slice) = self.blocks.get(start_idx..) {
            for (offset, block) in slice.iter().enumerate() {
                index_block(&mut self.id_index, start_idx + offset, block);
            }
        }
    }

    pub(crate) fn insert_block(&mut self, idx: usize, block: BlockNode) {
        self.blocks.insert(idx, block);
        self.reindex_from(idx);
    }

    pub(crate) fn drain_blocks(&mut self, range: std::ops::RangeInclusive<usize>) {
        let start = *range.start();
        for removed in self.blocks.drain(range) {
            unindex_block(&mut self.id_index, &removed);
        }
        self.reindex_from(start);
    }

    pub(crate) fn splice_blocks(
        &mut self,
        range: std::ops::Range<usize>,
        replacement: Vec<BlockNode>,
    ) -> Vec<BlockNode> {
        let start = range.start;
        let same_len = range.len() == replacement.len();
        let displaced: Vec<BlockNode> = self.blocks.splice(range, replacement).collect();
        for removed in &displaced {
            unindex_block(&mut self.id_index, removed);
        }
        if same_len {
            let end = start + displaced.len();
            if let Some(slice) = self.blocks.get(start..end) {
                for (offset, block) in slice.iter().enumerate() {
                    index_block(&mut self.id_index, start + offset, block);
                }
            }
        } else {
            self.reindex_from(start);
        }
        displaced
    }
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
            BlockNode::Table(t) => t
                .paragraphs()
                .next()
                .map(|p| DocPosition::new(self.story, p.id, 0)),
            BlockNode::Opaque(_) => None,
        })
    }

    /// Returns the end position of the last editable paragraph in this story, if any.
    #[must_use]
    pub fn end_position(&self) -> Option<DocPosition> {
        self.blocks.iter().rev().find_map(|block| match block {
            BlockNode::Paragraph(p) => Some(DocPosition::new(self.story, p.id, p.text_len())),
            BlockNode::Table(t) => t
                .rows
                .iter()
                .rev()
                .flat_map(|row| row.cells.iter().rev())
                .flat_map(|cell| cell.paragraphs.iter().rev())
                .next()
                .map(|p| DocPosition::new(self.story, p.id, p.text_len())),
            BlockNode::Opaque(_) => None,
        })
    }
}

/// Main-reader style, theme, and numbering context used by [`EditableDoc::selection_format`]
/// so toolbar formatting state and toggle commands match the exact cascade used by layout.
#[derive(Clone, Debug)]
pub(crate) struct StyleContext {
    pub(crate) styles: crate::styles::Styles,
    pub(crate) theme: crate::styles::Theme,
    pub(crate) numbering: crate::numbering::Numbering,
    pub(crate) latin_theme_script: Option<&'static str>,
    pub(crate) template_styles: crate::styles::TemplateStyles,
}

impl Default for StyleContext {
    fn default() -> Self {
        Self {
            styles: crate::styles::Styles::without_part(),
            theme: crate::styles::Theme::default(),
            numbering: crate::numbering::Numbering::default(),
            latin_theme_script: None,
            template_styles: crate::styles::TemplateStyles::default(),
        }
    }
}

impl PartialEq for StyleContext {
    fn eq(&self, _other: &Self) -> bool {
        // Derived solely from `EditableDoc::original_bytes`, which `EditableDoc::eq` compares.
        true
    }
}

impl Eq for StyleContext {}

/// Resolved effective paragraph properties (direct -> list level -> style chain -> `docDefaults`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors independent OOXML paragraph pagination flags"
)]
pub(crate) struct ResolvedParaFormat {
    pub(crate) style: Option<BuiltInStyle>,
    pub(crate) alignment: Alignment,
    pub(crate) line_spacing: LineSpacing,
    pub(crate) space_before_twips: u32,
    pub(crate) space_after_twips: u32,
    pub(crate) list_kind: Option<ListKind>,
    pub(crate) list_level: Option<u8>,
    pub(crate) indent_left_twips: i32,
    pub(crate) indent_right_twips: i32,
    pub(crate) indent_first_line_twips: i32,
    pub(crate) tab_stops: Vec<TabStop>,
    pub(crate) keep_with_next: bool,
    pub(crate) keep_lines_together: bool,
    pub(crate) widow_control: bool,
    pub(crate) page_break_before: bool,
}

/// Resolved effective run properties (direct -> character style -> paragraph style -> `docDefaults`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors independent OOXML character toggle properties"
)]
pub(crate) struct ResolvedRunFormat {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
    pub(crate) strike: bool,
    pub(crate) vertical_align: VerticalAlign,
    pub(crate) font_family: Option<String>,
    pub(crate) font_size_half_pt: Option<u32>,
    pub(crate) color_hex: Option<String>,
    pub(crate) highlight: Option<HighlightColor>,
}

impl StyleContext {
    /// Resolves effective list membership and overlays the list level's paragraph properties onto
    /// `cascaded` in the same cascade position used by layout.
    fn resolve_para_list(
        &self,
        para: &ParagraphProps,
        cascaded: &mut crate::props::ParaProps,
    ) -> (Option<ListKind>, Option<u8>) {
        let effective_num_id = if para.num_id == Some(0) {
            None
        } else {
            para.num_id
                .and_then(std::num::NonZeroU32::new)
                .or_else(|| cascaded.numbering.and_then(crate::props::ListRef::id))
        };
        let Some(num_id) = effective_num_id else {
            return (None, None);
        };
        let level_idx = para
            .num_level
            .or_else(|| {
                cascaded
                    .numbering_level
                    .and_then(crate::props::ListLevel::index)
                    .and_then(|l| u8::try_from(l).ok())
            })
            .unwrap_or(0);
        let level_entry = self.numbering.level(num_id, usize::from(level_idx));
        if let Some(level) = level_entry {
            if para.num_id.is_none() {
                *cascaded =
                    self.styles
                        .paragraph_with_level(para.style_id.as_deref(), None, &level.para);
            } else {
                cascaded.apply(&level.para);
            }
        }
        let kind = match level_entry {
            Some(level) => match level.format {
                crate::numbering::Format::Bullet => Some(ListKind::Bulleted),
                crate::numbering::Format::Nothing => None,
                _ => Some(ListKind::Numbered),
            },
            None => para.list_kind(),
        };
        (kind, kind.map(|_| level_idx))
    }

    /// Resolves effective paragraph formatting using the main reader's [`crate::styles::Styles`]
    /// and [`crate::numbering::Numbering`].
    pub(crate) fn resolve_para(&self, para: &ParagraphProps) -> ResolvedParaFormat {
        let style_id = para.style_id.as_deref();
        let (mut cascaded, _) = self.styles.paragraph(style_id, None);
        let (list_kind, list_level) = self.resolve_para_list(para, &mut cascaded);

        let style = match style_id {
            Some(id) => BuiltInStyle::from_style_id(id),
            None => cascaded
                .style
                .as_deref()
                .map_or(Some(BuiltInStyle::Normal), BuiltInStyle::from_style_id),
        };
        let single_240 = single_line_240();

        ResolvedParaFormat {
            style,
            alignment: para
                .alignment
                .or_else(|| cascaded.alignment.map(map_main_alignment))
                .unwrap_or(Alignment::Left),
            line_spacing: para
                .line_spacing
                .or_else(|| cascaded.line.map(map_main_line_spacing))
                .unwrap_or(LineSpacing::Auto {
                    lines_240: single_240,
                }),
            space_before_twips: para
                .space_before_twips
                .or_else(|| cascaded.before.map(length_to_twips_u32))
                .unwrap_or(0),
            space_after_twips: para
                .space_after_twips
                .or_else(|| cascaded.after.map(length_to_twips_u32))
                .unwrap_or(0),
            list_kind,
            list_level,
            indent_left_twips: para
                .indent_left_twips
                .or_else(|| cascaded.indent_left.map(nodes::length_to_twips_i32))
                .unwrap_or(0),
            indent_right_twips: para
                .indent_right_twips
                .or_else(|| cascaded.indent_right.map(nodes::length_to_twips_i32))
                .unwrap_or(0),
            indent_first_line_twips: para
                .indent_first_line_twips
                .or_else(|| cascaded.indent_first.map(nodes::length_to_twips_i32))
                .unwrap_or(0),
            tab_stops: resolve_tab_stops(&cascaded, &para.tab_stops),
            keep_with_next: para.keep_with_next || cascaded.keep_next.unwrap_or(false),
            keep_lines_together: para.keep_lines_together || cascaded.keep_lines.unwrap_or(false),
            widow_control: para
                .widow_control
                .or(cascaded.widow_control)
                .unwrap_or(true),
            page_break_before: para.page_break_before
                || cascaded.page_break_before.unwrap_or(false),
        }
    }

    /// Resolves effective character formatting through `docDefaults` -> paragraph style ->
    /// character style (`w:rStyle`) -> direct run properties, resolving theme fonts and colors
    /// via [`crate::styles::Theme`].
    pub(crate) fn resolve_run(&self, para: &ParagraphProps, run: &RunProps) -> ResolvedRunFormat {
        let (_, mut cascaded) = self.styles.paragraph(para.style_id.as_deref(), None);
        if let Some(rstyle) = run.style_id.as_deref() {
            self.styles.apply_character(&mut cascaded, rstyle);
        }
        // Overlay any preserved direct `<w:rPr>` children (theme fonts, theme colors,
        // `highlight="none"`) through the main reader so direct theme references resolve too.
        if let Some(preserved) = run.preserved.as_deref() {
            let direct = parse_preserved_direct_run_props(preserved, self.theme.shapes.colors);
            cascaded.apply(&direct);
        }

        let bold = run.bold.unwrap_or_else(|| cascaded.bold.unwrap_or(false));
        let italic = run
            .italic
            .unwrap_or_else(|| cascaded.italic.unwrap_or(false));
        let underline = run.underline.unwrap_or_else(|| {
            cascaded
                .underline
                .is_some_and(|u| u != crate::props::Underline::None)
        });
        let strike = run.strike.unwrap_or_else(|| {
            cascaded
                .strike
                .is_some_and(|s| s != crate::props::Strike::None)
        });
        let vertical_align = run
            .vertical_align
            .or_else(|| cascaded.vertical.map(map_main_vertical_align))
            .unwrap_or(VerticalAlign::Baseline);
        // The run's own font, unless it is still the font of the file's `w:rFonts`, which the
        // overlay above read with its theme attributes, which name the font before it.
        let untouched_fonts = (run.preserved.as_deref())
            .and_then(|preserved| preserved.rfonts.as_ref())
            .is_some_and(|(saved, _)| *saved == run.font_family);
        let own_font = run.font_family.clone().filter(|_| !untouched_fonts);
        let font_family = own_font.or_else(|| {
            let font_ref = cascaded
                .font_ascii
                .as_ref()
                .or(cascaded.font_hansi.as_ref())
                .or(cascaded.font_cs.as_deref())?;
            self.theme
                .latin_family(font_ref, self.latin_theme_script)
                .or_else(|| self.theme.family(font_ref))
                .map(str::to_owned)
        });
        let font_size_half_pt = run
            .font_size_half_pt
            .or_else(|| cascaded.size.and_then(|s| u32::try_from(s).ok()));
        let color_hex = run.color_hex.clone().or_else(|| {
            cascaded
                .color
                .and_then(crate::props::Color::rgb)
                .map(|rgb| format!("{:02X}{:02X}{:02X}", rgb.r, rgb.g, rgb.b))
        });
        let highlight = run.highlight.or_else(|| {
            cascaded
                .highlight
                .and_then(crate::props::Highlight::color)
                .and_then(HighlightColor::from_main)
        });

        ResolvedRunFormat {
            bold,
            italic,
            underline,
            strike,
            vertical_align,
            font_family,
            font_size_half_pt,
            color_hex,
            highlight,
        }
    }
}

fn parse_preserved_direct_run_props(
    preserved: &nodes::PreservedRunXml,
    colors: f_office_drawingml::color::SchemeColors,
) -> crate::props::RunProps {
    let mut inner = String::new();
    if let Some((_, xml)) = &preserved.rfonts {
        inner.push_str(xml);
    }
    if let Some((_, xml)) = &preserved.color {
        inner.push_str(xml);
    }
    if let Some((_, xml)) = &preserved.highlight {
        inner.push_str(xml);
    }
    if inner.is_empty() {
        return crate::props::RunProps::default();
    }
    let wrapped = format!(r#"<w:rPr xmlns:w="{}">{inner}</w:rPr>"#, crate::ns::W);
    let Ok(doc) = f_office_xml::Document::parse_with_aliases(
        wrapped.as_bytes(),
        &f_office_xml::Limits::default(),
        crate::ns::STRICT_ALIASES,
    ) else {
        return crate::props::RunProps::default();
    };
    let Ok(root) = doc.root() else {
        return crate::props::RunProps::default();
    };
    let ids = crate::body::ParagraphIds::default();
    let mut reader = crate::reader::PartReader::of_part(&doc, "", &ids).with_scheme(colors);
    crate::props::RunProps::read(&mut reader, root)
}

const fn map_main_alignment(align: crate::props::Alignment) -> Alignment {
    match align {
        crate::props::Alignment::Start => Alignment::Left,
        crate::props::Alignment::Center => Alignment::Center,
        crate::props::Alignment::End => Alignment::Right,
        crate::props::Alignment::Both | crate::props::Alignment::ThaiDistribute => {
            Alignment::Justified
        }
    }
}

fn single_line_240() -> u32 {
    u32::try_from(crate::params::SPACING_LINE_UNIT.units() / f_office_units::Length::UNITS_PER_TWIP)
        .unwrap_or(0)
}

fn map_main_line_spacing(spacing: crate::props::LineSpacing) -> LineSpacing {
    match spacing {
        crate::props::LineSpacing::Auto(n) => LineSpacing::Auto {
            lines_240: u32::try_from(n.max(0)).unwrap_or_else(|_| single_line_240()),
        },
        crate::props::LineSpacing::AtLeast(len) => LineSpacing::AtLeast {
            twips: length_to_twips_u32(len),
        },
        crate::props::LineSpacing::Exact(len) => LineSpacing::Exact {
            twips: length_to_twips_u32(len),
        },
    }
}

const fn map_main_vertical_align(va: crate::props::VerticalAlign) -> VerticalAlign {
    match va {
        crate::props::VerticalAlign::Baseline => VerticalAlign::Baseline,
        crate::props::VerticalAlign::Superscript => VerticalAlign::Superscript,
        crate::props::VerticalAlign::Subscript => VerticalAlign::Subscript,
    }
}

const fn map_main_tab_kind(kind: crate::props::TabKind) -> TabKind {
    match kind {
        crate::props::TabKind::Left => TabKind::Left,
        crate::props::TabKind::Center => TabKind::Center,
        crate::props::TabKind::Right => TabKind::Right,
        crate::props::TabKind::Decimal => TabKind::Decimal,
    }
}

fn resolve_tab_stops(cascaded: &crate::props::ParaProps, direct: &[TabStop]) -> Vec<TabStop> {
    let mut tabs: Vec<TabStop> = cascaded
        .tab_stops()
        .map(|stop| TabStop {
            kind: map_main_tab_kind(stop.kind),
            position_twips: nodes::length_to_twips_i32(stop.position),
        })
        .collect();
    for &stop in direct {
        tabs.retain(|existing| existing.position_twips != stop.position_twips);
        tabs.push(stop);
    }
    tabs.sort_by_key(|stop| stop.position_twips);
    tabs
}

fn length_to_twips_u32(len: f_office_units::Length) -> u32 {
    u32::try_from(nodes::length_to_twips_i32(len).max(0)).unwrap_or(0)
}

/// Pure-Rust, OOXML-shaped editable document with lossless selective serialization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditableDoc {
    pub(crate) original_bytes: Arc<[u8]>,
    pub(crate) stories: BTreeMap<StoryId, StoryTree>,
    pub(crate) page_setup: PageSetup,
    pub(crate) style_context: Rc<StyleContext>,
    pub(crate) styles_part: defs::AuxXmlPart,
    pub(crate) numbering_part: defs::AuxXmlPart,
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

    /// How many of the edits since opening added a style definition to the styles part or a
    /// list definition to the numbering part; an undone edit no longer counts. A new definition
    /// can change paragraphs that the edit did not touch (those that already named its style or
    /// list), so a layout that follows the edits paragraph by paragraph lays out the whole
    /// document again when this count moves.
    #[must_use]
    pub const fn definitions_revision(&self) -> u64 {
        self.styles_part.edits + self.numbering_part.edits
    }

    /// Whether any story, auxiliary definition part, or section setup has been mutated since opening.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.section_dirty
            || self.styles_part.dirty
            || self.numbering_part.dirty
            || self.stories.values().any(StoryTree::is_dirty)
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

    /// Document theme's `(headings, body)` Latin font families (`a:majorFont` / `a:minorFont`),
    /// falling back to `None` when the document carries no theme font scheme.
    #[must_use]
    pub fn theme_fonts(&self) -> (Option<&str>, Option<&str>) {
        let theme = &self.style_context.theme;
        (
            theme.family_for(&crate::props::FontRef::MajorLatin, None),
            theme.family_for(&crate::props::FontRef::MinorLatin, None),
        )
    }

    /// Document theme's 10 primary color scheme slots in Word's palette order:
    /// `[bg1 (lt1), tx1 (dk1), bg2 (lt2), tx2 (dk2), accent1..accent6]`.
    #[must_use]
    pub fn theme_colors(&self) -> [Option<[u8; 3]>; 10] {
        use f_office_drawingml::color::SchemeSlot as S;
        let colors = &self.style_context.theme.shapes.colors;
        [
            S::Light1,
            S::Dark1,
            S::Light2,
            S::Dark2,
            S::Accent1,
            S::Accent2,
            S::Accent3,
            S::Accent4,
            S::Accent5,
            S::Accent6,
        ]
        .map(|slot| colors.get(slot).map(|rgb| [rgb.r, rgb.g, rgb.b]))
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

    /// Looks up a top-level block node by `(story, id)`.
    #[must_use]
    pub fn block(&self, story: StoryId, id: NodeId) -> Option<&BlockNode> {
        let tree = self.stories.get(&story)?;
        let idx = tree.block_index(id)?;
        tree.blocks.get(idx)
    }

    /// Looks up an editable paragraph by `(story, id)` (either top-level or inside an editable
    /// table cell).
    #[must_use]
    pub fn paragraph(&self, story: StoryId, id: NodeId) -> Option<&ParagraphNode> {
        let tree = self.stories.get(&story)?;
        match tree.node_loc(id)? {
            NodeLoc::Top(idx) => match tree.blocks.get(idx)? {
                BlockNode::Paragraph(p) => Some(p),
                BlockNode::Table(_) | BlockNode::Opaque(_) => None,
            },
            NodeLoc::Cell {
                block_idx,
                row,
                col,
                para_idx,
            } => {
                let BlockNode::Table(t) = tree.blocks.get(block_idx)? else {
                    return None;
                };
                t.rows.get(row)?.cells.get(col)?.paragraphs.get(para_idx)
            }
        }
    }

    /// Joins the plain text of all editable paragraphs in `story` (including editable table cells)
    /// with `\n`.
    #[must_use]
    pub fn plain_text(&self, story: StoryId) -> String {
        let Some(tree) = self.stories.get(&story) else {
            return String::new();
        };
        let mut lines = Vec::new();
        for block in &tree.blocks {
            match block {
                BlockNode::Paragraph(p) => lines.push(p.plain_text()),
                BlockNode::Table(t) => {
                    for p in t.paragraphs() {
                        lines.push(p.plain_text());
                    }
                }
                BlockNode::Opaque(_) => {}
            }
        }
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

    /// Serializes a single top-level paragraph (`<w:p>...</w:p>`) in `story` without rebuilding
    /// the ZIP. Returns `None` for table cell paragraphs or opaque blocks.
    #[must_use]
    pub fn serialize_paragraph_xml(&self, story: StoryId, id: NodeId) -> Option<String> {
        let tree = self.stories.get(&story)?;
        let idx = tree.top_block_index(id)?;
        let BlockNode::Paragraph(para) = tree.blocks.get(idx)? else {
            return None;
        };
        Some(serialize::serialize_single_paragraph(tree, para))
    }

    /// Returns the 0-based top-level block index of `id` in the main body story when `id` names a
    /// top-level block (returns `None` for table cell paragraphs).
    #[must_use]
    pub fn body_block_index(&self, id: NodeId) -> Option<usize> {
        self.stories.get(&StoryId::Body)?.top_block_index(id)
    }

    /// Number of top-level blocks in the main body story.
    #[must_use]
    pub fn body_block_count(&self) -> usize {
        self.stories
            .get(&StoryId::Body)
            .map_or(0, |tree| tree.blocks.len())
    }

    /// Maps a block or table cell paragraph `(story, id)` to its 0-based paragraph index in
    /// `Document::story_text` order (accounting for paragraphs inside editable and opaque tables
    /// and SDTs).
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
                BlockNode::Table(t) => {
                    if t.id == id {
                        return Some(para_idx);
                    }
                    for p in t.paragraphs() {
                        if p.id == id {
                            return Some(para_idx);
                        }
                        para_idx += 1;
                    }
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
    /// top-level [`BlockNode`] (an editable paragraph, an editable table, or an opaque block).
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
                BlockNode::Table(t) => {
                    let count = t.paragraph_count();
                    if para_index < cursor + count {
                        return Some(block);
                    }
                    cursor += count;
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
    /// [`ParagraphNode`] (including paragraphs inside editable [`BlockNode::Table`] cells),
    /// returning `None` if `para_index` lies inside an opaque table/block.
    #[must_use]
    pub fn paragraph_at_story_index(
        &self,
        story: StoryId,
        para_index: usize,
    ) -> Option<&ParagraphNode> {
        let tree = self.stories.get(&story)?;
        let mut cursor = 0usize;
        for block in &tree.blocks {
            match block {
                BlockNode::Paragraph(p) => {
                    if cursor == para_index {
                        return Some(p);
                    }
                    cursor += 1;
                }
                BlockNode::Table(t) => {
                    let count = t.paragraph_count();
                    if para_index < cursor + count {
                        return t.paragraphs().nth(para_index - cursor);
                    }
                    cursor += count;
                }
                BlockNode::Opaque(o) => {
                    let count = query::count_opaque_story_paragraphs(o);
                    if para_index < cursor + count {
                        return None;
                    }
                    cursor += count;
                }
            }
        }
        None
    }
}
