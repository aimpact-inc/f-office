//! Per-paragraph placement slots, per-page layout checkpoints, fast single-paragraph relayout,
//! and early-stopping checkpoint reflow for interactive editing.

use std::ops::{Add, Neg, Range, RangeInclusive};
use std::rc::Rc;

use f_office_paint::{Item, Page};
use f_office_units::Length;

use crate::body::{Block, Body, Content, LineNumberRestart, PageAlign, Paragraph, Section};
use crate::lines::{Line, Piece, Placed};
use crate::note_setup::NoteRestart;
use crate::numbering::{ListCounters, Numbering};
use crate::props::{EastAsianScript, LineSpacing, ParaProps};
use crate::table::{Cell, Table};
use crate::text::{FaceIndex, Glyph};

use super::cursor::{BodyObserver, Budget, LayoutCursor};
use super::edit_route::{CheckpointDisabled, ContentKind, FastPathBailout, ReflowReason};
use super::line::height::REST_PARTS;
use super::line::{LinePlace, first_text_place};
use super::notes::{NoteNumbers, NumberedNote, PageNotes};
use super::output::BodyArea;
use super::page_items::BodyPlaces;
use super::paragraph::{HeldBorders, NewPageSpace, ParagraphChunkState, Previous};
use super::sections::SectionIndex;
use super::shift_list::{Moved, Shift, ShiftList};
use super::table::{CellAlone, CellItems, CellSlot, RowStart};
use super::{
    BodyEastAsian, BodyTop, HeaderStyles, Layout, LineStory, Pass, PlacedLine, Resolved, Rest,
    StoryPart, TableChain, TwipsRest,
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
    /// The count of the section's numbered lines that the paragraph's first line goes on from,
    /// where it enters; where it leaves, the count after its last line.
    line_count: i64,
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

/// Starting vertical cursor state entering one page slice of a plain multi-page paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PageCursor {
    y: Length,
    y_rest: i64,
    y_twips: Option<TwipsRest>,
    own_space_before: Length,
    first_space_before: Length,
    after_break: bool,
    started: bool,
}

/// Cached per-page placement for one page spanned by a plain multi-page paragraph.
#[derive(Clone, Debug)]
struct MultiPageSpan {
    /// Exact item index range inside `pages[page].items()` (including header/page-color prefix).
    items_range: Range<usize>,
    /// Exact line index range inside `TextMap` body lines.
    lines_range: Range<usize>,
    /// Visual vertical span of this paragraph on this page (for dirty-strip rasterization).
    visual_top: Length,
    visual_bottom: Length,
    /// Exact body top (with twips rest) and bottom of this page.
    body_top: BodyTop,
    body_bottom: Length,
    /// Cursor state entering this page's first line of the paragraph.
    entry: PageCursor,
    /// Index of this page's first line within the paragraph (`0` on the first page).
    first_line: usize,
    /// `(page_from, part_from)` text-piece origin used when drawing this page (`(0, 0)` on the
    /// first page, `(first_text_place, first_text_place)` on continuation pages).
    text_from: (u32, u32),
    /// Prepared lines belonging to this page (exact equality skips redrawing unchanged pages).
    lines: Vec<Line>,
    /// First prepared line of the following page (if any), since `written_end_spaces` reads `next`.
    next_line: Option<Line>,
}

/// Cached multi-page placement state for a plain single-column body paragraph spanning multiple pages.
#[derive(Clone, Debug)]
pub(crate) struct MultiPageSlot {
    props: ParaProps,
    para_mark_face: Option<FaceIndex>,
    run_script: Option<EastAsianScript>,
    total_lines: usize,
    spans: Vec<MultiPageSpan>,
}

/// Cached placement record for one body paragraph, enabling same-height fast-path splicing.
#[derive(Clone, Debug)]
pub(crate) struct ParagraphSlot {
    /// Zero-based page index where the paragraph starts (equals `page` unless `breaks_before_items`
    /// or `multipage.is_some()`).
    pub(crate) start_page: usize,
    /// Zero-based page index where this paragraph's drawn items end.
    pub(crate) page: usize,
    /// Page-top and page-break placement flags.
    placement: SlotPlacement,
    /// The index of the section that holds the paragraph.
    section_index: usize,
    /// Flow cursor state entering and leaving this paragraph.
    before: SlotFlowState,
    after: SlotFlowState,
    /// List counters entering and leaving this paragraph when it carries a list label or
    /// mutates counters. A layout that goes on from the slot takes its list definitions from
    /// its own context.
    numbering: Option<Box<(ListCounters, ListCounters)>>,
    /// Footnote/endnote state when the paragraph or its page involves notes.
    notes: Option<Box<SlotNotesState>>,
    /// Per-page spans when this paragraph spans multiple pages and qualifies for per-page fast
    /// updates; `None` for single-page paragraphs or ineligible multi-page paragraphs.
    multipage: Option<Box<MultiPageSlot>>,
    /// Exact item index range inside `pages[page].items()` (including header/page-color prefix).
    pub(crate) items_range: Range<usize>,
    /// Exact line index range inside `TextMap` body lines.
    pub(crate) lines_range: Range<usize>,
    /// Visual vertical span of this paragraph on `page` (for dirty-strip rasterization).
    pub(crate) visual_top: Length,
    pub(crate) visual_bottom: Length,
    /// Why this paragraph does not qualify for the zero-repagination fast path; `None` when it
    /// does.
    pub(crate) fast_bailout: Option<FastPathBailout>,
    /// The paragraph's settings that decide where its lines and those of a chain of kept blocks
    /// break across pages, which a layout of it alone must keep; `None` when the layout did
    /// not resolve the paragraph's properties, so that it lays out alone never.
    keeps: Option<PageKeeps>,
}

impl ParagraphSlot {
    /// Whether the paragraph is kept with the next block (`w:keepNext`); `None` when the layout
    /// did not resolve its properties.
    #[must_use]
    pub(crate) fn kept_with_next(&self) -> Option<bool> {
        self.keeps.map(|keeps| keeps.keep_next)
    }

    /// Whether this slot caches per-page spans for a multi-page single-paragraph fast path.
    #[must_use]
    pub(crate) const fn has_multipage(&self) -> bool {
        self.multipage.is_some()
    }

    /// Item range, line range, and visual vertical bounds of cached multi-page span `span_index`.
    #[must_use]
    pub(crate) fn multipage_span_bounds(
        &self,
        span_index: usize,
    ) -> Option<(Range<usize>, Range<usize>, Length, Length)> {
        let span = self.multipage.as_ref()?.spans.get(span_index)?;
        Some((
            span.items_range.clone(),
            span.lines_range.clone(),
            span.visual_top,
            span.visual_bottom,
        ))
    }

    /// End of this multi-page paragraph's item range on its final page (`slot.page`).
    #[must_use]
    pub(crate) fn multipage_last_items_end(&self) -> Option<usize> {
        self.multipage
            .as_ref()?
            .spans
            .last()
            .map(|span| span.items_range.end)
    }

    /// Shifts this multi-page slot's first-page item range when an earlier block on `start_page`
    /// changes item count.
    pub(crate) fn shift_multipage_first_items(&mut self, items_delta: isize) {
        if let Some(mp) = &mut self.multipage
            && let Some(first) = mp.spans.first_mut()
        {
            first.items_range = first.items_range.start.saturating_add_signed(items_delta)
                ..first.items_range.end.saturating_add_signed(items_delta);
        }
    }

    /// Applies one spliced multi-page patch to this slot's cached spans, shifting later spans'
    /// `lines_range` by `lines_delta`.
    pub(crate) fn apply_multipage_patch(
        &mut self,
        patch: FastPagePatchMeta,
        new_items_len: usize,
        new_lines_len: usize,
        lines_delta: isize,
    ) {
        let Some(mp) = &mut self.multipage else {
            return;
        };
        if let Some(span) = mp.spans.get_mut(patch.span_index) {
            span.items_range = span.items_range.start..(span.items_range.start + new_items_len);
            span.lines_range = span.lines_range.start..(span.lines_range.start + new_lines_len);
            span.visual_top = patch.visual_top;
            span.visual_bottom = patch.visual_bottom;
            span.entry = patch.entry;
            span.first_line = patch.first_line;
            span.text_from = patch.text_from;
            span.lines = patch.prepared;
            span.next_line = patch.next_line;
        }
        if lines_delta != 0 {
            for later in mp.spans.iter_mut().skip(patch.span_index + 1) {
                later.lines_range = later.lines_range.start.saturating_add_signed(lines_delta)
                    ..later.lines_range.end.saturating_add_signed(lines_delta);
            }
        }
        if let Some(last) = mp.spans.last() {
            self.items_range = last.items_range.clone();
        }
    }

    /// Updates this multi-page slot's total prepared line count (when the final page is no longer
    /// deferred) and full body `lines_range` after all patches have been applied.
    pub(crate) fn finish_multipage_patches(
        &mut self,
        total_lines: usize,
        total_lines_delta: isize,
        complete: bool,
    ) {
        if complete && let Some(mp) = &mut self.multipage {
            mp.total_lines = total_lines;
        }
        self.lines_range = self.lines_range.start
            ..self
                .lines_range
                .end
                .saturating_add_signed(total_lines_delta);
    }
}

/// A move of the places of a paragraph slot after an edit before it: of its pages and of its
/// text map lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SlotMove {
    /// The pages that the slot's pages move by.
    pub(crate) pages: isize,
    /// The text map lines that the slot's lines move by.
    pub(crate) lines: isize,
}

impl Add for SlotMove {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            pages: self.pages.wrapping_add(other.pages),
            lines: self.lines.wrapping_add(other.lines),
        }
    }
}

impl Neg for SlotMove {
    type Output = Self;

    fn neg(self) -> Self {
        Self {
            pages: self.pages.wrapping_neg(),
            lines: self.lines.wrapping_neg(),
        }
    }
}

impl Shift for ParagraphSlot {
    type Delta = SlotMove;

    fn shift(&mut self, delta: SlotMove) {
        self.start_page = self.start_page.wrapping_add_signed(delta.pages);
        self.page = self.page.wrapping_add_signed(delta.pages);
        self.lines_range = self.lines_range.start.wrapping_add_signed(delta.lines)
            ..self.lines_range.end.wrapping_add_signed(delta.lines);
        if let Some(mp) = &mut self.multipage {
            for span in &mut mp.spans {
                span.lines_range = span.lines_range.start.wrapping_add_signed(delta.lines)
                    ..span.lines_range.end.wrapping_add_signed(delta.lines);
            }
        }
    }
}

impl Moved<'_, ParagraphSlot> {
    /// The page where the paragraph starts.
    pub(crate) fn start_page(self) -> usize {
        self.stored()
            .start_page
            .wrapping_add_signed(self.by().pages)
    }
}

/// The settings of a paragraph that decide where its lines break across pages, and where the
/// chain of kept blocks that it belongs to breaks: whether it is kept with the next block
/// (`w:keepNext`), keeps its lines together (`w:keepLines`), and leaves no lone line at a page's
/// foot or top (`w:widowControl`). Where a chain or the paragraph breaks also depends on the
/// boxes of its lines, so a layout of the paragraph alone stands for the layout of the body only
/// when it keeps these settings and gives its lines the boxes that they had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PageKeeps {
    keep_next: bool,
    keep_lines: bool,
    widow_control: bool,
}

impl PageKeeps {
    /// The settings of the paragraph whose resolved properties are `props`.
    fn of(props: &crate::props::ParaProps) -> Self {
        let flags = props.flags();
        Self {
            keep_next: flags.keep_next,
            keep_lines: flags.keep_lines,
            widow_control: flags.widow_control,
        }
    }
}

/// Whether a layout resumes from the page of a checkpoint, converges with it or pauses at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resume {
    /// A layout resumes from the page, converges with it and pauses at it.
    Here,
    /// A layout converges with the page and pauses at it, and a layout of an edit after the
    /// chain of kept blocks that starts the page resumes from it, but not one of an edit of the
    /// chain: the page starts with a paragraph kept with the next block that the page before
    /// moved here whole, because the chain, or the paragraph itself, did not fit there, so the
    /// page before decided its place from the lines of the chain.
    AfterMovedChain,
    /// No layout resumes from the page, converges with it or pauses at it.
    Never,
}

impl Resume {
    /// How a layout resumes from a page whose state allows a resume when `resumable`, and that
    /// starts with a kept paragraph that the page before moved there when `moved_kept`.
    const fn of(resumable: bool, moved_kept: bool) -> Self {
        match (resumable, moved_kept) {
            (false, _) => Self::Never,
            (true, false) => Self::Here,
            (true, true) => Self::AfterMovedChain,
        }
    }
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
    /// The list counters at the start of the page. A layout that goes on from the checkpoint
    /// takes its list definitions from its own context.
    counters: ListCounters,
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
    /// Where the body starts on the pages of each kind of the section (its first page, an even
    /// page and any other page), as the layout holds them when this page starts: a layout that
    /// goes on from this page starts the body of its later pages there.
    tops: [BodyTop; 3],
    /// Where the body ends on the pages of each kind of the section, as `tops` says.
    bottoms: [Length; 3],
    /// Number of items prepended ahead of body items (page color + header/footer items).
    header_prefix_len: usize,
    /// First body line index in `TextMap` belonging to this page.
    pub(crate) first_line_idx: usize,
    /// Whether a layout resumes from the page, converges with it or pauses at it.
    pub(crate) resume: Resume,
    /// For a page that starts between two rows of the table `first_block_idx`, what the layout
    /// of its rows holds there (**row checkpoint**).
    pub(crate) table_row: Option<Box<RowStart>>,
    /// The **cell slots** of the cells that the rows of the page hold whole, which the
    /// layout of the page after its start noted, with their body blocks and line records
    /// counted from the page's.
    cells: Rc<Vec<PageCell>>,
}

/// A **cell slot** of a page: the body block of its table, counted from the page's first block,
/// and the slot, whose line records count from the page's first line.
#[derive(Clone, Debug)]
struct PageCell {
    block: isize,
    slot: CellSlot,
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

    /// Whether a layout resumes from the page, converges with it or pauses at it.
    #[must_use]
    pub(crate) fn resumable(&self) -> bool {
        self.resume != Resume::Never
    }

    /// Whether the page starts with a row of a chain of kept rows, whose place the page before
    /// decided: the chain moved there from a kept row, or a chain from above holds the row.
    #[must_use]
    pub(crate) fn starts_in_kept_rows(&self) -> bool {
        self.table_row
            .as_ref()
            .is_some_and(|start| start.in_kept_chain())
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
        crate::work::count(crate::work::Counter::CheckpointsInspected, 1);
        let base_match = self.resumable()
            && live.resume == self.resume
            && live.first_block_idx == self.first_block_idx.saturating_add_signed(block_delta)
            && live.section_index == self.section_index
            && live.section == self.section
            && live.previous == self.previous
            && live.section_previous == self.section_previous
            && live.counters == self.counters
            && live.after_break == self.after_break
            && live.new_page_space == self.new_page_space
            && live.started == self.started
            && live.body_area == self.body_area
            && live.tops == self.tops
            && live.bottoms == self.bottoms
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

/// A move of the places of a page checkpoint after an edit before its page: of its first block,
/// of its first text map line and of the first page of its section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CheckpointMove {
    /// The body blocks that the first block moves by.
    pub(crate) blocks: isize,
    /// The text map lines that the first line moves by.
    pub(crate) lines: isize,
    /// The pages that the first page of the section moves by.
    pub(crate) section_pages: isize,
}

impl Add for CheckpointMove {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            blocks: self.blocks.wrapping_add(other.blocks),
            lines: self.lines.wrapping_add(other.lines),
            section_pages: self.section_pages.wrapping_add(other.section_pages),
        }
    }
}

impl Neg for CheckpointMove {
    type Output = Self;

    fn neg(self) -> Self {
        Self {
            blocks: self.blocks.wrapping_neg(),
            lines: self.lines.wrapping_neg(),
            section_pages: self.section_pages.wrapping_neg(),
        }
    }
}

impl Shift for PageCheckpoint {
    type Delta = CheckpointMove;

    fn shift(&mut self, delta: CheckpointMove) {
        self.first_block_idx = self.first_block_idx.wrapping_add_signed(delta.blocks);
        self.first_line_idx = self.first_line_idx.wrapping_add_signed(delta.lines);
        self.section_first_page = self
            .section_first_page
            .wrapping_add_signed(delta.section_pages);
        self.section_title_page = self
            .section_title_page
            .map(|page| page.wrapping_add_signed(delta.section_pages));
    }
}

impl PageCheckpoint {
    /// Moves the checkpoint's first block and first text map line by `delta`, and the pages of
    /// its section by `delta` only when the section starts at or after page `stop`, the first
    /// page of a layout that the move follows. The section's title page is its first page or
    /// none, so the one test moves both.
    pub(crate) fn shift_after(&mut self, stop: usize, delta: CheckpointMove) {
        let section_pages = if self.section_first_page >= stop {
            delta.section_pages
        } else {
            0
        };
        self.shift(CheckpointMove {
            section_pages,
            ..delta
        });
    }

    /// Moves the places of the cell slots of the page, after the page's items from place
    /// `items_from` on moved by `items_delta` and its text map lines from line `lines_from` on
    /// by `lines_delta`: the items and the line records of each cell slot that stand at or
    /// after those places.
    pub(crate) fn shift_cells_after(
        &mut self,
        (items_from, items_delta): (usize, isize),
        (lines_from, lines_delta): (usize, isize),
    ) {
        let lines_from = lines_from.saturating_sub(self.first_line_idx);
        let moves = |noted: &PageCell| {
            let items = (items_delta != 0)
                && (noted.slot.items.places()).is_some_and(|places| places.start >= items_from);
            let lines = lines_delta != 0 && noted.slot.lines.start >= lines_from;
            items || lines
        };
        if !self.cells.iter().any(moves) {
            return;
        }
        for noted in Rc::make_mut(&mut self.cells) {
            let slot = &mut noted.slot;
            if (slot.items.places()).is_some_and(|places| places.start >= items_from) {
                slot.items = slot.items.moved(items_delta);
            }
            if slot.lines.start >= lines_from {
                slot.lines = slot.lines.start.saturating_add_signed(lines_delta)
                    ..slot.lines.end.saturating_add_signed(lines_delta);
            }
        }
    }

    /// Puts the places `items` and the line records `lines` in the cell slot of cell `cell` of
    /// row `row` of the table of body block `block`, after a layout of that cell alone took its
    /// place on the page.
    pub(crate) fn put_cell(
        &mut self,
        block: usize,
        (row, cell): (usize, usize),
        (items, lines): (CellItems, Range<usize>),
    ) {
        let first_block = self.first_block_idx;
        let first_line = self.first_line_idx;
        let cells = Rc::make_mut(&mut self.cells);
        let noted = cells.iter_mut().find(|noted| {
            first_block.checked_add_signed(noted.block) == Some(block)
                && noted.slot.row() == row
                && noted.slot.cell() == cell
        });
        if let Some(noted) = noted {
            noted.slot.items = items;
            noted.slot.lines =
                lines.start.saturating_sub(first_line)..lines.end.saturating_sub(first_line);
        }
    }
}

impl Moved<'_, PageCheckpoint> {
    /// The cell slot of cell `cell` of row `row` of the table of body block `block`, when the
    /// page holds it, with its line records among the text map's.
    pub(crate) fn cell_slot(self, block: usize, (row, cell): (usize, usize)) -> Option<CellSlot> {
        let first_block = self.first_block_idx();
        let first_line = self.first_line_idx();
        let found = self.stored().cells.iter().find(|noted| {
            first_block.checked_add_signed(noted.block) == Some(block)
                && noted.slot.row() == row
                && noted.slot.cell() == cell
        })?;
        let mut slot = found.slot.clone();
        slot.lines = first_line + slot.lines.start..first_line + slot.lines.end;
        Some(slot)
    }

    /// The first body block that starts on the page.
    pub(crate) fn first_block_idx(self) -> usize {
        self.stored()
            .first_block_idx
            .wrapping_add_signed(self.by().blocks)
    }

    /// The first text map line of the page's body.
    pub(crate) fn first_line_idx(self) -> usize {
        self.stored()
            .first_line_idx
            .wrapping_add_signed(self.by().lines)
    }

    /// The first page of the page's section.
    pub(crate) fn section_first_page(self) -> usize {
        self.stored()
            .section_first_page
            .wrapping_add_signed(self.by().section_pages)
    }

    /// Where the page starts in the flow of the body.
    pub(crate) fn place(self) -> FlowPlace {
        self.stored().place().shifted(self.by().blocks)
    }

    /// Whether a layout of an edit whose first changed place is `first_dirty` may start at the
    /// page. It may not when no layout resumes from the page, when the page starts with a row of
    /// a chain of kept rows, or when the page starts with a chain of kept blocks that the page
    /// before moved there and the edit changes a block of that chain, whose last block
    /// `chain_end` gives from its first, `None` when the layout does not know it: the page
    /// before decided the place of such a chain from the lines of its blocks.
    pub(crate) fn starts_layout_of(
        self,
        first_dirty: FlowPlace,
        chain_end: impl FnOnce(usize) -> Option<usize>,
    ) -> bool {
        match self.stored().resume {
            Resume::Never => false,
            Resume::Here => !self.stored().starts_in_kept_rows(),
            Resume::AfterMovedChain => {
                chain_end(self.first_block_idx()).is_some_and(|end| first_dirty.block > end)
            }
        }
    }

    /// Whether a newly laid-out page boundary `live` matches the page, as
    /// [`PageCheckpoint::matches_boundary`] says, after `block_delta` blocks that the edit added
    /// before it.
    pub(super) fn matches_boundary(
        self,
        live: &PageCheckpoint,
        block_delta: isize,
        notes: (&[NumberedNote], &[NumberedNote]),
        old_notes: &RecordedNotes,
        start_counts: (usize, usize),
    ) -> bool {
        self.stored().matches_boundary(
            live,
            block_delta.wrapping_add(self.by().blocks),
            notes,
            old_notes,
            start_counts,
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
    /// Why the pass's checkpoints cannot start a reflow; empty when they can.
    pub(crate) checkpoint_disabled: CheckpointDisabled,
}

/// Output of a fast single-paragraph relayout when height and cursor state match.
pub(crate) struct FastParagraphResult {
    pub(crate) items: Vec<Item>,
    pub(crate) lines: Vec<PlacedLine>,
    pub(crate) visual_top: Length,
    pub(crate) visual_bottom: Length,
}

/// Slot-update metadata for one page changed by a multi-page single-paragraph fast update.
pub(crate) struct FastPagePatchMeta {
    pub(crate) span_index: usize,
    pub(crate) visual_top: Length,
    pub(crate) visual_bottom: Length,
    entry: PageCursor,
    first_line: usize,
    text_from: (u32, u32),
    prepared: Vec<Line>,
    next_line: Option<Line>,
}

/// One page changed by a multi-page single-paragraph fast update.
pub(crate) struct FastPagePatch {
    pub(crate) span_index: usize,
    pub(crate) page: usize,
    pub(crate) items: Vec<Item>,
    pub(crate) lines: Vec<PlacedLine>,
    pub(crate) meta: FastPagePatchMeta,
}

/// Output of a fast multi-page single-paragraph relayout when page count and ending cursor match.
pub(crate) struct FastMultiPageResult {
    pub(crate) patches: Vec<FastPagePatch>,
    pub(crate) total_lines: usize,
    /// First global page index of a changed page skipped past `pause_after_page`, if any.
    pub(crate) deferred_first_page: Option<usize>,
}

/// Output of a checkpoint-resumed reflow pass, optionally stopping early upon convergence.
pub(crate) struct ReflowResult {
    /// Reflowed pages starting at `start_page`, with headers/footers and page color stamped.
    pub(crate) pages: Vec<Page>,
    /// Body placed lines produced during the reflowed span (global page indices already set).
    pub(crate) lines: Vec<PlacedLine>,
    /// The lines of the headers and footers of the reflowed pages, in the order of their pages
    /// (global page indices already set).
    pub(crate) header_footer_lines: Vec<PlacedLine>,
    /// Slots recorded for blocks touched during the reflowed span.
    pub(crate) slots: Vec<(usize, Option<ParagraphSlot>)>,
    /// Checkpoints recorded for the reflowed pages (starting at `start_page`).
    pub(crate) checkpoints: Vec<PageCheckpoint>,
    /// Cached old page index where the downstream page boundary converged, if early stop fired.
    pub(crate) converged_old_page: Option<usize>,
    /// Where the converged old page starts in the flow (in the new block numbering).
    pub(crate) converged_place: Option<FlowPlace>,
    /// When the reflow ran to the end of the body without converging, how many of its `lines`
    /// it placed before it ended the body's flow (`Layout::end_body`).
    pub(crate) ended_from: Option<usize>,
    /// Updated document-wide footnote/endnote tables when the reflow ran to the end of the body.
    pub(crate) recorded_notes: Option<RecordedNotes>,
    /// When the reflow paused past [`ConvergenceTarget::pause_after_page`], the checkpoint of the
    /// page at which it paused, from which a later reflow resumes. `converged_old_page` then names
    /// the cached page after which the old pages stay, and `converged_place` where it starts.
    pub(crate) paused: Option<PageCheckpoint>,
    /// What the reflow found on its pages that a pass after it would show, which a reflow does
    /// not lay out: the wraps of drawings placed from a page or its margins, and the drawings
    /// anchored after their page. Empty when it found neither.
    pub(crate) needs_pass: CheckpointDisabled,
}

/// Internal pre-block snapshot captured before stepping one body paragraph.
struct PreParagraphSnap {
    page: usize,
    items_start: usize,
    items_flat_start: Option<usize>,
    context_ok: bool,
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
}

/// Where a reflow of the body starts (**reflow start**): at the checkpoint of a page of the
/// cached layout, or at the start of the body with the state of a layout from scratch, as after
/// a change of the sections, whose geometry every page checkpoint holds.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ReflowStart<'a> {
    /// The checkpoint of a page of the cached layout.
    Checkpoint(&'a PageCheckpoint),
    /// The start of the body, on its first page.
    BodyStart,
}

impl ReflowStart<'_> {
    /// The first body block that the reflow lays out.
    pub(crate) const fn first_block(self) -> usize {
        match self {
            Self::Checkpoint(ckpt) => ckpt.first_block_idx,
            Self::BodyStart => 0,
        }
    }

    /// The first body line of the text map that the reflow lays out again.
    pub(crate) const fn first_line(self) -> usize {
        match self {
            Self::Checkpoint(ckpt) => ckpt.first_line_idx,
            Self::BodyStart => 0,
        }
    }

    /// The reflow reason of a reflow from this start.
    pub(crate) const fn reason(self) -> ReflowReason {
        match self {
            Self::Checkpoint(_) => ReflowReason::Checkpoint,
            Self::BodyStart => ReflowReason::BodyStart,
        }
    }
}

/// Convergence check target passed into [`Layout::reflow_from`].
pub(crate) struct ConvergenceTarget<'a> {
    pub(crate) old_checkpoints: &'a ShiftList<PageCheckpoint>,
    pub(crate) old_notes: &'a RecordedNotes,
    /// The place through which the layout may differ from the cached layout: the reflow
    /// converges only after it.
    pub(crate) last_dirty: FlowPlace,
    /// The place where the edit's same-paragraph blocks start, after the blocks or rows that it
    /// added: a pause comes only at a page that starts there or after, and keeps only the cached
    /// pages that start there or after, whose blocks move by `block_delta` alone and hold the
    /// paragraphs of the cached blocks, so that each paragraph that waits has the lines of an
    /// earlier layout.
    pub(crate) same_paragraphs_from: FlowPlace,
    /// The places of cached pages whose layout waits for a later reflow, which hold blocks or
    /// rows whose layout earlier edits changed: the reflow converges inside none of them.
    pub(crate) waiting_blocks: &'a [RangeInclusive<FlowPlace>],
    pub(crate) block_delta: isize,
    pub(crate) start_page: usize,
    pub(crate) old_total_pages: usize,
    pub(crate) has_bookmark_refs: bool,
    /// The styled text of the pages that the headers and footers of the cached pages show.
    pub(crate) old_styles: HeaderStyles,
    /// The last page that the reflow must lay out: past it, the reflow pauses at the first page
    /// that starts cleanly at or after `same_paragraphs_from`, and the cached pages from the
    /// first that starts at or after the same block stay in place. `None` lays out until
    /// convergence or the end.
    pub(crate) pause_after_page: Option<usize>,
    /// The end of the body when the cached pages end before it (**unlaid tail**): no layout
    /// placed the paragraphs after the last cached page yet, as after a **progressive open**. A
    /// pause past `pause_after_page` that finds no cached page to keep then keeps none, and the
    /// paragraphs from the page at which it paused to the body's end wait.
    pub(crate) unlaid_tail_end: Option<FlowPlace>,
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
    /// The state before the paragraph that the layout lays out now, for its slot.
    before: Option<PreParagraphSnap>,
    /// The body block of each table that the walk laid out, by the table's number.
    tables: Vec<(usize, usize)>,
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
            before: None,
            tables: Vec::new(),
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
            before: None,
            tables: Vec::new(),
        }
    }
}

/// The recorder sees each paragraph, table and row start of the body: it keeps a slot for each
/// paragraph and a checkpoint for each page, and stops the walk where the pages converge with
/// the cached pages or where a reflow pauses.
impl Recorder<'_> {
    /// Gives the checkpoints of the pages of a reflow the number of the items of their headers
    /// and footers before their body's items, `header_prefixes`, and the cell slots `cells` that
    /// the layout noted on their pages.
    fn finish_reflow_checkpoints(
        &mut self,
        cells: Vec<(usize, CellSlot)>,
        header_prefixes: &[usize],
    ) {
        for (page, ckpt) in self.checkpoints.iter_mut().enumerate() {
            ckpt.header_prefix_len = header_prefixes.get(page).copied().unwrap_or(0);
        }
        put_cell_slots(
            &mut self.checkpoints,
            (&self.tables, self.line_offset),
            cells,
            header_prefixes,
        );
    }
}

impl BodyObserver for Recorder<'_> {
    fn sees_each_block(&self) -> bool {
        true
    }

    fn begin_paragraphs(
        &mut self,
        layout: &mut Layout<'_>,
        group: &[&Paragraph],
        first: usize,
    ) -> ParagraphChunkState {
        if self.convergence.is_some() {
            layout.begin_lazy_recorded_paragraph_chunk(group, first)
        } else {
            layout.begin_recorded_paragraph_chunk(group, first)
        }
    }

    fn before_paragraph(
        &mut self,
        layout: &mut Layout<'_>,
        state: &ParagraphChunkState,
        (_, index): (&[&Paragraph], usize),
        (block, section): (usize, usize),
    ) -> bool {
        let Some(numbering) = state.numbering_before(index).cloned() else {
            return true;
        };
        if layout.record_clean_page_start(block, (section, &numbering), self) {
            return false;
        }
        self.before = Some(layout.capture_pre_paragraph(numbering));
        true
    }

    fn after_paragraph(
        &mut self,
        layout: &mut Layout<'_>,
        state: &ParagraphChunkState,
        (group, index): (&[&Paragraph], usize),
        ((block, section), pages_before): ((usize, usize), usize),
    ) -> bool {
        let (Some(snap), Some(&paragraph)) = (self.before.take(), group.get(index)) else {
            return true;
        };
        let pages_after = layout.output.pages.len();
        let resolved = state.resolved_at(index);
        if pages_after > pages_before
            && layout.handle_post_step_page_boundary(
                (block, resolved),
                section,
                (pages_before, pages_after),
                &snap,
                self,
            )
        {
            return false;
        }
        layout.finish_paragraph_slot(block, (index, paragraph, state, section), snap, self);
        true
    }

    // A page that starts with the table gets its checkpoint, as one that starts with a
    // paragraph does.
    fn before_table(&mut self, layout: &Layout<'_>, (block, section): (usize, usize)) -> bool {
        self.tables.push((layout.output.tables + 1, block));
        !layout.record_clean_page_start(block, (section, &layout.numbering), self)
    }

    fn at_row_start(
        &mut self,
        layout: &Layout<'_>,
        (block, section): (usize, usize),
        start: &RowStart,
    ) -> bool {
        self.tables.push((start.table_number(), block));
        !layout.record_row_page_start(block, section, start, self)
    }
}

/// Why a paragraph's own and resolved properties or its inline contents keep it from the
/// fast-path single-paragraph relayout; `None` when they qualify.
fn paragraph_bailout(
    para: &Paragraph,
    resolved: &Resolved,
    at_page_top: bool,
    has_bookmark_refs: bool,
) -> Option<FastPathBailout> {
    props_bailout(&para.props, &resolved.props, at_page_top).or_else(|| {
        para.runs
            .iter()
            .flat_map(|run| &run.content)
            .find_map(|content| content_bailout(content, has_bookmark_refs))
    })
}

/// Why the paragraph properties `direct` and `resolved` keep a paragraph from the fast path, the
/// first reason in the order of the checks; `None` when they qualify.
fn props_bailout(
    direct: &crate::props::ParaProps,
    resolved: &crate::props::ParaProps,
    at_page_top: bool,
) -> Option<FastPathBailout> {
    let either = |holds: fn(&crate::props::ParaProps) -> bool| holds(direct) || holds(resolved);
    let starts_page = either(|props| props.flags().page_break_before);
    let breaks_away = !at_page_top || resolved.space_before() != Length::ZERO;
    [
        (
            either(|props| props.borders.is_some()),
            FastPathBailout::Borders,
        ),
        (
            either(|props| props.shading.is_some()),
            FastPathBailout::Shading,
        ),
        (
            either(|props| props.frame.is_some()),
            FastPathBailout::Frame,
        ),
        (
            either(|props| props.suppress_line_numbers == Some(true)),
            FastPathBailout::SuppressLineNumbers,
        ),
        (resolved.div.is_some(), FastPathBailout::Div),
        (starts_page && breaks_away, FastPathBailout::PageBreakBefore),
    ]
    .into_iter()
    .find_map(|(holds, bailout)| holds.then_some(bailout))
}

/// Why `content` keeps its paragraph from the fast path: a kind that it does not lay out, or a
/// bookmark of a document whose fields refer to bookmarks; `None` when it qualifies.
fn content_bailout(content: &Content, has_bookmark_refs: bool) -> Option<FastPathBailout> {
    let kind = ContentKind::of(content)?;
    (kind != ContentKind::Bookmark || has_bookmark_refs)
        .then_some(FastPathBailout::NonFastContent(kind))
}

/// Why the content of the table cell `cell` keeps an edit of its text from the fast path: a
/// table in it, a note's reference, or content that the fast path does not lay out; `None` when
/// it qualifies.
pub(crate) fn cell_bailout(cell: &Cell, has_bookmark_refs: bool) -> Option<FastPathBailout> {
    let paragraphs = cell.blocks.iter().map(|block| match block {
        Block::Paragraph(paragraph) => Ok(paragraph),
        Block::Table(_) => Err(FastPathBailout::NotParagraph),
    });
    let deleted = cell.deleted_paragraphs.iter().map(Ok);
    paragraphs.chain(deleted).find_map(|paragraph| {
        let paragraph = match paragraph {
            Ok(paragraph) => paragraph,
            Err(bailout) => return Some(bailout),
        };
        let contents = paragraph.runs.iter().flat_map(|run| &run.content);
        contents.into_iter().find_map(|content| match content {
            Content::FootnoteReference(..) | Content::EndnoteReference(..) => {
                Some(FastPathBailout::Notes)
            }
            other => content_bailout(other, has_bookmark_refs),
        })
    })
}

/// Why the edit from the table cell `old` to `new` changes what the rows around the cell read of
/// its paragraphs, which decides where the table breaks across pages, besides the boxes of their
/// lines: the number of its paragraphs, or the style, the page keeps or the page break before
/// of one of them; `None` when it keeps them.
pub(crate) fn cell_keeps_bailout(old: &Cell, new: &Cell) -> Option<FastPathBailout> {
    if old.blocks.len() != new.blocks.len() {
        return Some(FastPathBailout::BlockCount);
    }
    let pairs = old.blocks.iter().zip(&new.blocks);
    pairs.into_iter().find_map(|pair| match pair {
        (Block::Paragraph(old), Block::Paragraph(new)) => {
            let (old, new) = (&old.props, &new.props);
            if old.page_break_before != new.page_break_before {
                return Some(FastPathBailout::PageBreakBeforeChanged);
            }
            let keeps_changed = old.style != new.style
                || old.keep_next != new.keep_next
                || old.keep_lines != new.keep_lines
                || old.widow_control != new.widow_control;
            keeps_changed.then_some(FastPathBailout::PageKeepsChanged)
        }
        _ => Some(FastPathBailout::NotParagraph),
    })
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

impl ParagraphSlot {
    /// Marks the slot off the fast path because the page's items do not hold its items where it
    /// kept them, unless an earlier reason keeps it off already.
    fn lose_prefix(&mut self) {
        self.fast_bailout.get_or_insert(FastPathBailout::PagePrefix);
    }

    /// Puts the slot's items, a range of the flat items of its page's body entries, at their
    /// places among the items of the finished page `page`, after the `header` items of its
    /// header and footer and at the places `body` of its body items. A slot whose page, header
    /// or places are missing, or whose range reaches past the page's items, loses the fast
    /// path for the page's prefix; one whose items a cell's group holds, for mixed items.
    fn place_items(
        &mut self,
        header: Option<usize>,
        body: Option<&BodyPlaces>,
        page: Option<&Page>,
    ) {
        let (Some(header), Some(body), Some(page)) = (header, body, page) else {
            self.lose_prefix();
            return;
        };
        let Some(range) = body.range(self.items_range.clone()) else {
            self.fast_bailout.get_or_insert(FastPathBailout::MixedItems);
            return;
        };
        if range.end + header > page.items().len() {
            self.lose_prefix();
        } else {
            self.items_range = range.start + header..range.end + header;
        }
    }

    fn place_multipage_items(
        &mut self,
        start_page: usize,
        (header_prefixes, body_places): (&[usize], &[BodyPlaces]),
        final_pages: &[Page],
    ) {
        let Some(mp) = &mut self.multipage else {
            return;
        };
        let last_idx = mp.spans.len().saturating_sub(1);
        for (idx, span) in mp.spans.iter_mut().enumerate() {
            let local_p = (self.start_page + idx).saturating_sub(start_page);
            let (Some(header), Some(page)) = (
                header_prefixes.get(local_p).copied(),
                final_pages.get(local_p),
            ) else {
                self.multipage = None;
                self.fast_bailout.get_or_insert(FastPathBailout::MultiPage);
                return;
            };
            let placed = if idx == last_idx {
                let Some(body) = body_places.get(local_p) else {
                    self.multipage = None;
                    self.fast_bailout.get_or_insert(FastPathBailout::MultiPage);
                    return;
                };
                let Some(range) = body.range(span.items_range.clone()) else {
                    self.multipage = None;
                    self.fast_bailout.get_or_insert(FastPathBailout::MixedItems);
                    return;
                };
                range
            } else {
                span.items_range.clone()
            };
            if placed.end + header > page.items().len() {
                self.multipage = None;
                self.fast_bailout.get_or_insert(FastPathBailout::MultiPage);
                return;
            }
            span.items_range = placed.start + header..placed.end + header;
        }
        if let Some(last) = mp.spans.last() {
            self.items_range = last.items_range.clone();
        }
    }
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
        let mut cursor = LayoutCursor::default();
        self.step_body(
            &body.blocks,
            &mut cursor,
            &mut Budget::unlimited(),
            &mut rec,
        );
        let body_line_count = self.output.placed.len();
        let raw_pages_before_finish = self.output.pages.len();
        self.end_body();
        let ended_line_count = self.output.placed.len();
        let cells = std::mem::take(&mut self.output.cell_slots);
        let (pass, header_prefixes, body_places, footnotes, endnotes) =
            self.finish_ended_pass_with_meta();
        let final_pages = pass.list.pages();
        let mut slots = match rec.slots {
            SlotStore::Full(s) => s,
            SlotStore::Reflow(_) => Vec::new(),
        };
        apply_page_prefixes(
            &mut slots,
            &mut rec.checkpoints,
            (&header_prefixes, &body_places),
            final_pages,
        );
        put_cell_slots(
            &mut rec.checkpoints,
            (&rec.tables, rec.line_offset),
            cells,
            &header_prefixes,
        );
        // Wraps leave the checkpoints of the pages before their last page only: the engine asks
        // the earlier pass whether a reflow can start on a page.
        let checkpoint_disabled = CheckpointDisabled::NONE
            .with(
                CheckpointDisabled::LATER_ANCHORS,
                !pass.later_anchors.is_empty(),
            )
            .with(
                CheckpointDisabled::NOTE_PLACES,
                !pass.note_places.is_empty(),
            )
            .with(CheckpointDisabled::NOTES_MISSED, pass.notes_missed)
            .with(
                CheckpointDisabled::PAGES_DROPPED,
                final_pages.len() < raw_pages_before_finish,
            );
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
            checkpoint_disabled,
        }
    }

    /// Attempts to lay out a single edited paragraph in isolation at `slot`'s cached state.
    ///
    /// Returns the layout only when the paragraph stays on the exact same page (or breaks once
    /// across its leading page break with zero items on `slot.start_page`) and ends with the
    /// exact same cursor position, `Previous`, list numbering, and footnote/endnote state,
    /// guaranteeing zero downstream repagination; else why it does not.
    pub(crate) fn try_fast_paragraph(
        mut self,
        para: &Paragraph,
        slot: &ParagraphSlot,
        (ckpts, recorded_notes, has_bookmark_refs): (
            &ShiftList<PageCheckpoint>,
            &RecordedNotes,
            bool,
        ),
    ) -> Result<FastParagraphResult, FastPathBailout> {
        if let Some(bailout) = slot.fast_bailout {
            return Err(bailout);
        }
        // The fast layout reads only what no move of the checkpoints changes.
        let (Some(ckpt_start), Some(ckpt_end)) = (
            ckpts.get(slot.start_page).map(Moved::stored),
            ckpts.get(slot.page).map(Moved::stored),
        ) else {
            return Err(FastPathBailout::NoCheckpoint);
        };
        self.init_fast_paragraph(slot, ckpt_start, ckpt_end, recorded_notes)?;

        let group = [para];
        let mut pstate = self.begin_paragraph_chunk(&group, 0);
        let resolved = pstate.resolved_at(0).ok_or(FastPathBailout::Unresolved)?;
        if resolved.props.flags().page_break_before != slot.placement.page_break_before {
            return Err(FastPathBailout::PageBreakBeforeChanged);
        }
        if Some(PageKeeps::of(&resolved.props)) != slot.keeps {
            return Err(FastPathBailout::PageKeepsChanged);
        }
        if let Some(bailout) = paragraph_bailout(
            para,
            resolved,
            slot.placement.at_page_top,
            has_bookmark_refs,
        ) {
            return Err(bailout);
        }
        if self.story_styles().show(para) {
            return Err(FastPathBailout::StoryText);
        }
        if !self.fast_numbering_ok(slot, &pstate, para) {
            return Err(FastPathBailout::NumberingChanged);
        }
        let (done, _) = self.flow_step(&group, Rest(&[]), &mut pstate, None, 1);
        if !done {
            return Err(FastPathBailout::HeightChanged);
        }
        self.fast_post_state(slot, ckpt_start.body_area.end, recorded_notes)?;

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
        let items = self.items.take_items();
        Ok(FastParagraphResult {
            items,
            lines,
            visual_top,
            visual_bottom,
        })
    }

    /// Attempts to update a plain single-column multi-page paragraph in place by re-breaking its
    /// lines once, paginating without calling `new_page()`, and redrawing only the pages whose
    /// prepared lines or entry cursor actually changed.
    ///
    /// Returns [`FastMultiPageResult`] only when total page count and ending cursor state match
    /// `slot` exactly, guaranteeing zero downstream repagination and bit-identical cold parity.
    pub(crate) fn try_fast_multipage_paragraph(
        mut self,
        para: &Paragraph,
        slot: &ParagraphSlot,
        (ckpts, has_bookmark_refs, pause_after_page): (
            &ShiftList<PageCheckpoint>,
            bool,
            Option<usize>,
        ),
    ) -> Result<FastMultiPageResult, FastPathBailout> {
        let mp = self.init_multipage_fast(slot, ckpts)?;
        let group = [para];
        let pstate = self.begin_paragraph_chunk(&group, 0);
        let resolved = self.validate_multipage_fast(para, slot, mp, &pstate, has_bookmark_refs)?;

        let props = ParaProps::clone(&resolved.props);
        let run_script = resolved.run.east_asian_script();
        self.set_body_grid_pitch(&props);
        let (lines, mark_face, _, dropped_lead) =
            self.prepare_with(para, resolved, self.drops_leading_break_space());
        if dropped_lead || lines.is_empty() || self.has_non_plain_multipage_line(&lines) {
            return Err(FastPathBailout::HeightChanged);
        }
        let frame = self.frame_with(resolved, false);
        let slices = self
            .dry_run_multipage_slices(&lines, &props, mark_face, slot, mp)
            .ok_or(FastPathBailout::HeightChanged)?;
        self.collect_multipage_patches(
            (para, resolved, slot, mp),
            (&props, &frame, mark_face, run_script),
            (&lines, slices, pause_after_page),
        )
    }

    fn init_multipage_fast<'s>(
        &mut self,
        slot: &'s ParagraphSlot,
        ckpts: &ShiftList<PageCheckpoint>,
    ) -> Result<&'s MultiPageSlot, FastPathBailout> {
        let Some(mp) = slot.multipage.as_deref() else {
            return Err(FastPathBailout::MultiPage);
        };
        if slot.fast_bailout.is_some() || slot.notes.is_some() || mp.spans.len() < 2 {
            return Err(slot.fast_bailout.unwrap_or(FastPathBailout::MultiPage));
        }
        let Some(ckpt_start) = ckpts.get(slot.start_page).map(Moved::stored) else {
            return Err(FastPathBailout::NoCheckpoint);
        };
        if slot.section_index != ckpt_start.section_index
            || ckpt_start.section.columns.count > 1
            || ckpt_start.section.vertical != PageAlign::Top
            || ckpt_start.section.line_numbers.is_some()
            || self.settings.side_margins != crate::styles::SideMargins::Section
        {
            return Err(FastPathBailout::SectionChanged);
        }
        self.enter_page_section(ckpt_start);
        if let Some(nums) = &slot.numbering {
            self.numbering.restore_counters(&nums.0);
        }
        Ok(mp)
    }

    fn validate_multipage_fast<'p>(
        &self,
        para: &Paragraph,
        slot: &ParagraphSlot,
        mp: &MultiPageSlot,
        pstate: &'p ParagraphChunkState,
        has_bookmark_refs: bool,
    ) -> Result<&'p Resolved, FastPathBailout> {
        let resolved = pstate.resolved_at(0).ok_or(FastPathBailout::Unresolved)?;
        if *resolved.props != mp.props
            || resolved.props.flags().page_break_before != slot.placement.page_break_before
            || Some(PageKeeps::of(&resolved.props)) != slot.keeps
        {
            return Err(FastPathBailout::HeightChanged);
        }
        if para_has_page_break(para) {
            return Err(FastPathBailout::PageBreak);
        }
        if let Some(bailout) = paragraph_bailout(
            para,
            resolved,
            slot.placement.at_page_top,
            has_bookmark_refs,
        ) {
            return Err(bailout);
        }
        if self.story_styles().show(para) {
            return Err(FastPathBailout::StoryText);
        }
        if !self.fast_numbering_ok(slot, pstate, para) {
            return Err(FastPathBailout::NumberingChanged);
        }
        Ok(resolved)
    }

    fn has_non_plain_multipage_line(&self, lines: &[Line]) -> bool {
        lines.iter().any(|l| {
            l.display_align.is_some()
                || !l.anchors.is_empty()
                || l.breaks_page_or_column()
                || self.holds_horizontal_rule(l)
        })
    }

    fn collect_multipage_patches(
        &mut self,
        (para, resolved, slot, mp): (&Paragraph, &Resolved, &ParagraphSlot, &MultiPageSlot),
        (props, frame, mark_face, run_script): (
            &ParaProps,
            &crate::lines::Frame,
            Option<FaceIndex>,
            Option<EastAsianScript>,
        ),
        (lines, slices, pause_after_page): (&[Line], Vec<DryPageSlice>, Option<usize>),
    ) -> Result<FastMultiPageResult, FastPathBailout> {
        let mut patches = Vec::new();
        let mut deferred_first_page = None;
        let props_same = mark_face == mp.para_mark_face && run_script == mp.run_script;
        let total_lines = lines.len();
        let piece_len = self.piece_length(props);
        for (span_idx, slice) in slices.into_iter().enumerate() {
            let span = mp
                .spans
                .get(span_idx)
                .ok_or(FastPathBailout::HeightChanged)?;
            let page_lines = lines
                .get(slice.range.clone())
                .ok_or(FastPathBailout::HeightChanged)?;
            let next_line = lines.get(slice.range.end);
            let text_origin = page_text_origin(span_idx, page_lines);
            if multipage_span_unchanged(
                (span, props_same, span_idx + 1 == mp.spans.len()),
                (mp.total_lines, total_lines, piece_len),
                (&slice, page_lines, next_line, text_origin),
            ) {
                continue;
            }
            let global_page = slot.start_page + span_idx;
            if pause_after_page.is_some_and(|limit| global_page > limit) {
                deferred_first_page = Some(global_page);
                break;
            }
            let (items, placed, visual_top, visual_bottom) = self.draw_multipage_slice(
                para,
                resolved,
                (props, frame, mark_face, run_script),
                (lines, &slice, span, text_origin),
                global_page,
            )?;
            patches.push(FastPagePatch {
                span_index: span_idx,
                page: global_page,
                items,
                lines: placed,
                meta: FastPagePatchMeta {
                    span_index: span_idx,
                    visual_top,
                    visual_bottom,
                    entry: slice.entry,
                    first_line: slice.range.start,
                    text_from: text_origin,
                    prepared: page_lines.to_vec(),
                    next_line: next_line.cloned(),
                },
            });
        }
        Ok(FastMultiPageResult {
            patches,
            total_lines,
            deferred_first_page,
        })
    }

    fn set_body_grid_pitch(&mut self, props: &ParaProps) {
        let line_grid = !matches!(
            props.line,
            Some(LineSpacing::AtLeast(min)) if min <= Length::ZERO
        );
        self.grid_pitch = self
            .section
            .line_pitch
            .filter(|_| props.flags().snap_to_grid && line_grid);
    }

    fn dry_run_first_break(
        &self,
        remaining: &[Line],
        props: &ParaProps,
        mark_face: Option<FaceIndex>,
        page_empty: bool,
    ) -> Option<usize> {
        let mut y = self.y;
        for (rel, line) in remaining.iter().enumerate() {
            let last = rel + 1 == remaining.len();
            let size = self.line_box_of(line, (mark_face, last), props);
            let after = self.kept_after(props, last);
            let first = rel == 0 && page_empty;
            if self.lacks_room_at(y, &size, after, Length::ZERO, Length::ZERO) && !first {
                return Some(rel);
            }
            y += size.height;
        }
        None
    }

    fn dry_run_widow_break(
        &self,
        lines: &[Line],
        start: usize,
        props: &ParaProps,
        mark_face: Option<FaceIndex>,
        page_empty: bool,
    ) -> Option<usize> {
        let remaining = lines.get(start..)?;
        if !props.flags().widow_control || remaining.len() < 2 {
            return None;
        }
        let rel = self
            .dry_run_first_break(remaining, props, mark_face, page_empty)
            .filter(|&index| index > 0)?;
        let offset = if rel == 1 {
            Some(0)
        } else if rel + 1 == remaining.len() {
            let moved = remaining.len().saturating_sub(2);
            Some(if moved < 2 { 0 } else { moved })
        } else {
            None
        };
        offset.map(|off| start + off)
    }

    fn dry_run_multipage_slices(
        &mut self,
        lines: &[Line],
        props: &ParaProps,
        mark_face: Option<FaceIndex>,
        slot: &ParagraphSlot,
        mp: &MultiPageSlot,
    ) -> Option<Vec<DryPageSlice>> {
        let first_span = mp.spans.first()?;
        self.tops = [first_span.body_top; 3];
        self.bottoms = [first_span.body_bottom; 3];
        self.column_top = first_span.body_top.at();
        self.apply_page_cursor(first_span.entry);
        self.previous = None;
        self.new_page_space = NewPageSpace::Goes;

        let mut widow_line =
            self.dry_run_widow_break(lines, 0, props, mark_face, slot.placement.at_page_top);
        if widow_line == Some(0) {
            return None;
        }
        let mut slices = Vec::with_capacity(mp.spans.len());
        let mut k = 0usize;
        let mut page_start = 0usize;
        let mut page_entry = first_span.entry;
        let mut page_line_count = 0usize;
        let mut page_fit_room = Length::ZERO;
        let mut index = 0usize;

        while let Some(line) = lines.get(index) {
            let last = index + 1 == lines.len();
            let stays = self.empty_lines() == super::EmptyLines::Stay && line.placed.is_empty();
            let page_empty = page_line_count == 0 && (k > 0 || slot.placement.at_page_top);
            let size = self.line_box_of(line, (mark_face, last), props);
            let after = self.kept_after(props, last);
            let hit_widow = widow_line == Some(index);
            let overflowed = !stays
                && !page_empty
                && self.lacks_room_at(self.y, &size, after, Length::ZERO, Length::ZERO);
            if hit_widow || overflowed {
                if page_line_count == 0 {
                    return None;
                }
                let next_span = mp.spans.get(k + 1)?;
                slices.push(DryPageSlice {
                    range: page_start..index,
                    entry: page_entry,
                    end_y: self.y,
                    end_y_rest: self.y_rest,
                    end_y_twips: self.y_twips,
                });
                k += 1;
                page_entry = self.enter_dry_continuation_page(next_span);
                page_start = index;
                page_line_count = 0;
                page_fit_room = Length::ZERO;
                widow_line = self
                    .dry_run_widow_break(lines, index, props, mark_face, true)
                    .filter(|&at| at > index);
                continue;
            }
            self.own_space_before = Length::ZERO;
            self.first_space_before = Length::ZERO;
            self.after_break = false;
            self.advance_line_dry(&size);
            page_fit_room += size.fit_room;
            if last && page_fit_room > Length::ZERO {
                self.advance_space(page_fit_room);
            }
            page_line_count += 1;
            index += 1;
        }
        if page_line_count == 0 {
            return None;
        }
        slices.push(DryPageSlice {
            range: page_start..lines.len(),
            entry: page_entry,
            end_y: self.y,
            end_y_rest: self.y_rest,
            end_y_twips: self.y_twips,
        });
        if slices.len() != mp.spans.len() {
            return None;
        }
        self.previous = Some(Previous::of(props));
        if self.capture_after_state() != slot.after {
            return None;
        }
        Some(slices)
    }

    fn enter_dry_continuation_page(&mut self, next_span: &MultiPageSpan) -> PageCursor {
        self.tops = [next_span.body_top; 3];
        self.bottoms = [next_span.body_bottom; 3];
        self.column_top = next_span.body_top.at();
        self.move_to_body_top(0);
        self.own_space_before = Length::ZERO;
        self.first_space_before = Length::ZERO;
        self.after_break = true;
        self.started = true;
        PageCursor {
            y: self.y,
            y_rest: self.y_rest,
            y_twips: self.y_twips,
            own_space_before: Length::ZERO,
            first_space_before: Length::ZERO,
            after_break: true,
            started: true,
        }
    }

    fn apply_page_cursor(&mut self, cursor: PageCursor) {
        self.y = cursor.y;
        self.y_rest = cursor.y_rest;
        self.y_twips = cursor.y_twips;
        self.own_space_before = cursor.own_space_before;
        self.first_space_before = cursor.first_space_before;
        self.after_break = cursor.after_break;
        self.started = cursor.started;
    }

    fn advance_line_dry(&mut self, size: &super::line::height::LineBox) {
        let twips = self.twips_here();
        let rest = self.y_rest + size.rest;
        let carry = f_office_units::div_round(rest, REST_PARTS);
        self.y += size.height + Length::from_units(carry);
        self.y_rest = rest - carry * REST_PARTS;
        self.set_twips(twips.zip(size.twips).map(|(above, own)| above + own));
    }

    fn draw_multipage_slice(
        &mut self,
        para: &Paragraph,
        resolved: &Resolved,
        (props, frame, mark_face, run_script): (
            &ParaProps,
            &crate::lines::Frame,
            Option<FaceIndex>,
            Option<EastAsianScript>,
        ),
        (lines, slice, span, text_from): (&[Line], &DryPageSlice, &MultiPageSpan, (u32, u32)),
        global_page: usize,
    ) -> Result<(Vec<Item>, Vec<PlacedLine>, Length, Length), FastPathBailout> {
        self.tops = [span.body_top; 3];
        self.bottoms = [span.body_bottom; 3];
        self.column_top = span.body_top.at();
        self.apply_page_cursor(slice.entry);
        self.previous = None;
        self.new_page_space = NewPageSpace::Goes;
        self.paragraph_fit_room = (0, Length::ZERO);
        self.text_part = ((0, 0), text_from);
        let _ = self.items.take_items();
        self.output.placed.clear();

        let count = lines.len();
        for index in slice.range.clone() {
            let line = lines.get(index).ok_or(FastPathBailout::HeightChanged)?;
            let first = index == 0;
            let line_props = resolved.line_props(props, first);
            let normal = frame.on_page(first, self.column.width, false);
            let own = if first {
                frame.first_start - frame.start
            } else {
                Length::ZERO
            };
            let place = LinePlace {
                start: normal.0,
                own,
                edge: None,
                width: normal.1,
                index,
                last: index + 1 == count,
                before_rule: false,
                stays_on_page: false,
                center_group_width: None,
                paragraph: para.id,
            };
            let spaced =
                self.written_end_spaces(line, lines.get(index + 1), line_props, run_script);
            let kashida_line = self.with_kashidas(&spaced, line_props, place);
            self.line(&kashida_line, line_props, mark_face, place);
            self.own_space_before = Length::ZERO;
            self.first_space_before = Length::ZERO;
            self.held_borders.top = Length::ZERO;
            if !self.output.pages.is_empty() {
                return Err(FastPathBailout::HeightChanged);
            }
        }
        if self.y != slice.end_y
            || self.y_rest != slice.end_y_rest
            || self.y_twips != slice.end_y_twips
        {
            return Err(FastPathBailout::HeightChanged);
        }
        let mut placed = std::mem::take(&mut self.output.placed);
        for line in &mut placed {
            line.page = global_page;
        }
        let (visual_top, visual_bottom) =
            lines_vertical_bounds_on_page(&placed, global_page, slice.entry.y, self.y);
        let items = self.items.take_items();
        Ok((items, placed, visual_top, visual_bottom))
    }

    fn init_fast_paragraph(
        &mut self,
        slot: &ParagraphSlot,
        ckpt_start: &PageCheckpoint,
        ckpt_end: &PageCheckpoint,
        recorded_notes: &RecordedNotes,
    ) -> Result<(), FastPathBailout> {
        // The layout of the paragraph alone takes the geometry of the section in which its page
        // starts, which a section that starts on the page after it does not have.
        if slot.section_index != ckpt_end.section_index {
            return Err(FastPathBailout::SectionChanged);
        }
        if slot.placement.breaks_before_items
            && (ckpt_start.section_index != ckpt_end.section_index
                || ckpt_start.body_top != ckpt_end.body_top
                || ckpt_start.body_area.end != ckpt_end.body_area.end)
        {
            return Err(FastPathBailout::SectionChanged);
        }
        self.enter_page_section(ckpt_end);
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
        // The paragraph's lines stand on the first page of the layout, or on the second after a
        // leading page break.
        self.output.line_count = (
            slot.before.line_count,
            usize::from(slot.placement.breaks_before_items),
        );
        if let Some(nums) = &slot.numbering {
            self.numbering.restore_counters(&nums.0);
        }
        self.seed_fast_notes(slot, recorded_notes);
        Ok(())
    }

    /// Stands in the section of the page of `ckpt`, as the page holds it after its start: its
    /// geometry, device and columns, the tops and bottoms of the body, and whether East Asian
    /// text came before.
    fn enter_page_section(&mut self, ckpt: &PageCheckpoint) {
        self.section = ckpt.section;
        self.section_index = SectionIndex::from_raw(ckpt.section_index);
        self.take_section_device();
        self.set_columns();
        self.tops = ckpt.tops;
        self.bottoms = ckpt.bottoms;
        self.column_top = ckpt.body_area.top;
        self.east_asian_text = ckpt.east_asian_text;
    }

    /// Lays out the content of the cell of `slot` in `table` alone, on the page of `ckpt`, as
    /// [`Self::lay_out_cell_alone`] does, after `columns` asked whether `table` keeps the
    /// widths of the columns of the slot's table; else why it does not: a header or footer can
    /// show the text of one of the cell's paragraphs, the table takes other columns, has no such
    /// cell, or the content ended the page or put floating items on it.
    pub(crate) fn cell_alone(
        mut self,
        (table, columns): (&Table, bool),
        slot: &CellSlot,
        ckpt: &PageCheckpoint,
    ) -> Result<CellAlone, FastPathBailout> {
        let cell = (table.rows.get(slot.row()))
            .and_then(|row| row.cells.get(slot.cell()))
            .ok_or(FastPathBailout::NoSlot)?;
        let story_styles = self.story_styles();
        let shown = cell.blocks.iter().any(|block| match block {
            Block::Paragraph(paragraph) => story_styles.show(paragraph),
            Block::Table(_) => false,
        });
        if shown {
            return Err(FastPathBailout::StoryText);
        }
        self.enter_page_section(ckpt);
        if columns && !self.keeps_cell_columns(table, slot) {
            return Err(FastPathBailout::TableGridChanged);
        }
        let alone = self
            .lay_out_cell_alone(table, slot)
            .ok_or(FastPathBailout::NoSlot)?;
        if !self.output.pages.is_empty() {
            return Err(FastPathBailout::HeightChanged);
        }
        if !(self.behind.is_empty() && self.front.is_empty()) {
            return Err(FastPathBailout::FloatingItems);
        }
        Ok(alone)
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
            Some(nums) => *self.numbering.counters() == nums.1,
            None => !pstate.has_label(0) && para.props.numbering.is_none(),
        }
    }

    /// Checks that the layout after the paragraph is the one that `slot` kept: on the same
    /// pages, with the cursor and the paragraph that the next one follows as they were, plain
    /// items only and the same notes; else why it is not.
    fn fast_post_state(
        &self,
        slot: &ParagraphSlot,
        start_page_body_end: Length,
        recorded: &RecordedNotes,
    ) -> Result<(), FastPathBailout> {
        if !self.fast_pages_kept(slot, start_page_body_end) {
            return Err(FastPathBailout::HeightChanged);
        }
        let height_kept = self.y == slot.after.y
            && self.y_rest == slot.after.y_rest
            && self.y_twips == slot.after.y_twips;
        let state_kept = self.previous == slot.after.previous
            && self.after_break == slot.after.after_break
            && self.new_page_space == slot.after.new_page_space
            && self.started == slot.after.started
            && self.output.line_count.0 == slot.after.line_count;
        let floating_kept = self.behind.is_empty() && self.front.is_empty();
        [
            (height_kept, FastPathBailout::HeightChanged),
            (state_kept, FastPathBailout::StateMismatch),
            (floating_kept, FastPathBailout::FloatingItems),
            (self.items.paints_in_place(), FastPathBailout::MixedItems),
            (
                self.fast_notes_match(slot, recorded),
                FastPathBailout::Notes,
            ),
        ]
        .into_iter()
        .find_map(|(kept, bailout)| (!kept).then_some(bailout))
        .map_or(Ok(()), Err)
    }

    /// Whether the paragraph's lines lie on the pages that `slot` kept: on its page alone, or
    /// after a leading page break that left no item on the page before and no line in the room
    /// of that page's notes.
    fn fast_pages_kept(&self, slot: &ParagraphSlot, start_page_body_end: Length) -> bool {
        let expected_pages = usize::from(slot.placement.breaks_before_items);
        if self.output.pages.len() != expected_pages {
            return false;
        }
        if !slot.placement.breaks_before_items {
            return true;
        }
        if self
            .output
            .pages
            .first()
            .is_none_or(|pg| !pg.items().is_empty())
        {
            return false;
        }
        let Some(notes) = slot
            .notes
            .as_ref()
            .filter(|notes| notes.start_page_notes_height > Length::ZERO)
        else {
            return true;
        };
        let limit = start_page_body_end - notes.start_page_notes_height;
        !self
            .output
            .placed
            .iter()
            .any(|line| line.page == 0 && line.top + line.height > limit)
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

    /// Lays out the body from `start`, on page `convergence.start_page`, stopping as soon as a
    /// downstream page boundary converges with `convergence.old_checkpoints` or the reflow
    /// pauses.
    #[must_use]
    pub(crate) fn reflow_from(
        mut self,
        body: &Body,
        start: ReflowStart<'_>,
        convergence: ConvergenceTarget<'_>,
    ) -> ReflowResult {
        let start_page = convergence.start_page;
        let old_total_pages = convergence.old_total_pages;
        let old_styles = convergence.old_styles.clone();
        let (mut rec, mut cursor) = match start {
            ReflowStart::Checkpoint(ckpt) => {
                self.restore_checkpoint(body, ckpt, start_page, convergence.old_notes);
                let rec = Recorder::new_reflow(
                    start_page,
                    ckpt.first_line_idx,
                    (ckpt.notes_count, ckpt.endnotes_count),
                    convergence,
                );
                let row = ckpt.table_row.as_deref().cloned();
                let cursor = LayoutCursor::at_page((ckpt.section_index, ckpt.first_block_idx), row);
                (rec, cursor)
            }
            ReflowStart::BodyStart => {
                self.begin_body(body);
                let rec = Recorder::new_reflow(0, 0, (0, 0), convergence);
                (rec, LayoutCursor::default())
            }
        };
        self.step_body(
            &body.blocks,
            &mut cursor,
            &mut Budget::unlimited(),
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
        let styles_kept = self.take_shown_styles(
            old_styles,
            start_page,
            (
                converged.map(|(old_page, _)| old_page),
                start_page + reflowed_count,
            ),
        );
        let provisional_count = f_office_units::count_factor(new_total_pages);
        let stamped = self.stamp_pages_with_chrome(provisional_count);
        let (stamped_pages, header_prefixes) = (stamped.pages, stamped.prefixes);
        let body_places = std::mem::take(&mut self.output.page_body_places);
        let recorded_notes = converged.is_none().then(|| RecordedNotes {
            footnotes: self.output.notes.numbered().to_vec(),
            endnotes: std::mem::take(&mut self.output.endnotes),
        });

        let mut lines = std::mem::take(&mut self.output.placed);
        let mut header_footer_lines = stamped.lines;
        for line in lines.iter_mut().chain(&mut header_footer_lines) {
            line.page += start_page;
        }
        let cells = std::mem::take(&mut self.output.cell_slots);
        rec.finish_reflow_checkpoints(cells, &header_prefixes);
        let touched = match rec.slots {
            SlotStore::Reflow(s) => s,
            SlotStore::Full(_) => Vec::new(),
        };
        let touched_slots = finalize_reflow_slots(
            touched,
            start_page,
            (&header_prefixes, &body_places),
            &stamped_pages,
        );
        let needs_pass = CheckpointDisabled::NONE
            .with(CheckpointDisabled::WRAPS, !self.output.found.is_empty())
            .with(
                CheckpointDisabled::LATER_ANCHORS,
                !self.output.found_later.is_empty(),
            )
            .with(CheckpointDisabled::HEADER_STYLES, !styles_kept);
        ReflowResult {
            pages: stamped_pages,
            lines,
            slots: touched_slots,
            checkpoints: rec.checkpoints,
            converged_old_page: converged.map(|(old_p, _)| old_p),
            converged_place: converged.map(|(_, place)| place),
            header_footer_lines,
            ended_from,
            recorded_notes,
            paused,
            needs_pass,
        }
    }

    /// Whether `table`, body block `ckpt`'s first block after an edit that changed only the
    /// content of the cells of its rows from the row that starts the page of `ckpt` on, takes
    /// the columns that the row start of `ckpt` holds, so that a layout may go on from `ckpt`;
    /// `start_page` is the page of `ckpt`. A checkpoint of no row start holds no columns.
    pub(crate) fn table_keeps_columns(
        mut self,
        (body, table): (&Body, &Table),
        (ckpt, start_page): (&PageCheckpoint, usize),
        old_notes: &RecordedNotes,
    ) -> bool {
        let Some(start) = ckpt.table_row.as_deref() else {
            return false;
        };
        self.restore_checkpoint(body, ckpt, start_page, old_notes);
        self.keeps_frame_columns(table, start.frame())
    }

    /// Restores the state of the page that `ckpt`, the checkpoint of page `start_page` of an
    /// earlier layout of `body`, starts, as page 0 of this layout, whose footnotes and endnotes
    /// before it are those of `old_notes`; the walk from it goes on with a cursor at the page
    /// ([`LayoutCursor::at_page`]).
    fn restore_checkpoint(
        &mut self,
        body: &Body,
        ckpt: &PageCheckpoint,
        start_page: usize,
        old_notes: &RecordedNotes,
    ) {
        self.body_part = std::rc::Rc::clone(&body.part);
        self.first_page = start_page;
        // The styled text of the reflowed pages, which the reflow compares with the cached.
        self.output.styled = crate::stories_read_styled_text(&self.sections)
            .then(super::style_refs::Record::default);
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
        self.numbering.restore_counters(&ckpt.counters);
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
        self.tops = ckpt.tops;
        self.bottoms = ckpt.bottoms;
        self.move_to_body_top(0);
        self.first_column();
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
            counters: numbering.counters().clone(),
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
            tops: self.tops,
            bottoms: self.bottoms,
            header_prefix_len: 0,
            first_line_idx: rec.line_offset + self.output.placed.len(),
            resume: Resume::of(resumable, false),
            table_row: None,
            cells: Rc::default(),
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
                resume: Resume::Never,
                ..next.clone()
            });
        }
    }

    /// Detects when a paragraph jumped wholly to a new page during `flow_step`, records the true
    /// page-top checkpoint for that page (including pre-Mode-15 `<w:pageBreakBefore/>` spacing
    /// state and post-`new_page()` resumability), and stops reflow immediately on convergence.
    fn handle_post_step_page_boundary(
        &mut self,
        (block_idx, resolved): (usize, Option<&super::Resolved>),
        section_index: usize,
        (pages_before, pages_after): (usize, usize),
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
        let kept = resolved.is_some_and(|r| r.props.flags().keep_next);
        let page_break_before = resolved.is_some_and(|r| r.props.flags().page_break_before);
        let with_frame = resolved.is_some_and(|r| r.props.frame.is_some());
        let display_eq = resolved.is_some_and(|r| r.props.internal.display_equation());
        let space_before = resolved.map_or(Length::ZERO, |r| r.props.space_before());
        let keeps_break_space =
            page_break_before && !with_frame && !self.drops_leading_break_space();
        let (after_break, section_previous) =
            if keeps_break_space {
                let section_previous =
                    if super::decisions::space_above_after(&self.context.quirks, space_before)
                        .is_some()
                    {
                        snap.previous_before.clone()
                    } else {
                        snap.section_previous_before.clone()
                    };
                (false, section_previous)
            } else {
                (true, snap.section_previous_before.clone())
            };
        let goes_at_top = snap
            .previous_before
            .as_ref()
            .is_none_or(|p| p.next_space == NewPageSpace::Goes)
            && (!display_eq || page_break_before || snap.after_break_before);
        let page_start_resumable = self.page_start_resumable(snap, pages_after);
        let body_area = self.current_body_area(pages_after);
        let body_top = self.body_top_of(pages_after);
        let ckpt = PageCheckpoint {
            first_block_idx: block_idx,
            section_index,
            section: snap.section_before,
            previous: None,
            section_previous,
            counters: snap.numbering_before.counters().clone(),
            notes_count: snap.notes_before,
            endnotes_count: snap.endnotes_before,
            flushed_endnotes: snap.flushed_endnotes_before,
            after_break,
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
            tops: self.tops,
            bottoms: self.bottoms,
            header_prefix_len: 0,
            first_line_idx: rec.line_offset + snap.lines_start,
            resume: Resume::of(page_start_resumable && goes_at_top, kept),
            table_row: None,
            cells: Rc::default(),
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

    /// Whether the fresh page `pages_after` started by `new_page()` is cleanly resumable.
    /// `new_page()` drains `behind`/`front` and clears page-local `squares`, `bands`, and
    /// `frame_boxes`, reloading only `wraps_for_page(pages_after)`.
    fn page_start_resumable(&mut self, snap: &PreParagraphSnap, pages_after: usize) -> bool {
        self.balance.is_none()
            && snap.page_notes_before == PageNotes::default()
            && self.endnote.is_none()
            && self.open_frame.is_none()
            && self.table_chain == TableChain::Ends
            && {
                let (bands, squares) = self.wraps_for_page(pages_after);
                bands.is_empty() && squares.is_empty()
            }
    }

    fn current_body_area(&self, local_page: usize) -> BodyArea {
        BodyArea {
            top: self.page_top(local_page),
            end: self.body_bottom_of(local_page),
            notes: self.notes_height(),
        }
    }

    /// Whether a later layout may resume at the page that starts now, from the page's
    /// checkpoint: no balance of columns runs, no note waits for the page, and no float, frame,
    /// wrap or chain of table rows runs on into it. A page of a section of several columns starts
    /// in its first column, which a resume sets up again from the section.
    fn is_resumable_context(&self) -> bool {
        self.balance.is_none()
            && self.page_notes.is_empty()
            && self.squares.is_empty()
            && self.bands.is_empty()
            && self.frame_boxes.is_empty()
            && self.open_frame.is_none()
            && self.table_chain == TableChain::Ends
            && self.behind.is_empty()
            && self.front.is_empty()
    }

    /// Why the layout's context keeps a paragraph from the fast single-paragraph update, the
    /// first reason in the order of the checks; `None` when it allows it (active `page_notes`
    /// on the page are allowed).
    fn context_bailout(&self) -> Option<FastPathBailout> {
        [
            (self.section.columns.count > 1, FastPathBailout::Columns),
            (
                self.section.vertical != PageAlign::Top,
                FastPathBailout::VerticalAlignment,
            ),
            (self.balance.is_some(), FastPathBailout::BalancedSection),
            (
                !self.squares.is_empty() || !self.bands.is_empty(),
                FastPathBailout::Wraps,
            ),
            (
                !self.frame_boxes.is_empty() || self.open_frame.is_some(),
                FastPathBailout::Frames,
            ),
            (
                self.table_chain != TableChain::Ends,
                FastPathBailout::TableChain,
            ),
            (
                !self.behind.is_empty() || !self.front.is_empty(),
                FastPathBailout::FloatingItems,
            ),
        ]
        .into_iter()
        .find_map(|(holds, bailout)| holds.then_some(bailout))
    }

    /// The state before a paragraph, whose numbering from before its resolve is `numbering`.
    fn capture_pre_paragraph(&self, numbering: Numbering) -> PreParagraphSnap {
        PreParagraphSnap {
            page: self.output.pages.len(),
            items_start: self.items.len(),
            items_flat_start: self.items.flat_range(0..self.items.len()).map(|r| r.end),
            context_ok: self.context_bailout().is_none(),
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
        &mut self,
        block_idx: usize,
        (local_i, para, pstate, section_index): (usize, &Paragraph, &ParagraphChunkState, usize),
        snap: PreParagraphSnap,
        rec: &mut Recorder<'_>,
    ) {
        let page_after = self.output.pages.len();
        let items_end = self.items.len();
        let lines_end = self.output.placed.len();
        let (moved_wholly, same_page, breaks_before_items) = self.classify_paragraph_break(
            block_idx,
            (para, section_index),
            (&snap, page_after, lines_end),
            rec,
        );
        let (start_local_page, base_local_page, items_start, y_start, at_page_top) =
            self.slot_origin_coords(moved_wholly, breaks_before_items, &snap, page_after);
        let flat_range = self.items.flat_range(items_start..items_end);
        let (slot_notes, notes_ok) =
            self.build_slot_notes(para, section_index, &snap, breaks_before_items);
        let multipage = if page_after > snap.page && !moved_wholly && !breaks_before_items {
            self.build_multipage_slot(
                (para, local_i, pstate),
                (&snap, page_after, items_end, lines_end, at_page_top),
                rec,
            )
        } else {
            None
        };
        let slot_local_page = if multipage.is_some() {
            page_after
        } else {
            base_local_page
        };
        let fast_bailout = if multipage.is_some() {
            None
        } else {
            self.fast_bailout(
                (para, local_i, pstate, rec.has_bookmark_refs),
                (same_page, moved_wholly, breaks_before_items, at_page_top),
                (
                    flat_range.is_some(),
                    notes_ok,
                    snap.previous_before.as_ref(),
                ),
            )
        };
        let numbering = self.slot_numbering(para, local_i, pstate, &snap.numbering_before);
        let fallback_top = if breaks_before_items {
            self.page_top(page_after)
        } else {
            y_start
        };
        let para_lines = self
            .output
            .placed
            .get(snap.lines_start..lines_end)
            .unwrap_or_default();
        let (visual_top, visual_bottom) =
            lines_vertical_bounds_on_page(para_lines, slot_local_page, fallback_top, self.y);
        let lines_start = snap.lines_start;
        let line_count = self.line_count_on(snap.line_count, slot_local_page);
        let before = build_before_state(moved_wholly, (y_start, line_count), snap);
        let after = self.capture_after_state();
        let placement = SlotPlacement {
            at_page_top,
            breaks_before_items,
            page_break_before: pstate
                .resolved_at(local_i)
                .is_some_and(|r| r.props.flags().page_break_before),
        };
        let keeps = pstate.resolved_at(local_i).map(|r| PageKeeps::of(&r.props));
        let slot = ParagraphSlot {
            start_page: rec.page_offset + start_local_page,
            page: rec.page_offset + slot_local_page,
            placement,
            section_index,
            before,
            after,
            numbering,
            notes: slot_notes,
            multipage,
            items_range: flat_range.unwrap_or(items_start..items_end),
            lines_range: (rec.line_offset + lines_start)..(rec.line_offset + lines_end),
            visual_top,
            visual_bottom,
            fast_bailout,
            keeps,
        };
        rec.slots.put(block_idx, slot);
    }

    fn classify_paragraph_break(
        &self,
        block_idx: usize,
        (para, section_index): (&Paragraph, usize),
        (snap, page_after, lines_end): (&PreParagraphSnap, usize, usize),
        rec: &mut Recorder<'_>,
    ) -> (bool, bool, bool) {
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
                snap,
                rec,
            );
        }
        (moved_wholly, same_page, breaks_before_items)
    }

    fn slot_origin_coords(
        &self,
        moved_wholly: bool,
        breaks_before_items: bool,
        snap: &PreParagraphSnap,
        page_after: usize,
    ) -> (usize, usize, usize, Length, bool) {
        if moved_wholly {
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
        }
    }

    fn build_multipage_slot(
        &mut self,
        (para, local_i, pstate): (&Paragraph, usize, &ParagraphChunkState),
        (snap, page_after, items_end, lines_end, at_page_top): (
            &PreParagraphSnap,
            usize,
            usize,
            usize,
            bool,
        ),
        rec: &Recorder<'_>,
    ) -> Option<Box<MultiPageSlot>> {
        let resolved = pstate.resolved_at(local_i)?;
        if !self.multipage_slot_eligible(
            (para, local_i, pstate, resolved),
            (snap, at_page_top, rec.has_bookmark_refs),
        ) {
            return None;
        }
        let flat_start = snap.items_flat_start?;
        let last_flat_range = self.items.flat_range(0..items_end)?;
        let para_lines_len = lines_end.checked_sub(snap.lines_start)?;
        let page_line_ranges = self.group_multipage_lines(snap, page_after, para_lines_len)?;
        let (prepared, mark_face, _, dropped_lead) = self.layout_without_warnings(|this| {
            this.prepare_with(para, resolved, this.drops_leading_break_space())
        });
        if dropped_lead
            || prepared.len() != para_lines_len
            || self.has_non_plain_multipage_line(&prepared)
        {
            return None;
        }
        let spans = self.build_multipage_spans(
            (snap, page_after, flat_start, &last_flat_range),
            (page_line_ranges, &prepared, rec.line_offset),
        )?;
        Some(Box::new(MultiPageSlot {
            props: ParaProps::clone(&resolved.props),
            para_mark_face: mark_face,
            run_script: resolved.run.east_asian_script(),
            total_lines: prepared.len(),
            spans,
        }))
    }

    fn multipage_slot_eligible(
        &self,
        (para, local_i, pstate, resolved): (&Paragraph, usize, &ParagraphChunkState, &Resolved),
        (snap, at_page_top, has_bookmark_refs): (&PreParagraphSnap, bool, bool),
    ) -> bool {
        let flags = resolved.props.flags();
        let context_clean = snap.context_ok
            && self.context_bailout().is_none()
            && snap.page_notes_before == PageNotes::default()
            && self.page_notes == PageNotes::default()
            && self.output.notes.count() == snap.notes_before
            && self.output.endnotes.len() == snap.endnotes_before
            && self.section == snap.section_before
            && self.section.line_numbers.is_none()
            && self.settings.side_margins == crate::styles::SideMargins::Section
            && self.held_borders == HeldBorders::NONE
            && !snap
                .previous_before
                .as_ref()
                .is_some_and(Previous::has_fill)
            && !self.previous.as_ref().is_some_and(Previous::has_fill);
        let props_clean = !para_has_page_break(para)
            && !pstate.is_joined(local_i)
            && !flags.keep_next
            && !flags.keep_lines
            && !flags.page_break_before
            && !flags.bidi
            && !flags.stays_at_foot()
            && !resolved.props.internal.display_equation()
            && paragraph_bailout(para, resolved, at_page_top, has_bookmark_refs).is_none()
            && !self.story_styles().show(para)
            && (at_page_top || snap.y_start > self.page_top(snap.page));
        context_clean && props_clean
    }

    fn group_multipage_lines(
        &self,
        snap: &PreParagraphSnap,
        page_after: usize,
        para_lines_len: usize,
    ) -> Option<Vec<Range<usize>>> {
        if para_lines_len == 0 {
            return None;
        }
        let page_count = page_after - snap.page + 1;
        let mut ranges = Vec::with_capacity(page_count);
        let mut cur_start = 0usize;
        for rel_p in 0..page_count {
            let target_page = snap.page + rel_p;
            let end = self.scan_page_body_lines(
                snap.lines_start,
                cur_start,
                para_lines_len,
                target_page,
            )?;
            if end == cur_start {
                return None;
            }
            ranges.push(cur_start..end);
            cur_start = end;
        }
        (cur_start == para_lines_len).then_some(ranges)
    }

    fn scan_page_body_lines(
        &self,
        lines_start: usize,
        start: usize,
        para_lines_len: usize,
        target_page: usize,
    ) -> Option<usize> {
        let mut end = start;
        while end < para_lines_len {
            let line = self.output.placed.get(lines_start + end)?;
            if line.story != LineStory::Body || line.part != StoryPart::Own {
                return None;
            }
            if line.page != target_page {
                break;
            }
            end += 1;
        }
        Some(end)
    }

    fn build_multipage_spans(
        &self,
        (snap, page_after, flat_start, last_flat_range): (
            &PreParagraphSnap,
            usize,
            usize,
            &Range<usize>,
        ),
        (page_line_ranges, prepared, line_offset): (Vec<Range<usize>>, &[Line], usize),
    ) -> Option<Vec<MultiPageSpan>> {
        let mut spans = Vec::with_capacity(page_line_ranges.len());
        for (rel_p, rel_range) in page_line_ranges.into_iter().enumerate() {
            let local_page = snap.page + rel_p;
            let items_range = self.multipage_page_items(
                local_page,
                page_after,
                (rel_p == 0, flat_start, last_flat_range),
            )?;
            let page_placed = self
                .output
                .placed
                .get(snap.lines_start + rel_range.start..snap.lines_start + rel_range.end)?;
            let first_placed = page_placed.first()?;
            let entry = multipage_entry_cursor(first_placed, rel_p == 0, snap.after_break_before);
            let fallback_bottom = if local_page == page_after {
                self.y
            } else {
                page_placed.last().map_or(entry.y, |l| l.top + l.height)
            };
            let (visual_top, visual_bottom) =
                lines_vertical_bounds_on_page(page_placed, local_page, entry.y, fallback_bottom);
            let page_prepared = prepared.get(rel_range.clone())?;
            spans.push(MultiPageSpan {
                items_range,
                lines_range: (line_offset + snap.lines_start + rel_range.start)
                    ..(line_offset + snap.lines_start + rel_range.end),
                visual_top,
                visual_bottom,
                body_top: self.body_top_of(local_page),
                body_bottom: self.body_bottom_of(local_page),
                entry,
                first_line: rel_range.start,
                text_from: page_text_origin(rel_p, page_prepared),
                lines: page_prepared.to_vec(),
                next_line: prepared.get(rel_range.end).cloned(),
            });
        }
        Some(spans)
    }

    fn multipage_page_items(
        &self,
        local_page: usize,
        page_after: usize,
        (is_first, flat_start, last_flat_range): (bool, usize, &Range<usize>),
    ) -> Option<Range<usize>> {
        if local_page >= page_after {
            return Some(last_flat_range.clone());
        }
        let page_items_len = self.output.pages.get(local_page)?.items().len();
        let body_places = self.output.page_body_places.get(local_page)?;
        let raw_start = if is_first { flat_start } else { 0 };
        let finished_start = body_places.range(raw_start..raw_start)?.start;
        (finished_start <= page_items_len).then_some(finished_start..page_items_len)
    }

    fn slot_numbering(
        &self,
        para: &Paragraph,
        local_i: usize,
        pstate: &ParagraphChunkState,
        numbering_before: &Numbering,
    ) -> Option<Box<(ListCounters, ListCounters)>> {
        let numbering_after = pstate.numbering_after(local_i, &self.numbering);
        let needs = pstate.has_label(local_i)
            || para.props.numbering.is_some()
            || !numbering_before.counters_eq(numbering_after);
        needs.then(|| {
            Box::new((
                numbering_before.counters().clone(),
                numbering_after.counters().clone(),
            ))
        })
    }

    /// The count of the section's numbered lines that a line on the page `page` goes on from,
    /// after the count `count` of the lines numbered through the page `counted_page`: none when
    /// the section numbers its lines anew on each page and `counted_page` is another page.
    fn line_count_on(&self, (count, counted_page): (i64, usize), page: usize) -> i64 {
        let anew = self
            .section
            .line_numbers
            .is_some_and(|numbers| numbers.restart == LineNumberRestart::NewPage);
        if anew && counted_page != page {
            0
        } else {
            count
        }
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
            line_count: self.output.line_count.0,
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
            counters: snap.numbering_before.counters().clone(),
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
            tops: self.tops,
            bottoms: self.bottoms,
            header_prefix_len: 0,
            first_line_idx: rec.line_offset + first_on_page,
            resume: Resume::Never,
            table_row: None,
            cells: Rc::default(),
        };
        self.fill_page_checkpoints(page_after, &ckpt, rec);
        rec.checkpoints.push(ckpt);
    }

    /// Why the paragraph that the layout just laid out does not qualify for the fast path, the
    /// first reason in the order of the checks; `None` when it qualifies.
    fn fast_bailout(
        &self,
        (para, local_i, pstate, has_bookmark_refs): (&Paragraph, usize, &ParagraphChunkState, bool),
        (same_page, moved_wholly, breaks_before_items, at_page_top): (bool, bool, bool, bool),
        (flat_ok, notes_ok, previous_before): (bool, bool, Option<&Previous>),
    ) -> Option<FastPathBailout> {
        let Some(resolved) = pstate.resolved_at(local_i) else {
            return Some(FastPathBailout::Unresolved);
        };
        let goes_at_top = previous_before.is_none_or(|p| p.next_space == NewPageSpace::Goes);
        let page_ok = same_page || (moved_wholly && goes_at_top) || breaks_before_items;
        let inner_break = !breaks_before_items && para_has_page_break(para);
        [
            (!page_ok, FastPathBailout::MultiPage),
            (inner_break, FastPathBailout::PageBreak),
            (!flat_ok, FastPathBailout::MixedItems),
            (!notes_ok, FastPathBailout::Notes),
            (pstate.is_joined(local_i), FastPathBailout::JoinedParagraph),
        ]
        .into_iter()
        .find_map(|(holds, bailout)| holds.then_some(bailout))
        .or_else(|| paragraph_bailout(para, resolved, at_page_top, has_bookmark_refs))
        .or_else(|| {
            self.story_styles()
                .show(para)
                .then_some(FastPathBailout::StoryText)
        })
        .or_else(|| self.context_bailout())
        .or_else(|| {
            (self.held_borders != HeldBorders::NONE).then_some(FastPathBailout::HeldBorders)
        })
        .or_else(|| {
            previous_before
                .is_some_and(Previous::has_fill)
                .then_some(FastPathBailout::PreviousFill)
        })
        .or_else(|| {
            (self.previous.as_ref())
                .is_some_and(Previous::has_fill)
                .then_some(FastPathBailout::Shading)
        })
    }
}

fn build_before_state(
    moved_wholly: bool,
    (y_start, line_count): (Length, i64),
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
            line_count,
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
            line_count,
        }
    }
}

/// The index of the first of `checkpoints`, the page checkpoints of a layout in page order, whose
/// place moved by `block_delta` blocks is at or after `place`, or their count when none is. The
/// places of a layout's checkpoints never go back from one page to the next, so the search
/// halves the checkpoints at each look.
fn first_checkpoint_from(
    checkpoints: &ShiftList<PageCheckpoint>,
    place: FlowPlace,
    block_delta: isize,
) -> usize {
    checkpoints.partition_point(|ckpt| {
        crate::work::count(crate::work::Counter::CheckpointsInspected, 1);
        ckpt.place().shifted(block_delta) < place
    })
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
    // Only a cached page that starts at the same place can match the new one.
    let from = first_checkpoint_from(conv.old_checkpoints, place, conv.block_delta);
    let matched = (conv.old_checkpoints.iter_from(from))
        .map(|(_, old)| old)
        .take_while(|old| old.place().shifted(conv.block_delta) == place)
        .position(|old| {
            old.matches_boundary(
                ckpt,
                conv.block_delta,
                live_notes,
                conv.old_notes,
                start_counts,
            )
        });
    let Some(offset) = matched else {
        return pause_at(ckpt, local_page, place, live_notes, rec);
    };
    rec.converged = Some((from + offset, place));
    true
}

/// Pauses the reflow at the page that `ckpt` starts, a page past the reflow's last page to lay
/// out which starts cleanly at `place`, at or after the edit's same-paragraph blocks start, when
/// the notes numbered so far are those of the cached notes and a cached page from the reflow's
/// first on starts cleanly at or after the same place: the cached pages from that page on stay
/// in place, and the paragraphs before it wait for a later reflow from `ckpt`.
/// So every paragraph that waits has the lines of an earlier layout, whose text the text map
/// keeps for it: the text before the edit, for a paragraph whose text the edit changed. The
/// cached pages kept may hold blocks whose layout changed, through the last dirty block; they
/// wait too, and the later reflows converge only after that block. Where no cached page is left
/// to keep and the cached pages end before the body does (an **unlaid tail**), the reflow pauses
/// all the same and keeps none: the paragraphs from `ckpt` to the body's end wait, those that
/// no layout placed yet with no lines.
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
    if !past_last_page || rec.no_kept_tail || !ckpt.resumable() || place < conv.same_paragraphs_from
    {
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
    let from = first_checkpoint_from(conv.old_checkpoints, place, conv.block_delta);
    let kept = (conv.old_checkpoints.iter_from(from.max(conv.start_page)))
        .inspect(|_| crate::work::count(crate::work::Counter::CheckpointsInspected, 1))
        .find(|(_, old)| old.stored().resumable())
        .map(|(page, old)| (page, old.place().shifted(conv.block_delta)));
    let Some((old_page, first_place)) = kept.or_else(|| {
        conv.unlaid_tail_end
            .map(|body_end| (conv.old_total_pages, body_end))
    }) else {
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

/// Puts each of `cells`, the cell slots that a layout noted with their pages, into the
/// checkpoint of its page among `checkpoints`, with the body block of its table, which `tables`
/// gives by the table's number, its items after the items of its page's header and footer
/// (`header_prefixes`), and its line records counted from the page's first line: the layout's
/// first line is the text map's line `line_offset`. A slot of a page without a checkpoint or of
/// a table that the walk did not see, or whose items wait for their page's end, is left out.
fn put_cell_slots(
    checkpoints: &mut [PageCheckpoint],
    (tables, line_offset): (&[(usize, usize)], usize),
    cells: Vec<(usize, CellSlot)>,
    header_prefixes: &[usize],
) {
    for (page, mut slot) in cells {
        let number = slot.table_number();
        let block = tables.iter().rev().find(|(at, _)| *at == number);
        let (Some(&(_, block)), Some(ckpt)) = (block, checkpoints.get_mut(page)) else {
            continue;
        };
        let header = header_prefixes.get(page).copied().unwrap_or(0);
        slot.items = match &slot.items {
            CellItems::Entries(_) => continue,
            placed => placed.moved(isize::try_from(header).unwrap_or(0)),
        };
        let lines = (line_offset + slot.lines.start).checked_sub(ckpt.first_line_idx);
        let (Some(first), Ok(block), Ok(first_block)) = (
            lines,
            isize::try_from(block),
            isize::try_from(ckpt.first_block_idx),
        ) else {
            continue;
        };
        slot.lines = first..first + slot.lines.len();
        Rc::make_mut(&mut ckpt.cells).push(PageCell {
            block: block - first_block,
            slot,
        });
    }
}

fn apply_page_prefixes(
    slots: &mut [Option<ParagraphSlot>],
    checkpoints: &mut [PageCheckpoint],
    (header_prefixes, body_places): (&[usize], &[BodyPlaces]),
    final_pages: &[Page],
) {
    for (idx, ckpt) in checkpoints.iter_mut().enumerate() {
        ckpt.header_prefix_len = header_prefixes.get(idx).copied().unwrap_or(0);
    }
    for slot in slots.iter_mut().flatten() {
        if slot.has_multipage() {
            slot.place_multipage_items(0, (header_prefixes, body_places), final_pages);
        } else {
            let page = slot.page;
            slot.place_items(
                header_prefixes.get(page).copied(),
                body_places.get(page),
                final_pages.get(page),
            );
        }
    }
}

fn finalize_reflow_slots(
    touched: Vec<(usize, ParagraphSlot)>,
    start_page: usize,
    (header_prefixes, body_places): (&[usize], &[BodyPlaces]),
    stamped_pages: &[Page],
) -> Vec<(usize, Option<ParagraphSlot>)> {
    touched
        .into_iter()
        .map(|(idx, mut slot)| {
            if slot.has_multipage() {
                slot.place_multipage_items(
                    start_page,
                    (header_prefixes, body_places),
                    stamped_pages,
                );
            } else {
                let local_p = slot.page.saturating_sub(start_page);
                slot.place_items(
                    header_prefixes.get(local_p).copied(),
                    body_places.get(local_p),
                    stamped_pages.get(local_p),
                );
            }
            (idx, Some(slot))
        })
        .collect()
}

/// One page's line range and cursor bounds produced by dry-run multi-page pagination.
struct DryPageSlice {
    range: Range<usize>,
    entry: PageCursor,
    end_y: Length,
    end_y_rest: i64,
    end_y_twips: Option<TwipsRest>,
}

/// Whether two slices of prepared lines for the same page produce bit-identical drawn items and
/// `TextMap` lines, allowing paragraph-wide `TextPlace` offsets (`in_run`/`in_side`/`in_paragraph`)
/// to shift uniformly as long as `run`, `starts_buffer`, and `starts_piece` stay identical.
fn page_lines_equivalent(
    old: &[Line],
    new: &[Line],
    text_from: ((u32, u32), (u32, u32)),
    piece_len: Option<usize>,
) -> bool {
    old.len() == new.len()
        && old
            .iter()
            .zip(new)
            .all(|(a, b)| line_equivalent(a, b, text_from, piece_len))
}

fn line_equivalent(
    a: &Line,
    b: &Line,
    text_from: ((u32, u32), (u32, u32)),
    piece_len: Option<usize>,
) -> bool {
    a.end == b.end
        && a.kept == b.kept
        && a.wrapped == b.wrapped
        && a.hung == b.hung
        && a.anchors == b.anchors
        && a.hyphen == b.hyphen
        && a.written_end_spaces == b.written_end_spaces
        && a.wraps_into_rtl_letter == b.wraps_into_rtl_letter
        && a.display_align == b.display_align
        && a.placed.len() == b.placed.len()
        && a.placed
            .iter()
            .zip(&b.placed)
            .all(|(pa, pb)| placed_equivalent(pa, pb, text_from, piece_len))
}

fn placed_equivalent(
    a: &Placed,
    b: &Placed,
    text_from: ((u32, u32), (u32, u32)),
    piece_len: Option<usize>,
) -> bool {
    a.x == b.x
        && a.advance == b.advance
        && a.leader == b.leader
        && a.tab == b.tab
        && match (&a.piece, &b.piece) {
            (Piece::Glyph(ga), Piece::Glyph(gb)) => glyph_equivalent(ga, gb, text_from, piece_len),
            (pa, pb) => pa == pb,
        }
}

fn page_text_origin(rel_page: usize, page_lines: &[Line]) -> (u32, u32) {
    if rel_page == 0 {
        (0, 0)
    } else {
        let from = page_lines.first().map_or(0, first_text_place);
        (from, from)
    }
}

fn multipage_entry_cursor(
    first_placed: &PlacedLine,
    is_first_page: bool,
    after_break_before: bool,
) -> PageCursor {
    let before = if is_first_page {
        first_placed.before
    } else {
        Length::ZERO
    };
    PageCursor {
        y: first_placed.top,
        y_rest: first_placed.top_rests.0,
        y_twips: first_placed.top_rests.1.map(|rest| TwipsRest {
            at: first_placed.top,
            rest,
        }),
        own_space_before: before,
        first_space_before: before,
        after_break: if is_first_page {
            after_break_before
        } else {
            true
        },
        started: true,
    }
}

fn multipage_span_unchanged(
    (span, props_same, is_last_span): (&MultiPageSpan, bool, bool),
    (old_total, new_total, piece_len): (usize, usize, Option<usize>),
    (slice, page_lines, next_line, text_origin): (
        &DryPageSlice,
        &[Line],
        Option<&Line>,
        (u32, u32),
    ),
) -> bool {
    let next_same = match (span.next_line.as_ref(), next_line) {
        (None, None) => true,
        (Some(prev_next), Some(live_next)) => {
            let prev_origin = (first_text_place(prev_next), first_text_place(prev_next));
            let live_origin = (first_text_place(live_next), first_text_place(live_next));
            line_equivalent(prev_next, live_next, (prev_origin, live_origin), None)
        }
        _ => false,
    };
    props_same
        && span.entry == slice.entry
        && span.first_line == slice.range.start
        && (!is_last_span || old_total == new_total)
        && page_lines_equivalent(
            &span.lines,
            page_lines,
            (span.text_from, text_origin),
            piece_len,
        )
        && next_same
}

fn glyph_equivalent(
    a: &Glyph,
    b: &Glyph,
    (old_from, new_from): ((u32, u32), (u32, u32)),
    piece_len: Option<usize>,
) -> bool {
    if a.place.run != b.place.run || a.place.starts_buffer != b.place.starts_buffer {
        return false;
    }
    if let Some(len) = piece_len
        && a.place.starts_piece(old_from, len) != b.place.starts_piece(new_from, len)
    {
        return false;
    }
    let mut normalized = *b;
    normalized.place = a.place;
    *a == normalized
}
