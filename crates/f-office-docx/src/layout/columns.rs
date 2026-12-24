//! Text columns: a section's body fills its columns from left to right, a line that does not
//! fit continues at the top of the next column, and only the last column moves on to the next
//! page. Before a continuous section break, the columns of the page share their text evenly.

use std::rc::Rc;

use f_office_paint::{Item, Rect, Rgb};
use f_office_units::Length;

use crate::body::{Block, Section};
use crate::params::{COLUMN_SEPARATOR_WIDTH, MAX_BALANCE_TRIALS};
use crate::quirks::Quirks;
use crate::warnings::Limit;

use super::{Layout, decisions};

/// While the columns of a section are balanced: the lowest position that they may fill,
/// whether the layout ran past the last column, how the target balances them, and the number of
/// placed lines before the trial's first line.
#[derive(Clone, Copy, Debug)]
pub(super) struct Balance {
    pub(super) limit: Length,
    pub(super) overflowed: bool,
    pub(super) rule: decisions::ColumnBalance,
    pub(super) first_line: usize,
}

/// Where a layout of a section's blocks starts: the chunk of [`Layout::blocks`] and the
/// paragraph of that chunk's run of paragraphs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct BlockStart {
    pub(super) chunk: usize,
    pub(super) paragraph: usize,
}

/// Why a section's multi-column blocks are balanced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BalanceKind {
    /// Before a continuous section break on the same page.
    Continuous,
    /// At the end of the document before endnotes in compatibility mode 15+.
    BeforeEndnotes,
}

/// While the first layout of a section of balanced columns keeps them: how deep the layout of
/// blocks is, the section's own blocks being the first level, the active endnote index (0 for
/// body blocks), the chunk of the section's blocks being laid out, and the mark of the first
/// paragraph of the section's blocks that starts on the newest page, with that page, endnote
/// index, and where the paragraph's layout starts.
#[derive(Default)]
pub(super) struct PageMarks {
    depth: usize,
    note_index: usize,
    chunk: usize,
    first: Option<(usize, usize, BlockStart, Mark)>,
    /// While laying out a section-level paragraph before its first line is drawn: the paragraph's
    /// index, the page count when it began, and the chunk's `run_start`.
    active: Option<(usize, usize, crate::numbering::Numbering, super::TableChain)>,
}

/// Whether the first paragraph of a section whose columns are balanced is still to come: the
/// space after of the paragraph before it lies above all columns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SectionTop {
    /// The columns have their top.
    #[default]
    Placed,
    /// The next paragraph of the body sets the top of the columns below that space after.
    Pending,
}

/// How the trials of balanced columns end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trials {
    /// The blocks fit below the limit of the last trial.
    Fit,
    /// The blocks fit below no limit that the page has room for.
    NoFit,
    /// The blocks fit within no trial of [`MAX_BALANCE_TRIALS`].
    Limit,
}

/// What a layout has done up to a point, so that it can go back there and try again. It
/// keeps the warnings too, so that the layout that a rewind takes back adds none: the layout
/// after the rewind gives them again. [`Layout::mark`] names every field of the layout,
/// [`OutputMark::of`] every field of its output, and [`Layout::rewind`] every field of the
/// mark, so that a new field does not compile until it is sorted. Its first part is the row mark ([`RowMark`]), which a
/// row's trial takes back too, so that each field is noted and taken back in one place.
pub(super) struct Mark {
    row: RowMark,
    behind: usize,
    front: usize,
    bands: usize,
    squares: usize,
    frame_boxes: usize,
    previous: Option<super::Previous>,
    y: Length,
    y_rest: i64,
    y_twips: Option<super::TwipsRest>,
    started: bool,
    after_break: bool,
    alone_break: Option<super::Previous>,
    column: super::Column,
    column_index: usize,
    column_top: Length,
    column_ends: Vec<Length>,
    section_top: SectionTop,
    output: OutputMark,
}

/// What the layout has written before a trial of a table row (a row mark), which it takes back when it lays the row out again: the items, the placed
/// lines, the numbering, the count of the tables that number the cells of the line records,
/// the pictures and inline drawings that the pieces of the row's lines name, the record of
/// styled text with the number of the last chapter heading, the last paragraph of the
/// previous section and the keep chain of the table before, which the first paragraph after
/// the mark takes, the comments' record, the wraps found of drawings placed from a page, the later anchors found,
/// the bookmark records of page number texts and number contexts, the current page's footnotes,
/// and the endnotes and footnote numbers allocated during the trial. So a trial leaves none of
/// them as it found them, and the layout after the rewind writes them as a layout without the
/// trial would. It is the first part of every
/// [`Mark`] too. Of the other fields that a mark keeps, a row's trial changes none that the
/// layout after it reads, or the field is an open gap:
///
/// - the items behind and in front of the text: a floating drawing in a cell stays in the
///   items (`cell_drawing`);
/// - the bands and frame boxes: a frame in a cell keeps neither (`keep_frame_box`,
///   `wrap_frame`);
/// - the wrap squares: each cell lays out its content with its own (`swap_cell_state`);
/// - the paragraph before and the column: each cell sets them before its content (`content`),
///   so between two rows the column is the last cell's after a trial as after a row, and the
///   table sets back the column outside it and no paragraph before after its last row;
/// - whether a paragraph has been laid out: a cell's paragraph sets it, which the layout after
///   the trial sets again, and only a paragraph outside a cell reads it (`space_before`);
/// - whether the last line broke the page or the column: the table sets it to no before its
///   rows (`Layout::table`), and a line in a cell, which does not paginate (`Layout::line`),
///   sets it to no;
/// - the column's index, top and ends, and the pages: they change at a page or column break,
///   at the start of a page or section, or above balanced columns, which no cell reaches, so
///   a trial ends no page or column;
/// - the warnings and the story warnings: a warnings trial around each row's trial takes them
///   back (`PassOutput::start_trial`), and a row that splits measures its header rows
///   without warnings (`layout_without_warnings`);
/// - the place down the page: each cell sets it before its content, and the callers lay the
///   row out again from the top that they hold or on the next page. Open gap: a row that is
///   the first thing on its page and does not split is laid out again from the place that its
///   trials left (`Layout::row`).
pub(super) struct RowMark {
    /// The count of the items, where the row's items start.
    pub(super) items: usize,
    /// The count of the placed lines, where the row's line records start.
    pub(super) lines: usize,
    /// The count of the cell slots ([`super::table::CellSlot`]).
    cell_slots: usize,
    /// The count of the cell clips ([`super::table::CellClips`]).
    clips: usize,
    /// The count of the fills that went into the fills entries of earlier rows' merged
    /// regions (`PageItems::region_fill_count`).
    region_fills: usize,
    numbering: crate::numbering::Numbering,
    tables: usize,
    pictures: usize,
    drawings: usize,
    styled: Option<super::style_refs::RecordMark>,
    chapter_number: Option<i64>,
    section_previous: Option<super::Previous>,
    table_chain: super::TableChain,
    markup_mark: super::markup::MarkupMark,
    found: super::WrapCounts,
    body_floatings: usize,
    found_later: usize,
    bookmarks: usize,
    bookmark_numbers: usize,
    page_notes: super::notes::PageNotes,
    endnotes: usize,
    flushed_endnotes: usize,
    note_numbers: usize,
}

/// The part of a [`Mark`] that the layout's output gives, but for its part in the
/// [`RowMark`].
struct OutputMark {
    pages: usize,
    note_places: super::notes::NotePlaces,
    warnings: crate::Warnings,
    story_warnings: Vec<(super::output::StoryKey, crate::Warnings)>,
}

impl OutputMark {
    /// Notes what `output` holds so far. It names every field of the output, in the groups of
    /// [`Layout::mark`].
    fn of(output: &super::output::PassOutput) -> Self {
        let super::output::PassOutput {
            // Kept.
            pages,
            notes,
            warnings,
            story_warnings,
            // Kept by the row mark (`Layout::row_mark`).
            placed: _,
            cell_slots: _,
            pictures: _,
            drawings: _,
            tables: _,
            styled: _,
            chapter_number: _,
            endnotes: _,
            flushed_endnotes: _,
            found: _,
            found_later: _,
            found_bookmarks: _,
            found_numbers: _,
            // Changed only when a page starts, as `Layout::mark` says, or when the body's
            // layout ends.
            page_infos: _,
            page_body_places: _,
            page_numbers: _,
            body_areas: _,
            // A record that the end of the pass compares with the footnotes of each page; an
            // entry of a trial counts as one of the layout that it gives.
            margin_notes: _,
            blank_pages: _,
            style_pages: _,
            // Open gap: a trial's numbered lines stay counted.
            line_count: _,
            // A record for tools, in which a later entry of a table that a trial starts again
            // wins.
            table_columns: _,
            // A count that only numbers story parts, so a number that a trial took stays taken,
            // and the current part, set around the endnotes as `endnote` is.
            story_parts: _,
            story_frame_wraps: _,
        } = output;
        Self {
            pages: pages.len(),
            note_places: notes.places(),
            warnings: warnings.clone(),
            story_warnings: story_warnings.clone(),
        }
    }
}

impl Layout<'_> {
    /// Takes the columns of the current section, with their top at the current position.
    pub(super) fn set_columns(&mut self) {
        self.columns = areas(&self.section, &self.context.quirks);
        self.column_index = 0;
        self.column_top = self.y;
        self.column_ends.clear();
        if let Some(&(left, width)) = self.columns.first() {
            self.column.left = left;
            self.column.origin = left;
            self.column.width = width;
        }
    }

    /// Paints the lines between the text columns of the section on the page being filled, as
    /// its columns end there, where the section asks for them (`w:sep`) and the target draws
    /// them ([`decisions::column_separators`]).
    pub(super) fn paint_column_separators(&mut self) {
        if !self.section.columns.separator || self.columns.len() < 2 || self.story.is_some() {
            return;
        }
        let lines = decisions::column_separators(&self.context.quirks, || self.separator_lines());
        self.items.extend(lines.into_iter().flatten());
    }

    /// The lines between the text columns of the page being filled: one in each space between
    /// two neighboring columns that both hold a line of the body outside tables below the
    /// columns' top, its left edge on the dot nearest to half its width left of the space's
    /// middle, from the dot nearest to the columns' top to the dot nearest to the bottom of the
    /// lowest such line of all the columns. The lines of the paragraph that ends the section do
    /// not count when they draw nothing.
    fn separator_lines(&self) -> Vec<Item> {
        let page = self.output.pages.len();
        let mut bottoms: Vec<Option<Length>> = vec![None; self.columns.len()];
        let lines = self.output.placed.iter().rev();
        for line in lines.take_while(|line| line.page == page) {
            let counts = line.story == super::LineStory::Body
                && line.area == super::LineArea::OutsideTables
                && line.top >= self.column_top
                && !(self
                    .section_end_paragraph
                    .is_some_and(|(id, _)| id == line.paragraph)
                    && line.drawn.is_empty());
            let column = self
                .columns
                .iter()
                .position(|&(left, _)| left == line.column_left);
            if let Some(bottom) = column
                .filter(|_| counts)
                .and_then(|index| bottoms.get_mut(index))
            {
                let end = line.top + line.height;
                *bottom = Some(bottom.map_or(end, |b| b.max(end)));
            }
        }
        let Some(lowest) = bottoms.iter().flatten().copied().reduce(Length::max) else {
            return Vec::new();
        };
        let device = &self.device;
        let width = device.snap(COLUMN_SEPARATOR_WIDTH);
        let (top, bottom) = (device.snap(self.column_top), device.snap(lowest));
        self.columns
            .iter()
            .zip(&bottoms)
            .zip(self.columns.iter().zip(&bottoms).skip(1))
            .filter(|((_, a), (_, b))| a.is_some() && b.is_some())
            .map(|((&first, _), (&second, _))| {
                // The columns of a right-to-left section lie from the right.
                let (left, right) = if first.0 <= second.0 {
                    (first, second)
                } else {
                    (second, first)
                };
                let middle = (left.0 + left.1 + right.0).div_toward_zero(2);
                Item::Rect(Rect {
                    x: device.snap(middle - width.div_toward_zero(2)),
                    y: top,
                    width,
                    height: bottom - top,
                    color: Rgb::BLACK,
                })
            })
            .collect()
    }

    /// The snapped midpoints of the gutters between `column` and its physical left and right
    /// neighbors among `filled`, or `None` on sides with no populated neighbor.
    fn column_gutter_bounds(
        &self,
        filled: &[(Length, Length)],
        column: usize,
    ) -> (Option<Length>, Option<Length>) {
        let Some(&(cur_left, cur_width)) = filled.get(column) else {
            return (None, None);
        };
        let cur_right = cur_left + cur_width;
        let left_neighbor = filled
            .iter()
            .map(|&(l, w)| l + w)
            .filter(|&right| right <= cur_left)
            .max();
        let right_neighbor = filled
            .iter()
            .map(|&(l, _)| l)
            .filter(|&left| left >= cur_right)
            .min();
        let midpoint = |a: Length, b: Length| self.device.snap((a + b).div_toward_zero(2));
        (
            left_neighbor.map(|right| midpoint(right, cur_left)),
            right_neighbor.map(|left| midpoint(cur_right, left)),
        )
    }

    /// Clips recorded inline pictures of the current paragraph to the paragraph's vertical band on
    /// this page and column, and forwards multi-column body pictures for deferred gutter clipping.
    pub(super) fn flush_paragraph_pictures(&mut self) {
        let (band, pending) = self.items.take_paragraph_pictures();
        let Some((band_top, band_bottom)) = band else {
            return;
        };
        for clip in pending {
            let raw = super::metafile::PictureCut::Line {
                top: band_top,
                bottom: band_bottom,
                left: None,
                right: None,
            };
            let cut = match clip.dot_shift {
                Some(shift) => raw.moved(shift),
                None => raw.snapped(&self.device),
            };
            for at in clip.entries.clone() {
                if let Some(item) = self.items.item_mut(at) {
                    super::metafile::clip_item_to(item, clip.bounds, cut);
                }
            }
            if let Some(column) = clip.column {
                self.items
                    .push_column_picture(super::page_items::ColumnPictureClip {
                        entries: clip.entries,
                        column,
                        bounds: clip.bounds,
                        cut_down: cut.down(),
                    });
            }
        }
    }

    /// Clips recorded multi-column DrawingML inline pictures horizontally at the snapped midpoints
    /// of neighboring columns that hold content in this multi-column block (`0..=column_index`).
    pub(super) fn clip_column_pictures(&mut self) {
        self.flush_paragraph_pictures();
        let pending = self.items.take_column_pictures();
        if pending.is_empty() || self.story.is_some() || self.columns.len() < 2 {
            return;
        }
        let filled = self
            .columns
            .get(..=self.column_index)
            .unwrap_or(&self.columns)
            .to_vec();
        if filled.len() < 2 {
            return;
        }
        for clip in pending {
            let (left, right) = self.column_gutter_bounds(&filled, clip.column);
            let cut = super::metafile::PictureCut::Line {
                top: clip.cut_down.0,
                bottom: clip.cut_down.1,
                left,
                right,
            };
            for at in clip.entries {
                if let Some(item) = self.items.item_mut(at) {
                    super::metafile::clip_item_to(item, clip.bounds, cut);
                }
            }
        }
    }

    /// Marks the column top as placed at the current vertical position if a continuous
    /// multi-column section is still waiting for the preceding section's trailing space after.
    pub(super) fn place_column_top(&mut self) {
        if self.column.cell.is_none()
            && std::mem::take(&mut self.section_top) == SectionTop::Pending
        {
            self.column_top = self.y;
        }
    }

    /// Goes back to the first column at the top of a new page.
    pub(super) fn first_column(&mut self) {
        self.column_index = 0;
        self.column_top = self.y;
        self.section_top = SectionTop::Placed;
        self.column_ends.clear();
        if let Some(&(left, width)) = self.columns.first().filter(|_| self.column.cell.is_none()) {
            self.column.left = left;
            self.column.origin = left;
            self.column.width = width;
        }
    }

    /// Continues at the top of the next column, or on the next page after the last column.
    pub(super) fn next_column(&mut self) {
        self.flush_paragraph_pictures();
        self.close_frame_part();
        self.end_column();
        if let Some(balance) = self.balance.as_mut()
            && self
                .column_ends
                .get(self.column_index)
                .copied()
                .unwrap_or(self.column_top)
                <= self.column_top
        {
            // Leaving an empty column during a balance trial means the limit is too low for even
            // the first line or kept block of that column.
            balance.overflowed = true;
        }
        if let Some(&(left, width)) = self.columns.get(self.column_index + 1) {
            self.place_column_notes();
            self.column_index += 1;
            self.column.left = left;
            self.column.origin = left;
            self.column.width = width;
            self.move_to(self.column_top);
        } else if let Some(balance) = self.balance.as_mut() {
            // A trial that runs past the last column has failed; it goes on in that column.
            balance.overflowed = true;
            self.move_to(self.column_top);
        } else {
            self.new_page();
        }
    }

    /// The top of the place where the next column or the next page starts.
    pub(super) fn next_area_top(&self) -> Length {
        if self.column_index + 1 < self.columns.len() {
            self.column_top
        } else {
            self.page_top(self.output.pages.len() + 1)
        }
    }

    /// Records how far down the current column is filled.
    fn end_column(&mut self) {
        if self.column_ends.len() <= self.column_index {
            self.column_ends
                .resize(self.column_index + 1, self.column_top);
        }
        let filled = self.pre_wrap_column_end.take().unwrap_or(self.y);
        if let Some(end) = self.column_ends.get_mut(self.column_index) {
            *end = (*end).max(filled);
        }
    }

    /// Lays out the blocks of a section whose columns end at a continuous section break. When
    /// the section ends on the page where it started, its columns share the text: all columns
    /// end at one limit, which starts at the mean height of the columns, the height of the
    /// section's text divided by the number of columns. While a line fits in no column, the
    /// limit grows by the smallest height of the section, a line or a paragraph's space
    /// before, rounded up to whole points. The space after of the paragraph before the
    /// section lies above all columns. The next section starts below the longest column.
    /// Where the target balances by the mean line before mode 15
    /// (`decisions::column_balance`), the limit grows by the mean height of a line, with the
    /// line of the empty paragraph that ends the section as one more line; the first column
    /// takes its first line in any case; the last column need not hold the space after of its
    /// last paragraph below the limit, and that space takes the next section no lower than the
    /// limit.
    /// Where the target balances the last page of a section that starts on an earlier page
    /// (`decisions::balanced_last_page`), the columns of that page share the text from its
    /// first paragraph that starts on it in the same way, with the page's top as their top;
    /// the lines before that paragraph stay in the first column, and the pages before stay as
    /// they fill.
    /// Whether the current section's multi-column blocks balance before a continuous section break
    /// or, in compatibility mode 15+, before endnotes flushed at the end of this section.
    pub(super) fn section_balance_kind(
        &self,
        flushes_endnotes: bool,
        continuous: bool,
    ) -> Option<BalanceKind> {
        if self.columns.len() <= 1 {
            return None;
        }
        if continuous {
            Some(BalanceKind::Continuous)
        } else if flushes_endnotes && self.uses_modern_floating_layout() {
            Some(BalanceKind::BeforeEndnotes)
        } else {
            None
        }
    }

    pub(super) fn balanced_blocks(&mut self, blocks: &[Block], kind: BalanceKind) {
        let section_mark = self.mark();
        let count = i64::try_from(self.columns.len()).unwrap_or(1);
        if count >= 2 {
            self.page_marks =
                decisions::balanced_last_page(&self.context.quirks, PageMarks::default());
        }
        self.plain_blocks(blocks, BlockStart::default(), kind);
        let marks = self.page_marks.take();
        if count < 2 || (kind == BalanceKind::BeforeEndnotes && !self.has_pending_endnotes()) {
            return;
        }
        let page = self.output.pages.len();
        let (mark, start) = if page == section_mark.output.pages {
            (section_mark, BlockStart::default())
        } else {
            match marks
                .and_then(|marks| marks.first)
                .filter(|(on, ..)| *on == page)
            {
                Some((_, _, start, mark)) => (mark, start),
                None => return,
            }
        };
        let (after, end_line) = if kind == BalanceKind::Continuous {
            (
                self.hidden_end(blocks)
                    .map_or(Length::ZERO, |(after, _)| after),
                self.end_line_height(blocks),
            )
        } else {
            (Length::ZERO, None)
        };
        self.balance(&mark, (after, end_line), |layout| {
            layout.plain_blocks(blocks, start, kind);
        });
        self.finish_balanced_blocks(blocks, kind);
    }

    /// Finalizes a balanced section's trailing spacing and moves the cursor below its longest
    /// column.
    fn finish_balanced_blocks(&mut self, blocks: &[Block], kind: BalanceKind) {
        match kind {
            BalanceKind::Continuous => {
                // The section ends below its longest column, with the space after of that
                // column's last paragraph. The empty paragraph that ends the section and shows
                // nothing is the paragraph before the next one, and its space after lies within
                // the section: the next paragraph has only the part of its space before beyond
                // it.
                if let Some((_, props)) = self.hidden_end(blocks) {
                    self.section_previous = Some(super::Previous::of(&props));
                }
            }
            BalanceKind::BeforeEndnotes => {
                if let Some(previous) = self.previous.take() {
                    self.advance_space(previous.after);
                }
            }
        }
        self.end_column();
        let end = self.column_ends.iter().copied().fold(self.y, Length::max);
        if end > self.y {
            self.move_to(end);
        }
    }

    /// Lays out endnote paragraphs across the current multi-column section and balances their
    /// last page in compatibility mode 15+.
    pub(super) fn balanced_endnotes(&mut self, notes: &[super::notes::NumberedNote]) {
        let start_mark = self.mark();
        let count = i64::try_from(self.columns.len()).unwrap_or(1);
        if count >= 2 {
            self.page_marks =
                decisions::balanced_last_page(&self.context.quirks, PageMarks::default());
        }
        self.flow_endnotes_from(notes, (0, BlockStart::default()));
        let marks = self.page_marks.take();
        if count < 2 {
            return;
        }
        let page = self.output.pages.len();
        let (mark, start) = if page == start_mark.output.pages {
            (start_mark, (0, BlockStart::default()))
        } else {
            match marks
                .and_then(|marks| marks.first)
                .filter(|(on, ..)| *on == page)
            {
                Some((_, note, block, mark)) => (mark, (note, block)),
                None => return,
            }
        };
        self.balance(&mark, (Length::ZERO, None), |layout| {
            layout.flow_endnotes_from(notes, start);
        });
        self.end_column();
        let end = self.column_ends.iter().copied().fold(self.y, Length::max);
        if end > self.y {
            self.move_to(end);
        }
    }

    /// Balances the columns on the current page from `mark` by growing the column height limit
    /// from the mean height by `limit_step`, or by `mean_line_step` where the target balances
    /// by the mean line, until `flow` fits within the page's columns. `after` is the space
    /// after that the last column holds, and `end_line` the height of the line of the empty
    /// paragraph that ends the section, when it shows nothing.
    fn balance<F: FnMut(&mut Self)>(
        &mut self,
        mark: &Mark,
        (after, end_line): (Length, Option<Length>),
        mut flow: F,
    ) {
        self.end_column();
        let top = self.column_top;
        let bottom = self.page_bottom();
        let rule = decisions::column_balance(&self.context.quirks, self.settings.mode_rules);
        let step = match rule {
            decisions::ColumnBalance::SmallestStep => self.limit_step(mark, after),
            decisions::ColumnBalance::MeanLine => self.mean_line_step(mark, end_line),
        };
        let mut limit = top + self.mean_height(top);
        let mut trials = Trials::Limit;
        for _ in 0..MAX_BALANCE_TRIALS {
            self.rewind(mark);
            self.balance = Some(Balance {
                limit,
                overflowed: false,
                rule,
                first_line: self.output.placed.len(),
            });
            flow(self);
            let overflowed = self.balance.take().is_some_and(|b| b.overflowed);
            if !overflowed && self.output.pages.len() == mark.output.pages {
                trials = Trials::Fit;
                break;
            }
            // A column break leaves no column for the rest, or the page has no room.
            if step <= Length::ZERO || limit >= bottom {
                trials = Trials::NoFit;
                break;
            }
            limit += step;
        }
        if trials != Trials::Fit {
            // The columns stay as they fill.
            self.rewind(mark);
            flow(self);
        }
        if trials == Trials::Limit {
            // After the rewind, which takes back the warnings of the trials.
            self.output.warnings.push(crate::Warning::LimitReached {
                part: (*self.body_part).clone(),
                limit: Limit::BalanceTrials,
            });
        }
    }

    /// The space after of the last paragraph of a section's blocks that shows something,
    /// and the properties of the empty paragraph that ends the section, when that paragraph
    /// shows nothing. The space is the one between the two paragraphs, which contextual
    /// spacing can remove.
    pub(super) fn hidden_end(
        &mut self,
        blocks: &[Block],
    ) -> Option<(Length, crate::props::ParaProps)> {
        let Some(Block::Paragraph(paragraph)) = blocks.last() else {
            return None;
        };
        // The paragraph's own layout counted it in its list already: this look at it keeps
        // the counters as they were.
        let numbering = self.numbering.clone();
        let resolved = self.resolve(paragraph);
        self.numbering = numbering;
        if !self.shows_nothing(paragraph, &resolved) {
            return None;
        }
        let after = super::paragraph::gap_parts(self.previous.as_ref(), &resolved.props).after;
        Some((after, Rc::unwrap_or_clone(resolved.props)))
    }

    /// The mean height of the columns as they filled below `top`: the area of their text
    /// divided by the width of all columns. For columns of one width, it is the height of
    /// the text divided by the number of columns.
    /// The area and the widths count in `i128`: the mean of columns of widths above zero lies
    /// between their lowest and their highest height.
    fn mean_height(&self, top: Length) -> Length {
        let filled = self.columns.iter().zip(&self.column_ends);
        let area: i128 = filled
            .map(|(&(_, width), &end)| i128::from((end - top).units()) * i128::from(width.units()))
            .sum();
        let widths: i128 = self
            .columns
            .iter()
            .map(|&(_, width)| i128::from(width.units()))
            .sum();
        Length::from_units(f_office_units::saturated(area / widths.max(1)))
    }

    /// The step by which the limit of balanced columns grows: the smallest height among the
    /// upright lines placed after `mark`, their paragraphs' own spaces before and `after`, the
    /// space after that the last column holds, rounded up to whole points.
    fn limit_step(&self, mark: &Mark, after: Length) -> Length {
        let lines = self.output.placed.get(mark.row.lines..).unwrap_or_default();
        let upright = lines.iter().filter(|line| line.upright());
        let heights = upright.flat_map(|line| [line.height, line.before]);
        let heights = heights.chain([after]);
        let smallest = heights
            .filter(|&height| height > Length::ZERO)
            .min()
            .unwrap_or(Length::ZERO);
        smallest.up_to_whole(Length::UNITS_PER_POINT)
    }

    /// The step by which the limit of balanced columns grows where the target balances by the
    /// mean line: the mean height of the upright lines placed after `mark`, each with its
    /// paragraph's own space before, and of `end_line`, the line of the empty paragraph that
    /// ends the section.
    fn mean_line_step(&self, mark: &Mark, end_line: Option<Length>) -> Length {
        let lines = self.output.placed.get(mark.row.lines..).unwrap_or_default();
        let heights = lines
            .iter()
            .filter(|line| line.upright())
            .map(|line| line.height + line.before)
            .chain(end_line);
        let (total, count) = heights.fold((0_i64, 0_i64), |(total, count), height| {
            (total.saturating_add(height.units()), count + 1)
        });
        Length::from_units(total / count.max(1))
    }

    /// The height of the line of the empty paragraph that ends a section's `blocks`, when that
    /// paragraph shows nothing, as its line would be without that.
    fn end_line_height(&mut self, blocks: &[Block]) -> Option<Length> {
        let (_, props) = self.hidden_end(blocks)?;
        let Some(Block::Paragraph(paragraph)) = blocks.last() else {
            return None;
        };
        let numbering = self.numbering.clone();
        let resolved = self.resolve(paragraph);
        let (lines, mark, _) = self.prepare(paragraph, &resolved);
        self.numbering = numbering;
        let line = lines.first()?;
        Some(
            self.line_box_of(line, (mark, lines.len() == 1), &props)
                .height,
        )
    }

    /// Whether a line of a trial of balanced columns stays in the first column where it does
    /// not fit: the target that balances by the mean line puts the first line there in any
    /// case.
    pub(super) fn first_balanced_line(&self) -> bool {
        self.balance.is_some_and(|balance| {
            balance.rule == decisions::ColumnBalance::MeanLine
                && self.column_index == 0
                && self.output.placed.len() == balance.first_line
        })
    }

    /// Lays out the blocks from `start` with their columns down to the foot of the page. The
    /// last column holds the space after of its last paragraph, above the empty paragraph that
    /// ends the section: with that space the column must end at the limit, and the mean counts
    /// it. A layout from a later paragraph than the section's first finds the columns' top
    /// placed.
    fn plain_blocks(&mut self, blocks: &[Block], start: BlockStart, kind: BalanceKind) {
        if start == BlockStart::default() {
            self.section_top = SectionTop::Pending;
        }
        self.blocks_from(blocks, start);
        self.section_top = SectionTop::Placed;
        if kind == BalanceKind::Continuous
            && let Some((after, _)) = self.hidden_end(blocks)
        {
            if let Some(balance) = self.balance
                && balance.rule == decisions::ColumnBalance::MeanLine
            {
                // The space after reaches no lower than the limit.
                self.y = self.y.max((self.y + after).min(balance.limit));
                return;
            }
            self.y += after;
            if let Some(balance) = self.balance.as_mut()
                && self.y > balance.limit
            {
                balance.overflowed = true;
            }
        }
    }

    /// Continues in the next column with a line whose paragraph has `before` of its own space
    /// above it, and gives the space that the line has above it there. That space is not part
    /// of the column that the line leaves. The line keeps it at the top of the next column,
    /// and not at the top of the next page, but for the first paragraph after a continuous
    /// section end, which keeps it there too. Where the target leaves it out at the top of a
    /// column whose top is the top of the page, as at the top of a page, the line has none of
    /// it there either.
    pub(super) fn leave_column(&mut self, before: Length) -> Length {
        if self.columns.len() > 1 {
            self.y -= before;
        }
        let page = self.output.pages.len();
        self.next_column();
        if self.new_page_space == super::NewPageSpace::Goes {
            let new_page = self.output.pages.len() != page;
            let at_page_top = self.column_top <= self.page_top(page);
            if new_page || decisions::column_top_space_goes(&self.context.quirks, at_page_top) {
                return Length::ZERO;
            }
        }
        self.y += before;
        before
    }

    /// Starts a layout of blocks: one level deeper while the first layout of a section of
    /// balanced columns keeps its marks.
    pub(super) fn enter_blocks(&mut self) {
        if let Some(marks) = self.page_marks.as_mut() {
            marks.depth += 1;
        }
    }

    /// Ends a layout of blocks that [`Self::enter_blocks`] started.
    pub(super) fn leave_blocks(&mut self) {
        if let Some(marks) = self.page_marks.as_mut() {
            marks.depth = marks.depth.saturating_sub(1);
        }
    }

    /// Notes the active endnote index while balanced endnotes keep their page marks.
    pub(super) fn note_endnote_index(&mut self, note: usize) {
        if let Some(marks) = self.page_marks.as_mut() {
            marks.note_index = note;
        }
    }

    /// Notes that the chunk `chunk` of the blocks being laid out starts, when they are the
    /// blocks of a section whose first layout keeps its marks.
    pub(super) fn note_chunk(&mut self, chunk: usize) {
        if let Some(marks) = self.page_marks.as_mut().filter(|marks| marks.depth == 1) {
            marks.chunk = chunk;
        }
    }

    /// Whether the first layout of a section of balanced columns keeps its marks, and the
    /// paragraphs being laid out are the section's own.
    pub(super) fn keeps_page_marks(&self) -> bool {
        self.page_marks
            .as_ref()
            .is_some_and(|marks| marks.depth == 1)
    }

    /// Keeps the mark of the paragraph `paragraph` of the run of paragraphs being laid out,
    /// at its start, when it is the first of the section's paragraphs that starts on the
    /// newest page. `run_start` is the numbering and the keep chain before the run, which the
    /// layout that starts again at the paragraph takes, as the run's layout did; without it,
    /// no mark is kept.
    pub(super) fn note_paragraph_start(
        &mut self,
        paragraph: usize,
        run_start: Option<&(crate::numbering::Numbering, super::TableChain)>,
    ) {
        let page = self.output.pages.len();
        let Some(run_start) = run_start else {
            self.clear_active_paragraph_mark();
            return;
        };
        let Some(marks) = self.page_marks.as_mut().filter(|marks| marks.depth == 1) else {
            return;
        };
        if marks.first.as_ref().is_some_and(|(on, ..)| *on == page) {
            marks.active = Some((paragraph, page, run_start.0.clone(), run_start.1));
            return;
        }
        let (note_index, chunk) = (marks.note_index, marks.chunk);
        marks.active = None;
        let mut mark = self.mark();
        mark.row.numbering = run_start.0.clone();
        mark.row.table_chain = run_start.1;
        if let Some(marks) = self.page_marks.as_mut() {
            marks.first = Some((page, note_index, BlockStart { chunk, paragraph }, mark));
        }
    }

    /// Records the mark of the active section-level paragraph when it moved whole onto a fresh
    /// page before any of its lines were placed on the old page (via `w:pageBreakBefore`, keep
    /// breaks, widow/orphan control, or overflow).
    pub(super) fn note_moved_paragraph_start(
        &mut self,
        drop_space: bool,
        section_previous: Option<super::Previous>,
    ) {
        let page = self.output.pages.len();
        if !self.page_is_empty() || self.column_index != 0 {
            return;
        }
        let Some((note_index, chunk, paragraph, numbering, table_chain)) = self
            .page_marks
            .as_mut()
            .filter(|marks| marks.depth == 1)
            .and_then(|marks| {
                let (_, start_page, _, _) = marks.active.as_ref()?;
                if *start_page == page || marks.first.as_ref().is_some_and(|(on, ..)| *on == page) {
                    return None;
                }
                let (paragraph, _, numbering, table_chain) = marks.active.take()?;
                Some((
                    marks.note_index,
                    marks.chunk,
                    paragraph,
                    numbering,
                    table_chain,
                ))
            })
        else {
            return;
        };
        let mut mark = self.mark();
        mark.row.numbering = numbering;
        mark.row.table_chain = table_chain;
        if drop_space {
            mark.previous = None;
            mark.after_break = true;
        } else if let Some(previous) = section_previous {
            mark.previous = None;
            mark.row.section_previous = Some(previous);
        }
        if let Some(marks) = self.page_marks.as_mut() {
            marks.first = Some((page, note_index, BlockStart { chunk, paragraph }, mark));
        }
    }

    /// Clears any pending moved-paragraph mark once the paragraph's first line is placed or the
    /// paragraph finishes.
    pub(super) fn clear_active_paragraph_mark(&mut self) {
        if let Some(marks) = self.page_marks.as_mut() {
            marks.active = None;
        }
    }

    /// Notes what the layout has done so far. It names every field of the layout, and
    /// [`OutputMark::of`] every field of its output, each in one of three groups: kept by the
    /// mark (a list that only grows by its count, another value by a copy); not changed by a
    /// trial, with the reason; or an open gap, which a trial changes and the rewind does not
    /// take back, with the reason.
    #[expect(
        clippy::too_many_lines,
        reason = "one line for each field of the layout, which the mark sorts by name"
    )]
    pub(super) fn mark(&self) -> Mark {
        let Self {
            // Kept.
            behind,
            front,
            bands,
            squares,
            frame_boxes,
            previous,
            y,
            y_rest,
            y_twips,
            started,
            after_break,
            alone_break,
            column,
            column_index,
            column_top,
            column_ends,
            section_top,
            output,
            // Kept by the row mark (`Self::row_mark`), with the border lines, cell clips, and
            // page footnotes among them.
            items: _,
            page_notes: _,
            // Each row sets them and its caller reads them at once (`Layout::row_at`).
            table_twips: _,
            numbering: _,
            section_previous: _,
            table_chain: _,
            comment_markup: _,
            // Fixed for the layout.
            context: _,
            body_part: _,
            stories: _,
            styles: _,
            settings: _,
            story: _,
            page: _,
            story_notes: _,
            story_margins: _,
            style_page: _,
            sections: _,
            first_page: _,
            // A result of the cascade for its inputs, which a trial cannot change.
            resolved_reuse: _,
            // Found from the sections, which a trial cannot change.
            story_styles: _,
            // Changed only when a section or a page starts. A trial starts no section:
            // `sections_flow` lays out the blocks of a section between the starts. A trial
            // starts a page only in the open gap that `Self::rewind` names at `pages`.
            device: _,
            section: _,
            tops: _,
            bottoms: _,
            story_page: _,
            columns: _,
            section_end_paragraph: _,
            suppress_trailing_page_break: _,
            page_from_break: _,
            section_index: _,
            section_first_page: _,
            section_title_page: _,
            number_start: _,
            pending: _,
            // Set and given back around their own use, so a trial ends with the value that it
            // found: around the measure of a paragraph (`number_context`, `hyphen_runs`), a table
            // (`table_number`), a cell (`swap_cell_state`) and a balanced trial (`balance`,
            // (`Self::balance`). `endnote` is set around the blocks of each endnote
            // (`endnotes_flow`), so a trial inside them, such as a row keep of a table in an
            // endnote, finds the same value before and after it.
            number_context: _,
            hyphen_runs: _,
            measured: _,
            table_number: _,
            // A table sets the frame around its rows and gives back what it found; the stop is
            // set only where a page starts outside a trial, and the layout takes it before any
            // mark; the row start to go on from waits before the first table.
            row_starts: _,
            table_prev_style: _,
            pre_wrap_column_end: _,
            cell_place: _,
            cell_top: _,
            cell_sides: _,
            cell_prev_style: _,
            cell_start: _,
            cell_floatings: _,
            cell_upward_earlier: _,
            cell_upward_found: _,
            story_earlier_wraps: _,
            cell_carried: _,
            body_floatings: _,
            balance: _,
            endnote: _,
            endnote_notice: _,
            last_line_text_end: _,
            // Changed in place while they are set: the fragment of a cell of a split row counts
            // its kept lines and drawings and stops its parts, and a drawing or a floating
            // table in a cell lowers the floor. They hold only because no mark is taken while a
            // fragment is in place, or inside a cell whose own content the trial lays out. The
            // keep chains need a column outside a cell. The row keeps and `splits_with_lines`
            // run only for a table that paginates, which is outside cells. A floating table in
            // a cell hangs on the text, so it measures no height for an alignment.
            // `carried_row` takes the holder out before its mark, and the cells of its row swap
            // in their own floor. A new trial inside a cell must sort these again.
            fragment: _,
            cell_floor: _,
            // The paragraph before a frame sets it and the frame takes it at once (`flow`,
            // `frame_at`), so it holds nothing between the blocks and rows where the marks are
            // taken.
            frame_places: _,
            // Each paragraph sets them before its lines read them (`flow` and `paragraph`), so
            // the layout after the rewind reads no value of a trial.
            grid_pitch: _,
            following_after: _,
            page_break_own: _,
            kept_tail: _,
            // The line that sets them clears them once drawn (`line`, `emit_with`), so they hold
            // nothing between lines.
            centered_middle: _,
            east_asian_axis: _,
            aligned_parts: _,
            // The line that fills it takes it once drawn (`emit_with`), so it holds nothing
            // between lines.
            glyph_places: _,
            own_space_before: _,
            first_space_before: _,
            held_borders: _,
            new_page_space: _,
            text_part: _,
            text_piece_length: _,
            // A paragraph leaves them empty when it ends (`go_on_beside` after its last line,
            // and the end of `paragraph`), so they hold nothing between the blocks and rows
            // where the marks are taken.
            same_baseline: _,
            line_floor: _,
            last_bar: _,
            // A paragraph's first line starts it and its last line takes it (`add_fit_room`), so
            // it holds nothing between the blocks and rows where the marks are taken.
            paragraph_fit_room: _,
            // Each paragraph sets it as its lines start and clears it when its fill comes
            // (`paragraph`), so it holds nothing between the blocks and rows where the marks
            // are taken.
            drawings_under_fill: _,
            // Each paragraph with a part frame opens it as its lines start and closes it when
            // it ends (`paragraph`), so it holds nothing between the blocks and rows where the
            // marks are taken.
            open_frame: _,
            // The last paragraph of a frame's story leaves it open, and the frame closes it
            // after the story (`close_frame_last_box`), so it holds nothing between the blocks
            // and rows where the marks are taken.
            open_last_box: _,
            // Only `Self::balanced_blocks` sets it, around the first layout of a section, and
            // takes it back before any trial.
            page_marks: _,
            // Caches of faces, and font notes, which are a set: a trial shapes the text that
            // the layout after the rewind shapes again.
            shaper: _,
            // Open gap: a trial's numbered lines on a page that a page break began move
            // it, with `line_count`.
            break_numbers: _,
            // Body-wide property fixed at `begin_body`.
            east_asian_text: _,
            // Transient per-`measure_with_off_grid` scratch state, saved and restored on exit.
            last_kern_run: _,
            // Chain state between adjacent tables; nested cell state saves and restores it.
            joined_table_chain: _,
        } = self;
        Mark {
            row: self.row_mark(),
            behind: behind.len(),
            front: front.len(),
            bands: bands.len(),
            squares: squares.len(),
            frame_boxes: frame_boxes.len(),
            previous: previous.clone(),
            y: *y,
            y_rest: *y_rest,
            y_twips: *y_twips,
            started: *started,
            after_break: *after_break,
            alone_break: alone_break.clone(),
            column: column.clone(),
            column_index: *column_index,
            column_top: *column_top,
            column_ends: column_ends.clone(),
            section_top: *section_top,
            output: OutputMark::of(output),
        }
    }

    /// Goes back to a mark on the same page, and forgets what the layout did after it. It
    /// names every field of the mark, so that each one that [`Self::mark`] keeps comes back.
    pub(super) fn rewind(&mut self, mark: &Mark) {
        let Mark {
            row,
            behind,
            front,
            bands,
            squares,
            frame_boxes,
            previous,
            y,
            y_rest,
            y_twips,
            started,
            after_break,
            alone_break,
            column,
            column_index,
            column_top,
            column_ends,
            section_top,
            output,
        } = mark;
        let OutputMark {
            note_places,
            warnings,
            story_warnings,
            // The callers compare it with the pages after a trial; the rewind takes back no
            // page. Open gap: a trial that starts a page leaves it, and a balanced trial
            // after it goes on there.
            pages: _,
        } = output;
        self.back_to_row_mark(row);
        self.behind.truncate(*behind);
        self.front.truncate(*front);
        self.bands.truncate(*bands);
        self.squares.truncate(*squares);
        self.frame_boxes.truncate(*frame_boxes);
        self.previous.clone_from(previous);
        self.y = *y;
        self.y_rest = *y_rest;
        self.y_twips = *y_twips;
        self.started = *started;
        self.after_break = *after_break;
        self.alone_break.clone_from(alone_break);
        self.column = column.clone();
        self.column_index = *column_index;
        self.column_top = *column_top;
        self.column_ends.clone_from(column_ends);
        self.section_top = *section_top;
        self.output.notes.restore_places(note_places);
        self.output.warnings.clone_from(warnings);
        self.output.story_warnings.clone_from(story_warnings);
    }

    /// Notes what the layout has written so far, before a trial of a table row, and as the
    /// first part of a [`Mark`].
    pub(super) fn row_mark(&self) -> RowMark {
        RowMark {
            items: self.items.len(),
            lines: self.output.placed.len(),
            cell_slots: self.output.cell_slots.len(),
            clips: self.items.clip_count(),
            region_fills: self.items.region_fill_count(),
            numbering: self.numbering.clone(),
            tables: self.output.tables,
            pictures: self.output.pictures.len(),
            drawings: self.output.drawings.len(),
            styled: self
                .output
                .styled
                .as_ref()
                .map(super::style_refs::Record::mark),
            chapter_number: self.output.chapter_number,
            section_previous: self.section_previous.clone(),
            table_chain: self.table_chain,
            markup_mark: self.comment_markup.mark(),
            found: self.output.found.counts(),
            body_floatings: self.body_floatings,
            found_later: self.output.found_later.len(),
            bookmarks: self.output.found_bookmarks.count(),
            bookmark_numbers: self.output.found_numbers.count(),
            page_notes: self.page_notes.clone(),
            endnotes: self.output.endnotes.len(),
            flushed_endnotes: self.output.flushed_endnotes,
            note_numbers: self.output.notes.count(),
        }
    }

    /// Takes back what the layout wrote after `mark`, to lay a row out again, and for a
    /// rewind to a [`Mark`]. It names every field of the row mark.
    pub(super) fn back_to_row_mark(&mut self, mark: &RowMark) {
        let RowMark {
            items,
            lines,
            cell_slots,
            clips,
            region_fills,
            numbering,
            tables,
            pictures,
            drawings,
            styled,
            chapter_number,
            section_previous,
            table_chain,
            markup_mark,
            found,
            body_floatings,
            found_later,
            bookmarks,
            bookmark_numbers,
            page_notes,
            endnotes,
            flushed_endnotes,
            note_numbers,
        } = mark;
        // A fill that went under an earlier row's content after the mark lies before the
        // mark: the fills come out first, the last first.
        self.items.take_back_region_fills(*region_fills);
        self.items.cut(*items);
        self.items.clear_paragraph_pictures();
        self.items.truncate_clips(*clips);
        self.output.placed.truncate(*lines);
        self.output.cell_slots.truncate(*cell_slots);
        self.numbering.clone_from(numbering);
        self.output.tables = *tables;
        self.output.pictures.truncate(*pictures);
        self.output.drawings.truncate(*drawings);
        self.back_to_styled(*styled, *chapter_number);
        self.section_previous.clone_from(section_previous);
        self.table_chain = *table_chain;
        self.comment_markup.rewind(markup_mark);
        self.output.found.take_back(*found);
        self.body_floatings = *body_floatings;
        self.output.found_later.truncate(*found_later);
        self.output.found_bookmarks.take_back(*bookmarks);
        self.output.found_numbers.take_back(*bookmark_numbers);
        self.page_notes.clone_from(page_notes);
        self.output.endnotes.truncate(*endnotes);
        self.output.flushed_endnotes = *flushed_endnotes;
        self.output.notes.take_back(*note_numbers);
    }
}

/// The columns of `section`, as the left edge and the width of each in the order of the text,
/// equal columns with the width that the target's `quirks` give
/// ([`decisions::equal_column_width`]). Where the target mirrors them
/// ([`decisions::mirrored_columns`]), the columns of a right-to-left section lie at the mirrors
/// of their places across the text area.
pub(super) fn areas(section: &Section, quirks: &Quirks) -> Vec<(Length, Length)> {
    let width = section.width - section.left - section.right;
    let areas = section.columns.areas(section.left, width, |exact| {
        decisions::equal_column_width(quirks, exact)
    });
    if !section.right_to_left {
        return areas;
    }
    let right = section.left + width;
    decisions::mirrored_columns(quirks, || {
        areas
            .iter()
            .map(|&(left, column)| (section.left + right - left - column, column))
            .collect()
    })
    .unwrap_or(areas)
}
