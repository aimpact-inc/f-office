//! Stage-validated document mutations for [`super::EditableDoc`].
//!
//! Every operation validates its target addresses, story boundaries, and opaque-node guards
//! before mutating any AST node. When tracked changes are enabled, insertions emit `w:ins`,
//! deletions emit `w:del`, and formatting changes record `w:rPrChange` / `w:pPrChange`.

use super::defs::{ListDefKind, ensure_builtin_style, ensure_list_definition};
use super::nodes::{
    BlockNode, BreakKind, BuiltInStyle, BulletChoice, DocPosition, DocRange, EditRefusal,
    HyperlinkNode, InlineNode, NodeId, NumberingChoice, OpaqueKind, PageSetup, ParagraphNode,
    ParagraphProps, PropertyChange, RunNode, RunProps, StoryId, TabStop, TrackedRunNode,
};
use super::serialize::{serialize_para_props_xml, serialize_run_props_xml, xml_local_name};
use super::{EditableDoc, TrackingAuthor};

/// Validated ordered span inside a single story (`start <= end` in document order).
#[derive(Clone, Copy, Debug)]
pub(super) struct OrderedSpan {
    pub(super) story: StoryId,
    pub(super) start_idx: usize,
    pub(super) start_offset: usize,
    pub(super) end_idx: usize,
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
        let block_idx = self.validate_editable_pos(pos)?;
        if text.is_empty() {
            return Ok(pos);
        }
        let tracking = self.track_changes.clone();
        let para = self.paragraph_mut_by_idx(pos.story, block_idx)?;
        insert_text_in_para(para, pos.offset, text, override_props, tracking.as_ref())?;
        self.mark_story_dirty(pos.story);
        Ok(DocPosition::new(
            pos.story,
            pos.node_id,
            pos.offset + text.len(),
        ))
    }

    /// Inserts an inline break (`Line`, `Page`, or `Tab`) at `pos`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `pos` is invalid or targets an opaque construct.
    pub fn insert_break(
        &mut self,
        pos: DocPosition,
        kind: BreakKind,
    ) -> Result<DocPosition, EditRefusal> {
        let block_idx = self.validate_editable_pos(pos)?;
        let para = self.paragraph_mut_by_idx(pos.story, block_idx)?;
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

    /// Deletes the text covered by `range`, collapsing the selection to its start position.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` crosses stories, has invalid endpoints, or covers any
    /// opaque/locked block or inline node.
    pub fn delete_range(&mut self, range: DocRange) -> Result<DocPosition, EditRefusal> {
        let span = self.validate_ordered_span(range)?;
        if span.start_idx == span.end_idx && span.start_offset == span.end_offset {
            let id = self.block_id_at(span.story, span.start_idx)?;
            return Ok(DocPosition::new(span.story, id, span.start_offset));
        }
        self.check_span_editable(span)?;
        let tracking = self.track_changes.clone();
        let start_id = self.block_id_at(span.story, span.start_idx)?;
        if span.start_idx == span.end_idx {
            let para = self.paragraph_mut_by_idx(span.story, span.start_idx)?;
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
    /// Returns [`EditRefusal::StoryBoundary`] at the start of the story or opaque refusals if the
    /// character or previous block is opaque.
    pub fn delete_backward(&mut self, pos: DocPosition) -> Result<DocPosition, EditRefusal> {
        let block_idx = self.validate_editable_pos(pos)?;
        if pos.offset > 0 {
            if let Some(new_offset) =
                self.try_delete_preceding_opaque_inline(pos.story, block_idx, pos.offset)?
            {
                return Ok(DocPosition::new(pos.story, pos.node_id, new_offset));
            }
            let prev = self.prev_char_offset(pos.story, block_idx, pos.offset)?;
            return self.delete_range(DocRange::new(
                DocPosition::new(pos.story, pos.node_id, prev),
                pos,
            ));
        }
        if block_idx == 0 {
            return Err(EditRefusal::StoryBoundary);
        }
        let prev_block = self.block_at(pos.story, block_idx - 1)?;
        let BlockNode::Paragraph(prev_para) = prev_block else {
            return Err(match prev_block {
                BlockNode::Opaque(o) => opaque_refusal(o.kind),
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

    /// Deletes one character forward from `pos`, or merges with the next paragraph at paragraph end.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::StoryBoundary`] at the end of the story or opaque refusals.
    pub fn delete_forward(&mut self, pos: DocPosition) -> Result<DocPosition, EditRefusal> {
        let block_idx = self.validate_editable_pos(pos)?;
        let para_len = self.paragraph_len_at(pos.story, block_idx)?;
        if pos.offset < para_len {
            let next = self.next_char_offset(pos.story, block_idx, pos.offset)?;
            return self.delete_range(DocRange::new(
                pos,
                DocPosition::new(pos.story, pos.node_id, next),
            ));
        }
        let block_count = self.stories.get(&pos.story).map_or(0, |s| s.blocks.len());
        if block_idx + 1 >= block_count {
            return Err(EditRefusal::StoryBoundary);
        }
        let next_block = self.block_at(pos.story, block_idx + 1)?;
        let BlockNode::Paragraph(next_para) = next_block else {
            return Err(match next_block {
                BlockNode::Opaque(o) => opaque_refusal(o.kind),
                BlockNode::Paragraph(_) => EditRefusal::InvalidPosition,
            });
        };
        let next_id = next_para.id;
        self.delete_range(DocRange::new(pos, DocPosition::new(pos.story, next_id, 0)))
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
        let block_idx = self.validate_editable_pos(pos)?;
        let (is_empty_list, at_end, props_snapshot, mut caret_props) = {
            let BlockNode::Paragraph(p) = self.block_at(pos.story, block_idx)? else {
                return Err(EditRefusal::InvalidPosition);
            };
            (
                p.props.num_id.is_some() && p.text_len() == 0,
                pos.offset == p.text_len(),
                p.props.clone(),
                props_at_offset(p, pos.offset),
            )
        };
        if is_empty_list {
            let para = self.paragraph_mut_by_idx(pos.story, block_idx)?;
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
            let para = self.paragraph_mut_by_idx(pos.story, block_idx)?;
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
            story.insert_block(block_idx + 1, BlockNode::Paragraph(new_para));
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
        let tracking = self.track_changes.clone();
        for idx in span.start_idx..=span.end_idx {
            let para = self.paragraph_mut_by_idx(span.story, idx)?;
            let from = if idx == span.start_idx {
                span.start_offset
            } else {
                0
            };
            let to = if idx == span.end_idx {
                span.end_offset
            } else {
                para.text_len()
            };
            format_para_runs(para, from, to, &mutate, tracking.as_ref())?;
            if idx < span.end_idx {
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
        let tracking = self.track_changes.clone();
        for idx in span.start_idx..=span.end_idx {
            let para = self.paragraph_mut_by_idx(span.story, idx)?;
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
        if span.start_idx != span.end_idx {
            return Err(EditRefusal::InvalidArgument(
                "Hyperlinks must lie within a single paragraph.".to_owned(),
            ));
        }
        self.check_span_editable(span)?;
        let para_id = self.block_id_at(span.story, span.start_idx)?;
        let para = self.paragraph_mut_by_idx(span.story, span.start_idx)?;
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
        for idx in span.start_idx..=span.end_idx {
            let para = self.paragraph_mut_by_idx(span.story, idx)?;
            let from = if idx == span.start_idx {
                span.start_offset
            } else {
                0
            };
            let to = if idx == span.end_idx {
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

    /// Updates section page dimensions, orientation, and margins after validating printable area.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::InvalidPageSetup`] if margins or dimensions are invalid.
    pub fn set_page_setup(&mut self, mut setup: PageSetup) -> Result<(), EditRefusal> {
        setup.validate()?;
        setup.raw_xml = None;
        setup.raw_extras.clone_from(&self.page_setup.raw_extras);
        self.page_setup = setup;
        self.section_dirty = true;
        self.revision += 1;
        Ok(())
    }

    /// Validates that `pos` points to a valid UTF-8 boundary inside an editable paragraph.
    pub(super) fn validate_editable_pos(&self, pos: DocPosition) -> Result<usize, EditRefusal> {
        let story = self
            .stories
            .get(&pos.story)
            .ok_or(EditRefusal::InvalidPosition)?;
        let idx = story
            .block_index(pos.node_id)
            .ok_or(EditRefusal::InvalidPosition)?;
        match story.blocks.get(idx) {
            Some(BlockNode::Paragraph(p)) => {
                if let Some(kind) = interior_opaque_kind(&p.children, pos.offset) {
                    return Err(opaque_refusal(kind));
                }
                let text = p.plain_text();
                if pos.offset > text.len() || !text.is_char_boundary(pos.offset) {
                    return Err(EditRefusal::InvalidPosition);
                }
                Ok(idx)
            }
            Some(BlockNode::Opaque(o)) => Err(opaque_refusal(o.kind)),
            None => Err(EditRefusal::InvalidPosition),
        }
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
        let a_idx = self.validate_pos_any_block(range.anchor)?;
        let f_idx = self.validate_pos_any_block(range.focus)?;
        if a_idx < f_idx || (a_idx == f_idx && range.anchor.offset <= range.focus.offset) {
            Ok(OrderedSpan {
                story,
                start_idx: a_idx,
                start_offset: range.anchor.offset,
                end_idx: f_idx,
                end_offset: range.focus.offset,
            })
        } else {
            Ok(OrderedSpan {
                story,
                start_idx: f_idx,
                start_offset: range.focus.offset,
                end_idx: a_idx,
                end_offset: range.anchor.offset,
            })
        }
    }

    /// Validates that `pos` exists (allowing opaque blocks to be caught with typed refusals).
    fn validate_pos_any_block(&self, pos: DocPosition) -> Result<usize, EditRefusal> {
        let story = self
            .stories
            .get(&pos.story)
            .ok_or(EditRefusal::InvalidPosition)?;
        let idx = story
            .block_index(pos.node_id)
            .ok_or(EditRefusal::InvalidPosition)?;
        if let Some(BlockNode::Paragraph(p)) = story.blocks.get(idx)
            && interior_opaque_kind(&p.children, pos.offset).is_none()
        {
            let text = p.plain_text();
            if pos.offset > text.len() || !text.is_char_boundary(pos.offset) {
                return Err(EditRefusal::InvalidPosition);
            }
        }
        Ok(idx)
    }

    /// Ensures every block in `span` is an editable paragraph.
    pub(super) fn check_span_blocks_editable(&self, span: OrderedSpan) -> Result<(), EditRefusal> {
        for idx in span.start_idx..=span.end_idx {
            if let BlockNode::Opaque(o) = self.block_at(span.story, idx)? {
                return Err(opaque_refusal(o.kind));
            }
        }
        Ok(())
    }

    /// Ensures every block and every covered inline node in `span` is editable (no opaque overlap).
    fn check_span_editable(&self, span: OrderedSpan) -> Result<(), EditRefusal> {
        self.check_span_blocks_editable(span)?;
        for idx in span.start_idx..=span.end_idx {
            let BlockNode::Paragraph(para) = self.block_at(span.story, idx)? else {
                continue;
            };
            let from = if idx == span.start_idx {
                span.start_offset
            } else {
                0
            };
            let to = if idx == span.end_idx {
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
        block_idx: usize,
        offset: usize,
    ) -> Result<Option<usize>, EditRefusal> {
        let para = self.paragraph_mut_by_idx(story, block_idx)?;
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
        let (deleted_head, trailing_children, end_props) = {
            let end_para = self.paragraph_mut_by_idx(span.story, span.end_idx)?;
            let (left, right) = split_inlines_at(&end_para.children, span.end_offset)?;
            (left, right, end_para.props.clone())
        };
        let mut staying = self.markers_between(span.story, span.start_idx + 1, span.end_idx)?;
        staying.extend(deleted_head.into_iter().filter(stays_after_delete));
        let first_len = self.paragraph_len_at(span.story, span.start_idx)?;
        {
            let start_para = self.paragraph_mut_by_idx(span.story, span.start_idx)?;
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
        }
        if let Some(story) = self.stories.get_mut(&span.story) {
            story.drain_blocks((span.start_idx + 1)..=span.end_idx);
        }
        Ok(())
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

    pub(super) fn block_id_at(&self, story: StoryId, idx: usize) -> Result<NodeId, EditRefusal> {
        self.block_at(story, idx).map(BlockNode::id)
    }

    pub(super) fn paragraph_mut_by_idx(
        &mut self,
        story: StoryId,
        idx: usize,
    ) -> Result<&mut ParagraphNode, EditRefusal> {
        match self
            .stories
            .get_mut(&story)
            .and_then(|s| s.blocks.get_mut(idx))
        {
            Some(BlockNode::Paragraph(p)) => Ok(p),
            Some(BlockNode::Opaque(o)) => Err(opaque_refusal(o.kind)),
            None => Err(EditRefusal::InvalidPosition),
        }
    }

    fn paragraph_len_at(&self, story: StoryId, idx: usize) -> Result<usize, EditRefusal> {
        match self.block_at(story, idx)? {
            BlockNode::Paragraph(p) => Ok(p.text_len()),
            BlockNode::Opaque(o) => Err(opaque_refusal(o.kind)),
        }
    }

    fn prev_char_offset(
        &self,
        story: StoryId,
        idx: usize,
        offset: usize,
    ) -> Result<usize, EditRefusal> {
        let BlockNode::Paragraph(p) = self.block_at(story, idx)? else {
            return Err(EditRefusal::InvalidPosition);
        };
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
        idx: usize,
        offset: usize,
    ) -> Result<usize, EditRefusal> {
        let BlockNode::Paragraph(p) = self.block_at(story, idx)? else {
            return Err(EditRefusal::InvalidPosition);
        };
        let text = p.plain_text();
        let suffix = text.get(offset..).ok_or(EditRefusal::InvalidPosition)?;
        let first = suffix.chars().next().ok_or(EditRefusal::StoryBoundary)?;
        Ok(offset + first.len_utf8())
    }
}

/// Computes the properties of a newly split paragraph.
fn next_paragraph_props(props: &ParagraphProps, at_end: bool) -> ParagraphProps {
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
