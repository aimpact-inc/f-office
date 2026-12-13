//! Per-paragraph placement slots, per-page layout checkpoints, fast single-paragraph relayout,
//! and early-stopping checkpoint reflow for interactive editing.

use std::ops::Range;

use f_office_paint::{Item, Page};
use f_office_units::Length;

use crate::body::{Block, Body, Content, Paragraph, Section};
use crate::numbering::Numbering;

use super::output::BodyArea;
use super::paragraph::{HeldBorders, NewPageSpace, Previous};
use super::sections::{SectionFlow, SectionIndex};
use super::{BodyEastAsian, Layout, Pass, PlacedLine, Rest, TableChain, TwipsRest, goes_on};

/// Flow cursor and inter-paragraph boundary state entering or leaving a paragraph slot.
#[derive(Clone, Debug, PartialEq)]
struct SlotFlowState {
    y: Length,
    y_rest: i64,
    y_twips: Option<TwipsRest>,
    previous: Option<Previous>,
    after_break: bool,
    new_page_space: NewPageSpace,
    started: bool,
}

/// Cached placement record for one body paragraph, enabling same-height fast-path splicing.
#[derive(Clone, Debug)]
pub(crate) struct ParagraphSlot {
    /// Zero-based index into `Body::blocks`.
    pub(crate) block_idx: usize,
    /// Zero-based page index where the paragraph starts.
    pub(crate) page: usize,
    /// Whether this paragraph begins at the top of a fresh page (`move_to_body_top`).
    at_page_top: bool,
    /// Flow cursor state entering and leaving this paragraph.
    before: SlotFlowState,
    after: SlotFlowState,
    /// Exact item index range inside `pages[page].items()` (including header/page-color prefix).
    pub(crate) items_range: Range<usize>,
    /// Exact line index range inside `TextMap` body lines.
    pub(crate) lines_range: Range<usize>,
    /// Visual vertical span of this paragraph on `page` (for dirty-strip rasterization).
    pub(crate) visual_top: Length,
    pub(crate) visual_bottom: Length,
    /// Whether this paragraph qualifies for the zero-repagination fast path.
    pub(crate) fast_eligible: bool,
}

/// Snapshot of layout state captured at the first body block of a fresh page.
#[derive(Clone, Debug)]
pub(crate) struct PageCheckpoint {
    /// Zero-based index of the first body block that starts cleanly at the top of this page.
    pub(crate) first_block_idx: usize,
    /// Zero-based section index active at the start of this page.
    section_index: usize,
    /// Active section geometry on this page.
    section: Section,
    previous: Option<Previous>,
    numbering: Numbering,
    after_break: bool,
    new_page_space: NewPageSpace,
    started: bool,
    section_first_page: usize,
    section_title_page: Option<usize>,
    number_start: i64,
    line_count: (i64, usize),
    chapter_number: Option<i64>,
    tables: usize,
    east_asian_text: BodyEastAsian,
    body_area: BodyArea,
    /// Number of items prepended ahead of body items (page color + header/footer items).
    header_prefix_len: usize,
    /// First body line index in `TextMap` belonging to this page.
    pub(crate) first_line_idx: usize,
    /// Whether reflow may safely resume from this page checkpoint.
    pub(crate) resumable: bool,
}

impl PageCheckpoint {
    /// Whether a newly laid-out page boundary matches this cached checkpoint (accounting for
    /// `block_delta` added/removed body blocks earlier in the document).
    #[must_use]
    pub(crate) fn matches_boundary(&self, live: &Self, block_delta: isize) -> bool {
        self.resumable
            && live.resumable
            && live.first_block_idx == self.first_block_idx.saturating_add_signed(block_delta)
            && live.section_index == self.section_index
            && live.section == self.section
            && live.previous == self.previous
            && live.numbering.counters_eq(&self.numbering)
            && live.after_break == self.after_break
            && live.new_page_space == self.new_page_space
            && live.started == self.started
            && live.body_area == self.body_area
    }
}

/// Output of a full recording pass used to seed or rebuild `EditableLayoutEngine`.
pub(crate) struct RecordedPass {
    pub(crate) pass: Pass,
    pub(crate) slots: Vec<Option<ParagraphSlot>>,
    pub(crate) checkpoints: Vec<PageCheckpoint>,
    pub(crate) body_line_count: usize,
    pub(crate) checkpoint_safe: bool,
}

/// Output of a fast single-paragraph relayout when height and cursor state match.
pub(crate) struct FastParagraphResult {
    pub(crate) items: Vec<Item>,
    pub(crate) lines: Vec<PlacedLine>,
    pub(crate) visual_top: Length,
    pub(crate) visual_bottom: Length,
}

/// Output of a checkpoint-resumed reflow pass, optionally stopping early upon convergence.
pub(crate) struct ReflowResult {
    /// Reflowed pages starting at `start_page`, with headers/footers and page color stamped.
    pub(crate) pages: Vec<Page>,
    /// Body placed lines produced during the reflowed span (global page indices already set).
    pub(crate) lines: Vec<PlacedLine>,
    /// Slots recorded for blocks touched during the reflowed span.
    pub(crate) slots: Vec<(usize, Option<ParagraphSlot>)>,
    /// Checkpoints recorded for the reflowed pages (starting at `start_page`).
    pub(crate) checkpoints: Vec<PageCheckpoint>,
    /// Cached old page index where the downstream page boundary converged, if early stop fired.
    pub(crate) converged_old_page: Option<usize>,
    /// First body block index of the converged old page (in the new block numbering).
    pub(crate) converged_block_idx: Option<usize>,
    /// Whether any header/footer or page-number field may need a deferred full-document refresh.
    pub(crate) has_headers_or_footers: bool,
}

/// Internal pre-block snapshot captured before stepping one body paragraph.
struct PreParagraphSnap {
    page: usize,
    items_start: usize,
    lines_start: usize,
    y_start: Length,
    y_rest_start: i64,
    y_twips_start: Option<TwipsRest>,
    previous_before: Option<Previous>,
    numbering_before: Numbering,
    after_break_before: bool,
    new_page_space_before: NewPageSpace,
    started_before: bool,
    section_before: Section,
    section_first_page: usize,
    section_title_page: Option<usize>,
    number_start: i64,
    line_count: (i64, usize),
    chapter_number: Option<i64>,
    tables: usize,
    resumable_context: bool,
}

/// Convergence check target passed into [`Layout::reflow_from_checkpoint`].
pub(crate) struct ConvergenceTarget<'a> {
    pub(crate) old_checkpoints: &'a [PageCheckpoint],
    pub(crate) last_dirty_block: usize,
    pub(crate) block_delta: isize,
    pub(crate) start_page: usize,
    pub(crate) old_total_pages: usize,
}

/// Accumulator state threaded through recording block traversal.
struct Recorder<'a> {
    slots: Vec<Option<ParagraphSlot>>,
    checkpoints: Vec<PageCheckpoint>,
    raw_page_item_counts: Vec<usize>,
    page_offset: usize,
    line_offset: usize,
    convergence: Option<ConvergenceTarget<'a>>,
    converged: Option<(usize, usize)>,
    simple_only: bool,
}

impl<'a> Recorder<'a> {
    fn new_full(block_count: usize) -> Self {
        Self {
            slots: vec![None; block_count],
            checkpoints: Vec::new(),
            raw_page_item_counts: Vec::new(),
            page_offset: 0,
            line_offset: 0,
            convergence: None,
            converged: None,
            simple_only: true,
        }
    }

    fn new_reflow(
        block_count: usize,
        page_offset: usize,
        line_offset: usize,
        convergence: ConvergenceTarget<'a>,
    ) -> Self {
        Self {
            slots: vec![None; block_count],
            checkpoints: Vec::new(),
            raw_page_item_counts: Vec::new(),
            page_offset,
            line_offset,
            convergence: Some(convergence),
            converged: None,
            simple_only: true,
        }
    }
}

/// Checks whether a paragraph's own properties and inline contents qualify for fast-path relayout.
pub(crate) fn is_simple_paragraph(para: &Paragraph) -> bool {
    let props = &para.props;
    let flags = props.flags();
    if flags.keep_next
        || flags.keep_lines
        || flags.page_break_before
        || props.borders.is_some()
        || props.shading.is_some()
        || props.numbering.is_some()
        || props.frame.is_some()
        || props.suppress_line_numbers == Some(true)
    {
        return false;
    }
    para.runs
        .iter()
        .all(|run| run.content.iter().all(is_simple_content))
}

const fn is_simple_content(content: &Content) -> bool {
    matches!(
        content,
        Content::Text(_) | Content::Tab | Content::LineBreak
    )
}

impl Layout<'_> {
    /// Runs a full body pass while recording per-paragraph slots and per-page checkpoints.
    #[must_use]
    pub(crate) fn run_recording(mut self, body: &Body) -> RecordedPass {
        self.begin_body(body);
        let mut rec = Recorder::new_full(body.blocks.len());
        self.flow_sections_recording(&body.blocks, 0, 0, &mut rec);
        let body_line_count = self.output.placed.len();
        let raw_pages_before_finish = self.output.pages.len();
        let last_page_plain = self.items.is_plain_only()
            && self.behind.is_empty()
            && self.front.is_empty()
            && self.page_notes.is_empty();
        rec.raw_page_item_counts.push(if last_page_plain {
            self.items.len()
        } else {
            usize::MAX
        });
        let pass = self.finish_body_pass();
        let final_pages = pass.list.pages();
        let header_prefixes = compute_header_prefixes(final_pages, &rec.raw_page_item_counts);
        apply_header_prefixes(
            &mut rec.slots,
            &mut rec.checkpoints,
            &header_prefixes,
            final_pages,
        );
        let checkpoint_safe = rec.simple_only
            && pass.wraps.is_empty()
            && pass.later_anchors.is_empty()
            && pass.note_places.is_empty()
            && !pass.notes_missed
            && final_pages.len() >= raw_pages_before_finish;
        RecordedPass {
            pass,
            slots: rec.slots,
            checkpoints: rec.checkpoints,
            body_line_count,
            checkpoint_safe,
        }
    }

    /// Attempts to lay out a single edited paragraph in isolation at `slot`'s cached state.
    ///
    /// Returns `Some` only when the paragraph stays on the exact same page and ends with the exact
    /// same cursor position and `Previous` state, guaranteeing zero downstream repagination.
    pub(crate) fn try_fast_paragraph(
        mut self,
        para: &Paragraph,
        slot: &ParagraphSlot,
        ckpt: &PageCheckpoint,
    ) -> Option<FastParagraphResult> {
        if !slot.fast_eligible || !is_simple_paragraph(para) {
            return None;
        }
        self.section = ckpt.section;
        self.set_columns();
        self.tops = [ckpt.body_area.top; 3];
        self.bottoms = [ckpt.body_area.end; 3];
        self.column_top = ckpt.body_area.top;
        if slot.at_page_top {
            self.move_to_body_top(0);
            self.first_column();
        } else {
            self.y = slot.before.y;
            self.y_rest = slot.before.y_rest;
            self.y_twips = slot.before.y_twips;
        }
        self.previous.clone_from(&slot.before.previous);
        self.after_break = slot.before.after_break;
        self.new_page_space = slot.before.new_page_space;
        self.started = slot.before.started;
        self.east_asian_text = ckpt.east_asian_text;

        let group = [para];
        let mut pstate = self.begin_paragraph_chunk(&group, 0);
        let (done, _) = self.flow_step(&group, Rest(&[]), &mut pstate, None, 1);
        if !done || !self.output.pages.is_empty() {
            return None;
        }
        let cursor_matches = self.y == slot.after.y
            && self.y_rest == slot.after.y_rest
            && self.y_twips == slot.after.y_twips
            && self.previous == slot.after.previous
            && self.after_break == slot.after.after_break
            && self.new_page_space == slot.after.new_page_space
            && self.started == slot.after.started;
        let plain = self.behind.is_empty()
            && self.front.is_empty()
            && self.page_notes.is_empty()
            && self.items.is_plain_only();
        if !cursor_matches || !plain {
            return None;
        }

        let mut lines = std::mem::take(&mut self.output.placed);
        for line in &mut lines {
            line.page = slot.page;
        }
        let (visual_top, visual_bottom) =
            lines_vertical_bounds(&lines, slot.before.y, slot.after.y);
        let items = self.items.take_plain_items();
        Some(FastParagraphResult {
            items,
            lines,
            visual_top,
            visual_bottom,
        })
    }

    /// Resumes body layout from `ckpt` on `convergence.start_page`, stopping as soon as a
    /// downstream page boundary converges with `convergence.old_checkpoints`.
    #[must_use]
    pub(crate) fn reflow_from_checkpoint(
        mut self,
        body: &Body,
        ckpt: &PageCheckpoint,
        convergence: ConvergenceTarget<'_>,
    ) -> ReflowResult {
        let start_page = convergence.start_page;
        let old_total_pages = convergence.old_total_pages;
        self.init_from_checkpoint(body, ckpt);

        let mut rec = Recorder::new_reflow(
            body.blocks.len(),
            start_page,
            ckpt.first_line_idx,
            convergence,
        );
        self.flow_sections_recording(
            &body.blocks,
            ckpt.section_index,
            ckpt.first_block_idx,
            &mut rec,
        );

        let converged = rec.converged;
        if converged.is_none() {
            self.flush_reflow_tail(&mut rec);
        }

        let reflowed_count = self.output.pages.len();
        let new_total_pages = match converged {
            Some((old_page, _)) => {
                start_page + reflowed_count + old_total_pages.saturating_sub(old_page)
            }
            None => start_page + reflowed_count,
        };
        let (stamped_pages, header_prefixes, has_headers_or_footers) =
            self.stamp_reflow_pages(reflowed_count, new_total_pages);

        let mut lines = std::mem::take(&mut self.output.placed);
        for line in &mut lines {
            line.page += start_page;
        }
        let touched_slots = finalize_reflow_slots(
            rec.slots,
            start_page,
            &header_prefixes,
            &rec.raw_page_item_counts,
        );
        for (local_p, ckpt_out) in rec.checkpoints.iter_mut().enumerate() {
            ckpt_out.header_prefix_len = header_prefixes.get(local_p).copied().unwrap_or(0);
        }
        ReflowResult {
            pages: stamped_pages,
            lines,
            slots: touched_slots,
            checkpoints: rec.checkpoints,
            converged_old_page: converged.map(|(old_p, _)| old_p),
            converged_block_idx: converged.map(|(_, blk)| blk),
            has_headers_or_footers,
        }
    }

    fn init_from_checkpoint(&mut self, body: &Body, ckpt: &PageCheckpoint) {
        self.body_part = std::rc::Rc::clone(&body.part);
        self.east_asian_text = ckpt.east_asian_text;
        self.section = ckpt.section;
        self.section_index = SectionIndex::from_raw(ckpt.section_index);
        self.section_first_page = ckpt.section_first_page;
        self.section_title_page = ckpt.section_title_page;
        self.number_start = ckpt.number_start;
        self.numbering.clone_from(&ckpt.numbering);
        self.previous.clone_from(&ckpt.previous);
        self.after_break = ckpt.after_break;
        self.new_page_space = ckpt.new_page_space;
        self.started = ckpt.started;
        self.output.line_count = ckpt.line_count;
        self.output.chapter_number = ckpt.chapter_number;
        self.output.tables = ckpt.tables;
        self.set_columns();
        self.tops = [ckpt.body_area.top; 3];
        self.bottoms = [ckpt.body_area.end; 3];
        self.move_to_body_top(0);
        self.first_column();
    }

    fn flush_reflow_tail(&mut self, rec: &mut Recorder<'_>) {
        let trailing = !self.output.pages.is_empty()
            && self.page_from_break == Some(self.output.pages.len())
            && self.page_is_empty()
            && self.y == self.page_top(self.output.pages.len());
        if !trailing {
            let raw_plain = self.items.is_plain_only()
                && self.behind.is_empty()
                && self.front.is_empty()
                && self.page_notes.is_empty();
            rec.raw_page_item_counts.push(if raw_plain {
                self.items.len()
            } else {
                usize::MAX
            });
            self.pending = None;
            self.new_page();
        }
    }

    fn stamp_reflow_pages(
        &mut self,
        reflowed_count: usize,
        new_total_pages: usize,
    ) -> (Vec<Page>, Vec<usize>, bool) {
        let provisional_count = f_office_units::count_factor(new_total_pages);
        let mut stamped_pages = Vec::with_capacity(reflowed_count);
        let mut header_prefixes = Vec::with_capacity(reflowed_count);
        let mut has_headers_or_footers = false;
        let page_color = self.settings.page_color;
        for local_idx in 0..reflowed_count {
            let Some(raw_page) = self.output.pages.get(local_idx).cloned() else {
                continue;
            };
            let header_footer_items = if self.output.blank_pages.contains(&local_idx) {
                Vec::new()
            } else {
                self.headers_and_footers(local_idx, provisional_count).0
            };
            if !header_footer_items.is_empty() {
                has_headers_or_footers = true;
            }
            let color = page_color.map(|[r, g, b]| {
                Item::Rect(f_office_paint::Rect {
                    x: Length::ZERO,
                    y: Length::ZERO,
                    width: raw_page.width(),
                    height: raw_page.height(),
                    color: f_office_paint::Rgb { r, g, b },
                })
            });
            header_prefixes.push(usize::from(color.is_some()) + header_footer_items.len());
            stamped_pages.push(raw_page.map_items(|mut body_items| {
                body_items.splice(0..0, color.into_iter().chain(header_footer_items));
                body_items
            }));
        }
        (stamped_pages, header_prefixes, has_headers_or_footers)
    }

    fn flow_sections_recording(
        &mut self,
        blocks: &[Block],
        start_section: usize,
        start_block: usize,
        rec: &mut Recorder<'_>,
    ) {
        let mut begin = start_block;
        let section_count = self.sections.count();
        for sec_idx in start_section..section_count {
            let entered = sec_idx == start_section && start_block > 0;
            let outcome = self.flow_section(blocks, sec_idx, begin, entered, |layout, part, _| {
                layout.enter_blocks();
                let finished = layout.flow_blocks_recording(part, begin, sec_idx, rec);
                if finished {
                    layout.leave_blocks();
                }
                finished
            });
            match outcome {
                SectionFlow::Missing => {}
                SectionFlow::Paused => return,
                SectionFlow::Balanced { end, .. } => {
                    rec.simple_only = false;
                    begin = end;
                }
                SectionFlow::Finished { end, .. } => {
                    begin = end;
                }
            }
        }
    }

    fn flow_blocks_recording(
        &mut self,
        part: &[Block],
        part_base_idx: usize,
        section_index: usize,
        rec: &mut Recorder<'_>,
    ) -> bool {
        let chunks = super::paragraph_chunks(part);
        let mut offset = 0usize;
        for (ci, &chunk) in chunks.iter().enumerate() {
            let rest = Rest(chunks.get(ci + 1..).unwrap_or_default());
            let next = chunks.get(ci + 1).and_then(|n| n.first());
            self.note_chunk(ci);
            let chunk_base = part_base_idx + offset;
            if matches!(chunk.first(), Some(Block::Paragraph(_))) {
                if !self.flow_para_chunk_recording(chunk, chunk_base, section_index, rest, rec) {
                    return false;
                }
            } else {
                rec.simple_only = false;
                self.flow_table_chunk(chunk, next, rest);
            }
            offset += chunk.len();
        }
        true
    }

    fn flow_table_chunk(&mut self, chunk: &[Block], next: Option<&Block>, rest: Rest<'_>) {
        let mut joined: Option<crate::table::Table> = None;
        for block in chunk {
            if let Block::Table(table) = block {
                let more = goes_on(table, next);
                match joined.as_mut() {
                    Some(whole) => whole.rows.extend(table.rows.iter().cloned()),
                    None if more => joined = Some(crate::table::Table::clone(table)),
                    None => self.table(table, rest),
                }
                if let Some(whole) = joined.take_if(|_| !more) {
                    self.table(&whole, rest);
                }
            }
        }
    }

    fn flow_para_chunk_recording(
        &mut self,
        chunk: &[Block],
        chunk_base: usize,
        section_index: usize,
        rest: Rest<'_>,
        rec: &mut Recorder<'_>,
    ) -> bool {
        let group: Vec<&Paragraph> = chunk
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                Block::Table(_) => None,
            })
            .collect();
        let mut pstate = self.begin_paragraph_chunk(&group, 0);
        while pstate.index < group.len() {
            let local_i = pstate.index;
            let block_idx = chunk_base + local_i;
            let Some(&para) = group.get(local_i) else {
                break;
            };
            if self.record_clean_page_start(block_idx, section_index, rec) {
                return false;
            }
            let snap = self.capture_pre_paragraph();
            let pages_before = self.output.pages.len();
            let (_done, _) = self.flow_step(&group, rest, &mut pstate, None, 1);
            let pages_after = self.output.pages.len();
            if pages_after > pages_before {
                self.record_flushed_pages(pages_before, pages_after, rec);
                if self.handle_post_step_page_boundary(
                    block_idx,
                    section_index,
                    pages_before,
                    pages_after,
                    &snap,
                    rec,
                ) {
                    return false;
                }
            }
            self.finish_paragraph_slot(block_idx, para, snap, rec);
        }
        true
    }

    fn record_flushed_pages(
        &self,
        pages_before: usize,
        pages_after: usize,
        rec: &mut Recorder<'_>,
    ) {
        for p in pages_before..pages_after {
            let count = self
                .output
                .pages
                .get(p)
                .map_or(usize::MAX, |pg| pg.items().len());
            rec.raw_page_item_counts.push(count);
        }
    }

    /// Records page 0 (or any fresh empty page after an explicit break) and checks convergence.
    fn record_clean_page_start(
        &self,
        block_idx: usize,
        section_index: usize,
        rec: &mut Recorder<'_>,
    ) -> bool {
        let local_page = self.output.pages.len();
        if local_page < rec.checkpoints.len() {
            return false;
        }
        let body_area = self.current_body_area(local_page);
        let resumable = self.items.is_empty() && self.is_resumable_context();
        let ckpt = PageCheckpoint {
            first_block_idx: block_idx,
            section_index,
            section: self.section,
            previous: self.previous.clone(),
            numbering: self.numbering.clone(),
            after_break: self.after_break,
            new_page_space: self.new_page_space,
            started: self.started,
            section_first_page: self.section_first_page,
            section_title_page: self.section_title_page,
            number_start: self.number_start,
            line_count: self.output.line_count,
            chapter_number: self.output.chapter_number,
            tables: self.output.tables,
            east_asian_text: self.east_asian_text,
            body_area,
            header_prefix_len: 0,
            first_line_idx: rec.line_offset + self.output.placed.len(),
            resumable,
        };
        if check_convergence(&ckpt, local_page, block_idx, rec) {
            return true;
        }
        rec.checkpoints.push(ckpt);
        false
    }

    /// Detects when a paragraph jumped wholly to a new page during `flow_step`, records the true
    /// page-top checkpoint for that page, and stops reflow immediately on convergence.
    fn handle_post_step_page_boundary(
        &mut self,
        block_idx: usize,
        section_index: usize,
        pages_before: usize,
        pages_after: usize,
        snap: &PreParagraphSnap,
        rec: &mut Recorder<'_>,
    ) -> bool {
        if pages_after != pages_before + 1 || rec.checkpoints.len() > pages_after {
            return false;
        }
        let para_lines = self
            .output
            .placed
            .get(snap.lines_start..)
            .unwrap_or_default();
        let moved_wholly =
            !para_lines.is_empty() && para_lines.iter().all(|line| line.page == pages_after);
        if !moved_wholly {
            return false;
        }
        let goes_at_top = snap
            .previous_before
            .as_ref()
            .is_none_or(|p| p.next_space == NewPageSpace::Goes);
        let body_area = self.current_body_area(pages_after);
        let ckpt = PageCheckpoint {
            first_block_idx: block_idx,
            section_index,
            section: snap.section_before,
            previous: None,
            numbering: snap.numbering_before.clone(),
            after_break: true,
            new_page_space: NewPageSpace::Goes,
            started: true,
            section_first_page: snap.section_first_page,
            section_title_page: snap.section_title_page,
            number_start: snap.number_start,
            line_count: snap.line_count,
            chapter_number: snap.chapter_number,
            tables: snap.tables,
            east_asian_text: self.east_asian_text,
            body_area,
            header_prefix_len: 0,
            first_line_idx: rec.line_offset + snap.lines_start,
            resumable: snap.resumable_context && goes_at_top,
        };
        if check_convergence(&ckpt, pages_after, block_idx, rec) {
            // Rewind the partial lines placed on the converged new page; finished pages stay intact.
            self.output.placed.truncate(snap.lines_start);
            return true;
        }
        rec.checkpoints.push(ckpt);
        false
    }

    fn current_body_area(&self, local_page: usize) -> BodyArea {
        BodyArea {
            top: self.page_top(local_page),
            end: self.body_bottom_of(local_page),
            notes: self.notes_height(),
        }
    }

    fn is_resumable_context(&self) -> bool {
        self.section.columns.count <= 1
            && self.balance.is_none()
            && self.page_notes.is_empty()
            && self.squares.is_empty()
            && self.bands.is_empty()
            && self.frame_boxes.is_empty()
            && self.open_frame.is_none()
            && self.table_chain == TableChain::Ends
            && self.behind.is_empty()
            && self.front.is_empty()
    }

    fn capture_pre_paragraph(&self) -> PreParagraphSnap {
        PreParagraphSnap {
            page: self.output.pages.len(),
            items_start: self.items.len(),
            lines_start: self.output.placed.len(),
            y_start: self.y,
            y_rest_start: self.y_rest,
            y_twips_start: self.y_twips,
            previous_before: self.previous.clone(),
            numbering_before: self.numbering.clone(),
            after_break_before: self.after_break,
            new_page_space_before: self.new_page_space,
            started_before: self.started,
            section_before: self.section,
            section_first_page: self.section_first_page,
            section_title_page: self.section_title_page,
            number_start: self.number_start,
            line_count: self.output.line_count,
            chapter_number: self.output.chapter_number,
            tables: self.output.tables,
            resumable_context: self.is_resumable_context(),
        }
    }

    fn is_slot_fast_eligible(
        &self,
        para: &Paragraph,
        same_page: bool,
        moved_wholly: bool,
        items_range: Range<usize>,
        previous_before: Option<&Previous>,
    ) -> bool {
        let goes_at_top = previous_before.is_none_or(|p| p.next_space == NewPageSpace::Goes);
        (same_page || (moved_wholly && goes_at_top))
            && is_simple_paragraph(para)
            && self.is_resumable_context()
            && self.held_borders == HeldBorders::NONE
            && self.items.range_is_plain(items_range)
            && previous_before.is_none_or(|p| !p.kept)
            && self.previous.as_ref().is_none_or(|p| !p.kept)
    }

    fn finish_paragraph_slot(
        &self,
        block_idx: usize,
        para: &Paragraph,
        snap: PreParagraphSnap,
        rec: &mut Recorder<'_>,
    ) {
        let page_after = self.output.pages.len();
        let items_end = self.items.len();
        let lines_end = self.output.placed.len();
        let para_lines = self
            .output
            .placed
            .get(snap.lines_start..lines_end)
            .unwrap_or_default();
        let moved_wholly = page_after == snap.page + 1
            && !para_lines.is_empty()
            && para_lines.iter().all(|line| line.page == page_after);
        let same_page = page_after == snap.page;
        let (slot_local_page, items_start, y_start, at_page_top) = if moved_wholly {
            (page_after, 0, self.page_top(page_after), true)
        } else {
            (
                snap.page,
                snap.items_start,
                snap.y_start,
                snap.items_start == 0 && snap.y_start == self.page_top(snap.page),
            )
        };
        let fast_eligible = self.is_slot_fast_eligible(
            para,
            same_page,
            moved_wholly,
            items_start..items_end,
            snap.previous_before.as_ref(),
        );
        let (visual_top, visual_bottom) = lines_vertical_bounds(para_lines, y_start, self.y);
        let before = if moved_wholly {
            SlotFlowState {
                y: y_start,
                y_rest: 0,
                y_twips: None,
                previous: None,
                after_break: true,
                new_page_space: NewPageSpace::Goes,
                started: true,
            }
        } else {
            SlotFlowState {
                y: y_start,
                y_rest: snap.y_rest_start,
                y_twips: snap.y_twips_start,
                previous: snap.previous_before,
                after_break: snap.after_break_before,
                new_page_space: snap.new_page_space_before,
                started: snap.started_before,
            }
        };
        let after = SlotFlowState {
            y: self.y,
            y_rest: self.y_rest,
            y_twips: self.y_twips,
            previous: self.previous.clone(),
            after_break: self.after_break,
            new_page_space: self.new_page_space,
            started: self.started,
        };
        let slot = ParagraphSlot {
            block_idx,
            page: rec.page_offset + slot_local_page,
            at_page_top,
            before,
            after,
            items_range: items_start..items_end,
            lines_range: (rec.line_offset + snap.lines_start)..(rec.line_offset + lines_end),
            visual_top,
            visual_bottom,
            fast_eligible,
        };
        if let Some(target) = rec.slots.get_mut(block_idx) {
            *target = Some(slot);
        }
    }
}

fn check_convergence(
    ckpt: &PageCheckpoint,
    local_page: usize,
    block_idx: usize,
    rec: &mut Recorder<'_>,
) -> bool {
    let Some(conv) = &rec.convergence else {
        return false;
    };
    if local_page == 0 || block_idx <= conv.last_dirty_block {
        return false;
    }
    let Some(old_page) = conv
        .old_checkpoints
        .iter()
        .position(|old| old.matches_boundary(ckpt, conv.block_delta))
    else {
        return false;
    };
    rec.converged = Some((old_page, block_idx));
    true
}

fn lines_vertical_bounds(
    lines: &[PlacedLine],
    fallback_top: Length,
    fallback_bottom: Length,
) -> (Length, Length) {
    let Some(first) = lines.first() else {
        return (fallback_top, fallback_bottom);
    };
    let mut top = first.top;
    let mut bottom = first.top + first.height;
    for line in lines.iter().skip(1) {
        top = top.min(line.top);
        bottom = bottom.max(line.top + line.height);
    }
    (top.min(fallback_top), bottom.max(fallback_bottom))
}

fn compute_header_prefixes(final_pages: &[Page], raw_counts: &[usize]) -> Vec<Option<usize>> {
    final_pages
        .iter()
        .enumerate()
        .map(|(idx, page)| {
            let raw = raw_counts.get(idx).copied()?;
            if raw == usize::MAX || page.items().len() < raw {
                None
            } else {
                Some(page.items().len() - raw)
            }
        })
        .collect()
}

fn apply_header_prefixes(
    slots: &mut [Option<ParagraphSlot>],
    checkpoints: &mut [PageCheckpoint],
    prefixes: &[Option<usize>],
    final_pages: &[Page],
) {
    for (idx, ckpt) in checkpoints.iter_mut().enumerate() {
        ckpt.header_prefix_len = prefixes.get(idx).copied().flatten().unwrap_or(0);
    }
    for slot in slots.iter_mut().flatten() {
        let Some(prefix) = prefixes.get(slot.page).copied().flatten() else {
            slot.fast_eligible = false;
            continue;
        };
        let end = slot.items_range.end + prefix;
        let page_len = final_pages.get(slot.page).map_or(0, |p| p.items().len());
        if end > page_len {
            slot.fast_eligible = false;
        } else {
            slot.items_range = (slot.items_range.start + prefix)..end;
        }
    }
}

fn finalize_reflow_slots(
    raw_slots: Vec<Option<ParagraphSlot>>,
    start_page: usize,
    header_prefixes: &[usize],
    raw_counts: &[usize],
) -> Vec<(usize, Option<ParagraphSlot>)> {
    let mut touched = Vec::new();
    for (idx, maybe_slot) in raw_slots.into_iter().enumerate() {
        if let Some(mut slot) = maybe_slot {
            let local_p = slot.page.saturating_sub(start_page);
            let prefix = header_prefixes.get(local_p).copied().unwrap_or(0);
            let raw_ok = raw_counts
                .get(local_p)
                .copied()
                .is_some_and(|c| c != usize::MAX);
            if raw_ok {
                slot.items_range =
                    (slot.items_range.start + prefix)..(slot.items_range.end + prefix);
            } else {
                slot.fast_eligible = false;
            }
            touched.push((idx, Some(slot)));
        }
    }
    touched
}
