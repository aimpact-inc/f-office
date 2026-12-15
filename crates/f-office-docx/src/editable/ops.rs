//! Stage-validated document mutations for [`super::EditableDoc`].
//!
//! Every operation validates its target addresses, story boundaries, and opaque-node guards
//! before mutating any AST node. When tracked changes are enabled, insertions emit `w:ins`,
//! deletions emit `w:del`, and formatting changes record `w:rPrChange` / `w:pPrChange`.

use super::defs::{ListDefKind, ensure_builtin_style, ensure_list_definition};
use super::nodes::{
    BlockNode, BreakKind, BuiltInStyle, BulletChoice, DocPosition, DocRange, EditRefusal,
    HyperlinkNode, InlineNode, NodeId, NumberingChoice, OpaqueKind, PageSetup, ParagraphNode,
    ParagraphProps, PropertyChange, RunNode, RunProps, StoryId, TabStop, TableCellNode, TableNode,
    TableRowNode, TrackedRunNode,
};
use super::serialize::{serialize_para_props_xml, serialize_run_props_xml, xml_local_name};
use super::{EditableDoc, NodeLoc, TrackingAuthor};

/// Validated ordered span inside a single story (`start <= end` in document order).
#[derive(Clone, Copy, Debug)]
pub(super) struct OrderedSpan {
    pub(super) story: StoryId,
    pub(super) start_loc: NodeLoc,
    pub(super) start_offset: usize,
    pub(super) end_loc: NodeLoc,
    pub(super) end_offset: usize,
}

/// Converts an [`OpaqueKind`] into its corresponding [`EditRefusal`].
pub(super) const fn opaque_refusal(kind: OpaqueKind) -> EditRefusal {
    match kind {
        OpaqueKind::LockedSdt => EditRefusal::LockedSdt,
        OpaqueKind::ComplexField => EditRefusal::ComplexField,
        other => EditRefusal::OpaqueNode(other),
    }
}

impl EditableDoc {
    /// Inserts plain UTF-8 text at `pos`, returning the new caret position after the inserted text.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `pos` is invalid or targets an opaque/locked construct.
    pub fn insert_text(
        &mut self,
        pos: DocPosition,
        text: &str,
        override_props: Option<&RunProps>,
    ) -> Result<DocPosition, EditRefusal> {
        let loc = self.validate_editable_pos(pos)?;
        if text.is_empty() {
            return Ok(pos);
        }
        let tracking = self.track_changes.clone();
        let para = self.paragraph_mut_at_loc(pos.story, loc)?;
        insert_text_in_para(para, pos.offset, text, override_props, tracking.as_ref())?;
        self.mark_story_dirty(pos.story);
        Ok(DocPosition::new(
            pos.story,
            pos.node_id,
            pos.offset + text.len(),
        ))
    }

    /// Inserts a standard Word horizontal rule paragraph (`<w:pBdr><w:bottom .../></w:pBdr>`)
    /// at `pos` and returns the caret position on the clean paragraph immediately following it.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `pos` is invalid or targets an opaque construct.
    pub fn insert_horizontal_line(&mut self, pos: DocPosition) -> Result<DocPosition, EditRefusal> {
        const HORIZONTAL_RULE_PBDR: &str =
            r#"<w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/></w:pBdr>"#;

        let loc = self.validate_editable_pos(pos)?;
        let (para_len, has_children, props_snapshot) = {
            let p = self.paragraph_at_loc(pos.story, loc)?;
            (p.text_len(), !p.children.is_empty(), p.props.clone())
        };
        let make_rule = |id: NodeId| ParagraphNode {
            id,
            props: ParagraphProps {
                raw_extras: vec![HORIZONTAL_RULE_PBDR.to_owned()],
                ..ParagraphProps::default()
            },
            children: Vec::new(),
            raw_xml: None,
            dirty: true,
        };
        let caret_id = if para_len == 0 && !has_children {
            let next_id = self.alloc_node_id();
            let sect_extras = self.take_loc_sect_pr(pos.story, loc);
            {
                let para = self.paragraph_mut_at_loc(pos.story, loc)?;
                para.props = ParagraphProps {
                    raw_extras: vec![HORIZONTAL_RULE_PBDR.to_owned()],
                    ..ParagraphProps::default()
                };
                para.raw_xml = None;
                para.dirty = true;
            }
            let next_para = ParagraphNode {
                id: next_id,
                props: ParagraphProps {
                    raw_extras: sect_extras,
                    ..ParagraphProps::default()
                },
                children: Vec::new(),
                raw_xml: None,
                dirty: true,
            };
            self.insert_paragraphs_after(pos.story, loc, vec![next_para]);
            next_id
        } else if pos.offset == 0 {
            let rule_id = self.alloc_node_id();
            self.insert_paragraph_before(pos.story, loc, make_rule(rule_id));
            pos.node_id
        } else if pos.offset == para_len {
            let rule_id = self.alloc_node_id();
            let next_id = self.alloc_node_id();
            let sect_extras = self.take_loc_sect_pr(pos.story, loc);
            let next_para = ParagraphNode {
                id: next_id,
                props: ParagraphProps {
                    raw_extras: sect_extras,
                    ..ParagraphProps::default()
                },
                children: Vec::new(),
                raw_xml: None,
                dirty: true,
            };
            self.insert_paragraphs_after(pos.story, loc, vec![make_rule(rule_id), next_para]);
            next_id
        } else {
            let rule_id = self.alloc_node_id();
            let right_id = self.alloc_node_id();
            let next_props = next_paragraph_props(&props_snapshot, false);
            let right_children = {
                let para = self.paragraph_mut_at_loc(pos.story, loc)?;
                para.props.raw_extras.retain(|x| !is_section_break(x));
                let (left, right) = split_inlines_at(&para.children, pos.offset)?;
                para.children = normalize_inlines(left);
                para.dirty = true;
                normalize_inlines(right)
            };
            let right_para = ParagraphNode {
                id: right_id,
                props: next_props,
                children: right_children,
                raw_xml: None,
                dirty: true,
            };
            self.insert_paragraphs_after(pos.story, loc, vec![make_rule(rule_id), right_para]);
            right_id
        };
        self.mark_story_dirty(pos.story);
        Ok(DocPosition::new(pos.story, caret_id, 0))
    }

    fn take_loc_sect_pr(&mut self, story: StoryId, loc: NodeLoc) -> Vec<String> {
        let Ok(para) = self.paragraph_mut_at_loc(story, loc) else {
            return Vec::new();
        };
        let mut moved = Vec::new();
        let mut kept = Vec::new();
        for extra in std::mem::take(&mut para.props.raw_extras) {
            if is_section_break(&extra) {
                moved.push(extra);
            } else {
                kept.push(extra);
            }
        }
        para.props.raw_extras = kept;
        if !moved.is_empty() {
            para.dirty = true;
        }
        moved
    }

    fn insert_paragraph_before(&mut self, story: StoryId, loc: NodeLoc, para: ParagraphNode) {
        let Some(tree) = self.stories.get_mut(&story) else {
            return;
        };
        match loc {
            NodeLoc::Top(block_idx) => tree.insert_block(block_idx, BlockNode::Paragraph(para)),
            NodeLoc::Cell {
                block_idx,
                row,
                col,
                para_idx,
            } => {
                if let Some(BlockNode::Table(table)) = tree.blocks.get_mut(block_idx)
                    && let Some(cell) = table.rows.get_mut(row).and_then(|tr| tr.cells.get_mut(col))
                {
                    cell.paragraphs.insert(para_idx, para);
                    table.dirty = true;
                }
                tree.reindex_from(block_idx);
            }
        }
    }

    fn insert_paragraphs_after(&mut self, story: StoryId, loc: NodeLoc, paras: Vec<ParagraphNode>) {
        let Some(tree) = self.stories.get_mut(&story) else {
            return;
        };
        match loc {
            NodeLoc::Top(block_idx) => {
                for (offset, para) in paras.into_iter().enumerate() {
                    tree.insert_block(block_idx + 1 + offset, BlockNode::Paragraph(para));
                }
            }
            NodeLoc::Cell {
                block_idx,
                row,
                col,
                para_idx,
            } => {
                if let Some(BlockNode::Table(table)) = tree.blocks.get_mut(block_idx)
                    && let Some(cell) = table.rows.get_mut(row).and_then(|tr| tr.cells.get_mut(col))
                {
                    for (offset, para) in paras.into_iter().enumerate() {
                        cell.paragraphs.insert(para_idx + 1 + offset, para);
                    }
                    table.dirty = true;
                }
                tree.reindex_from(block_idx);
            }
        }
    }

    /// Inserts an inline break (`Line`, `Page`, `Column`, or `Tab`) at `pos`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `pos` is invalid or targets an opaque construct.
    pub fn insert_break(
        &mut self,
        pos: DocPosition,
        kind: BreakKind,
    ) -> Result<DocPosition, EditRefusal> {
        let loc = self.validate_editable_pos(pos)?;
        let para = self.paragraph_mut_at_loc(pos.story, loc)?;
        let props = props_at_offset(para, pos.offset);
        let (left, right) = split_inlines_at(&para.children, pos.offset)?;
        let mut next = left;
        next.push(InlineNode::Break { kind, props });
        next.extend(right);
        para.children = normalize_inlines(next);
        para.dirty = true;
        self.mark_story_dirty(pos.story);
        Ok(DocPosition::new(
            pos.story,
            pos.node_id,
            pos.offset + kind.as_str().len(),
        ))
    }

    /// Inserts a Word-valid editable `rows` x `cols` table at `pos` in the main body, with equal
    /// column widths summing to the section's usable body width, returning the caret position at
    /// cell `(0, 0)` offset `0`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::InvalidArgument`] when `rows` or `cols` is outside `1..=20`, when
    /// `pos` is outside [`StoryId::Body`], or when `pos` lies inside an existing table cell
    /// (nested table insertion is not supported). Returns opaque/position refusals if `pos` is
    /// invalid or targets an opaque construct.
    pub fn insert_table(
        &mut self,
        pos: DocPosition,
        rows: usize,
        cols: usize,
    ) -> Result<DocPosition, EditRefusal> {
        let max_rows = crate::params::EDITOR_TABLE_MAX_ROWS;
        let max_cols = crate::params::EDITOR_TABLE_MAX_COLS;
        if rows == 0 || rows > max_rows || cols == 0 || cols > max_cols {
            return Err(EditRefusal::InvalidArgument(format!(
                "Table size must be between 1x1 and {max_rows}x{max_cols}."
            )));
        }
        if pos.story != StoryId::Body {
            return Err(EditRefusal::InvalidArgument(
                "Tables can only be inserted in the document body.".to_owned(),
            ));
        }
        let loc = self.validate_editable_pos(pos)?;
        let NodeLoc::Top(block_idx) = loc else {
            return Err(EditRefusal::InvalidArgument(
                "Nested tables are not supported.".to_owned(),
            ));
        };
        let (table, first_cell_para_id) = self.build_empty_table(rows, cols);
        self.splice_inserted_table(block_idx, pos.offset, table)?;
        self.mark_story_dirty(StoryId::Body);
        Ok(DocPosition::new(StoryId::Body, first_cell_para_id, 0))
    }

    /// Builds a fresh `rows` x `cols` [`TableNode`] with equal column widths summing to the
    /// section's usable body width and returns `(table, cell_0_0_para_id)`.
    fn build_empty_table(&mut self, rows: usize, cols: usize) -> (TableNode, NodeId) {
        let raw_usable = self.page_setup.width_twips
            - self.page_setup.margin_left_twips
            - self.page_setup.margin_right_twips;
        let usable_width = if raw_usable > 0 {
            raw_usable
        } else {
            crate::params::EDITOR_TABLE_FALLBACK_WIDTH_TWIPS
        };
        let cols_i32 = i32::try_from(cols).unwrap_or(1);
        let base_w = usable_width / cols_i32;
        let rem = usize::try_from(usable_width % cols_i32).unwrap_or(0);
        let col_widths_twips: Vec<i32> = (0..cols).map(|c| base_w + i32::from(c < rem)).collect();

        let table_id = self.alloc_node_id();
        let mut first_cell_para_id = NodeId(0);
        let mut table_rows = Vec::with_capacity(rows);
        for r in 0..rows {
            let mut cells = Vec::with_capacity(cols);
            for (c, &width_twips) in col_widths_twips.iter().enumerate() {
                let para_id = self.alloc_node_id();
                if r == 0 && c == 0 {
                    first_cell_para_id = para_id;
                }
                let para = ParagraphNode {
                    id: para_id,
                    props: ParagraphProps::default(),
                    children: Vec::new(),
                    raw_xml: None,
                    dirty: true,
                };
                cells.push(TableCellNode {
                    width_twips,
                    paragraphs: vec![para],
                });
            }
            table_rows.push(TableRowNode { cells });
        }
        (
            TableNode {
                id: table_id,
                col_widths_twips,
                rows: table_rows,
                raw_xml: None,
                dirty: true,
            },
            first_cell_para_id,
        )
    }

    /// Inserts `table` into `StoryId::Body` at `(block_idx, offset)`, splitting the paragraph when
    /// inserting mid-paragraph and preserving a trailing paragraph after a table at body end.
    fn splice_inserted_table(
        &mut self,
        block_idx: usize,
        offset: usize,
        table: TableNode,
    ) -> Result<(), EditRefusal> {
        let (para_len, props_snapshot, story_len) = {
            let story = self
                .stories
                .get(&StoryId::Body)
                .ok_or(EditRefusal::InvalidPosition)?;
            let Some(BlockNode::Paragraph(p)) = story.blocks.get(block_idx) else {
                return Err(EditRefusal::InvalidPosition);
            };
            (p.text_len(), p.props.clone(), story.blocks.len())
        };

        if offset == 0 {
            if let Some(story) = self.stories.get_mut(&StoryId::Body) {
                story.insert_block(block_idx, BlockNode::Table(table));
            }
            return Ok(());
        }

        if offset == para_len {
            let need_trailing = block_idx + 1 >= story_len;
            let trailing_para = if need_trailing {
                let trailing_id = self.alloc_node_id();
                let moved_sect_pr = self.take_paragraph_sect_pr(StoryId::Body, block_idx);
                let trailing_props = ParagraphProps {
                    raw_extras: moved_sect_pr,
                    ..ParagraphProps::default()
                };
                Some(ParagraphNode {
                    id: trailing_id,
                    props: trailing_props,
                    children: Vec::new(),
                    raw_xml: None,
                    dirty: true,
                })
            } else {
                None
            };
            if let Some(story) = self.stories.get_mut(&StoryId::Body) {
                story.insert_block(block_idx + 1, BlockNode::Table(table));
                if let Some(trailing) = trailing_para {
                    story.insert_block(block_idx + 2, BlockNode::Paragraph(trailing));
                }
            }
            return Ok(());
        }

        // Mid-paragraph insertion: split text around the new table so nothing is lost.
        let right_id = self.alloc_node_id();
        let next_props = next_paragraph_props(&props_snapshot, false);
        let right_children = {
            let para = self.paragraph_mut_at_loc(StoryId::Body, NodeLoc::Top(block_idx))?;
            para.props
                .raw_extras
                .retain(|x| !x.trim_start().starts_with("<w:sectPr"));
            let (left, right) = split_inlines_at(&para.children, offset)?;
            para.children = normalize_inlines(left);
            para.dirty = true;
            normalize_inlines(right)
        };
        let right_para = ParagraphNode {
            id: right_id,
            props: next_props,
            children: right_children,
            raw_xml: None,
            dirty: true,
        };
        if let Some(story) = self.stories.get_mut(&StoryId::Body) {
            story.insert_block(block_idx + 1, BlockNode::Table(table));
            story.insert_block(block_idx + 2, BlockNode::Paragraph(right_para));
        }
        Ok(())
    }

    fn take_paragraph_sect_pr(&mut self, story: StoryId, block_idx: usize) -> Vec<String> {
        self.take_loc_sect_pr(story, NodeLoc::Top(block_idx))
    }

    /// Deletes the text covered by `range`, collapsing the selection to its start position.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` crosses stories, has invalid endpoints, or covers any
    /// opaque/locked block or inline node.
    pub fn delete_range(&mut self, range: DocRange) -> Result<DocPosition, EditRefusal> {
        let span = self.validate_ordered_span(range)?;
        if span.start_loc == span.end_loc && span.start_offset == span.end_offset {
            let id = self.node_id_at_loc(span.story, span.start_loc)?;
            return Ok(DocPosition::new(span.story, id, span.start_offset));
        }
        self.check_span_editable(span)?;
        let tracking = self.track_changes.clone();
        let start_id = self.node_id_at_loc(span.story, span.start_loc)?;
        if span.start_loc == span.end_loc {
            let para = self.paragraph_mut_at_loc(span.story, span.start_loc)?;
            delete_in_para(para, span.start_offset, span.end_offset, tracking.as_ref())?;
        } else {
            self.delete_multi_paragraph(span, tracking.as_ref())?;
        }
        self.mark_story_dirty(span.story);
        Ok(DocPosition::new(span.story, start_id, span.start_offset))
    }

    /// Deletes one character backward from `pos`, or merges with the previous paragraph at offset 0.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::StoryBoundary`] at the start of the story or table cell, or opaque
    /// refusals if the character or previous block is opaque.
    pub fn delete_backward(&mut self, pos: DocPosition) -> Result<DocPosition, EditRefusal> {
        let loc = self.validate_editable_pos(pos)?;
        if pos.offset > 0 {
            if let Some(new_offset) =
                self.try_delete_preceding_opaque_inline(pos.story, loc, pos.offset)?
            {
                return Ok(DocPosition::new(pos.story, pos.node_id, new_offset));
            }
            let prev = self.prev_char_offset(pos.story, loc, pos.offset)?;
            return self.delete_range(DocRange::new(
                DocPosition::new(pos.story, pos.node_id, prev),
                pos,
            ));
        }
        match loc {
            NodeLoc::Top(0) => Err(EditRefusal::StoryBoundary),
            NodeLoc::Top(block_idx) => {
                let prev_block = self.block_at(pos.story, block_idx - 1)?;
                let BlockNode::Paragraph(prev_para) = prev_block else {
                    return Err(match prev_block {
                        BlockNode::Opaque(o) => opaque_refusal(o.kind),
                        BlockNode::Table(_) => EditRefusal::StoryBoundary,
                        BlockNode::Paragraph(_) => EditRefusal::InvalidPosition,
                    });
                };
                let prev_id = prev_para.id;
                let prev_len = prev_para.text_len();
                self.delete_range(DocRange::new(
                    DocPosition::new(pos.story, prev_id, prev_len),
                    pos,
                ))
            }
            NodeLoc::Cell {
                block_idx,
                row,
                col,
                para_idx,
            } => {
                if para_idx == 0 {
                    return Err(EditRefusal::StoryBoundary);
                }
                let prev_loc = NodeLoc::Cell {
                    block_idx,
                    row,
                    col,
                    para_idx: para_idx - 1,
                };
                let prev_para = self.paragraph_at_loc(pos.story, prev_loc)?;
                let prev_id = prev_para.id;
                let prev_len = prev_para.text_len();
                self.delete_range(DocRange::new(
                    DocPosition::new(pos.story, prev_id, prev_len),
                    pos,
                ))
            }
        }
    }

    /// Deletes one character forward from `pos`, or merges with the next paragraph at paragraph end.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::StoryBoundary`] at the end of the story or table cell, or opaque
    /// refusals.
    pub fn delete_forward(&mut self, pos: DocPosition) -> Result<DocPosition, EditRefusal> {
        let loc = self.validate_editable_pos(pos)?;
        let para_len = self.paragraph_len_at(pos.story, loc)?;
        if pos.offset < para_len {
            let next = self.next_char_offset(pos.story, loc, pos.offset)?;
            return self.delete_range(DocRange::new(
                pos,
                DocPosition::new(pos.story, pos.node_id, next),
            ));
        }
        match loc {
            NodeLoc::Top(block_idx) => {
                let block_count = self.stories.get(&pos.story).map_or(0, |s| s.blocks.len());
                if block_idx + 1 >= block_count {
                    return Err(EditRefusal::StoryBoundary);
                }
                let next_block = self.block_at(pos.story, block_idx + 1)?;
                let BlockNode::Paragraph(next_para) = next_block else {
                    return Err(match next_block {
                        BlockNode::Opaque(o) => opaque_refusal(o.kind),
                        BlockNode::Table(_) => EditRefusal::StoryBoundary,
                        BlockNode::Paragraph(_) => EditRefusal::InvalidPosition,
                    });
                };
                let next_id = next_para.id;
                self.delete_range(DocRange::new(pos, DocPosition::new(pos.story, next_id, 0)))
            }
            NodeLoc::Cell {
                block_idx,
                row,
                col,
                para_idx,
            } => {
                let next_loc = NodeLoc::Cell {
                    block_idx,
                    row,
                    col,
                    para_idx: para_idx + 1,
                };
                let Ok(next_para) = self.paragraph_at_loc(pos.story, next_loc) else {
                    return Err(EditRefusal::StoryBoundary);
                };
                let next_id = next_para.id;
                self.delete_range(DocRange::new(pos, DocPosition::new(pos.story, next_id, 0)))
            }
        }
    }

    /// Splits a paragraph at `pos` (Enter key).
    ///
    /// If `pos` is in an empty list item, removes list formatting instead of creating a new bullet.
    /// If `pos` is at the end of a heading/title/subtitle, the new paragraph uses `Normal`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `pos` is invalid or targets an opaque node.
    pub fn split_paragraph(&mut self, pos: DocPosition) -> Result<DocPosition, EditRefusal> {
        let loc = self.validate_editable_pos(pos)?;
        let (is_empty_list, at_end, props_snapshot, mut caret_props) = {
            let p = self.paragraph_at_loc(pos.story, loc)?;
            (
                p.props.num_id.is_some() && p.text_len() == 0,
                pos.offset == p.text_len(),
                p.props.clone(),
                props_at_offset(p, pos.offset),
            )
        };
        if is_empty_list {
            let para = self.paragraph_mut_at_loc(pos.story, loc)?;
            para.props.num_id = None;
            para.props.num_level = None;
            para.dirty = true;
            self.mark_story_dirty(pos.story);
            return Ok(pos);
        }
        let new_id = self.alloc_node_id();
        caret_props.rpr_change = None;
        let mut next_props = next_paragraph_props(&props_snapshot, at_end);
        next_props.mark_run_props = (!caret_props.is_empty()).then(|| Box::new(caret_props));
        let right_children = {
            let para = self.paragraph_mut_at_loc(pos.story, loc)?;
            // A paragraph-level `<w:sectPr>` ends the section, so on split it stays on the
            // trailing paragraph rather than being duplicated onto both halves.
            para.props.raw_extras.retain(|x| !is_section_break(x));
            let (mut left, mut right) = split_inlines_at(&para.children, pos.offset)?;
            if at_end {
                left.extend(std::mem::take(&mut right));
            }
            para.children = normalize_inlines(left);
            para.dirty = true;
            normalize_inlines(right)
        };
        let new_para = ParagraphNode {
            id: new_id,
            props: next_props,
            children: right_children,
            raw_xml: None,
            dirty: true,
        };
        if let Some(story) = self.stories.get_mut(&pos.story) {
            match loc {
                NodeLoc::Top(block_idx) => {
                    story.insert_block(block_idx + 1, BlockNode::Paragraph(new_para));
                }
                NodeLoc::Cell {
                    block_idx,
                    row,
                    col,
                    para_idx,
                } => {
                    if let Some(BlockNode::Table(table)) = story.blocks.get_mut(block_idx)
                        && let Some(cell) =
                            table.rows.get_mut(row).and_then(|tr| tr.cells.get_mut(col))
                    {
                        cell.paragraphs.insert(para_idx + 1, new_para);
                        table.dirty = true;
                    }
                    story.reindex_from(block_idx);
                }
            }
        }
        self.mark_story_dirty(pos.story);
        Ok(DocPosition::new(pos.story, new_id, 0))
    }

    /// Applies a character formatting mutation to all runs covered by `range`, and to the mark
    /// of each paragraph that `range` crosses, which it holds as Word's selection does.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn apply_run_format(
        &mut self,
        range: DocRange,
        mutate: impl Fn(&mut RunProps),
    ) -> Result<(), EditRefusal> {
        let span = self.validate_ordered_span(range)?;
        self.check_span_blocks_editable(span)?;
        let locs = self.span_paragraph_locs(span)?;
        let tracking = self.track_changes.clone();
        for loc in locs {
            let para = self.paragraph_mut_at_loc(span.story, loc)?;
            let from = if loc == span.start_loc {
                span.start_offset
            } else {
                0
            };
            let to = if loc == span.end_loc {
                span.end_offset
            } else {
                para.text_len()
            };
            format_para_runs(para, from, to, &mutate, tracking.as_ref())?;
            if loc.order_key() < span.end_loc.order_key() {
                format_paragraph_mark(para, &mutate, tracking.as_ref());
            }
        }
        self.mark_story_dirty(span.story);
        Ok(())
    }

    /// Applies a paragraph formatting mutation to every paragraph touched by `range`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn apply_paragraph_format(
        &mut self,
        range: DocRange,
        mutate: impl Fn(&mut ParagraphProps),
    ) -> Result<(), EditRefusal> {
        let span = self.validate_ordered_span(range)?;
        self.check_span_blocks_editable(span)?;
        let locs = self.span_paragraph_locs(span)?;
        let tracking = self.track_changes.clone();
        for loc in locs {
            let para = self.paragraph_mut_at_loc(span.story, loc)?;
            let prior = tracking
                .as_ref()
                .map(|t| record_para_change(&para.props, t));
            mutate(&mut para.props);
            if let Some(change) = prior {
                para.props.ppr_change = Some(Box::new(change));
            }
            para.dirty = true;
        }
        self.mark_story_dirty(span.story);
        Ok(())
    }

    /// Applies a built-in paragraph style to every paragraph touched by `range`, synthesizing the
    /// missing `<w:style>` definition (and bullet list definition for [`BuiltInStyle::ListBullet`])
    /// on demand if the document does not define it yet.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn apply_style(&mut self, range: DocRange, style: BuiltInStyle) -> Result<(), EditRefusal> {
        let span = self.validate_ordered_span(range)?;
        self.check_span_blocks_editable(span)?;
        ensure_builtin_style(self, style);
        let bullet_num_id = (style == BuiltInStyle::ListBullet)
            .then(|| ensure_list_definition(self, ListDefKind::BulletDisc));
        self.apply_paragraph_format(range, |props| {
            props.style_id = if style == BuiltInStyle::Normal {
                None
            } else {
                Some(style.style_id().to_owned())
            };
            if let Some(num_id) = bullet_num_id {
                props.num_id = Some(num_id);
                props.num_level = Some(props.num_level.unwrap_or(0));
            }
        })
    }

    /// Applies or removes a bulleted list on every paragraph touched by `range`, reusing an
    /// existing matching disc bullet definition or allocating a fresh non-colliding `w:numId` in
    /// `word/numbering.xml`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn apply_bullets(
        &mut self,
        range: DocRange,
        choice: BulletChoice,
    ) -> Result<(), EditRefusal> {
        let span = self.validate_ordered_span(range)?;
        self.check_span_blocks_editable(span)?;
        let num_id = match choice {
            BulletChoice::Disc => Some(ensure_list_definition(self, ListDefKind::BulletDisc)),
            BulletChoice::None => None,
        };
        self.apply_list(range, num_id, 0)
    }

    /// Applies or removes a numbered list on every paragraph touched by `range`, reusing an
    /// existing matching decimal list definition or allocating a fresh non-colliding `w:numId` in
    /// `word/numbering.xml`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn apply_numbering(
        &mut self,
        range: DocRange,
        choice: NumberingChoice,
    ) -> Result<(), EditRefusal> {
        let span = self.validate_ordered_span(range)?;
        self.check_span_blocks_editable(span)?;
        let num_id = match choice {
            NumberingChoice::Decimal => {
                Some(ensure_list_definition(self, ListDefKind::NumberingDecimal))
            }
            NumberingChoice::None => None,
        };
        self.apply_list(range, num_id, 0)
    }

    /// Sets or removes list numbering on every paragraph touched by `range`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn apply_list(
        &mut self,
        range: DocRange,
        num_id: Option<u32>,
        level: u8,
    ) -> Result<(), EditRefusal> {
        let max_lvl = super::nodes::max_list_level();
        self.apply_paragraph_format(range, |props| {
            props.num_id = num_id;
            props.num_level = num_id.map(|_| level.min(max_lvl));
        })
    }

    /// Increases or decreases list nesting level (when in a list) or left indent (otherwise).
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn indent_delta(&mut self, range: DocRange, delta_twips: i32) -> Result<(), EditRefusal> {
        let max_lvl = super::nodes::max_list_level();
        self.apply_paragraph_format(range, |props| {
            if props.num_id.is_some() {
                let cur = props.num_level.unwrap_or(0);
                let next = if delta_twips > 0 {
                    cur.saturating_add(1).min(max_lvl)
                } else {
                    cur.saturating_sub(1)
                };
                props.num_level = Some(next);
            } else {
                let cur = props.indent_left_twips.unwrap_or(0);
                let next = cur.saturating_add(delta_twips).max(0);
                props.indent_left_twips = (next > 0).then_some(next);
            }
        })
    }

    /// Sets explicit paragraph indents in twips.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn set_indents(
        &mut self,
        range: DocRange,
        left: Option<i32>,
        right: Option<i32>,
        first_line: Option<i32>,
    ) -> Result<(), EditRefusal> {
        self.apply_paragraph_format(range, |props| {
            if let Some(v) = left {
                props.indent_left_twips = Some(v.max(0));
            }
            if let Some(v) = right {
                props.indent_right_twips = Some(v.max(0));
            }
            if let Some(v) = first_line {
                props.indent_first_line_twips = Some(v);
            }
        })
    }

    /// Adds or replaces a tab stop on paragraphs touched by `range`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn add_tab_stop(&mut self, range: DocRange, stop: TabStop) -> Result<(), EditRefusal> {
        self.apply_paragraph_format(range, |props| {
            props
                .tab_stops
                .retain(|existing| existing.position_twips != stop.position_twips);
            props.tab_stops.push(stop);
            props.tab_stops.sort_by_key(|s| s.position_twips);
        })
    }

    /// Moves an existing tab stop from `from_twips` to `to_twips`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn move_tab_stop(
        &mut self,
        range: DocRange,
        from_twips: i32,
        to_twips: i32,
    ) -> Result<(), EditRefusal> {
        self.apply_paragraph_format(range, |props| {
            for stop in &mut props.tab_stops {
                if stop.position_twips == from_twips {
                    stop.position_twips = to_twips.max(0);
                }
            }
            props.tab_stops.sort_by_key(|s| s.position_twips);
        })
    }

    /// Removes the tab stop at `position_twips`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn remove_tab_stop(
        &mut self,
        range: DocRange,
        position_twips: i32,
    ) -> Result<(), EditRefusal> {
        self.apply_paragraph_format(range, |props| {
            props
                .tab_stops
                .retain(|stop| stop.position_twips != position_twips);
        })
    }

    /// Wraps the selected text in a hyperlink or inserts a new hyperlink when collapsed.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `url` is empty, `range` crosses paragraphs/stories, or targets
    /// an opaque construct.
    pub fn set_hyperlink(
        &mut self,
        range: DocRange,
        url: &str,
        tooltip: Option<&str>,
    ) -> Result<DocRange, EditRefusal> {
        if url.trim().is_empty() {
            return Err(EditRefusal::InvalidArgument(
                "Hyperlink URL cannot be empty.".to_owned(),
            ));
        }
        let span = self.validate_ordered_span(range)?;
        if span.start_loc != span.end_loc {
            return Err(EditRefusal::InvalidArgument(
                "Hyperlinks must lie within a single paragraph.".to_owned(),
            ));
        }
        self.check_span_editable(span)?;
        let para_id = self.node_id_at_loc(span.story, span.start_loc)?;
        let para = self.paragraph_mut_at_loc(span.story, span.start_loc)?;
        let new_end = apply_hyperlink_in_para(
            para,
            span.start_offset,
            span.end_offset,
            url.trim(),
            tooltip,
        )?;
        self.mark_story_dirty(span.story);
        Ok(DocRange::new(
            DocPosition::new(span.story, para_id, span.start_offset),
            DocPosition::new(span.story, para_id, new_end),
        ))
    }

    /// Removes hyperlink wrappers intersecting `range`, keeping their display text intact.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn remove_hyperlink(&mut self, range: DocRange) -> Result<(), EditRefusal> {
        let span = self.validate_ordered_span(range)?;
        self.check_span_blocks_editable(span)?;
        let locs = self.span_paragraph_locs(span)?;
        for loc in locs {
            let para = self.paragraph_mut_at_loc(span.story, loc)?;
            let from = if loc == span.start_loc {
                span.start_offset
            } else {
                0
            };
            let to = if loc == span.end_loc {
                span.end_offset
            } else {
                para.text_len()
            };
            unwrap_hyperlinks_in_para(para, from, to);
        }
        self.mark_story_dirty(span.story);
        Ok(())
    }

    /// Clears direct character formatting on `range`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn reset_char_formatting(&mut self, range: DocRange) -> Result<(), EditRefusal> {
        self.apply_run_format(range, |props| {
            *props = RunProps::default();
        })
    }

    /// Resets paragraph formatting on `range` back to `Normal`. The character formatting of each
    /// paragraph's mark stays, as character formatting does.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn reset_para_formatting(&mut self, range: DocRange) -> Result<(), EditRefusal> {
        self.apply_paragraph_format(range, |props| {
            // A paragraph's section break is no formatting, and its mark's character formatting
            // is no paragraph formatting, so both stay.
            props.raw_extras.retain(|x| is_section_break(x));
            *props = ParagraphProps {
                raw_extras: std::mem::take(&mut props.raw_extras),
                mark_run_props: props.mark_run_props.take(),
                ..ParagraphProps::default()
            };
        })
    }

    /// Clears both direct character formatting and paragraph formatting on `range`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or covers an opaque block.
    pub fn clear_formatting(&mut self, range: DocRange) -> Result<(), EditRefusal> {
        self.reset_char_formatting(range)?;
        self.reset_para_formatting(range)
    }

    /// Updates section page dimensions, orientation, margins, and columns after validating
    /// printable area.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::InvalidPageSetup`] if margins, dimensions, or columns are invalid.
    pub fn set_page_setup(&mut self, mut setup: PageSetup) -> Result<(), EditRefusal> {
        setup.validate()?;
        let cols_changed = setup.columns != self.page_setup.columns
            || setup.column_space_twips != self.page_setup.column_space_twips;
        setup.raw_xml = None;
        setup.raw_extras.clone_from(&self.page_setup.raw_extras);
        if cols_changed {
            setup
                .raw_extras
                .retain(|extra| xml_local_name(extra) != "cols");
        }
        self.page_setup = setup;
        self.section_dirty = true;
        self.revision += 1;
        Ok(())
    }

    /// Sets equal-width section columns (`1..=45`, `Format > Columns` offers `1`, `2`, or `3`)
    /// with standard 0.5 in (`720` twips) inter-column spacing in `<w:sectPr><w:cols .../>`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::InvalidArgument`] if `columns` is outside Word's `1..=45` limit, or
    /// [`EditRefusal::InvalidPageSetup`] if the resulting column width is too narrow.
    pub fn set_columns(&mut self, columns: u8) -> Result<(), EditRefusal> {
        let max_cols = crate::params::MAX_COLUMN_COUNT;
        if columns == 0 || usize::from(columns) > max_cols {
            return Err(EditRefusal::InvalidArgument(format!(
                "Column count must be between 1 and {max_cols}."
            )));
        }
        let mut setup = self.page_setup.clone();
        setup.columns = columns;
        setup.column_space_twips =
            super::nodes::length_to_twips_i32(crate::params::DEFAULT_HEADER_DISTANCE);
        setup.validate()?;
        setup.raw_xml = None;
        setup
            .raw_extras
            .retain(|extra| xml_local_name(extra) != "cols");
        self.page_setup = setup;
        self.section_dirty = true;
        self.revision += 1;
        Ok(())
    }

    /// Validates that `pos` points to a valid UTF-8 boundary inside an editable paragraph
    /// (top-level or inside an editable table cell).
    pub(super) fn validate_editable_pos(&self, pos: DocPosition) -> Result<NodeLoc, EditRefusal> {
        let story = self
            .stories
            .get(&pos.story)
            .ok_or(EditRefusal::InvalidPosition)?;
        let loc = story
            .node_loc(pos.node_id)
            .ok_or(EditRefusal::InvalidPosition)?;
        let para = self.paragraph_at_loc(pos.story, loc)?;
        if let Some(kind) = interior_opaque_kind(&para.children, pos.offset) {
            return Err(opaque_refusal(kind));
        }
        let text = para.plain_text();
        if pos.offset > text.len() || !text.is_char_boundary(pos.offset) {
            return Err(EditRefusal::InvalidPosition);
        }
        Ok(loc)
    }

    /// Resolves and orders `range` within a single story.
    pub(super) fn validate_ordered_span(
        &self,
        range: DocRange,
    ) -> Result<OrderedSpan, EditRefusal> {
        if range.anchor.story != range.focus.story {
            return Err(EditRefusal::CrossStorySelection);
        }
        let story = range.anchor.story;
        let a_loc = self.validate_pos_any_node(range.anchor)?;
        let f_loc = self.validate_pos_any_node(range.focus)?;
        let a_key = (a_loc.order_key(), range.anchor.offset);
        let f_key = (f_loc.order_key(), range.focus.offset);
        if a_key <= f_key {
            Ok(OrderedSpan {
                story,
                start_loc: a_loc,
                start_offset: range.anchor.offset,
                end_loc: f_loc,
                end_offset: range.focus.offset,
            })
        } else {
            Ok(OrderedSpan {
                story,
                start_loc: f_loc,
                start_offset: range.focus.offset,
                end_loc: a_loc,
                end_offset: range.anchor.offset,
            })
        }
    }

    /// Validates that `pos` exists (allowing opaque blocks to be caught with typed refusals).
    fn validate_pos_any_node(&self, pos: DocPosition) -> Result<NodeLoc, EditRefusal> {
        let story = self
            .stories
            .get(&pos.story)
            .ok_or(EditRefusal::InvalidPosition)?;
        let loc = story
            .node_loc(pos.node_id)
            .ok_or(EditRefusal::InvalidPosition)?;
        if let Ok(p) = self.paragraph_at_loc(pos.story, loc)
            && interior_opaque_kind(&p.children, pos.offset).is_none()
        {
            let text = p.plain_text();
            if pos.offset > text.len() || !text.is_char_boundary(pos.offset) {
                return Err(EditRefusal::InvalidPosition);
            }
        }
        Ok(loc)
    }

    /// Ensures every block in `span` is editable (no opaque block overlapped).
    pub(super) fn check_span_blocks_editable(&self, span: OrderedSpan) -> Result<(), EditRefusal> {
        let start_b = span.start_loc.block_idx();
        let end_b = span.end_loc.block_idx();
        for idx in start_b..=end_b {
            if let BlockNode::Opaque(o) = self.block_at(span.story, idx)? {
                return Err(opaque_refusal(o.kind));
            }
        }
        Ok(())
    }

    /// Collects every editable paragraph [`NodeLoc`] covered by `span` in reading order.
    pub(super) fn span_paragraph_locs(
        &self,
        span: OrderedSpan,
    ) -> Result<Vec<NodeLoc>, EditRefusal> {
        let story = self
            .stories
            .get(&span.story)
            .ok_or(EditRefusal::InvalidPosition)?;
        let start_key = span.start_loc.order_key();
        let end_key = span.end_loc.order_key();
        let start_b = span.start_loc.block_idx();
        let end_b = span.end_loc.block_idx();
        let mut out = Vec::new();
        for block_idx in start_b..=end_b {
            match story.blocks.get(block_idx) {
                Some(BlockNode::Paragraph(_)) => {
                    let loc = NodeLoc::Top(block_idx);
                    let key = loc.order_key();
                    if key >= start_key && key <= end_key {
                        out.push(loc);
                    }
                }
                Some(BlockNode::Table(table)) => {
                    for (row, tr) in table.rows.iter().enumerate() {
                        for (col, tc) in tr.cells.iter().enumerate() {
                            for para_idx in 0..tc.paragraphs.len() {
                                let loc = NodeLoc::Cell {
                                    block_idx,
                                    row,
                                    col,
                                    para_idx,
                                };
                                let key = loc.order_key();
                                if key >= start_key && key <= end_key {
                                    out.push(loc);
                                }
                            }
                        }
                    }
                }
                Some(BlockNode::Opaque(_)) => {}
                None => return Err(EditRefusal::InvalidPosition),
            }
        }
        Ok(out)
    }

    /// Ensures every block and every covered inline node in `span` is editable (no opaque overlap).
    fn check_span_editable(&self, span: OrderedSpan) -> Result<(), EditRefusal> {
        self.check_span_blocks_editable(span)?;
        for loc in self.span_paragraph_locs(span)? {
            let para = self.paragraph_at_loc(span.story, loc)?;
            let from = if loc == span.start_loc {
                span.start_offset
            } else {
                0
            };
            let to = if loc == span.end_loc {
                span.end_offset
            } else {
                para.text_len()
            };
            check_inline_range_editable(&para.children, from, to)?;
        }
        Ok(())
    }

    /// Word rule E54: when Backspace fires immediately after a non-locked opaque inline node
    /// (e.g. an inline drawing, equation, or field), delete the whole opaque node in one step.
    /// Locked content controls (`OpaqueKind::LockedSdt`) remain refused.
    fn try_delete_preceding_opaque_inline(
        &mut self,
        story: StoryId,
        loc: NodeLoc,
        offset: usize,
    ) -> Result<Option<usize>, EditRefusal> {
        let para = self.paragraph_mut_at_loc(story, loc)?;
        let mut cursor = 0usize;
        let mut target: Option<(usize, usize, OpaqueKind)> = None;
        for (idx, node) in para.children.iter().enumerate() {
            let len = node.text_len();
            if len > 0 && cursor + len == offset {
                if let InlineNode::Opaque(o) = node {
                    target = Some((idx, cursor, o.kind));
                }
                break;
            }
            cursor += len;
        }
        let Some((idx, start_offset, kind)) = target else {
            return Ok(None);
        };
        if kind == OpaqueKind::LockedSdt {
            return Err(EditRefusal::LockedSdt);
        }
        para.children.remove(idx);
        para.children = normalize_inlines(std::mem::take(&mut para.children));
        para.dirty = true;
        self.mark_story_dirty(story);
        Ok(Some(start_offset))
    }

    /// Deletes across multiple paragraphs and merges the trailing paragraph into the first.
    ///
    /// When an empty leading paragraph is deleted into a following styled or non-empty paragraph
    /// (Word rule E02: `¶ ‸Head¶` + Backspace), the surviving paragraph adopts the trailing
    /// paragraph's properties so the heading or paragraph style is preserved.
    fn delete_multi_paragraph(
        &mut self,
        span: OrderedSpan,
        tracking: Option<&TrackingAuthor>,
    ) -> Result<(), EditRefusal> {
        match (span.start_loc, span.end_loc) {
            (NodeLoc::Top(start_idx), NodeLoc::Top(end_idx)) => {
                let staying = self.markers_between(span.story, start_idx + 1, end_idx)?;
                self.merge_span_endpoints(span, staying, tracking)?;
                if let Some(story) = self.stories.get_mut(&span.story) {
                    story.drain_blocks((start_idx + 1)..=end_idx);
                }
                Ok(())
            }
            (
                NodeLoc::Cell {
                    block_idx: b1,
                    row: r1,
                    col: c1,
                    para_idx: p1,
                },
                NodeLoc::Cell {
                    block_idx: b2,
                    row: r2,
                    col: c2,
                    para_idx: p2,
                },
            ) if (b1, r1, c1) == (b2, r2, c2) => {
                let staying = self.cell_markers_between(span.story, b1, r1, c1, p1 + 1, p2)?;
                self.merge_span_endpoints(span, staying, tracking)?;
                if let Some(story) = self.stories.get_mut(&span.story) {
                    if let Some(BlockNode::Table(table)) = story.blocks.get_mut(b1)
                        && let Some(cell) =
                            table.rows.get_mut(r1).and_then(|tr| tr.cells.get_mut(c1))
                    {
                        cell.paragraphs.drain((p1 + 1)..=p2);
                        table.dirty = true;
                    }
                    story.reindex_from(b1);
                }
                Ok(())
            }
            _ => Err(EditRefusal::OpaqueNode(OpaqueKind::Table)),
        }
    }

    fn merge_span_endpoints(
        &mut self,
        span: OrderedSpan,
        mut staying: Vec<InlineNode>,
        tracking: Option<&TrackingAuthor>,
    ) -> Result<(), EditRefusal> {
        let (deleted_head, trailing_children, end_props) = {
            let end_para = self.paragraph_mut_at_loc(span.story, span.end_loc)?;
            let (left, right) = split_inlines_at(&end_para.children, span.end_offset)?;
            (left, right, end_para.props.clone())
        };
        staying.extend(deleted_head.into_iter().filter(stays_after_delete));
        let first_len = self.paragraph_len_at(span.story, span.start_loc)?;
        let start_para = self.paragraph_mut_at_loc(span.story, span.start_loc)?;
        let adopt_end_props = first_len == 0
            && span.start_offset == 0
            && (!trailing_children.is_empty()
                || (start_para.props.is_empty() && !end_props.is_empty()));
        delete_in_para(start_para, span.start_offset, first_len, tracking)?;
        merge_props(start_para, end_props, adopt_end_props);
        start_para.children.extend(staying);
        start_para.children.extend(trailing_children);
        start_para.children = normalize_inlines(std::mem::take(&mut start_para.children));
        start_para.dirty = true;
        Ok(())
    }

    fn cell_markers_between(
        &self,
        story: StoryId,
        block_idx: usize,
        row: usize,
        col: usize,
        first: usize,
        end: usize,
    ) -> Result<Vec<InlineNode>, EditRefusal> {
        let mut staying = Vec::new();
        for para_idx in first..end {
            let para = self.paragraph_at_loc(
                story,
                NodeLoc::Cell {
                    block_idx,
                    row,
                    col,
                    para_idx,
                },
            )?;
            staying.extend(
                para.children
                    .iter()
                    .filter(|n| stays_after_delete(n))
                    .cloned(),
            );
        }
        Ok(staying)
    }

    /// The inline nodes of the paragraphs `first..end` of `story` that stay when a delete removes
    /// those paragraphs whole, in their order.
    fn markers_between(
        &self,
        story: StoryId,
        first: usize,
        end: usize,
    ) -> Result<Vec<InlineNode>, EditRefusal> {
        let mut staying = Vec::new();
        for idx in first..end {
            if let BlockNode::Paragraph(para) = self.block_at(story, idx)? {
                staying.extend(
                    para.children
                        .iter()
                        .filter(|n| stays_after_delete(n))
                        .cloned(),
                );
            }
        }
        Ok(staying)
    }

    pub(super) fn mark_story_dirty(&mut self, story: StoryId) {
        if let Some(tree) = self.stories.get_mut(&story) {
            tree.dirty = true;
        }
        self.revision += 1;
    }

    pub(super) const fn alloc_node_id(&mut self) -> NodeId {
        let id = self.next_node_id;
        self.next_node_id += 1;
        NodeId(id)
    }

    pub(super) fn block_at(&self, story: StoryId, idx: usize) -> Result<&BlockNode, EditRefusal> {
        self.stories
            .get(&story)
            .and_then(|s| s.blocks.get(idx))
            .ok_or(EditRefusal::InvalidPosition)
    }

    pub(super) fn node_id_at_loc(
        &self,
        story: StoryId,
        loc: NodeLoc,
    ) -> Result<NodeId, EditRefusal> {
        self.stories
            .get(&story)
            .and_then(|s| s.node_id_at_loc(loc))
            .ok_or(EditRefusal::InvalidPosition)
    }

    pub(super) fn paragraph_at_loc(
        &self,
        story: StoryId,
        loc: NodeLoc,
    ) -> Result<&ParagraphNode, EditRefusal> {
        match loc {
            NodeLoc::Top(idx) => match self.block_at(story, idx)? {
                BlockNode::Paragraph(p) => Ok(p),
                BlockNode::Table(_) => Err(EditRefusal::OpaqueNode(OpaqueKind::Table)),
                BlockNode::Opaque(o) => Err(opaque_refusal(o.kind)),
            },
            NodeLoc::Cell {
                block_idx,
                row,
                col,
                para_idx,
            } => {
                let BlockNode::Table(table) = self.block_at(story, block_idx)? else {
                    return Err(EditRefusal::InvalidPosition);
                };
                table
                    .rows
                    .get(row)
                    .and_then(|tr| tr.cells.get(col))
                    .and_then(|tc| tc.paragraphs.get(para_idx))
                    .ok_or(EditRefusal::InvalidPosition)
            }
        }
    }

    pub(super) fn paragraph_mut_at_loc(
        &mut self,
        story: StoryId,
        loc: NodeLoc,
    ) -> Result<&mut ParagraphNode, EditRefusal> {
        let block = self
            .stories
            .get_mut(&story)
            .and_then(|s| s.blocks.get_mut(loc.block_idx()))
            .ok_or(EditRefusal::InvalidPosition)?;
        match loc {
            NodeLoc::Top(_) => match block {
                BlockNode::Paragraph(p) => Ok(p),
                BlockNode::Table(_) => Err(EditRefusal::OpaqueNode(OpaqueKind::Table)),
                BlockNode::Opaque(o) => Err(opaque_refusal(o.kind)),
            },
            NodeLoc::Cell {
                row, col, para_idx, ..
            } => {
                let BlockNode::Table(table) = block else {
                    return Err(EditRefusal::InvalidPosition);
                };
                table.dirty = true;
                table
                    .rows
                    .get_mut(row)
                    .and_then(|tr| tr.cells.get_mut(col))
                    .and_then(|tc| tc.paragraphs.get_mut(para_idx))
                    .ok_or(EditRefusal::InvalidPosition)
            }
        }
    }

    fn paragraph_len_at(&self, story: StoryId, loc: NodeLoc) -> Result<usize, EditRefusal> {
        self.paragraph_at_loc(story, loc)
            .map(ParagraphNode::text_len)
    }

    fn prev_char_offset(
        &self,
        story: StoryId,
        loc: NodeLoc,
        offset: usize,
    ) -> Result<usize, EditRefusal> {
        let p = self.paragraph_at_loc(story, loc)?;
        let text = p.plain_text();
        let prefix = text.get(..offset).ok_or(EditRefusal::InvalidPosition)?;
        let last = prefix
            .chars()
            .next_back()
            .ok_or(EditRefusal::StoryBoundary)?;
        Ok(offset - last.len_utf8())
    }

    fn next_char_offset(
        &self,
        story: StoryId,
        loc: NodeLoc,
        offset: usize,
    ) -> Result<usize, EditRefusal> {
        let p = self.paragraph_at_loc(story, loc)?;
        let text = p.plain_text();
        let suffix = text.get(offset..).ok_or(EditRefusal::InvalidPosition)?;
        let first = suffix.chars().next().ok_or(EditRefusal::StoryBoundary)?;
        Ok(offset + first.len_utf8())
    }
}

/// Computes the properties of a newly split paragraph.
pub(super) fn next_paragraph_props(props: &ParagraphProps, at_end: bool) -> ParagraphProps {
    let mut next = props.clone();
    next.ppr_change = None;
    if at_end
        && let Some(style_id) = &props.style_id
        && let Some(built_in) = BuiltInStyle::from_style_id(style_id)
    {
        let follow = built_in.next_style();
        next.style_id = if follow == BuiltInStyle::Normal {
            None
        } else {
            Some(follow.style_id().to_owned())
        };
    }
    next
}

/// Inserts text at `offset` inside a single paragraph, respecting tracked changes.
fn insert_text_in_para(
    para: &mut ParagraphNode,
    offset: usize,
    text: &str,
    override_props: Option<&RunProps>,
    tracking: Option<&TrackingAuthor>,
) -> Result<(), EditRefusal> {
    let props = override_props
        .cloned()
        .unwrap_or_else(|| props_at_offset(para, offset));
    let (left, right) = split_inlines_at(&para.children, offset)?;
    let mut next = left;
    let run = RunNode {
        text: text.to_owned(),
        props,
    };
    if let Some(author) = tracking {
        next.push(InlineNode::TrackedInsert(TrackedRunNode {
            author: author.author.clone(),
            date: author.date.clone(),
            runs: vec![run],
        }));
    } else {
        next.push(InlineNode::Run(run));
    }
    next.extend(right);
    para.children = normalize_inlines(next);
    para.dirty = true;
    Ok(())
}

/// Deletes `[from, to)` inside a single paragraph, emitting `w:del` when tracking is enabled.
fn delete_in_para(
    para: &mut ParagraphNode,
    from: usize,
    to: usize,
    tracking: Option<&TrackingAuthor>,
) -> Result<(), EditRefusal> {
    if from >= to {
        return Ok(());
    }
    let (left, rest) = split_inlines_at(&para.children, from)?;
    let (mid, right) = split_inlines_at(&rest, to - from)?;
    let mut next = left;
    if let Some(author) = tracking {
        let deleted_runs = extract_deleted_runs(&mid);
        if !deleted_runs.is_empty() {
            next.push(InlineNode::TrackedDelete(TrackedRunNode {
                author: author.author.clone(),
                date: author.date.clone(),
                runs: deleted_runs,
            }));
        }
    }
    next.extend(mid.into_iter().filter(stays_after_delete));
    next.extend(right);
    para.children = normalize_inlines(next);
    para.dirty = true;
    Ok(())
}

/// Whether a raw `w:pPr` child kept verbatim is the paragraph's section break (`w:sectPr`), which
/// ends the section at the paragraph's mark.
fn is_section_break(extra: &str) -> bool {
    xml_local_name(extra) == "sectPr"
}

/// Gives the paragraph that a merge keeps the properties of the merged paragraphs: those of the
/// last one, `end_props`, when `adopt` holds, else its own. Its mark is the last paragraph's
/// mark, so it also ends the section that the last paragraph ended, unless it ends one itself.
fn merge_props(para: &mut ParagraphNode, end_props: ParagraphProps, adopt: bool) {
    if adopt {
        para.props = end_props;
        para.raw_xml = None;
    } else if !para.props.raw_extras.iter().any(|x| is_section_break(x)) {
        let breaks: Vec<String> = end_props
            .raw_extras
            .into_iter()
            .filter(|x| is_section_break(x))
            .collect();
        if !breaks.is_empty() {
            para.props.raw_extras.extend(breaks);
            para.raw_xml = None;
        }
    }
}

/// Whether a deleted inline node stays at the delete's point: a zero-width marker, such as a
/// bookmark's start or end, a comment range's start or end, or a proofing mark, stays, so that a
/// delete leaves no bookmark or comment range without one of its ends.
const fn stays_after_delete(node: &InlineNode) -> bool {
    matches!(node, InlineNode::Opaque(o) if o.zero_width)
}

/// Collects runs from deleted inline nodes to preserve inside `<w:del>`.
fn extract_deleted_runs(nodes: &[InlineNode]) -> Vec<RunNode> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            InlineNode::Run(run) if !run.text.is_empty() => out.push(run.clone()),
            InlineNode::Hyperlink(link) => out.extend(link.runs.iter().cloned()),
            InlineNode::TrackedInsert(tr) => out.extend(tr.runs.iter().cloned()),
            _ => {}
        }
    }
    out
}

/// Formats runs within `[from, to)` inside `para`, recording `w:rPrChange` when tracking.
fn format_para_runs(
    para: &mut ParagraphNode,
    from: usize,
    to: usize,
    mutate: &impl Fn(&mut RunProps),
    tracking: Option<&TrackingAuthor>,
) -> Result<(), EditRefusal> {
    if from >= to {
        return Ok(());
    }
    let (left, rest) = split_inlines_at(&para.children, from)?;
    let (mut mid, right) = split_inlines_at(&rest, to - from)?;
    for node in &mut mid {
        apply_run_mutate_node(node, mutate, tracking);
    }
    let mut next = left;
    next.extend(mid);
    next.extend(right);
    para.children = normalize_inlines(next);
    para.dirty = true;
    Ok(())
}

/// Applies `mutate` to the character formatting of the paragraph mark of `para`
/// (`w:pPr/w:rPr`), recording `w:rPrChange` when tracking.
fn format_paragraph_mark(
    para: &mut ParagraphNode,
    mutate: &impl Fn(&mut RunProps),
    tracking: Option<&TrackingAuthor>,
) {
    let mut props = para
        .props
        .mark_run_props
        .take()
        .map_or_else(RunProps::default, |props| *props);
    mutate_run_props(&mut props, mutate, tracking);
    para.props.mark_run_props = (!props.is_empty()).then(|| Box::new(props));
    para.dirty = true;
}

/// Applies `mutate` to `props`, recording `w:rPrChange` when tracking.
fn mutate_run_props(
    props: &mut RunProps,
    mutate: &impl Fn(&mut RunProps),
    tracking: Option<&TrackingAuthor>,
) {
    let prior = tracking.map(|t| record_run_change(props, t));
    mutate(props);
    if let Some(change) = prior {
        props.rpr_change = Some(Box::new(change));
    }
}

/// Applies `mutate` to runs inside a single [`InlineNode`].
fn apply_run_mutate_node(
    node: &mut InlineNode,
    mutate: &impl Fn(&mut RunProps),
    tracking: Option<&TrackingAuthor>,
) {
    let apply_one = |props: &mut RunProps| mutate_run_props(props, mutate, tracking);
    match node {
        InlineNode::Run(run) => apply_one(&mut run.props),
        InlineNode::Break { props, .. } => apply_one(props),
        InlineNode::Hyperlink(link) => {
            for run in &mut link.runs {
                apply_one(&mut run.props);
            }
        }
        InlineNode::TrackedInsert(tr) => {
            for run in &mut tr.runs {
                apply_one(&mut run.props);
            }
        }
        InlineNode::TrackedDelete(_) | InlineNode::Opaque(_) => {}
    }
}

/// Wraps `[from, to)` in a [`HyperlinkNode`], or inserts the URL text when `from == to`.
fn apply_hyperlink_in_para(
    para: &mut ParagraphNode,
    from: usize,
    to: usize,
    url: &str,
    tooltip: Option<&str>,
) -> Result<usize, EditRefusal> {
    let (left, rest) = split_inlines_at(&para.children, from)?;
    let (mid, right) = split_inlines_at(&rest, to.saturating_sub(from))?;
    let base_props = props_at_offset(para, from);
    let mut runs = extract_deleted_runs(&mid);
    let added_len = if runs.is_empty() {
        runs.push(RunNode {
            text: url.to_owned(),
            props: base_props,
        });
        url.len()
    } else {
        runs.iter().map(|r| r.text.len()).sum()
    };
    for run in &mut runs {
        run.props.underline = Some(true);
        if run.props.color_hex.is_none() {
            run.props.color_hex = Some("0563C1".to_owned());
        }
    }
    let link = HyperlinkNode {
        rel_id: None,
        url: url.to_owned(),
        tooltip: tooltip.map(str::to_owned),
        runs,
    };
    let mut next = left;
    next.push(InlineNode::Hyperlink(link));
    next.extend(right);
    para.children = normalize_inlines(next);
    para.dirty = true;
    Ok(from + added_len)
}

/// Unwraps any [`InlineNode::Hyperlink`] intersecting `[from, to]` in `para`.
fn unwrap_hyperlinks_in_para(para: &mut ParagraphNode, from: usize, to: usize) {
    let mut pos = 0usize;
    let mut next = Vec::with_capacity(para.children.len());
    for node in std::mem::take(&mut para.children) {
        let len = node.text_len();
        let overlaps = pos <= to && pos + len >= from;
        match node {
            InlineNode::Hyperlink(link) if overlaps => {
                for mut run in link.runs {
                    run.props.underline = None;
                    if run.props.color_hex.as_deref() == Some("0563C1") {
                        run.props.color_hex = None;
                    }
                    next.push(InlineNode::Run(run));
                }
            }
            other => next.push(other),
        }
        pos += len;
    }
    para.children = normalize_inlines(next);
    para.dirty = true;
}

/// Returns the opaque kind when `offset` lies strictly inside an [`InlineNode::Opaque`] span.
pub(super) fn interior_opaque_kind(nodes: &[InlineNode], offset: usize) -> Option<OpaqueKind> {
    let mut cursor = 0usize;
    for node in nodes {
        let len = node.text_len();
        if let InlineNode::Opaque(o) = node
            && offset > cursor
            && offset < cursor + len
        {
            return Some(o.kind);
        }
        cursor += len;
    }
    None
}

/// Verifies that no opaque inline node intersects `[from, to)`.
fn check_inline_range_editable(
    nodes: &[InlineNode],
    from: usize,
    to: usize,
) -> Result<(), EditRefusal> {
    let mut pos = 0usize;
    for node in nodes {
        let len = node.text_len();
        if let InlineNode::Opaque(o) = node
            && !o.zero_width
            && pos < to
            && pos + len > from
        {
            return Err(opaque_refusal(o.kind));
        }
        pos += len;
    }
    Ok(())
}

/// Returns true when `node` is a zero-width closing marker positioned right at the split point.
fn is_closing_marker_at_boundary(
    node: &InlineNode,
    len: usize,
    cursor: usize,
    offset: usize,
) -> bool {
    len == 0 && cursor == offset && matches!(node, InlineNode::Opaque(o) if o.is_closing_marker())
}

/// Splits an inline node slice cleanly at UTF-8 byte `offset`.
pub(super) fn split_inlines_at(
    nodes: &[InlineNode],
    offset: usize,
) -> Result<(Vec<InlineNode>, Vec<InlineNode>), EditRefusal> {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut cursor = 0usize;
    let mut split_done = false;

    for node in nodes {
        let len = node.text_len();
        if split_done || is_closing_marker_at_boundary(node, len, cursor, offset) {
            split_done = true;
            right.push(node.clone());
        } else if cursor + len <= offset {
            left.push(node.clone());
            cursor += len;
        } else if cursor == offset {
            split_done = true;
            right.push(node.clone());
        } else {
            let (l_part, r_part) = split_single_inline(node, offset - cursor)?;
            left.extend(l_part);
            right.extend(r_part);
            split_done = true;
        }
    }
    Ok((left, right))
}

/// Splits a single inline node at a strictly interior UTF-8 offset.
fn split_single_inline(
    node: &InlineNode,
    local: usize,
) -> Result<(Option<InlineNode>, Option<InlineNode>), EditRefusal> {
    match node {
        InlineNode::Run(run) => {
            let (a, b) = split_str_safe(&run.text, local)?;
            Ok((
                (!a.is_empty()).then(|| {
                    InlineNode::Run(RunNode {
                        text: a,
                        props: run.props.clone(),
                    })
                }),
                (!b.is_empty()).then(|| {
                    InlineNode::Run(RunNode {
                        text: b,
                        props: run.props.clone(),
                    })
                }),
            ))
        }
        InlineNode::Hyperlink(link) => {
            let (l_runs, r_runs) = split_runs_at(&link.runs, local)?;
            Ok((
                (!l_runs.is_empty()).then(|| {
                    InlineNode::Hyperlink(HyperlinkNode {
                        runs: l_runs,
                        ..link.clone()
                    })
                }),
                (!r_runs.is_empty()).then(|| {
                    InlineNode::Hyperlink(HyperlinkNode {
                        runs: r_runs,
                        ..link.clone()
                    })
                }),
            ))
        }
        InlineNode::TrackedInsert(tr) => {
            let (l_runs, r_runs) = split_runs_at(&tr.runs, local)?;
            Ok((
                (!l_runs.is_empty()).then(|| {
                    InlineNode::TrackedInsert(TrackedRunNode {
                        runs: l_runs,
                        ..tr.clone()
                    })
                }),
                (!r_runs.is_empty()).then(|| {
                    InlineNode::TrackedInsert(TrackedRunNode {
                        runs: r_runs,
                        ..tr.clone()
                    })
                }),
            ))
        }
        InlineNode::Opaque(o) => Err(opaque_refusal(o.kind)),
        InlineNode::Break { .. } | InlineNode::TrackedDelete(_) => {
            Err(EditRefusal::InvalidPosition)
        }
    }
}

/// Splits a slice of [`RunNode`]s at UTF-8 byte offset `local`.
fn split_runs_at(
    runs: &[RunNode],
    local: usize,
) -> Result<(Vec<RunNode>, Vec<RunNode>), EditRefusal> {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut cursor = 0usize;
    let mut done = false;
    for run in runs {
        let len = run.text.len();
        if done {
            right.push(run.clone());
        } else if cursor + len <= local {
            left.push(run.clone());
            cursor += len;
        } else if cursor == local {
            done = true;
            right.push(run.clone());
        } else {
            let (a, b) = split_str_safe(&run.text, local - cursor)?;
            if !a.is_empty() {
                left.push(RunNode {
                    text: a,
                    props: run.props.clone(),
                });
            }
            if !b.is_empty() {
                right.push(RunNode {
                    text: b,
                    props: run.props.clone(),
                });
            }
            done = true;
        }
    }
    Ok((left, right))
}

/// Splits `s` at UTF-8 byte `at` without panicking.
fn split_str_safe(s: &str, at: usize) -> Result<(String, String), EditRefusal> {
    if !s.is_char_boundary(at) {
        return Err(EditRefusal::InvalidPosition);
    }
    let a = s.get(..at).ok_or(EditRefusal::InvalidPosition)?;
    let b = s.get(at..).ok_or(EditRefusal::InvalidPosition)?;
    Ok((a.to_owned(), b.to_owned()))
}

/// Returns the character properties active at `offset` in `para` (preferring preceding run,
/// falling back to the paragraph-mark run properties when empty).
pub(super) fn props_at_offset(para: &ParagraphNode, offset: usize) -> RunProps {
    let mut pos = 0usize;
    let mut fallback = para
        .props
        .mark_run_props
        .as_deref()
        .cloned()
        .unwrap_or_default();
    for node in &para.children {
        let len = node.text_len();
        if let Some(p) = first_run_props(node) {
            if offset == 0 || (pos < offset && offset <= pos + len) {
                return p;
            }
            fallback = p;
        }
        pos += len;
    }
    fallback
}

/// Extracts representative [`RunProps`] from an [`InlineNode`].
pub(super) fn first_run_props(node: &InlineNode) -> Option<RunProps> {
    match node {
        InlineNode::Run(r) => Some(r.props.clone()),
        InlineNode::Break { props, .. } => Some(props.clone()),
        InlineNode::Hyperlink(h) => h.runs.first().map(|r| r.props.clone()),
        InlineNode::TrackedInsert(tr) => tr.runs.first().map(|r| r.props.clone()),
        InlineNode::TrackedDelete(_) | InlineNode::Opaque(_) => None,
    }
}

/// Coalesces adjacent identical runs and tracked insertions and drops empty runs.
pub(super) fn normalize_inlines(nodes: Vec<InlineNode>) -> Vec<InlineNode> {
    let mut out: Vec<InlineNode> = Vec::with_capacity(nodes.len());
    for node in nodes {
        match node {
            InlineNode::Run(run) if run.text.is_empty() => {}
            InlineNode::Run(run) => {
                if let Some(InlineNode::Run(prev)) = out.last_mut()
                    && prev.props == run.props
                {
                    prev.text.push_str(&run.text);
                } else {
                    out.push(InlineNode::Run(run));
                }
            }
            InlineNode::TrackedInsert(tr) if tr.runs.is_empty() => {}
            InlineNode::TrackedInsert(tr) => merge_or_push_tracked(&mut out, tr),
            other => out.push(other),
        }
    }
    out
}

/// Merges adjacent `TrackedInsert` nodes by the same author/date.
fn merge_or_push_tracked(out: &mut Vec<InlineNode>, tr: TrackedRunNode) {
    if let Some(InlineNode::TrackedInsert(prev)) = out.last_mut()
        && prev.author == tr.author
        && prev.date == tr.date
    {
        for run in tr.runs {
            if let Some(last) = prev.runs.last_mut()
                && last.props == run.props
            {
                last.text.push_str(&run.text);
            } else {
                prev.runs.push(run);
            }
        }
    } else {
        out.push(InlineNode::TrackedInsert(tr));
    }
}

fn record_run_change(props: &RunProps, author: &TrackingAuthor) -> PropertyChange {
    let mut clean = props.clone();
    clean.rpr_change = None;
    PropertyChange {
        author: author.author.clone(),
        date: author.date.clone(),
        prior_xml: serialize_run_props_xml(&clean),
    }
}

fn record_para_change(props: &ParagraphProps, author: &TrackingAuthor) -> PropertyChange {
    // The earlier properties of a paragraph (`CT_PPrBase`) hold no change record, no run
    // properties of the paragraph mark and no section break.
    let mut clean = props.clone();
    clean.ppr_change = None;
    clean.mark_run_props = None;
    clean.raw_extras.retain(|x| !is_section_break(x));
    PropertyChange {
        author: author.author.clone(),
        date: author.date.clone(),
        prior_xml: serialize_para_props_xml(&clean),
    }
}
