//! The one walk through the blocks of a body: a whole layout, a streaming layout that pauses
//! between slices, and a recorded layout of the editor take the same steps over the sections,
//! the runs of paragraphs, the tables and the row starts of a body. The layout cursor holds
//! where the walk stands between two steps, the layout budget says when it pauses, and a body
//! observer sees each paragraph, table and row start without changing a decision of the layout.

use crate::body::{Block, Paragraph};
use crate::table::Table;

use super::paragraph::ParagraphChunkState;
use super::sections::SectionFlow;
use super::table::RowStart;
use super::{Layout, Rest, columns, goes_on, paragraph_chunks, paragraphs_in_chunk};

/// Where a layout of a body stands between two of its steps: the section, the block at which
/// the section's blocks start, how far the section started, and where its blocks stand.
#[derive(Default)]
pub(crate) struct LayoutCursor {
    section_index: usize,
    section_begin: usize,
    entry: SectionEntry,
    blocks: BlockCursor,
    /// The body blocks laid out so far, for reports of progress.
    pub(crate) blocks_done: usize,
}

impl LayoutCursor {
    /// The cursor of a layout that goes on from the page that body block `first_block` of section
    /// `section_index` starts, or the row start `row` of that block's table, of an earlier
    /// layout: the page's state stands restored, after the start of its section, unless the
    /// page is the body's first.
    pub(super) fn at_page(
        (section_index, first_block): (usize, usize),
        row: Option<RowStart>,
    ) -> Self {
        let entry = if (section_index, first_block) == (0, 0) {
            SectionEntry::New
        } else {
            SectionEntry::Restored
        };
        Self {
            section_index,
            section_begin: first_block,
            entry,
            blocks: BlockCursor {
                row_start: row,
                ..BlockCursor::default()
            },
            blocks_done: 0,
        }
    }

    /// Whether the layout went through every one of the body's `section_count` sections.
    #[must_use]
    pub(crate) const fn is_done(&self, section_count: usize) -> bool {
        self.section_index >= section_count
    }

    /// Goes on to the next section, whose blocks start at `next_begin` when it is known.
    fn advance_section(&mut self, next_begin: Option<usize>) {
        if let Some(end) = next_begin {
            self.section_begin = end;
        }
        self.section_index += 1;
        self.entry = SectionEntry::New;
        self.blocks = BlockCursor::default();
    }
}

/// How far the layout started the section at the cursor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SectionEntry {
    /// The section has not started: the layout starts it, decides whether its columns balance,
    /// and starts its blocks.
    #[default]
    New,
    /// The section started before the page from which the layout goes on: the layout takes
    /// the section's end from its blocks and starts its blocks.
    Restored,
    /// The layout started the section and its blocks.
    Entered,
}

/// Where the walk through the blocks of a section, or of another story, stands: the chunk of
/// [`paragraph_chunks`], the paragraph of that chunk's run at which it starts, the floating
/// table that the next table goes on, the run of paragraphs that paused inside, and the row
/// start of the chunk's table from which its rows go on.
#[derive(Default)]
pub(super) struct BlockCursor {
    chunk_index: usize,
    first_paragraph: usize,
    joined_table: Option<Table>,
    paragraph_chunk: Option<ParagraphChunkState>,
    row_start: Option<RowStart>,
}

impl BlockCursor {
    /// The cursor at `start`, when the blocks before it are laid out already and the layout
    /// stands at the mark of its paragraph.
    const fn at(start: columns::BlockStart) -> Self {
        Self {
            chunk_index: start.chunk,
            first_paragraph: start.paragraph,
            joined_table: None,
            paragraph_chunk: None,
            row_start: None,
        }
    }

    /// Goes on to the next chunk, from its first paragraph.
    fn next_chunk(&mut self) {
        self.chunk_index += 1;
        self.first_paragraph = 0;
        self.row_start = None;
    }
}

/// When a walk through a body pauses: once the body has `stop_pages` finished pages, or once it
/// laid out `max_blocks` blocks in this walk; and how many it laid out.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Budget {
    stop_pages: Option<usize>,
    max_blocks: usize,
    spent: usize,
}

impl Budget {
    /// The budget that pauses at `stop_pages` finished pages or after `max_blocks` blocks.
    #[must_use]
    pub(crate) const fn new(stop_pages: Option<usize>, max_blocks: usize) -> Self {
        Self {
            stop_pages,
            max_blocks,
            spent: 0,
        }
    }

    /// The budget of a walk that goes to the body's end.
    #[must_use]
    pub(crate) const fn unlimited() -> Self {
        Self::new(None, usize::MAX)
    }

    /// The paragraphs that one step of a run may lay out: what the budget has left, and at
    /// least one.
    const fn remaining(&self) -> usize {
        let left = self.max_blocks.saturating_sub(self.spent);
        if left == 0 { 1 } else { left }
    }

    /// Counts `blocks` blocks that the walk stepped through.
    fn spend(&mut self, blocks: usize) {
        self.spent += blocks;
        crate::work::count(crate::work::Counter::BlocksVisited, blocks);
    }

    /// Whether the walk pauses now, with `pages` finished pages.
    fn reached(&self, pages: usize) -> bool {
        self.stop_pages.is_some_and(|stop| pages >= stop) || self.spent >= self.max_blocks
    }
}

/// What sees a walk through a body: each paragraph, each table that lays out alone and each
/// row start, with the body block and the section where it lies. A hook that returns `false`
/// stops the walk there, as the editor's recorder does where the pages meet an earlier layout.
/// The hooks change no decision of the layout; the walk that nothing sees is `()`.
pub(super) trait BodyObserver {
    /// Whether the observer sees each paragraph and row start apart: the walk then lays out
    /// one paragraph in each step and stops a table's rows at each page that starts between
    /// them, from which the rows go on.
    fn sees_each_block(&self) -> bool {
        false
    }

    /// Starts the layout of the run of paragraphs `group` at its paragraph `first`.
    fn begin_paragraphs(
        &mut self,
        layout: &mut Layout<'_>,
        group: &[&Paragraph],
        first: usize,
    ) -> ParagraphChunkState {
        layout.begin_paragraph_chunk(group, first)
    }

    /// Sees the layout before paragraph `index` of `group`, body block `place`.
    fn before_paragraph(
        &mut self,
        _layout: &mut Layout<'_>,
        _state: &ParagraphChunkState,
        (_group, _index): (&[&Paragraph], usize),
        _place: (usize, usize),
    ) -> bool {
        true
    }

    /// Sees the layout after paragraph `index` of `group`, body block `place`, which started
    /// with `pages` finished pages.
    fn after_paragraph(
        &mut self,
        _layout: &mut Layout<'_>,
        _state: &ParagraphChunkState,
        (_group, _index): (&[&Paragraph], usize),
        (_place, _pages): ((usize, usize), usize),
    ) -> bool {
        true
    }

    /// Sees the layout before the table of body block `place`, which lays out alone, not as
    /// rows of a floating table before or after it.
    fn before_table(&mut self, _layout: &Layout<'_>, _place: (usize, usize)) -> bool {
        true
    }

    /// Sees the page that starts now with the row start `start` of the table of body block
    /// `place`, before its rows go on.
    fn at_row_start(
        &mut self,
        _layout: &Layout<'_>,
        _place: (usize, usize),
        _start: &RowStart,
    ) -> bool {
        true
    }
}

impl BodyObserver for () {}

/// A run of paragraphs of a walk: the paragraphs, the blocks after them, and the body block
/// and section of the first.
struct Run<'r> {
    group: &'r [&'r Paragraph],
    rest: Rest<'r>,
    place: (usize, usize),
}

impl Layout<'_> {
    /// Lays out the blocks of each section of the body `blocks` in turn, as a whole layout
    /// does.
    pub(super) fn sections_flow(&mut self, blocks: &[Block]) {
        let mut cursor = LayoutCursor::default();
        self.step_body(blocks, &mut cursor, &mut Budget::unlimited(), &mut ());
    }

    /// Walks the body `blocks` from `cursor` until `budget` pauses it or every section is laid
    /// out, as the streaming layout does in each of its slices.
    pub(crate) fn stream_body(
        &mut self,
        blocks: &[Block],
        cursor: &mut LayoutCursor,
        budget: &mut Budget,
    ) {
        self.step_body(blocks, cursor, budget, &mut ());
    }

    /// Lays out `blocks` from `start`, as [`Self::blocks`] does, when the blocks before it are
    /// laid out already and the layout stands at the mark of `start`'s paragraph.
    pub(super) fn blocks_from(&mut self, blocks: &[Block], start: columns::BlockStart) {
        self.enter_blocks();
        let mut walk = BlockCursor::at(start);
        let _ = self.step_blocks(blocks, (0, 0), &mut walk, &mut Budget::unlimited(), &mut ());
        self.leave_blocks();
    }

    /// Walks the body `blocks` from `cursor` until `budget` pauses it, `observer` stops it or
    /// every section is laid out.
    pub(super) fn step_body<O: BodyObserver>(
        &mut self,
        blocks: &[Block],
        cursor: &mut LayoutCursor,
        budget: &mut Budget,
        observer: &mut O,
    ) {
        let section_count = self.sections.count();
        while cursor.section_index < section_count {
            if !self.step_section(blocks, cursor, budget, observer)
                || budget.reached(self.output.pages.len())
            {
                return;
            }
        }
    }

    /// Walks the section at `cursor`; says whether the section ended, so that the walk goes on.
    fn step_section<O: BodyObserver>(
        &mut self,
        blocks: &[Block],
        cursor: &mut LayoutCursor,
        budget: &mut Budget,
        observer: &mut O,
    ) -> bool {
        let spent = budget.spent;
        let (index, begin) = (cursor.section_index, cursor.section_begin);
        let entry = &mut cursor.entry;
        let walk = &mut cursor.blocks;
        let outcome = self.flow_section(blocks, (index, begin), *entry, |layout, part| {
            if *entry != SectionEntry::Entered {
                layout.enter_blocks();
                *entry = SectionEntry::Entered;
            }
            let on = layout.row_starts.set_on(observer.sees_each_block());
            let ended = layout.step_blocks(part, (begin, index), walk, budget, observer);
            layout.row_starts.set_on(on);
            if ended {
                layout.leave_blocks();
            }
            ended
        });
        cursor.blocks_done += budget.spent - spent;
        match outcome {
            SectionFlow::Missing => cursor.advance_section(None),
            SectionFlow::Balanced { end, block_count } => {
                cursor.blocks_done += block_count;
                budget.spend(block_count.max(1));
                cursor.advance_section(Some(end));
            }
            SectionFlow::Paused => return false,
            SectionFlow::Finished {
                end,
                trailing_empty,
            } => {
                cursor.blocks_done += usize::from(trailing_empty);
                cursor.advance_section(Some(end));
            }
        }
        true
    }

    /// Walks `part`, the blocks of a section from its body block `base` of section `section`,
    /// or the blocks of another story, from `walk`; says whether it reached their end.
    fn step_blocks<O: BodyObserver>(
        &mut self,
        part: &[Block],
        (base, section): (usize, usize),
        walk: &mut BlockCursor,
        budget: &mut Budget,
        observer: &mut O,
    ) -> bool {
        let chunks = paragraph_chunks(part);
        let mut offset: usize = chunks.iter().take(walk.chunk_index).map(|c| c.len()).sum();
        while let Some(&chunk) = chunks.get(walk.chunk_index) {
            let place = (base + offset, section);
            if !self.step_chunk(&chunks, place, walk, budget, observer) {
                return false;
            }
            walk.next_chunk();
            offset += chunk.len();
            if budget.reached(self.output.pages.len()) {
                return false;
            }
        }
        true
    }

    /// Walks the chunk of `chunks` at `walk`, whose first block is body block `place`; says
    /// whether it reached the chunk's end.
    fn step_chunk<O: BodyObserver>(
        &mut self,
        chunks: &[&[Block]],
        place: (usize, usize),
        walk: &mut BlockCursor,
        budget: &mut Budget,
        observer: &mut O,
    ) -> bool {
        let index = walk.chunk_index;
        let Some(&chunk) = chunks.get(index) else {
            return true;
        };
        // A table is a chunk of its own, so the block after it starts the next chunk.
        let rest = Rest(chunks.get(index + 1..).unwrap_or_default());
        // A chunk that the walk goes on inside noted its start already.
        if walk.paragraph_chunk.is_none() && walk.row_start.is_none() {
            self.note_chunk(index);
        }
        match chunk.first() {
            Some(Block::Table(table)) => {
                let next = chunks.get(index + 1).and_then(|next| next.first());
                let after = chunks.get(index + 1..).unwrap_or_default();
                self.step_table(
                    (chunk, table),
                    (next, after, rest),
                    place,
                    walk,
                    budget,
                    observer,
                )
            }
            Some(Block::Paragraph(_)) => {
                self.clear_joined_table_chain();
                let group = paragraphs_in_chunk(chunk);
                let run = Run {
                    group: &group,
                    rest,
                    place,
                };
                self.step_paragraphs(&run, walk, budget, observer)
            }
            None => true,
        }
    }

    /// Walks the run of paragraphs `run` from `walk`; says whether it reached the run's end.
    fn step_paragraphs<O: BodyObserver>(
        &mut self,
        run: &Run<'_>,
        walk: &mut BlockCursor,
        budget: &mut Budget,
        observer: &mut O,
    ) -> bool {
        let mut state = match walk.paragraph_chunk.take() {
            Some(state) => state,
            None => observer.begin_paragraphs(self, run.group, walk.first_paragraph),
        };
        while state.index < run.group.len() {
            if !self.step_paragraph(run, &mut state, budget, observer) {
                walk.paragraph_chunk = Some(state);
                return false;
            }
        }
        true
    }

    /// Takes one step through the run `run` from its paragraph at `state`: one paragraph when
    /// the observer sees each, else as many as the budget has left. Says whether the walk goes
    /// on.
    fn step_paragraph<O: BodyObserver>(
        &mut self,
        run: &Run<'_>,
        state: &mut ParagraphChunkState,
        budget: &mut Budget,
        observer: &mut O,
    ) -> bool {
        let index = state.index;
        self.ensure_chunk_resolved(state, run.group, index);
        let place = (run.place.0 + index, run.place.1);
        if !observer.before_paragraph(self, state, (run.group, index), place) {
            return false;
        }
        let pages = self.output.pages.len();
        let most = if observer.sees_each_block() {
            1
        } else {
            budget.remaining()
        };
        let (done, count) = self.flow_step(run.group, run.rest, state, budget.stop_pages, most);
        budget.spend(count);
        if !observer.after_paragraph(self, state, (run.group, index), (place, pages)) {
            return false;
        }
        done || !budget.reached(self.output.pages.len())
    }

    /// Walks the table chunk `chunk`, whose table `table` is body block `place`, with the block
    /// after it (`next`) and the blocks after it (`rest`): lays the table out, or its rows from
    /// the cursor's row start, and goes on with its rows from each row start at which they
    /// stop. Says whether it reached the table's end.
    fn step_table<O: BodyObserver>(
        &mut self,
        (chunk, table): (&[Block], &Table),
        (next, after, rest): (Option<&Block>, &[&[Block]], Rest<'_>),
        place: (usize, usize),
        walk: &mut BlockCursor,
        budget: &mut Budget,
        observer: &mut O,
    ) -> bool {
        let stop = if let Some(start) = walk.row_start.take() {
            budget.spend(1);
            Some(start)
        } else {
            let joined = self.joined_table_chain.is_some() || self.table_joins_next(table, next);
            let alone = walk.joined_table.is_none() && !goes_on(table, next) && !joined;
            if alone && !observer.before_table(self, place) {
                return false;
            }
            budget.spend(self.step_table_chunk(chunk, next, after, rest, &mut walk.joined_table));
            self.stopped_rows(observer)
        };
        self.go_on_rows((table, rest), place, stop, walk, observer)
    }

    /// Goes on with the rows of the table `table` of body block `place` from the row start
    /// `stop` and from each row start at which they stop again; says whether they ended.
    fn go_on_rows<O: BodyObserver>(
        &mut self,
        (table, rest): (&Table, Rest<'_>),
        place: (usize, usize),
        mut stop: Option<RowStart>,
        walk: &mut BlockCursor,
        observer: &mut O,
    ) -> bool {
        while let Some(start) = stop {
            if !observer.at_row_start(self, place, &start) {
                walk.row_start = Some(start);
                return false;
            }
            self.table_resumed(table, rest, &start);
            stop = self.stopped_rows(observer);
        }
        true
    }

    /// The row start at which the rows of the table just laid out stopped, when the observer
    /// sees each row start.
    fn stopped_rows<O: BodyObserver>(&mut self, observer: &O) -> Option<RowStart> {
        if observer.sees_each_block() {
            self.row_starts.take_stop()
        } else {
            None
        }
    }

    /// Lays out one table chunk, carrying any floating table that continues into the following
    /// table via `joined` across chunks. Returns the number of table blocks stepped.
    fn step_table_chunk(
        &mut self,
        chunk: &[Block],
        next: Option<&Block>,
        after: &[&[Block]],
        rest: Rest<'_>,
        joined: &mut Option<Table>,
    ) -> usize {
        let mut count = 0usize;
        for block in chunk {
            if let Block::Table(table) = block {
                let more = goes_on(table, next);
                match joined.as_mut() {
                    Some(whole) => whole.rows.extend(table.rows.iter().cloned()),
                    None if more => *joined = Some(Table::clone(table)),
                    None => {
                        let (join, tail_plans) = self.begin_joined_table(table, next, after);
                        self.table_with_join(table, rest, join, tail_plans);
                    }
                }
                if let Some(whole) = joined.take_if(|_| !more) {
                    self.clear_joined_table_chain();
                    self.table(&whole, rest);
                }
                count += 1;
            }
        }
        count
    }
}
