//! Per-paragraph placement slots, per-page layout checkpoints, fast single-paragraph relayout,
//! and early-stopping checkpoint reflow for interactive editing.

use std::ops::{Range, RangeInclusive};

use f_office_paint::{Item, Page};
use f_office_units::Length;

use crate::body::{Block, Body, Content, PageAlign, Paragraph, Section};
use crate::note_setup::NoteRestart;
use crate::numbering::Numbering;

use super::notes::{NoteNumbers, NumberedNote, PageNotes};
use super::output::BodyArea;
use super::paragraph::{HeldBorders, NewPageSpace, ParagraphChunkState, Previous};
use super::sections::{SectionFlow, SectionIndex};
use super::table::RowStart;
use super::{
    BodyEastAsian, BodyTop, Layout, Pass, PlacedLine, Resolved, Rest, TableChain, TwipsRest,
};

/// Where a page starts in the flow of the body, or how far an edit changed the layout (**flow
/// place**): at the start of a body block, or before a row of a table block, which comes after
/// the start of its table. The place through a whole block comes after every row of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct FlowPlace {
    /// The body block, from 0.
    pub(crate) block: usize,
    /// The row of the table block before which the place lies, from 0, or `None` for the start
    /// of the block.
    pub(crate) row: Option<usize>,
}

impl FlowPlace {
    /// The start of body block `block`.
    #[must_use]
    pub(crate) const fn start(block: usize) -> Self {
        Self { block, row: None }
    }

    /// The place before row `row` of table block `block`.
    #[must_use]
    pub(crate) const fn before_row(block: usize, row: usize) -> Self {
        Self {
            block,
            row: Some(row),
        }
    }

    /// The place through the whole of body block `block`, after its start and every row.
    #[must_use]
    pub(crate) const fn through(block: usize) -> Self {
        Self::before_row(block, usize::MAX)
    }

    /// The place with its block moved by `delta` blocks.
    #[must_use]
    pub(crate) const fn shifted(self, delta: isize) -> Self {
        Self {
            block: self.block.saturating_add_signed(delta),
            row: self.row,
        }
    }

    /// The first block that the layout before this place leaves out whole: this place's block
    /// at its start, else the block after it.
    #[must_use]
    pub(crate) const fn first_whole_block(self) -> usize {
        match self.row {
            None => self.block,
            Some(_) => self.block.saturating_add(1),
        }
    }
}

/// Document-wide footnote and endnote numbering tables captured during a recording or reflow pass.
#[derive(Clone, Debug, Default)]
pub(crate) struct RecordedNotes {
    pub(super) footnotes: Vec<NumberedNote>,
    pub(super) endnotes: Vec<NumberedNote>,
}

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

/// Footnote and endnote state captured for a fast-path paragraph slot when the paragraph or its
/// page carries notes.
#[derive(Clone, Debug)]
struct SlotNotesState {
    page_notes_before: PageNotes,
    page_notes_after: PageNotes,
    footnotes_range: Range<usize>,
    endnotes_range: Range<usize>,
    note_base: usize,
    /// Height occupied by footnotes already placed on `start_page` before a leading page break.
    start_page_notes_height: Length,
}

/// Page-boundary placement flags for a fast-path [`ParagraphSlot`].
#[derive(Clone, Copy, Debug)]
struct SlotPlacement {
    /// Whether this paragraph begins at the top of a fresh page (`move_to_body_top`).
    at_page_top: bool,
    /// Whether the paragraph begins with an explicit page break that emits zero items on
    /// `start_page` and places all drawn items on `page = start_page + 1`.
    breaks_before_items: bool,
    /// Whether the paragraph had resolved `w:pageBreakBefore` when this slot was recorded.
    page_break_before: bool,
}

/// Cached placement record for one body paragraph, enabling same-height fast-path splicing.
#[derive(Clone, Debug)]
pub(crate) struct ParagraphSlot {
    /// Zero-based index into `Body::blocks`.
    pub(crate) block_idx: usize,
    /// Zero-based page index where the paragraph starts (equals `page` unless `breaks_before_items`).
    pub(crate) start_page: usize,
    /// Zero-based page index where this paragraph's drawn items live.
    pub(crate) page: usize,
    /// Page-top and page-break placement flags.
    placement: SlotPlacement,
    /// Flow cursor state entering and leaving this paragraph.
    before: SlotFlowState,
    after: SlotFlowState,
    /// List numbering counters entering and leaving this paragraph when it carries a list label
    /// or mutates counters.
    numbering: Option<Box<(Numbering, Numbering)>>,
    /// Footnote/endnote state when the paragraph or its page involves notes.
    notes: Option<Box<SlotNotesState>>,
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
    /// The last paragraph of the section before, when this page starts a section: the first
    /// paragraph of the section takes only the part of its space before beyond that
    /// paragraph's space after.
    section_previous: Option<Previous>,
    numbering: Numbering,
    /// Count of footnotes numbered on pages before this checkpoint (indexing `RecordedNotes::footnotes`).
    notes_count: usize,
    /// Count of endnotes numbered on pages before this checkpoint (indexing `RecordedNotes::endnotes`).
    endnotes_count: usize,
    /// Count of leading endnotes already flushed at earlier section ends.
    flushed_endnotes: usize,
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
    /// Where the body starts on this page, with the twips rest that the cursor takes there.
    body_top: BodyTop,
    /// Number of items prepended ahead of body items (page color + header/footer items).
    header_prefix_len: usize,
    /// First body line index in `TextMap` belonging to this page.
    pub(crate) first_line_idx: usize,
    /// Whether reflow may safely resume from this page checkpoint.
    pub(crate) resumable: bool,
    /// For a page that starts between two rows of the table `first_block_idx`, what the layout
    /// of its rows holds there (**row checkpoint**).
    pub(crate) table_row: Option<Box<RowStart>>,
}

impl PageCheckpoint {
    /// Where the page starts in the flow of the body.
    #[must_use]
    pub(crate) fn place(&self) -> FlowPlace {
        match &self.table_row {
            Some(start) => FlowPlace::before_row(self.first_block_idx, start.row()),
            None => FlowPlace::start(self.first_block_idx),
        }
    }

    /// Whether the page starts with a row of a chain of kept rows, whose place the page before
    /// decided: the chain moved there from the row, or a chain from above holds the row.
    #[must_use]
    pub(crate) fn starts_in_kept_chain(&self) -> bool {
        self.table_row
            .as_ref()
            .is_some_and(|start| start.in_kept_chain())
    }

    /// Shifts section-page anchors that began at or after `old_page_end` by `page_delta`.
    pub(crate) fn shift_section_pages(&mut self, old_page_end: usize, page_delta: isize) {
        if self.section_first_page >= old_page_end {
            self.section_first_page = self.section_first_page.saturating_add_signed(page_delta);
        }
        if let Some(tp) = self.section_title_page
            && tp >= old_page_end
        {
            self.section_title_page = Some(tp.saturating_add_signed(page_delta));
        }
    }

    /// Whether a newly laid-out page boundary matches this cached checkpoint (accounting for
    /// `block_delta` added/removed body blocks earlier in the document and newly numbered notes).
    #[must_use]
    pub(super) fn matches_boundary(
        &self,
        live: &Self,
        block_delta: isize,
        notes: (&[NumberedNote], &[NumberedNote]),
        old_notes: &RecordedNotes,
        start_counts: (usize, usize),
    ) -> bool {
        let base_match = self.resumable
            && live.resumable
            && live.first_block_idx == self.first_block_idx.saturating_add_signed(block_delta)
            && live.section_index == self.section_index
            && live.section == self.section
            && live.previous == self.previous
            && live.section_previous == self.section_previous
            && live.numbering.counters_eq(&self.numbering)
            && live.after_break == self.after_break
            && live.new_page_space == self.new_page_space
            && live.started == self.started
            && live.body_area == self.body_area
            && live.table_row == self.table_row
            && (live.table_row.is_none() || live.tables == self.tables);
        if !base_match {
            return false;
        }
        live.notes_count == self.notes_count
            && live.endnotes_count == self.endnotes_count
            && live.flushed_endnotes == self.flushed_endnotes
            && notes_tail_matches(
                notes.0,
                &old_notes.footnotes,
                start_counts.0,
                self.notes_count,
            )
            && notes_tail_matches(
                notes.1,
                &old_notes.endnotes,
                start_counts.1,
                self.endnotes_count,
            )
    }
}

/// Output of a full recording pass used to seed or rebuild `EditableLayoutEngine`.
pub(crate) struct RecordedPass {
    pub(crate) pass: Pass,
    pub(crate) slots: Vec<Option<ParagraphSlot>>,
    pub(crate) checkpoints: Vec<PageCheckpoint>,
    pub(crate) recorded_notes: RecordedNotes,
    pub(crate) body_line_count: usize,
    /// The lines placed when the body's flow ended (`Layout::end_body`): the body's lines, then
    /// those of the endnotes at the document's end and of the footnotes of the last pages.
    pub(crate) ended_line_count: usize,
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
    /// Where the converged old page starts in the flow (in the new block numbering).
    pub(crate) converged_place: Option<FlowPlace>,
    /// Whether any header/footer or page-number field may need a deferred full-document refresh.
    pub(crate) has_headers_or_footers: bool,
    /// When the reflow ran to the end of the body without converging, how many of its `lines`
    /// it placed before it ended the body's flow (`Layout::end_body`).
    pub(crate) ended_from: Option<usize>,
    /// Updated document-wide footnote/endnote tables when the reflow ran to the end of the body.
    pub(crate) recorded_notes: Option<RecordedNotes>,
    /// When the reflow paused past [`ConvergenceTarget::pause_after_page`], the checkpoint of the
    /// page at which it paused, from which a later reflow resumes. `converged_old_page` then names
    /// the cached page after which the old pages stay, and `converged_place` where it starts.
    pub(crate) paused: Option<PageCheckpoint>,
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
    section_previous_before: Option<Previous>,
    numbering_before: Numbering,
    /// How many footnotes were numbered before the paragraph.
    notes_before: usize,
    /// How many endnotes were numbered before the paragraph.
    endnotes_before: usize,
    /// How many endnotes were flushed before the paragraph.
    flushed_endnotes_before: usize,
    /// Active page footnotes before the paragraph.
    page_notes_before: PageNotes,
    /// Vertical height occupied by `page_notes_before` on the starting page.
    notes_height_before: Length,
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
    pub(crate) old_notes: &'a RecordedNotes,
    /// The place through which the layout may differ from the cached layout: the reflow
    /// converges only after it.
    pub(crate) last_dirty: FlowPlace,
    /// The place through which the edit replaced or added blocks or rows: a pause comes only at
    /// a page that starts after it, and keeps only the cached pages that start after it, whose
    /// blocks move by `block_delta` alone.
    pub(crate) last_spliced: FlowPlace,
    /// The places of cached pages whose layout waits for a later reflow, which hold blocks or
    /// rows whose layout earlier edits changed: the reflow converges inside none of them.
    pub(crate) waiting_blocks: &'a [RangeInclusive<FlowPlace>],
    pub(crate) block_delta: isize,
    pub(crate) start_page: usize,
    pub(crate) old_total_pages: usize,
    pub(crate) has_bookmark_refs: bool,
    /// The last page that the reflow must lay out: past it, the reflow pauses at the first page
    /// that starts cleanly after the spliced blocks, and the cached pages from the first that
    /// starts at or after the same block and after the spliced blocks stay in place. `None` lays
    /// out until convergence or the end.
    pub(crate) pause_after_page: Option<usize>,
}

/// Storage for slots recorded during a full pass (dense) or reflow pass (sparse).
enum SlotStore {
    Full(Vec<Option<ParagraphSlot>>),
    Reflow(Vec<(usize, ParagraphSlot)>),
}

impl SlotStore {
    fn put(&mut self, block_idx: usize, slot: ParagraphSlot) {
        match self {
            Self::Full(slots) => {
                if let Some(target) = slots.get_mut(block_idx) {
                    *target = Some(slot);
                }
            }
            Self::Reflow(touched) => touched.push((block_idx, slot)),
        }
    }
}

/// Accumulator state threaded through recording block traversal.
struct Recorder<'a> {
    slots: SlotStore,
    checkpoints: Vec<PageCheckpoint>,
    page_offset: usize,
    line_offset: usize,
    start_notes_counts: (usize, usize),
    has_bookmark_refs: bool,
    convergence: Option<ConvergenceTarget<'a>>,
    converged: Option<(usize, FlowPlace)>,
    /// The checkpoint of the page at which the reflow paused.
    paused: Option<PageCheckpoint>,
    /// Whether a pause found no cached page to keep after it, so that no later page tries again.
    no_kept_tail: bool,
    simple_only: bool,
}

impl<'a> Recorder<'a> {
    fn new_full(block_count: usize, has_bookmark_refs: bool) -> Self {
        Self {
            slots: SlotStore::Full(vec![None; block_count]),
            checkpoints: Vec::new(),
            page_offset: 0,
            line_offset: 0,
            start_notes_counts: (0, 0),
            has_bookmark_refs,
            convergence: None,
            converged: None,
            paused: None,
            no_kept_tail: false,
            simple_only: true,
        }
    }

    fn new_reflow(
        page_offset: usize,
        line_offset: usize,
        start_notes_counts: (usize, usize),
        convergence: ConvergenceTarget<'a>,
    ) -> Self {
        let has_bookmark_refs = convergence.has_bookmark_refs;
        Self {
            slots: SlotStore::Reflow(Vec::new()),
            checkpoints: Vec::new(),
            page_offset,
            line_offset,
            start_notes_counts,
            has_bookmark_refs,
            convergence: Some(convergence),
            converged: None,
            paused: None,
            no_kept_tail: false,
            simple_only: true,
        }
    }
}

/// Checks whether a paragraph's own and resolved properties and inline contents qualify for
/// fast-path single-paragraph relayout.
fn is_fast_paragraph(
    para: &Paragraph,
    resolved: &Resolved,
    at_page_top: bool,
    has_bookmark_refs: bool,
) -> bool {
    if !props_allow_fast(&para.props, &resolved.props, at_page_top) {
        return false;
    }
    para.runs.iter().all(|run| {
        run.content
            .iter()
            .all(|c| is_fast_content(c, has_bookmark_refs))
    })
}

fn props_allow_fast(
    direct: &crate::props::ParaProps,
    resolved: &crate::props::ParaProps,
    at_page_top: bool,
) -> bool {
    let df = direct.flags();
    let rf = resolved.flags();
    if df.keep_next
        || rf.keep_next
        || df.keep_lines
        || rf.keep_lines
        || direct.borders.is_some()
        || resolved.borders.is_some()
        || direct.shading.is_some()
        || resolved.shading.is_some()
        || direct.frame.is_some()
        || resolved.frame.is_some()
        || direct.suppress_line_numbers == Some(true)
        || resolved.suppress_line_numbers == Some(true)
        || resolved.div.is_some()
    {
        return false;
    }
    if (df.page_break_before || rf.page_break_before)
        && (!at_page_top || resolved.space_before() != Length::ZERO)
    {
        return false;
    }
    true
}

const fn is_fast_content(content: &Content, has_bookmark_refs: bool) -> bool {
    match content {
        Content::Text(_)
        | Content::Tab
        | Content::LineBreak
        | Content::PageBreak
        | Content::FootnoteReference(..)
        | Content::EndnoteReference(..) => true,
        Content::Bookmark(_) => !has_bookmark_refs,
        _ => false,
    }
}

/// Whether `para` contains exactly one explicit `Content::PageBreak` and zero visible/note
/// content before that break (so the break flushes the preceding page without adding items to it).
fn has_leading_page_break_only(para: &Paragraph) -> bool {
    let mut seen_break = false;
    for content in para.runs.iter().flat_map(|r| &r.content) {
        if matches!(content, Content::PageBreak) {
            if seen_break {
                return false;
            }
            seen_break = true;
            continue;
        }
        if !seen_break && !matches!(content, Content::Bookmark(_)) {
            return false;
        }
    }
    seen_break
}

fn para_has_page_break(para: &Paragraph) -> bool {
    para.runs
        .iter()
        .any(|r| r.content.iter().any(|c| matches!(c, Content::PageBreak)))
}

fn notes_tail_matches(
    live: &[NumberedNote],
    old: &[NumberedNote],
    start: usize,
    end: usize,
) -> bool {
    if live.len() < end || old.len() < end {
        return false;
    }
    let Some(live_slice) = live.get(start..end) else {
        return false;
    };
    let Some(old_slice) = old.get(start..end) else {
        return false;
    };
    live_slice
        .iter()
        .zip(old_slice)
        .all(|(a, b)| a.numbers_as(b))
}

impl Layout<'_> {
    /// Runs a full body pass while recording per-paragraph slots and per-page checkpoints.
    #[must_use]
    pub(crate) fn run_recording(mut self, body: &Body, has_bookmark_refs: bool) -> RecordedPass {
        self.begin_body(body);
        let mut rec = Recorder::new_full(body.blocks.len(), has_bookmark_refs);
        self.flow_sections_recording(&body.blocks, 0, 0, &mut rec);
        let body_line_count = self.output.placed.len();
        let raw_pages_before_finish = self.output.pages.len();
        self.end_body();
        let ended_line_count = self.output.placed.len();
        let (pass, header_prefixes, body_prefixes, footnotes, endnotes) =
            self.finish_ended_pass_with_meta();
        let final_pages = pass.list.pages();
        let mut slots = match rec.slots {
            SlotStore::Full(s) => s,
            SlotStore::Reflow(_) => Vec::new(),
        };
        apply_page_prefixes(
            &mut slots,
            &mut rec.checkpoints,
            (&header_prefixes, &body_prefixes),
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
            slots,
            checkpoints: rec.checkpoints,
            recorded_notes: RecordedNotes {
                footnotes,
                endnotes,
            },
            body_line_count,
            ended_line_count,
            checkpoint_safe,
        }
    }

    /// Attempts to lay out a single edited paragraph in isolation at `slot`'s cached state.
    ///
    /// Returns `Some` only when the paragraph stays on the exact same page (or breaks once across
    /// its leading page break with zero items on `slot.start_page`) and ends with the exact same
    /// cursor position, `Previous`, list numbering, and footnote/endnote state, guaranteeing zero
    /// downstream repagination.
    pub(crate) fn try_fast_paragraph(
        mut self,
        para: &Paragraph,
        slot: &ParagraphSlot,
        (ckpts, recorded_notes, has_bookmark_refs): (&[PageCheckpoint], &RecordedNotes, bool),
    ) -> Option<FastParagraphResult> {
        if !slot.fast_eligible {
            return None;
        }
        let ckpt_start = ckpts.get(slot.start_page)?;
        let ckpt_end = ckpts.get(slot.page)?;
        self.init_fast_paragraph(slot, ckpt_start, ckpt_end, recorded_notes)?;

        let group = [para];
        let mut pstate = self.begin_paragraph_chunk(&group, 0);
        let resolved = pstate.resolved_at(0)?;
        if resolved.props.flags().page_break_before != slot.placement.page_break_before
            || !is_fast_paragraph(
                para,
                resolved,
                slot.placement.at_page_top,
                has_bookmark_refs,
            )
        {
            return None;
        }
        if !self.fast_numbering_ok(slot, &pstate, para) {
            return None;
        }
        let (done, _) = self.flow_step(&group, Rest(&[]), &mut pstate, None, 1);
        if !done || !self.fast_post_state_ok(slot, ckpt_start.body_area.end, recorded_notes) {
            return None;
        }

        let mut lines = std::mem::take(&mut self.output.placed);
        for line in &mut lines {
            line.page += slot.start_page;
        }
        let fallback_top = if slot.placement.breaks_before_items {
            ckpt_end.body_top.at()
        } else {
            slot.before.y
        };
        let (visual_top, visual_bottom) =
            lines_vertical_bounds_on_page(&lines, slot.page, fallback_top, slot.after.y);
        let items = self.items.take_plain_items();
        Some(FastParagraphResult {
            items,
            lines,
            visual_top,
            visual_bottom,
        })
    }

    fn init_fast_paragraph(
        &mut self,
        slot: &ParagraphSlot,
        ckpt_start: &PageCheckpoint,
        ckpt_end: &PageCheckpoint,
        recorded_notes: &RecordedNotes,
    ) -> Option<()> {
        if slot.placement.breaks_before_items
            && (ckpt_start.section_index != ckpt_end.section_index
                || ckpt_start.body_top != ckpt_end.body_top
                || ckpt_start.body_area.end != ckpt_end.body_area.end)
        {
            return None;
        }
        self.section = ckpt_end.section;
        self.section_index = SectionIndex::from_raw(ckpt_end.section_index);
        self.take_section_device();
        self.set_columns();
        self.tops = [ckpt_end.body_top; 3];
        self.bottoms = [ckpt_end.body_area.end; 3];
        self.column_top = ckpt_end.body_area.top;
        if slot.placement.at_page_top {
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
        self.east_asian_text = ckpt_end.east_asian_text;
        if let Some(nums) = &slot.numbering {
            self.numbering.clone_from(&nums.0);
        }
        self.seed_fast_notes(slot, recorded_notes);
        Some(())
    }

    fn seed_fast_notes(&mut self, slot: &ParagraphSlot, recorded: &RecordedNotes) {
        let Some(notes) = &slot.notes else {
            return;
        };
        if !slot.placement.breaks_before_items {
            self.page_notes = notes.page_notes_before.clone();
        }
        let fn_start = notes.footnotes_range.start;
        if let Some(prefix) = recorded.footnotes.get(notes.note_base..fn_start) {
            self.output.notes = NoteNumbers::seeded(notes.note_base, prefix);
        }
        let en_start = notes.endnotes_range.start;
        if let Some(prev) = en_start
            .checked_sub(1)
            .and_then(|i| recorded.endnotes.get(i))
        {
            self.output.endnotes.push(prev.clone());
        }
    }

    fn fast_numbering_ok(
        &self,
        slot: &ParagraphSlot,
        pstate: &ParagraphChunkState,
        para: &Paragraph,
    ) -> bool {
        match &slot.numbering {
            Some(nums) => self.numbering.counters_eq(&nums.1),
            None => !pstate.has_label(0) && para.props.numbering.is_none(),
        }
    }

    fn fast_post_state_ok(
        &self,
        slot: &ParagraphSlot,
        start_page_body_end: Length,
        recorded: &RecordedNotes,
    ) -> bool {
        let expected_pages = usize::from(slot.placement.breaks_before_items);
        if self.output.pages.len() != expected_pages {
            return false;
        }
        if slot.placement.breaks_before_items {
            if self
                .output
                .pages
                .first()
                .is_none_or(|pg| !pg.items().is_empty())
            {
                return false;
            }
            if let Some(notes) = &slot.notes
                && notes.start_page_notes_height > Length::ZERO
            {
                let limit = start_page_body_end - notes.start_page_notes_height;
                if self
                    .output
                    .placed
                    .iter()
                    .any(|line| line.page == 0 && line.top + line.height > limit)
                {
                    return false;
                }
            }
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
            && self.items.is_plain_only()
            && self.items.clip_count() == 0;
        cursor_matches && plain && self.fast_notes_match(slot, recorded)
    }

    fn fast_notes_match(&self, slot: &ParagraphSlot, recorded: &RecordedNotes) -> bool {
        let Some(notes) = &slot.notes else {
            return self.page_notes.is_empty()
                && self.output.notes.numbered().is_empty()
                && self.output.endnotes.is_empty();
        };
        if self.page_notes != notes.page_notes_after {
            return false;
        }
        let fn_expected = recorded
            .footnotes
            .get(notes.note_base..notes.footnotes_range.end)
            .unwrap_or_default();
        let fn_live = self.output.notes.numbered();
        if fn_live.len() != fn_expected.len()
            || !fn_live
                .iter()
                .zip(fn_expected)
                .all(|(a, b)| a.numbers_as(b))
        {
            return false;
        }
        let en_seed = usize::from(notes.endnotes_range.start > 0);
        let en_live = self.output.endnotes.get(en_seed..).unwrap_or_default();
        let en_expected = recorded
            .endnotes
            .get(notes.endnotes_range.clone())
            .unwrap_or_default();
        en_live.len() == en_expected.len()
            && en_live
                .iter()
                .zip(en_expected)
                .all(|(a, b)| a.numbers_as(b))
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
        self.init_from_checkpoint(body, ckpt, start_page, convergence.old_notes);

        let mut rec = Recorder::new_reflow(
            start_page,
            ckpt.first_line_idx,
            (ckpt.notes_count, ckpt.endnotes_count),
            convergence,
        );
        self.flow_sections_recording(
            &body.blocks,
            ckpt.section_index,
            ckpt.first_block_idx,
            &mut rec,
        );

        let converged = rec.converged;
        let paused = rec.paused.take();
        let ended_from = converged.is_none().then(|| {
            let before_end = self.output.placed.len();
            self.end_body();
            before_end
        });

        let reflowed_count = self.output.pages.len();
        let new_total_pages = match converged {
            Some((old_page, _)) => {
                start_page + reflowed_count + old_total_pages.saturating_sub(old_page)
            }
            None => start_page + reflowed_count,
        };
        let provisional_count = f_office_units::count_factor(new_total_pages);
        let (stamped_pages, header_prefixes, has_headers_or_footers) =
            self.stamp_pages_with_chrome(provisional_count, false);
        let body_prefixes = std::mem::take(&mut self.output.page_body_prefixes);
        let recorded_notes = converged.is_none().then(|| RecordedNotes {
            footnotes: self.output.notes.numbered().to_vec(),
            endnotes: std::mem::take(&mut self.output.endnotes),
        });

        let mut lines = std::mem::take(&mut self.output.placed);
        for line in &mut lines {
            line.page += start_page;
        }
        let touched = match rec.slots {
            SlotStore::Reflow(s) => s,
            SlotStore::Full(_) => Vec::new(),
        };
        let touched_slots = finalize_reflow_slots(
            touched,
            start_page,
            (&header_prefixes, &body_prefixes),
            &stamped_pages,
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
            converged_place: converged.map(|(_, place)| place),
            has_headers_or_footers,
            ended_from,
            recorded_notes,
            paused,
        }
    }

    /// Whether `table`, body block `ckpt`'s first block after an edit that changed only the
    /// content of the cells of its rows from the row that starts the page of `ckpt` on, takes
    /// the columns that the row start of `ckpt` holds, so that a layout may go on from `ckpt`;
    /// `start_page` is the page of `ckpt`. A checkpoint of no row start holds no columns.
    pub(crate) fn table_keeps_columns(
        mut self,
        (body, table): (&Body, &crate::table::Table),
        (ckpt, start_page): (&PageCheckpoint, usize),
        old_notes: &RecordedNotes,
    ) -> bool {
        let Some(start) = ckpt.table_row.as_deref() else {
            return false;
        };
        self.init_from_checkpoint(body, ckpt, start_page, old_notes);
        self.keeps_frame_columns(table, start)
    }

    fn init_from_checkpoint(
        &mut self,
        body: &Body,
        ckpt: &PageCheckpoint,
        start_page: usize,
        old_notes: &RecordedNotes,
    ) {
        self.body_part = std::rc::Rc::clone(&body.part);
        self.east_asian_text = ckpt.east_asian_text;
        self.section = ckpt.section;
        self.take_section_device();
        self.section_index = SectionIndex::from_raw(ckpt.section_index);
        let pages_into_section = start_page.saturating_sub(ckpt.section_first_page);
        self.section_first_page = 0;
        self.section_title_page = ckpt
            .section_title_page
            .and_then(|tp| tp.checked_sub(start_page));
        self.number_start = ckpt
            .number_start
            .saturating_add(f_office_units::count_factor(pages_into_section));
        self.numbering.clone_from(&ckpt.numbering);
        self.output.notes = NoteNumbers::seeded(
            0,
            old_notes
                .footnotes
                .get(..ckpt.notes_count)
                .unwrap_or_default(),
        );
        self.output.endnotes = old_notes
            .endnotes
            .get(..ckpt.endnotes_count)
            .unwrap_or_default()
            .to_vec();
        self.output.flushed_endnotes = ckpt.flushed_endnotes;
        self.previous.clone_from(&ckpt.previous);
        self.section_previous.clone_from(&ckpt.section_previous);
        self.after_break = ckpt.after_break;
        self.new_page_space = ckpt.new_page_space;
        self.started = ckpt.started;
        self.output.line_count = ckpt.line_count;
        self.output.chapter_number = ckpt.chapter_number;
        self.output.tables = ckpt.tables;
        self.set_columns();
        self.tops = [ckpt.body_top; 3];
        self.bottoms = [ckpt.body_area.end; 3];
        self.move_to_body_top(0);
        self.first_column();
        if let Some(start) = &ckpt.table_row {
            self.row_starts.resume_at(RowStart::clone(start));
        }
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
        let mut start_chunk = 0;
        // A layout from a row checkpoint records its first page's row start again, as a layout
        // from a paragraph does, and goes on with the rows of the part's first block.
        if let Some(start) = self.row_starts.take_resume() {
            let chunks = super::paragraph_chunks(part);
            let rest = Rest(chunks.get(1..).unwrap_or_default());
            let Some(Block::Table(table)) = part.first() else {
                return true;
            };
            if self.record_row_page_start(part_base_idx, section_index, &start, rec) {
                return false;
            }
            self.table_resumed(table, rest, &start);
            let place = (part_base_idx, section_index);
            if !self.finish_table_recording(table, rest, place, rec) {
                return false;
            }
            start_chunk = 1;
        }
        let on = self.row_starts.set_on(true);
        let finished = self.walk_block_chunks(part, start_chunk, |layout, step| match step {
            super::ChunkStep::Paragraphs {
                group,
                offset,
                rest,
                ..
            } => layout.flow_para_chunk_recording(
                group,
                part_base_idx + offset,
                section_index,
                rest,
                rec,
            ),
            // A page that starts with the table gets its checkpoint, as one that starts with a
            // paragraph does.
            super::ChunkStep::TableAhead { offset } => !layout.record_clean_page_start(
                part_base_idx + offset,
                (section_index, &layout.numbering),
                rec,
            ),
            super::ChunkStep::Table {
                table,
                offset,
                rest,
            } => {
                let place = (part_base_idx + offset, section_index);
                layout.finish_table_recording(table, rest, place, rec)
            }
        });
        self.row_starts.set_on(on);
        finished
    }

    /// Records each page that starts between two rows of `table`, body block `block_idx` of
    /// section `section_index`, at which its rows stopped, and goes on with them, until they
    /// end or the reflow converges or pauses at such a page. Says whether the layout goes on.
    fn finish_table_recording(
        &mut self,
        table: &crate::table::Table,
        rest: Rest<'_>,
        (block_idx, section_index): (usize, usize),
        rec: &mut Recorder<'_>,
    ) -> bool {
        while let Some(start) = self.row_starts.take_stop() {
            if self.record_row_page_start(block_idx, section_index, &start, rec) {
                return false;
            }
            self.table_resumed(table, rest, &start);
        }
        true
    }

    /// Records the page that starts now between two rows of table block `block_idx` of section
    /// `section_index`, with `start`, and checks convergence there.
    fn record_row_page_start(
        &self,
        block_idx: usize,
        section_index: usize,
        start: &RowStart,
        rec: &mut Recorder<'_>,
    ) -> bool {
        let local_page = self.output.pages.len();
        if local_page < rec.checkpoints.len() {
            return false;
        }
        let ckpt = PageCheckpoint {
            table_row: Some(Box::new(start.clone())),
            ..self.page_start_checkpoint(block_idx, (section_index, &self.numbering), rec)
        };
        self.fill_page_checkpoints(local_page, &ckpt, rec);
        if check_convergence(
            &ckpt,
            local_page,
            ckpt.place(),
            (self.output.notes.numbered(), &self.output.endnotes),
            rec,
        ) {
            return true;
        }
        rec.checkpoints.push(ckpt);
        false
    }

    fn flow_para_chunk_recording(
        &mut self,
        group: &[&Paragraph],
        chunk_base: usize,
        section_index: usize,
        rest: Rest<'_>,
        rec: &mut Recorder<'_>,
    ) -> bool {
        let mut pstate = if rec.convergence.is_some() {
            self.begin_lazy_recorded_paragraph_chunk(group)
        } else {
            self.begin_recorded_paragraph_chunk(group)
        };
        while pstate.index < group.len() {
            let local_i = pstate.index;
            self.ensure_chunk_resolved(&mut pstate, group, local_i);
            let block_idx = chunk_base + local_i;
            let (Some(&para), Some(numbering)) = (
                group.get(local_i),
                pstate.numbering_before(local_i).cloned(),
            ) else {
                break;
            };
            if self.record_clean_page_start(block_idx, (section_index, &numbering), rec) {
                return false;
            }
            let snap = self.capture_pre_paragraph(numbering);
            let pages_before = self.output.pages.len();
            let (_done, _) = self.flow_step(group, rest, &mut pstate, None, 1);
            let pages_after = self.output.pages.len();
            if pages_after > pages_before
                && self.handle_post_step_page_boundary(
                    block_idx,
                    section_index,
                    pages_before,
                    pages_after,
                    &snap,
                    rec,
                )
            {
                return false;
            }
            self.finish_paragraph_slot(
                block_idx,
                (local_i, para, &pstate, section_index),
                snap,
                rec,
            );
        }
        true
    }

    /// Records page 0 (or any fresh empty page after an explicit break) and checks convergence.
    /// `numbering` is the numbering from before the resolve of paragraph `block_idx`, or before
    /// table `block_idx`.
    fn record_clean_page_start(
        &self,
        block_idx: usize,
        (section_index, numbering): (usize, &Numbering),
        rec: &mut Recorder<'_>,
    ) -> bool {
        let local_page = self.output.pages.len();
        if local_page < rec.checkpoints.len() {
            return false;
        }
        let ckpt = self.page_start_checkpoint(block_idx, (section_index, numbering), rec);
        self.fill_page_checkpoints(local_page, &ckpt, rec);
        if check_convergence(
            &ckpt,
            local_page,
            ckpt.place(),
            (self.output.notes.numbered(), &self.output.endnotes),
            rec,
        ) {
            return true;
        }
        rec.checkpoints.push(ckpt);
        false
    }

    /// The checkpoint of the page that starts now with body block `block_idx` of section
    /// `section_index`, whose list counters there are `numbering`.
    fn page_start_checkpoint(
        &self,
        block_idx: usize,
        (section_index, numbering): (usize, &Numbering),
        rec: &Recorder<'_>,
    ) -> PageCheckpoint {
        let local_page = self.output.pages.len();
        let body_area = self.current_body_area(local_page);
        let body_top = self.body_top_of(local_page);
        let resumable = self.items.is_empty() && self.is_resumable_context();
        PageCheckpoint {
            first_block_idx: block_idx,
            section_index,
            section: self.section,
            previous: self.previous.clone(),
            section_previous: self.section_previous.clone(),
            numbering: numbering.clone(),
            notes_count: self.output.notes.count(),
            endnotes_count: self.output.endnotes.len(),
            flushed_endnotes: self.output.flushed_endnotes,
            after_break: self.after_break,
            new_page_space: self.new_page_space,
            started: self.started,
            section_first_page: rec.page_offset + self.section_first_page,
            section_title_page: self.section_title_page.map(|tp| rec.page_offset + tp),
            number_start: self.number_start,
            line_count: self.output.line_count,
            chapter_number: self.output.chapter_number,
            tables: self.output.tables,
            east_asian_text: self.east_asian_text,
            body_area,
            body_top,
            header_prefix_len: 0,
            first_line_idx: rec.line_offset + self.output.placed.len(),
            resumable,
            table_row: None,
        }
    }

    /// Gives each page before `local_page` that has no checkpoint, because no paragraph starts on
    /// it, a checkpoint that a reflow never resumes from or converges on, so that the checkpoint
    /// of each page stays at the page's index. `next` is the checkpoint of `local_page`.
    fn fill_page_checkpoints(
        &self,
        local_page: usize,
        next: &PageCheckpoint,
        rec: &mut Recorder<'_>,
    ) {
        while rec.checkpoints.len() < local_page {
            let page = rec.checkpoints.len();
            let first_line = self
                .output
                .placed
                .iter()
                .position(|line| line.page == page)
                .unwrap_or(self.output.placed.len());
            rec.checkpoints.push(PageCheckpoint {
                first_line_idx: rec.line_offset + first_line,
                resumable: false,
                ..next.clone()
            });
        }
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
        let body_top = self.body_top_of(pages_after);
        let ckpt = PageCheckpoint {
            first_block_idx: block_idx,
            section_index,
            section: snap.section_before,
            previous: None,
            section_previous: snap.section_previous_before.clone(),
            numbering: snap.numbering_before.clone(),
            notes_count: snap.notes_before,
            endnotes_count: snap.endnotes_before,
            flushed_endnotes: snap.flushed_endnotes_before,
            after_break: true,
            new_page_space: NewPageSpace::Goes,
            started: true,
            section_first_page: rec.page_offset + snap.section_first_page,
            section_title_page: snap.section_title_page.map(|tp| rec.page_offset + tp),
            number_start: snap.number_start,
            line_count: snap.line_count,
            chapter_number: snap.chapter_number,
            tables: snap.tables,
            east_asian_text: self.east_asian_text,
            body_area,
            body_top,
            header_prefix_len: 0,
            first_line_idx: rec.line_offset + snap.lines_start,
            resumable: snap.resumable_context && goes_at_top,
            table_row: None,
        };
        let notes_before_para = self
            .output
            .notes
            .numbered()
            .get(..snap.notes_before)
            .unwrap_or_default();
        let endnotes_before_para = self
            .output
            .endnotes
            .get(..snap.endnotes_before)
            .unwrap_or_default();
        if check_convergence(
            &ckpt,
            pages_after,
            ckpt.place(),
            (notes_before_para, endnotes_before_para),
            rec,
        ) {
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

    /// Context check for fast single-paragraph updates (allows active `page_notes` on the page).
    fn is_fast_context(&self) -> bool {
        self.section.columns.count <= 1
            && self.section.vertical == PageAlign::Top
            && self.balance.is_none()
            && self.squares.is_empty()
            && self.bands.is_empty()
            && self.frame_boxes.is_empty()
            && self.open_frame.is_none()
            && self.table_chain == TableChain::Ends
            && self.behind.is_empty()
            && self.front.is_empty()
    }

    /// The state before a paragraph, whose numbering from before its resolve is `numbering`.
    fn capture_pre_paragraph(&self, numbering: Numbering) -> PreParagraphSnap {
        PreParagraphSnap {
            page: self.output.pages.len(),
            items_start: self.items.len(),
            lines_start: self.output.placed.len(),
            y_start: self.y,
            y_rest_start: self.y_rest,
            y_twips_start: self.y_twips,
            previous_before: self.previous.clone(),
            section_previous_before: self.section_previous.clone(),
            numbering_before: numbering,
            notes_before: self.output.notes.count(),
            endnotes_before: self.output.endnotes.len(),
            flushed_endnotes_before: self.output.flushed_endnotes,
            page_notes_before: self.page_notes.clone(),
            notes_height_before: self.notes_height(),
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

    fn build_slot_notes(
        &self,
        para: &Paragraph,
        section_index: usize,
        snap: &PreParagraphSnap,
        breaks_before_items: bool,
    ) -> (Option<Box<SlotNotesState>>, bool) {
        let notes_after = self.output.notes.count();
        let endnotes_after = self.output.endnotes.len();
        let page_notes_before = if breaks_before_items {
            PageNotes::default()
        } else {
            snap.page_notes_before.clone()
        };
        let involves_notes = !page_notes_before.is_empty()
            || !self.page_notes.is_empty()
            || notes_after != snap.notes_before
            || endnotes_after != snap.endnotes_before
            || (breaks_before_items && !snap.page_notes_before.is_empty());
        if !involves_notes {
            return (None, true);
        }
        let sec_notes = self
            .section_layout(SectionIndex::from_raw(section_index))
            .notes;
        if sec_notes.footnotes.restart == NoteRestart::EachPage
            || sec_notes.endnotes.restart == NoteRestart::EachPage
        {
            return (None, false);
        }
        let min_page = page_notes_before
            .min_note_index()
            .unwrap_or(snap.notes_before);
        let note_base = min_page.min(snap.notes_before.saturating_sub(1));
        if !self.slot_note_refs_in_window(para, note_base, snap.endnotes_before) {
            return (None, false);
        }
        let start_page_notes_height = if breaks_before_items {
            snap.notes_height_before
        } else {
            Length::ZERO
        };
        let state = SlotNotesState {
            page_notes_before,
            page_notes_after: self.page_notes.clone(),
            footnotes_range: snap.notes_before..notes_after,
            endnotes_range: snap.endnotes_before..endnotes_after,
            note_base,
            start_page_notes_height,
        };
        (Some(Box::new(state)), true)
    }

    /// Ensures `para` does not re-reference an earlier footnote or endnote outside the fast-path
    /// seeding window.
    fn slot_note_refs_in_window(
        &self,
        para: &Paragraph,
        note_base: usize,
        endnotes_before: usize,
    ) -> bool {
        for content in para.runs.iter().flat_map(|r| &r.content) {
            match content {
                Content::FootnoteReference(id, _) => {
                    let in_window = self
                        .output
                        .notes
                        .numbered()
                        .get(note_base..)
                        .unwrap_or_default()
                        .iter()
                        .any(|n| n.id == *id);
                    if !in_window {
                        return false;
                    }
                }
                Content::EndnoteReference(id, _) => {
                    let earlier = self
                        .output
                        .endnotes
                        .get(..endnotes_before)
                        .unwrap_or_default()
                        .iter()
                        .any(|n| n.id == *id);
                    if earlier {
                        return false;
                    }
                }
                _ => {}
            }
        }
        true
    }

    fn finish_paragraph_slot(
        &self,
        block_idx: usize,
        (local_i, para, pstate, section_index): (usize, &Paragraph, &ParagraphChunkState, usize),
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
        let breaks_before_items = !moved_wholly
            && page_after == snap.page + 1
            && has_leading_page_break_only(para)
            && !para_lines.is_empty()
            && para_lines.iter().any(|l| l.page == page_after);
        if breaks_before_items && rec.checkpoints.len() <= page_after {
            let first_on_page = para_lines
                .iter()
                .position(|l| l.page == page_after)
                .map_or(lines_end, |rel| snap.lines_start + rel);
            self.record_break_page_checkpoint(
                block_idx,
                (section_index, page_after, first_on_page),
                &snap,
                rec,
            );
        }
        let (start_local_page, slot_local_page, items_start, y_start, at_page_top) = if moved_wholly
        {
            (page_after, page_after, 0, self.page_top(page_after), true)
        } else if breaks_before_items {
            (snap.page, page_after, 0, snap.y_start, false)
        } else {
            (
                snap.page,
                snap.page,
                snap.items_start,
                snap.y_start,
                snap.items_start == 0 && snap.y_start == self.page_top(snap.page),
            )
        };
        let flat_range = self.items.flat_plain_range(items_start..items_end);
        let (slot_notes, notes_ok) =
            self.build_slot_notes(para, section_index, &snap, breaks_before_items);
        let fast_eligible = self.compute_fast_eligible(
            (para, local_i, pstate, rec.has_bookmark_refs),
            (same_page, moved_wholly, breaks_before_items, at_page_top),
            (
                flat_range.is_some(),
                notes_ok,
                snap.previous_before.as_ref(),
            ),
        );
        let numbering = self.slot_numbering(para, local_i, pstate, &snap.numbering_before);
        let fallback_top = if breaks_before_items {
            self.page_top(page_after)
        } else {
            y_start
        };
        let (visual_top, visual_bottom) =
            lines_vertical_bounds_on_page(para_lines, slot_local_page, fallback_top, self.y);
        let lines_start = snap.lines_start;
        let before = build_before_state(moved_wholly, y_start, snap);
        let after = self.capture_after_state();
        let placement = SlotPlacement {
            at_page_top,
            breaks_before_items,
            page_break_before: pstate
                .resolved_at(local_i)
                .is_some_and(|r| r.props.flags().page_break_before),
        };
        let slot = ParagraphSlot {
            block_idx,
            start_page: rec.page_offset + start_local_page,
            page: rec.page_offset + slot_local_page,
            placement,
            before,
            after,
            numbering,
            notes: slot_notes,
            items_range: flat_range.unwrap_or(items_start..items_end),
            lines_range: (rec.line_offset + lines_start)..(rec.line_offset + lines_end),
            visual_top,
            visual_bottom,
            fast_eligible,
        };
        rec.slots.put(block_idx, slot);
    }

    fn slot_numbering(
        &self,
        para: &Paragraph,
        local_i: usize,
        pstate: &ParagraphChunkState,
        numbering_before: &Numbering,
    ) -> Option<Box<(Numbering, Numbering)>> {
        let numbering_after = pstate.numbering_after(local_i, &self.numbering);
        let needs = pstate.has_label(local_i)
            || para.props.numbering.is_some()
            || !numbering_before.counters_eq(numbering_after);
        needs.then(|| Box::new((numbering_before.clone(), numbering_after.clone())))
    }

    fn capture_after_state(&self) -> SlotFlowState {
        SlotFlowState {
            y: self.y,
            y_rest: self.y_rest,
            y_twips: self.y_twips,
            previous: self.previous.clone(),
            after_break: self.after_break,
            new_page_space: self.new_page_space,
            started: self.started,
        }
    }

    /// Records a non-resumable page checkpoint for the destination page of a leading-page-break
    /// paragraph so fast-path updates on the document's final page still find its page geometry.
    fn record_break_page_checkpoint(
        &self,
        block_idx: usize,
        (section_index, page_after, first_on_page): (usize, usize, usize),
        snap: &PreParagraphSnap,
        rec: &mut Recorder<'_>,
    ) {
        let ckpt = PageCheckpoint {
            first_block_idx: block_idx,
            section_index,
            section: self.section,
            previous: None,
            section_previous: self.section_previous.clone(),
            numbering: snap.numbering_before.clone(),
            notes_count: snap.notes_before,
            endnotes_count: snap.endnotes_before,
            flushed_endnotes: snap.flushed_endnotes_before,
            after_break: true,
            new_page_space: NewPageSpace::Goes,
            started: true,
            section_first_page: rec.page_offset + self.section_first_page,
            section_title_page: self.section_title_page.map(|tp| rec.page_offset + tp),
            number_start: self.number_start,
            line_count: snap.line_count,
            chapter_number: snap.chapter_number,
            tables: snap.tables,
            east_asian_text: self.east_asian_text,
            body_area: self.current_body_area(page_after),
            body_top: self.body_top_of(page_after),
            header_prefix_len: 0,
            first_line_idx: rec.line_offset + first_on_page,
            resumable: false,
            table_row: None,
        };
        self.fill_page_checkpoints(page_after, &ckpt, rec);
        rec.checkpoints.push(ckpt);
    }

    fn compute_fast_eligible(
        &self,
        (para, local_i, pstate, has_bookmark_refs): (&Paragraph, usize, &ParagraphChunkState, bool),
        (same_page, moved_wholly, breaks_before_items, at_page_top): (bool, bool, bool, bool),
        (flat_ok, notes_ok, previous_before): (bool, bool, Option<&Previous>),
    ) -> bool {
        let Some(resolved) = pstate.resolved_at(local_i) else {
            return false;
        };
        let goes_at_top = previous_before.is_none_or(|p| p.next_space == NewPageSpace::Goes);
        let page_ok = same_page || (moved_wholly && goes_at_top) || breaks_before_items;
        let break_ok = breaks_before_items || !para_has_page_break(para);
        page_ok
            && break_ok
            && flat_ok
            && notes_ok
            && !pstate.is_joined(local_i)
            && is_fast_paragraph(para, resolved, at_page_top, has_bookmark_refs)
            && self.is_fast_context()
            && self.held_borders == HeldBorders::NONE
            && previous_before.is_none_or(|p| !p.kept && !p.has_fill())
            && self
                .previous
                .as_ref()
                .is_none_or(|p| !p.kept && !p.has_fill())
    }
}

fn build_before_state(
    moved_wholly: bool,
    y_start: Length,
    snap: PreParagraphSnap,
) -> SlotFlowState {
    if moved_wholly {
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
    }
}

fn check_convergence(
    ckpt: &PageCheckpoint,
    local_page: usize,
    place: FlowPlace,
    live_notes: (&[NumberedNote], &[NumberedNote]),
    rec: &mut Recorder<'_>,
) -> bool {
    let Some(conv) = &rec.convergence else {
        return false;
    };
    if local_page == 0 {
        return false;
    }
    let waits = conv
        .waiting_blocks
        .iter()
        .any(|places| places.contains(&place));
    if place <= conv.last_dirty || waits {
        return pause_at(ckpt, local_page, place, live_notes, rec);
    }
    let start_counts = rec.start_notes_counts;
    let Some(old_page) = conv.old_checkpoints.iter().position(|old| {
        old.matches_boundary(
            ckpt,
            conv.block_delta,
            live_notes,
            conv.old_notes,
            start_counts,
        )
    }) else {
        return pause_at(ckpt, local_page, place, live_notes, rec);
    };
    rec.converged = Some((old_page, place));
    true
}

/// Pauses the reflow at the page that `ckpt` starts, a page past the reflow's last page to lay
/// out which starts cleanly at `place`, after the spliced blocks, when the notes numbered so far
/// are those of the cached notes and a cached page from the reflow's first on starts cleanly at
/// or after the same place and after the spliced blocks: the cached pages from that page on stay
/// in place, and the paragraphs before it wait for a later reflow from `ckpt`.
/// So every paragraph that waits has the lines of an earlier layout, whose text the text map
/// keeps for it. The cached pages kept may hold blocks whose layout changed, through the last
/// dirty block; they wait too, and the later reflows converge only after that block.
fn pause_at(
    ckpt: &PageCheckpoint,
    local_page: usize,
    place: FlowPlace,
    live_notes: (&[NumberedNote], &[NumberedNote]),
    rec: &mut Recorder<'_>,
) -> bool {
    let Some(conv) = &rec.convergence else {
        return false;
    };
    let past_last_page = conv
        .pause_after_page
        .is_some_and(|last| rec.page_offset + local_page > last);
    if !past_last_page || rec.no_kept_tail || !ckpt.resumable || place <= conv.last_spliced {
        return false;
    }
    let start = rec.start_notes_counts;
    let notes_kept = notes_tail_matches(
        live_notes.0,
        &conv.old_notes.footnotes,
        start.0,
        ckpt.notes_count,
    ) && notes_tail_matches(
        live_notes.1,
        &conv.old_notes.endnotes,
        start.1,
        ckpt.endnotes_count,
    );
    if !notes_kept {
        return false;
    }
    let kept = conv
        .old_checkpoints
        .iter()
        .enumerate()
        .skip(conv.start_page)
        .map(|(page, old)| (page, old.resumable, old.place().shifted(conv.block_delta)))
        .find(|&(_, resumable, first)| resumable && first >= place && first > conv.last_spliced);
    let Some((old_page, _, first_place)) = kept else {
        rec.no_kept_tail = true;
        return false;
    };
    rec.converged = Some((old_page, first_place));
    rec.paused = Some(ckpt.clone());
    true
}

fn lines_vertical_bounds_on_page(
    lines: &[PlacedLine],
    page: usize,
    fallback_top: Length,
    fallback_bottom: Length,
) -> (Length, Length) {
    let mut bounds: Option<(Length, Length)> = None;
    for line in lines.iter().filter(|line| line.page == page) {
        let top = line.top;
        let bottom = line.top + line.height;
        bounds = Some(match bounds {
            Some((cur_top, cur_bottom)) => (cur_top.min(top), cur_bottom.max(bottom)),
            None => (top, bottom),
        });
    }
    match bounds {
        Some((top, bottom)) => (top.min(fallback_top), bottom.max(fallback_bottom)),
        None => (fallback_top, fallback_bottom),
    }
}

fn apply_page_prefixes(
    slots: &mut [Option<ParagraphSlot>],
    checkpoints: &mut [PageCheckpoint],
    (header_prefixes, body_prefixes): (&[usize], &[usize]),
    final_pages: &[Page],
) {
    for (idx, ckpt) in checkpoints.iter_mut().enumerate() {
        ckpt.header_prefix_len = header_prefixes.get(idx).copied().unwrap_or(0);
    }
    for slot in slots.iter_mut().flatten() {
        let Some(h_prefix) = header_prefixes.get(slot.page).copied() else {
            slot.fast_eligible = false;
            continue;
        };
        let Some(b_prefix) = body_prefixes.get(slot.page).copied() else {
            slot.fast_eligible = false;
            continue;
        };
        let prefix = h_prefix + b_prefix;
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
    touched: Vec<(usize, ParagraphSlot)>,
    start_page: usize,
    (header_prefixes, body_prefixes): (&[usize], &[usize]),
    stamped_pages: &[Page],
) -> Vec<(usize, Option<ParagraphSlot>)> {
    touched
        .into_iter()
        .map(|(idx, mut slot)| {
            let local_p = slot.page.saturating_sub(start_page);
            let prefix = header_prefixes.get(local_p).copied().unwrap_or(0)
                + body_prefixes.get(local_p).copied().unwrap_or(0);
            let end = slot.items_range.end + prefix;
            let page_len = stamped_pages.get(local_p).map_or(0, |p| p.items().len());
            if end <= page_len {
                slot.items_range = (slot.items_range.start + prefix)..end;
            } else {
                slot.fast_eligible = false;
            }
            (idx, Some(slot))
        })
        .collect()
}
