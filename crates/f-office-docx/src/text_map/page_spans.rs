//! The page spans of the body's text in a text map: for each page, the run of the map's lines
//! from its first through its last body line, with the paragraphs at both ends, so that a reader
//! of a page or of a range of paragraphs reads only those lines. A layout that replaces some lines
//! repairs the spans around them: the spans before keep their values, the spans after move by
//! the lines, paragraphs and pages that the new lines add, and only the pages of the replaced
//! lines are read again. A replacement that holds no body line, before or after, reads no page
//! again: the spans after it move by its lines.
//!
//! The spans need each paragraph's lines to be one run of the body's lines, which holds where a
//! table row breaks across pages too: the map gives the lines of each cell together, so its pages
//! go back from one cell to the next, and the span of a page can hold lines of the next page.
//! A span that starts among the lines of the spans before it joins them, so that the spans that
//! hold lines on both sides of a place of the map lie among the spans that join the last span
//! before the place: a repair finds them there, and the spans of the place, by binary searches
//! and not by a read of every span.
//!
//! The spans also keep the map's page tail (**Page tail**): the lines after its last body line,
//! which hold the lines of the headers and the footers of the pages in the order of their pages.
//! When no line of another story than the body lies before the tail, a reader of the header or the
//! footer of a page finds its lines by a binary search of the tail.
//!
//! The spans lie in a shift list (**Shift list**): a move of the lines, the paragraphs or the
//! pages of every span from one span on, as after a split or a join of paragraphs, is a move that
//! those spans owe, which costs no step for each span, and a reader of a span takes it with its
//! moves.

use std::collections::{HashMap, HashSet};
use std::ops::{Add, Neg, Range};

use super::{CompactLine, TextStory};
use crate::body::ParagraphId;
use crate::layout::{CellPlace, Moved, Shift, ShiftList};
use crate::work::{self, Counter};

/// The page span of one page (**Page span**).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PageSpan {
    /// The page.
    pub(super) page: usize,
    /// The map's lines from the page's first through its last body line, which can hold lines of
    /// other pages and of other stories between them.
    pub(super) lines: Range<usize>,
    /// The index of the paragraph of the first line.
    pub(super) first_para: usize,
    /// The index of the paragraph of the last line.
    pub(super) last_para: usize,
    /// The paragraph of the first line when its lines start before it, with the bytes of its text
    /// before it.
    pub(super) continued: Option<(ParagraphId, usize)>,
    /// The cell of the paragraph after the last line's paragraph; none outside a table or after
    /// the last paragraph.
    pub(super) next_cell: Option<CellPlace>,
    /// Whether a span before it holds a line after its first line, as the span of a later page of
    /// a table row that breaks across pages does.
    pub(super) joins: bool,
}

/// A move of the places of a page span after a change of the map before it: of its lines, of the
/// paragraphs of its first and its last line, and of its page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SpanMove {
    lines: isize,
    paragraphs: isize,
    pages: isize,
}

impl Add for SpanMove {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            lines: self.lines.wrapping_add(other.lines),
            paragraphs: self.paragraphs.wrapping_add(other.paragraphs),
            pages: self.pages.wrapping_add(other.pages),
        }
    }
}

impl Neg for SpanMove {
    type Output = Self;

    fn neg(self) -> Self {
        Self {
            lines: self.lines.wrapping_neg(),
            paragraphs: self.paragraphs.wrapping_neg(),
            pages: self.pages.wrapping_neg(),
        }
    }
}

impl Shift for PageSpan {
    type Delta = SpanMove;

    fn shift(&mut self, delta: SpanMove) {
        self.page = self.page.wrapping_add_signed(delta.pages);
        self.lines = self.lines.start.wrapping_add_signed(delta.lines)
            ..self.lines.end.wrapping_add_signed(delta.lines);
        self.first_para = self.first_para.wrapping_add_signed(delta.paragraphs);
        self.last_para = self.last_para.wrapping_add_signed(delta.paragraphs);
    }
}

impl Moved<'_, PageSpan> {
    /// The span's page.
    fn page(self) -> usize {
        self.stored().page.wrapping_add_signed(self.by().pages)
    }

    /// The span's lines.
    fn lines(self) -> Range<usize> {
        let (lines, by) = (&self.stored().lines, self.by().lines);
        lines.start.wrapping_add_signed(by)..lines.end.wrapping_add_signed(by)
    }

    /// The index of the paragraph of the span's first line.
    fn first_para(self) -> usize {
        self.stored()
            .first_para
            .wrapping_add_signed(self.by().paragraphs)
    }

    /// The index of the paragraph of the span's last line.
    fn last_para(self) -> usize {
        self.stored()
            .last_para
            .wrapping_add_signed(self.by().paragraphs)
    }
}

/// The page spans of the body of a text map, in the order of their pages.
#[derive(Clone, Debug)]
pub(super) struct PageSpans {
    /// Whether the lines of each paragraph of the body are one run of the body's lines, as the
    /// readers of the spans need.
    contiguous: bool,
    /// Whether each span comes after the span before it ([`precedes`]). A repair before the pages
    /// after it move can leave them out of order at the border of its lines until the move.
    ordered: bool,
    /// The index after the map's last body line, a waiting line too, where the page tail starts;
    /// 0 for a map without body lines.
    body_end: usize,
    /// The lines of the stories other than the body before the page tail.
    flow_others: usize,
    /// The faults of the page tail ([`tail_faults`]): none when each of its lines lies in a story
    /// on one page and on no earlier page than the line before it.
    tail_faults: usize,
    /// The number of the body's paragraphs, with those that wait for their layout.
    paragraphs: usize,
    spans: ShiftList<PageSpan>,
    /// The paragraphs of the body.
    members: HashSet<ParagraphId>,
}

impl PartialEq for PageSpans {
    /// Two page spans are equal when their spans with their moves and the rest are equal.
    fn eq(&self, other: &Self) -> bool {
        self.contiguous == other.contiguous
            && self.ordered == other.ordered
            && self.body_end == other.body_end
            && self.flow_others == other.flow_others
            && self.tail_faults == other.tail_faults
            && self.paragraphs == other.paragraphs
            && self.members == other.members
            && self.spans.len() == other.spans.len()
            && self
                .spans
                .iter_from(0)
                .zip(other.spans.iter_from(0))
                .all(|((_, one), (_, two))| one.cloned() == two.cloned())
    }
}

impl Eq for PageSpans {}

/// A repair of the page spans for a replacement of the lines `replaced` of a text map, which
/// [`PageSpans::open`] makes from the lines before the replacement and [`Repair::close`] ends on
/// the lines after it.
pub(super) struct Repair {
    spans: PageSpans,
    kind: RepairKind,
}

/// What a [`Repair`] reads again.
enum RepairKind {
    /// Nothing: a replacement of the lines `replaced`, none of the body's, by lines none of which
    /// is the body's, whose lines in the page tail added `faults` to its faults.
    Others {
        replaced: Range<usize>,
        faults: usize,
    },
    /// The lines of a window around a replacement that holds body lines.
    Window(Window),
}

/// The lines around a replacement that a [`Repair`] reads again, with what the spans and the
/// page tail had of them.
struct Window {
    /// The lines that the repair reads again, before the replacement: from the first line of a
    /// page span, or the map's start, to the first line of a page span or the end of the body.
    lines: Range<usize>,
    /// The number of the spans before the window.
    before: usize,
    /// The index in the spans of the first span after the window.
    after: usize,
    /// The paragraph of the window's first line and its bytes before it, when its lines start
    /// before the window, and the number of the paragraphs that start before the window.
    seed: (Option<(ParagraphId, usize)>, usize),
    /// The lines of the other stories in the window before the page tail.
    flow_others: usize,
    /// What the window's lines added to the faults of the page tail.
    tail_faults: usize,
}

impl PageSpans {
    /// The page spans of the body lines of `lines`.
    pub(super) fn build(lines: &[CompactLine]) -> Self {
        work::count(Counter::TextMapEntriesVisited, lines.len());
        let mut builder = Builder::new((None, 0), None);
        for (index, line) in lines.iter().enumerate() {
            builder.visit(index, line);
        }
        let paragraphs = builder.count;
        let body_end = builder.last_body.map_or(0, |last| last + 1);
        let flow_others = builder.flow_others();
        let contiguous = builder.contiguous;
        let (spans, members) = builder.finish(None);
        Self {
            contiguous,
            ordered: in_order(&spans),
            body_end,
            flow_others,
            tail_faults: tail_faults(lines, body_end, body_end..lines.len()),
            paragraphs,
            spans: ShiftList::new(spans, Counter::TextMapEntriesVisited),
            members,
        }
    }

    /// Whether the readers may use the spans.
    pub(super) const fn usable(&self) -> bool {
        self.contiguous && self.ordered
    }

    /// The index of the first line of the page tail, when the spans are usable, no line of
    /// another story than the body lies before the tail and the tail has no fault: a reader then
    /// finds every line of a page that is not the body's in the tail, by a binary search.
    pub(super) const fn page_tail(&self) -> Option<usize> {
        if self.usable() && self.flow_others == 0 && self.tail_faults == 0 {
            Some(self.body_end)
        } else {
            None
        }
    }

    /// The number of the body's paragraphs, with those that wait for their layout.
    pub(super) const fn paragraphs(&self) -> usize {
        self.paragraphs
    }

    /// The page span of `page`, with its moves; none for a page without body lines. The spans
    /// must be usable.
    pub(super) fn span(&self, page: usize) -> Option<PageSpan> {
        let at = self.spans.partition_point(|span| span.page() < page);
        self.spans
            .get(at)
            .filter(|span| span.page() == page)
            .map(Moved::cloned)
    }

    /// The span from whose first line a read of the paragraphs from `paragraph` on starts, with
    /// its moves: the one whose first line lies latest among those whose first line's paragraph
    /// comes before `paragraph`, or is `paragraph` and starts there. The spans must be usable, in
    /// which the paragraphs of the first lines do not fall, so that those spans are the first
    /// ones; none when no span qualifies, and a read then starts at the map's first line.
    pub(super) fn read_start(&self, paragraph: usize) -> Option<PageSpan> {
        let before = self
            .spans
            .partition_point(|span| span.first_para() < paragraph);
        let starts = self.spans.get(before).is_some_and(|span| {
            span.first_para() == paragraph && span.stored().continued.is_none()
        });
        self.spans
            .get((before + usize::from(starts)).checked_sub(1)?)
            .map(Moved::cloned)
    }

    /// Moves the pages of the spans whose lines lie in `lines` by `pages`, after the pages of
    /// those lines in `map` moved; returns false when a span holds lines both in `lines` and
    /// outside them, whose page the move splits, or when the move takes a span before the first
    /// page. Such a span holds lines on both sides of the start or of the end of `lines`, and the
    /// spans that the move moves are those that start in `lines`: they owe the move, which costs
    /// no step for each of them.
    pub(super) fn move_pages(
        &mut self,
        map: &[CompactLine],
        lines: Range<usize>,
        pages: isize,
    ) -> bool {
        let Some(faults) = self.moved_tail_faults(map, &lines, pages) else {
            return false;
        };
        self.tail_faults = faults;
        if !self.contiguous || lines.is_empty() {
            return true;
        }
        if self.across(lines.start).next().is_some() || self.across(lines.end).next().is_some() {
            return false;
        }
        let first = self
            .spans
            .partition_point(|span| span.lines().start < lines.start);
        let after = self
            .spans
            .partition_point(|span| span.lines().start < lines.end);
        if self
            .lowest_page(first..after)
            .is_some_and(|page| page.checked_add_signed(pages).is_none())
        {
            return false;
        }
        let moved = SpanMove {
            pages,
            ..SpanMove::default()
        };
        self.spans.shift_from(first, moved);
        self.spans.shift_from(after, -moved);
        // The spans that moved together keep their order among themselves, and so do the others:
        // only the two borders can break it. A repair that left the spans out of order did so at
        // the border of its lines, which the check of every span finds.
        self.ordered = if self.ordered {
            self.in_order_within(first.saturating_sub(1)..first + 1)
                && self.in_order_within(after.saturating_sub(1)..after + 1)
        } else {
            self.in_order_within(0..self.spans.len())
        };
        true
    }

    /// The lowest page of the spans of the indices `range`: the first span's when the spans are
    /// in order, else found among them all; none for no span.
    fn lowest_page(&self, range: Range<usize>) -> Option<usize> {
        if range.is_empty() {
            return None;
        }
        if self.ordered {
            return self.spans.get(range.start).map(Moved::page);
        }
        work::count(Counter::TextMapEntriesVisited, range.len());
        self.spans
            .iter_from(range.start)
            .take(range.len())
            .map(|(_, span)| span.page())
            .min()
    }

    /// Whether each span of the indices `range` comes after the span before it in the range
    /// ([`precedes`]).
    fn in_order_within(&self, range: Range<usize>) -> bool {
        let end = range.end.min(self.spans.len());
        let start = range.start.min(end);
        work::count(Counter::TextMapEntriesVisited, end - start);
        let mut before: Option<PageSpan> = None;
        for (_, span) in self.spans.iter_from(start).take(end - start) {
            let span = span.cloned();
            if before.as_ref().is_some_and(|one| !precedes(one, &span)) {
                return false;
            }
            before = Some(span);
        }
        true
    }

    /// The faults of the page tail after the pages of the lines `lines` of `map` moved by
    /// `pages`: a move changes no line's story and no order inside the moved lines, only the
    /// order of the moved lines' ends against the lines before and after them.
    fn moved_tail_faults(
        &self,
        map: &[CompactLine],
        lines: &Range<usize>,
        pages: isize,
    ) -> Option<usize> {
        let page_before = |at: usize| -> Option<usize> {
            let page = map.get(at)?.page;
            if lines.contains(&at) {
                page.checked_add_signed(pages.checked_neg()?)
            } else {
                Some(page)
            }
        };
        let mut faults = self.tail_faults;
        for at in [lines.start, lines.end] {
            if at <= self.body_end || at >= map.len() {
                continue;
            }
            let (before, after) = (map.get(at - 1)?.page, map.get(at)?.page);
            let (was_before, was_after) = (page_before(at - 1)?, page_before(at)?);
            faults = (faults + usize::from(after < before))
                .checked_sub(usize::from(was_after < was_before))?;
        }
        Some(faults)
    }

    /// The repair of the spans for a replacement of the lines `replaced` of `lines`, which are
    /// the lines before it, by `replacement`; none when the spans cannot be repaired and must be
    /// built again.
    pub(super) fn open(
        self,
        lines: &[CompactLine],
        replaced: Range<usize>,
        replacement: &[CompactLine],
    ) -> Option<Repair> {
        if !self.usable() {
            return None;
        }
        if !lines.get(replaced.clone())?.iter().any(is_body) && !replacement.iter().any(is_body) {
            work::count(Counter::TextMapEntriesVisited, replaced.len());
            let faults = tail_faults(lines, self.body_end, replaced.clone());
            return Some(Repair {
                spans: self,
                kind: RepairKind::Others { replaced, faults },
            });
        }
        self.open_window(lines, replaced)
    }

    /// The repair of [`Self::open`] for a replacement of the lines `replaced` of `lines` that
    /// holds body lines before or after it: it reads the lines of the pages around it again.
    fn open_window(mut self, lines: &[CompactLine], replaced: Range<usize>) -> Option<Repair> {
        let window = self.window_of(replaced);
        let before = self
            .spans
            .partition_point(|span| span.lines().start < window.start);
        let after = self
            .spans
            .partition_point(|span| span.lines().start < window.end);
        let seed = self.seed_of(before, window.start)?;
        let flow_others = self.forget(lines.get(window.clone())?, window.start, seed.0);
        let faults = tail_faults(lines, self.body_end, window.clone());
        Some(Repair {
            spans: self,
            kind: RepairKind::Window(Window {
                lines: window,
                before,
                after,
                seed,
                flow_others,
                tail_faults: faults,
            }),
        })
    }

    /// The paragraph of the line `start` of the map, the first line of the span `at` or of the
    /// map, and its bytes before it, when its lines start before it, and the number of the
    /// paragraphs that start before it; none when the line is neither.
    fn seed_of(&self, at: usize, start: usize) -> Option<(Option<(ParagraphId, usize)>, usize)> {
        match self
            .spans
            .get(at)
            .filter(|span| span.lines().start == start)
        {
            Some(span) => Some((
                span.stored().continued,
                span.first_para() + usize::from(span.stored().continued.is_some()),
            )),
            None if start == 0 => Some((None, 0)),
            None => None,
        }
    }

    /// Takes the paragraphs of the body lines `window`, the map's lines from `start` on, out of
    /// the members, but `continued`'s, whose lines start before them; returns the lines of the
    /// other stories among them before the body's end.
    fn forget(
        &mut self,
        window: &[CompactLine],
        start: usize,
        continued: Option<(ParagraphId, usize)>,
    ) -> usize {
        work::count(Counter::TextMapEntriesVisited, window.len());
        let kept = continued.map(|(id, _)| id);
        let flow = window
            .get(..self.body_end.saturating_sub(start).min(window.len()))
            .unwrap_or_default();
        for line in window.iter().filter(|line| is_body(line)) {
            if Some(line.paragraph) != kept {
                self.members.remove(&line.paragraph);
            }
        }
        flow.iter().filter(|line| !is_body(line)).count()
    }

    /// The lines that a repair for the replacement of `replaced` reads again: from the latest
    /// first line of a span at or before the replacement, moved back past each span that holds
    /// lines on both sides of it, to the first span after the replacement whose first line no
    /// span holds lines on both sides of, or the end of the body.
    fn window_of(&self, replaced: Range<usize>) -> Range<usize> {
        let at = self
            .spans
            .partition_point(|span| span.lines().start <= replaced.start);
        let mut start = at
            .checked_sub(1)
            .and_then(|at| self.spans.get(at))
            .map_or(0, |span| span.lines().start);
        while let Some(earlier) = self.across(start).map(|span| span.lines().start).min() {
            start = earlier;
        }
        let mut end = replaced.end;
        while let Some(later) = self.across(end).map(|span| span.lines().end).max() {
            end = later;
        }
        let next = self.spans.partition_point(|span| span.lines().start < end);
        let end = self
            .spans
            .get(next)
            .map_or(end.max(self.body_end), |span| span.lines().start);
        start..end.max(start)
    }

    /// The spans that hold lines on both sides of the place `place` of the map, with their
    /// moves: a line before it and a line at or after it. They lie among the spans that start
    /// before the place, from the last back to the first that does not join the spans before it.
    fn across(&self, place: usize) -> impl Iterator<Item = Moved<'_, PageSpan>> {
        let last = self
            .spans
            .partition_point(|span| span.lines().start < place);
        let first = self.first_joined(last);
        work::count(Counter::TextMapEntriesVisited, last - first);
        self.spans
            .iter_from(first)
            .take(last - first)
            .map(|(_, span)| span)
            .filter(move |span| span.lines().end > place)
    }

    /// The index of the first of the spans that the span before `end` joins, which is that
    /// span when it joins none; `end` when it is 0.
    fn first_joined(&self, end: usize) -> usize {
        let mut first = end;
        while let Some(span) = first.checked_sub(1).and_then(|at| self.spans.get(at)) {
            first -= 1;
            if !span.stored().joins {
                break;
            }
        }
        first
    }

    /// The spans after a replacement of the lines `replaced`, none of the body's, by lines none of
    /// which is the body's, which added `faults` to the faults of the page tail, from `lines`,
    /// the lines after it, in which the lines from the replacement's end on moved by `moved`.
    fn close_others(
        mut self,
        lines: &[CompactLine],
        (replaced, faults): (Range<usize>, usize),
        moved: isize,
    ) -> Option<Self> {
        let end = replaced.end.checked_add_signed(moved)?;
        work::count(Counter::TextMapEntriesVisited, end - replaced.start);
        if replaced.start >= self.body_end {
            self.tail_faults = self.tail_faults.checked_sub(faults)?
                + tail_faults(lines, self.body_end, replaced.start..end);
            return Some(self);
        }
        // The replaced lines lie before the body's last line, which none of them is.
        self.flow_others = self.flow_others.checked_add_signed(moved)?;
        self.body_end = self.body_end.checked_add_signed(moved)?;
        if moved != 0 {
            self.move_past(&replaced, moved)?;
        }
        Some(self)
    }

    /// Moves the lines of the spans after the lines `replaced` of other stories than the body by
    /// `moved`: the first lines of the spans that start after them and the ends of the spans
    /// that end after them. The spans that start after them owe the move; the ends of the spans
    /// that start before them and end after them, which join the first of the later ones, move
    /// one by one.
    fn move_past(&mut self, replaced: &Range<usize>, moved: isize) -> Option<()> {
        let later = self
            .spans
            .partition_point(|span| span.lines().start < replaced.end);
        let first = self.first_joined(later);
        work::count(Counter::TextMapEntriesVisited, later - first);
        for at in first..later {
            self.spans
                .update(at, |span| {
                    if span.lines.end > replaced.start {
                        span.lines.end = span.lines.end.checked_add_signed(moved)?;
                    }
                    Some(())
                })
                .flatten()?;
        }
        self.spans.shift_from(
            later,
            SpanMove {
                lines: moved,
                ..SpanMove::default()
            },
        );
        Some(())
    }

    /// The spans after a replacement in the window `window`, from `lines`, the lines after it, in
    /// which the lines from the window's end on moved by `moved` lines; none when they must be
    /// built again.
    fn close_window(
        mut self,
        lines: &[CompactLine],
        window: &Window,
        moved: isize,
    ) -> Option<Self> {
        let end = window.lines.end.checked_add_signed(moved)?;
        work::count(
            Counter::TextMapEntriesVisited,
            end.saturating_sub(window.lines.start),
        );
        let builder = Builder::read(
            window.seed,
            &self.members,
            lines.get(window.lines.start..end)?,
            window.lines.start,
        )?;
        (self.body_end, self.flow_others) = self.body_end_after(window, &builder, moved)?;
        self.tail_faults = self.tail_faults.checked_sub(window.tail_faults)?
            + tail_faults(lines, self.body_end, window.lines.start..end);
        let tail = match self.spans.get(window.after) {
            Some(first) => Some(TailStart::of(first.lines().start, lines, moved, &builder)?),
            None => None,
        };
        let next_after = next_cell_after(lines.get(end..self.body_end.max(end))?, builder.last_id);
        builder.mark_next_cells(&mut self.spans, window.before, next_after);
        let count = builder.count;
        let (window_spans, seen) = builder.finish(next_after);
        self.paragraphs = match tail {
            Some(tail) => self.shift_tail(&tail, window.after, moved)?,
            None => count,
        };
        self.members.extend(seen);
        self.put_window(window, window_spans)?;
        Some(self)
    }

    /// Moves the spans from the span `at` on, the tail after a repair's window, whose first
    /// paragraph is `tail`, by `moved` lines; returns the number of the body's paragraphs after
    /// the move.
    fn shift_tail(&mut self, tail: &TailStart, at: usize, moved: isize) -> Option<usize> {
        let paragraphs = tail.shift(&mut self.spans, at, moved)?;
        self.members.insert(tail.id);
        self.paragraphs.checked_add_signed(paragraphs)
    }

    /// The body's end and the lines of the other stories before it after `builder` read the
    /// lines of the window `window`, after which the lines moved by `moved`; none when the body
    /// ends before the window, whose body lines went, at a line that the repair did not read.
    fn body_end_after(
        &self,
        window: &Window,
        builder: &Builder<'_>,
        moved: isize,
    ) -> Option<(usize, usize)> {
        let others = self.flow_others.checked_sub(window.flow_others)?;
        if self.body_end > window.lines.end {
            return Some((
                self.body_end.checked_add_signed(moved)?,
                others + builder.other_lines,
            ));
        }
        let body_end = match builder.last_body {
            Some(last) => last + 1,
            None if self.body_end <= window.lines.start => self.body_end,
            None => return None,
        };
        Some((body_end, others + builder.flow_others()))
    }

    /// Puts the spans `read` of the window `window` in the place of its old spans; none when
    /// the page of the last span before the window does not come before the page after it.
    fn put_window(&mut self, window: &Window, read: Vec<PageSpan>) -> Option<()> {
        let last_before = window.before.checked_sub(1);
        let next_page = read
            .first()
            .map(|span| span.page)
            .or_else(|| self.spans.get(window.after).map(Moved::page));
        if let (Some(last), Some(next)) = (
            last_before
                .and_then(|at| self.spans.get(at))
                .map(Moved::page),
            next_page,
        ) && last >= next
        {
            return None;
        }
        let added = read.len();
        self.spans.splice(window.before..window.after, read);
        // The spans before and after the window kept their order; only the window's and its
        // borders can break it.
        let border = last_before.unwrap_or(window.before)..window.before + added + 1;
        self.ordered = self.in_order_within(border);
        Some(())
    }
}

impl Repair {
    /// The spans after the replacement, from `lines`, the lines after it, in which the lines
    /// from the window's end on moved by `moved`; none when they must be built again.
    pub(super) fn close(self, lines: &[CompactLine], moved: isize) -> Option<PageSpans> {
        let Self { spans, kind } = self;
        match kind {
            RepairKind::Others { replaced, faults } => {
                spans.close_others(lines, (replaced, faults), moved)
            }
            RepairKind::Window(window) => spans.close_window(lines, &window, moved),
        }
    }
}

/// The first paragraph of the spans after a repair's window, the tail.
struct TailStart {
    id: ParagraphId,
    /// Its index after the read of the window.
    first_para: usize,
    /// Its bytes before the tail, when its lines start in the window.
    continued: Option<(ParagraphId, usize)>,
}

impl TailStart {
    /// The first paragraph of the tail whose first span starts at the line `start` before the
    /// replacement, in `lines`, where the tail's lines moved by `moved`, after `builder` read the
    /// window; none when a paragraph of the window comes back in the tail.
    fn of(
        start: usize,
        lines: &[CompactLine],
        moved: isize,
        builder: &Builder<'_>,
    ) -> Option<Self> {
        let id = lines.get(start.checked_add_signed(moved)?)?.paragraph;
        if builder.last_id == Some(id) {
            return Some(Self {
                id,
                first_para: builder.count.checked_sub(1)?,
                continued: Some((id, builder.bytes)),
            });
        }
        if builder.seen.contains(&id) {
            return None;
        }
        Some(Self {
            id,
            first_para: builder.count,
            continued: None,
        })
    }

    /// Moves the spans of the tail, the spans of `spans` from `at` on, by `moved` lines and gives
    /// the first its paragraph, and the later spans of the same paragraph its bytes before them;
    /// returns the paragraphs by which the tail moved. The spans of the tail owe the move of
    /// their lines and paragraphs, which costs no step for each of them; none when the first
    /// span's line or paragraph would come before the map's first.
    fn shift(&self, spans: &mut ShiftList<PageSpan>, at: usize, moved: isize) -> Option<isize> {
        let first = spans.get(at)?;
        let paragraphs =
            isize::try_from(self.first_para).ok()? - isize::try_from(first.first_para()).ok()?;
        let bytes = continued_bytes(self.continued)? - continued_bytes(first.stored().continued)?;
        if first.lines().start.checked_add_signed(moved).is_none()
            || first.first_para().checked_add_signed(paragraphs).is_none()
        {
            return None;
        }
        spans.shift_from(
            at,
            SpanMove {
                lines: moved,
                paragraphs,
                pages: 0,
            },
        );
        spans.update(at, |first| first.continued = self.continued)?;
        if bytes != 0 {
            self.move_bytes(spans, at + 1, bytes)?;
        }
        Some(paragraphs)
    }

    /// Moves the bytes before the spans of `spans` from `from` on, the spans after the first of
    /// the tail, that continue its first paragraph by `bytes`. The spans of one paragraph lie
    /// together, at the tail's start.
    fn move_bytes(&self, spans: &mut ShiftList<PageSpan>, from: usize, bytes: isize) -> Option<()> {
        for at in from..spans.len() {
            let continues = spans
                .get(at)
                .and_then(|span| span.stored().continued)
                .is_some_and(|(continuing, _)| continuing == self.id);
            if !continues {
                break;
            }
            work::count(Counter::TextMapEntriesVisited, 1);
            spans
                .update(at, |span| {
                    let (_, before) = span.continued.as_mut()?;
                    *before = before.checked_add_signed(bytes)?;
                    Some(())
                })
                .flatten()?;
        }
        Some(())
    }
}

/// The bytes before a page of a paragraph that it continues, 0 for none.
fn continued_bytes(continued: Option<(ParagraphId, usize)>) -> Option<isize> {
    isize::try_from(continued.map_or(0, |(_, bytes)| bytes)).ok()
}

/// The cell of the first body line of `lines`, the lines after a repair's window to the body's
/// end, whose paragraph is not `last`.
fn next_cell_after(lines: &[CompactLine], last: Option<ParagraphId>) -> Option<CellPlace> {
    lines
        .iter()
        .inspect(|_| work::count(Counter::TextMapEntriesVisited, 1))
        .filter(|line| is_body(line))
        .find(|line| Some(line.paragraph) != last)
        .and_then(|line| line.cell)
}

/// Whether each span of `spans` comes after the span before it ([`precedes`]).
fn in_order(spans: &[PageSpan]) -> bool {
    spans.windows(2).all(|pair| match pair {
        [one, other] => precedes(one, other),
        _ => true,
    })
}

/// Whether the span `other` comes after the span `one`: it has a later page and a later first
/// line, and its first line's paragraph does not come before `one`'s, as the binary searches of
/// the spans need.
fn precedes(one: &PageSpan, other: &PageSpan) -> bool {
    one.page < other.page
        && one.lines.start < other.lines.start
        && one.first_para <= other.first_para
}

/// Whether `line` is a line of the body.
fn is_body(line: &CompactLine) -> bool {
    TextStory::of_compact(line) == TextStory::Body
}

/// Whether `line` lies in a story on one page, as the lines of the page tail do.
fn on_one_page(line: &CompactLine) -> bool {
    !TextStory::RUNNING.contains(&TextStory::of_compact(line))
}

/// The faults of the page tail, which starts at the line `tail` of `lines`, that the lines
/// `stretch` add: each of them in the tail that lies in a story that runs over the pages, and
/// each line in the tail from the stretch's first through the line after it that lies on an
/// earlier page than the line before it in the tail.
fn tail_faults(lines: &[CompactLine], tail: usize, stretch: Range<usize>) -> usize {
    let start = stretch.start.max(tail);
    let end = stretch.end.max(start);
    let running = lines
        .get(start..end)
        .unwrap_or_default()
        .iter()
        .filter(|line| !on_one_page(line))
        .count();
    let earlier = (start.max(tail + 1)..(end + 1).min(lines.len()))
        .filter(|&at| {
            matches!(
                (lines.get(at - 1), lines.get(at)),
                (Some(before), Some(line)) if line.page < before.page
            )
        })
        .count();
    running + earlier
}

/// A reader of body lines in the map's order that makes their page spans.
struct Builder<'a> {
    contiguous: bool,
    /// The lines of the other stories than the body that it read.
    other_lines: usize,
    /// The lines of the other stories after the last body line that it read, all of them when it
    /// read no body line.
    others_after_body: usize,
    /// The index of the last body line that it read.
    last_body: Option<usize>,
    /// The paragraphs whose lines lie outside the lines that the builder reads, which none of
    /// them may hold.
    outside: Option<&'a HashSet<ParagraphId>>,
    /// The paragraphs that the read lines hold.
    seen: HashSet<ParagraphId>,
    last_id: Option<ParagraphId>,
    /// The paragraphs that start before the next line.
    count: usize,
    /// The bytes so far of the last line's paragraph, and whether it has a line so far.
    bytes: usize,
    has_lines: bool,
    /// The index of the paragraph of the first cell of `cells`.
    base: usize,
    /// The cell of each paragraph that starts in the read lines.
    cells: Vec<Option<CellPlace>>,
    spans: Vec<PageSpan>,
    /// The index in `spans` of the span of each page.
    at: HashMap<usize, usize>,
}

impl<'a> Builder<'a> {
    /// A builder whose first line's paragraph is `continued`'s, which started before with its
    /// bytes, when it is some, and after `count` paragraphs.
    fn new(
        (continued, count): (Option<(ParagraphId, usize)>, usize),
        outside: Option<&'a HashSet<ParagraphId>>,
    ) -> Self {
        Self {
            contiguous: true,
            other_lines: 0,
            others_after_body: 0,
            last_body: None,
            outside,
            seen: continued.iter().map(|&(id, _)| id).collect(),
            last_id: continued.map(|(id, _)| id),
            count,
            bytes: continued.map_or(0, |(_, bytes)| bytes),
            has_lines: continued.is_some(),
            base: count,
            cells: Vec::new(),
            spans: Vec::new(),
            at: HashMap::new(),
        }
    }

    /// The builder of [`Builder::new`] after a read of `lines`, the map's lines from `start` on,
    /// whose paragraphs `outside` hold no line; none when the lines of a paragraph are not one
    /// run of the body's lines.
    fn read(
        seed: (Option<(ParagraphId, usize)>, usize),
        outside: &'a HashSet<ParagraphId>,
        lines: &[CompactLine],
        start: usize,
    ) -> Option<Self> {
        let mut builder = Self::new(seed, Some(outside));
        for (index, line) in lines.iter().enumerate() {
            builder.visit(start + index, line);
        }
        builder.contiguous.then_some(builder)
    }

    /// The lines of the other stories than the body that it read before its last body line.
    const fn flow_others(&self) -> usize {
        self.other_lines - self.others_after_body
    }

    /// Takes the next line, the map's line `index`: a waiting line counts in its paragraph and
    /// lies on no page.
    fn visit(&mut self, index: usize, line: &CompactLine) {
        if !is_body(line) {
            self.other_lines += 1;
            self.others_after_body += 1;
            return;
        }
        self.last_body = Some(index);
        self.others_after_body = 0;
        if self.last_id != Some(line.paragraph) {
            if !self.seen.insert(line.paragraph)
                || self
                    .outside
                    .is_some_and(|outside| outside.contains(&line.paragraph))
            {
                self.contiguous = false;
            }
            self.last_id = Some(line.paragraph);
            self.count += 1;
            self.bytes = 0;
            self.has_lines = false;
            self.cells.push(line.cell);
        }
        if !line.waits {
            self.place(index, line);
        }
        self.bytes = self.bytes.saturating_add(line.text.text.len());
        self.has_lines = true;
    }

    /// Puts the line `index` in the span of its page.
    fn place(&mut self, index: usize, line: &CompactLine) {
        let paragraph = self.count.saturating_sub(1);
        let at = match self.spans.last() {
            Some(span) if span.page == line.page => Some(self.spans.len() - 1),
            _ => self.at.get(&line.page).copied(),
        };
        if let Some(span) = at.and_then(|at| self.spans.get_mut(at)) {
            span.lines.end = index + 1;
            span.last_para = paragraph;
            return;
        }
        self.at.insert(line.page, self.spans.len());
        self.spans.push(PageSpan {
            page: line.page,
            lines: index..index + 1,
            first_para: paragraph,
            last_para: paragraph,
            continued: self.has_lines.then_some((line.paragraph, self.bytes)),
            next_cell: None,
            joins: false,
        });
    }

    /// The spans in the order of their pages, each marked when it joins the spans before it,
    /// and the paragraphs that the read lines hold. `next_after` is the cell of the paragraph
    /// after the last read paragraph.
    fn finish(mut self, next_after: Option<CellPlace>) -> (Vec<PageSpan>, HashSet<ParagraphId>) {
        let cells: Vec<Option<CellPlace>> = self
            .spans
            .iter()
            .map(|span| self.cell_of(span.last_para + 1, next_after))
            .collect();
        for (span, cell) in self.spans.iter_mut().zip(cells) {
            span.next_cell = cell;
        }
        self.spans.sort_unstable_by_key(|span| span.page);
        // The spans before the read lines end before them, so that only the read ones can join.
        let mut reach = 0;
        for span in &mut self.spans {
            span.joins = span.lines.start < reach;
            reach = reach.max(span.lines.end);
        }
        (self.spans, self.seen)
    }

    /// Gives each span of `spans` before the index `end`, which end before the read lines, whose
    /// next paragraph starts in the read lines or is the paragraph after them the cell of that
    /// paragraph, with `next_after` the cell of the paragraph after them. Those spans are the
    /// last ones before `end`, where the paragraphs of the spans' last lines grow, but among the
    /// spans that join one another, whose last lines can go back from one cell to the next.
    fn mark_next_cells(
        &self,
        spans: &mut ShiftList<PageSpan>,
        end: usize,
        next_after: Option<CellPlace>,
    ) {
        for at in (0..end).rev() {
            work::count(Counter::TextMapEntriesVisited, 1);
            let Some((last_para, joins)) = spans
                .get(at)
                .map(|span| (span.last_para(), span.stored().joins))
            else {
                break;
            };
            if last_para + 1 >= self.base {
                let cell = self.cell_of(last_para + 1, next_after);
                spans.update(at, |span| span.next_cell = cell);
            } else if !joins {
                break;
            }
        }
    }

    /// The cell of the paragraph `paragraph`, which starts in the read lines or is the paragraph
    /// after them, whose cell is `next_after`.
    fn cell_of(&self, paragraph: usize, next_after: Option<CellPlace>) -> Option<CellPlace> {
        match paragraph.checked_sub(self.base) {
            Some(at) if at < self.cells.len() => self.cells.get(at).copied().flatten(),
            _ => next_after,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use f_office_units::Length;

    use super::PageSpans;
    use crate::body::{ParagraphId, TEST_PARAGRAPH_IDS};
    use crate::layout::{CellPlace, LineStory, LineText, LineTextEnd, StoryPart};
    use crate::text_map::{CompactLine, TextMap, TextStory};
    use crate::work::layout_work;

    /// A line of `paragraph` on `page` of `story`, in `cell`, with `text`, which ends the
    /// paragraph when `ends`.
    fn line(
        (paragraph, story, cell): (ParagraphId, LineStory, Option<CellPlace>),
        page: usize,
        text: &str,
        ends: bool,
    ) -> CompactLine {
        CompactLine {
            paragraph,
            page,
            story,
            part: StoryPart::Own,
            cell,
            frame: None,
            top: Length::ZERO,
            height: Length::ZERO,
            baseline: Length::ZERO,
            text: LineText {
                text: text.to_owned(),
                end: if ends {
                    LineTextEnd::Paragraph
                } else {
                    LineTextEnd::Wrap
                },
                ..LineText::default()
            },
            waits: false,
        }
    }

    /// The lines of a paragraph of `story` in `cell` on each page of `pages`, one line each.
    fn paragraph(story: LineStory, cell: Option<CellPlace>, pages: &[usize]) -> Vec<CompactLine> {
        let id = TEST_PARAGRAPH_IDS.next();
        pages
            .iter()
            .enumerate()
            .map(|(at, &page)| line((id, story, cell), page, "words", at + 1 == pages.len()))
            .collect()
    }

    fn cell(table: usize, row: usize, column: usize) -> CellPlace {
        CellPlace { table, row, column }
    }

    /// A map whose body runs over six pages: paragraphs across a page break, a table row that
    /// breaks across pages, whose cells' lines go back a page from one cell to the next, a note
    /// line, two paragraphs that wait for their layout, a paragraph over three pages and a cell
    /// of two paragraphs.
    fn map() -> Vec<CompactLine> {
        let body = LineStory::Body;
        let mut lines = Vec::new();
        lines.extend(paragraph(body, None, &[0, 0]));
        lines.extend(paragraph(body, None, &[0, 0, 1]));
        lines.extend(paragraph(body, None, &[1]));
        lines.extend(paragraph(body, Some(cell(0, 0, 0)), &[1, 2]));
        lines.extend(paragraph(body, Some(cell(0, 0, 1)), &[1]));
        lines.extend(paragraph(body, Some(cell(0, 0, 2)), &[1, 2, 2]));
        lines.extend(paragraph(body, Some(cell(0, 0, 3)), &[1]));
        lines.extend(paragraph(LineStory::Footnote, None, &[1]));
        lines.extend(paragraph(body, None, &[2, 2]));
        for _ in 0..2 {
            lines.extend(
                paragraph(body, None, &[2])
                    .into_iter()
                    .map(|line| CompactLine {
                        waits: true,
                        ..line
                    }),
            );
        }
        lines.extend(paragraph(body, None, &[3, 4, 5]));
        lines.extend(paragraph(body, Some(cell(1, 0, 0)), &[5]));
        lines.extend(paragraph(body, Some(cell(1, 0, 0)), &[5, 5]));
        lines.extend(paragraph(body, None, &[5]));
        lines
    }

    /// The lines of `lines` with a page tail after them: the lines of a header and of a footer
    /// on each page from the first through the last page of `lines`.
    fn with_page_tail(mut lines: Vec<CompactLine>) -> Vec<CompactLine> {
        let last = lines.iter().map(|line| line.page).max().unwrap_or(0);
        for page in 0..=last {
            lines.extend(paragraph(LineStory::Header, None, &[page]));
            lines.extend(paragraph(LineStory::Footer, None, &[page]));
        }
        lines
    }

    /// The body lines of [`map`], without its note line.
    fn body_map() -> Vec<CompactLine> {
        map()
            .into_iter()
            .filter(|line| line.story == LineStory::Body)
            .collect()
    }

    /// The lines after `replacement` takes the place of `range` of `lines` and the pages of the
    /// lines after it move by `pages`, with the page spans of `lines` repaired for it; none when
    /// the repair gives no usable spans.
    fn repaired(
        lines: &[CompactLine],
        range: Range<usize>,
        replacement: Vec<CompactLine>,
        pages: isize,
    ) -> (Vec<CompactLine>, Option<PageSpans>) {
        let repair = PageSpans::build(lines).open(lines, range.clone(), &replacement);
        let mut after = lines.to_vec();
        let added = replacement.len();
        let removed = range.len();
        after.splice(range.clone(), replacement);
        let moved = isize::try_from(added).unwrap() - isize::try_from(removed).unwrap();
        let mut spans = repair.and_then(|repair| repair.close(&after, moved));
        if pages != 0 {
            let from = range.start + added;
            for line in &mut after[from..] {
                line.page = line.page.saturating_add_signed(pages);
            }
            let end = after.len();
            if spans
                .as_mut()
                .is_some_and(|spans| !spans.move_pages(&after, from..end, pages))
            {
                spans = None;
            }
        }
        (after, spans.filter(PageSpans::usable))
    }

    /// Whether the repair of the spans for the replacement gives usable spans, which then equal
    /// the spans built from the lines after it.
    fn repairs(
        lines: &[CompactLine],
        range: Range<usize>,
        replacement: Vec<CompactLine>,
        pages: isize,
    ) -> bool {
        let label = format!(
            "{range:?} with {} lines, pages moved {pages}",
            replacement.len()
        );
        let (after, spans) = repaired(lines, range, replacement, pages);
        let Some(spans) = spans else {
            return false;
        };
        assert_eq!(spans, PageSpans::build(&after), "{label}");
        true
    }

    /// The lines of `lines`, each with more text.
    fn longer(lines: &[CompactLine]) -> Vec<CompactLine> {
        lines
            .iter()
            .map(|line| {
                let mut line = line.clone();
                line.text.text.push_str(" more");
                line
            })
            .collect()
    }

    /// Checks that each replacement of a range of `lines` by the same lines repairs the spans,
    /// and each insertion of a header line or a note line, and counts the repairs that gave
    /// usable spans: of longer lines, of an added paragraph and of a removed line.
    fn repairs_in_place(lines: &[CompactLine]) -> [usize; 3] {
        let len = lines.len();
        let mut repaired = [0; 3];
        for start in 0..=len {
            for end in start..=len {
                assert!(
                    repairs(lines, start..end, lines[start..end].to_vec(), 0),
                    "the same lines in place of {start}..{end}"
                );
                if end - start <= 4 {
                    let longer = longer(&lines[start..end]);
                    repaired[0] += usize::from(repairs(lines, start..end, longer, 0));
                }
            }
            let page = lines[start.saturating_sub(1)].page;
            for story in [LineStory::Header, LineStory::Footnote] {
                assert!(
                    repairs(lines, start..start, paragraph(story, None, &[page]), 0),
                    "a line of {story:?} at {start}"
                );
            }
            let inserted = paragraph(LineStory::Body, None, &[page]);
            repaired[1] += usize::from(repairs(lines, start..start, inserted, 0));
            let end = (start + 1).min(len);
            repaired[2] += usize::from(repairs(lines, start..end, Vec::new(), 0));
        }
        repaired
    }

    /// The repairs that gave usable spans when the lines from the first line of one span of
    /// `starts` through the first of another, or the end, stay and the pages after them move.
    fn repairs_of_moved_pages(lines: &[CompactLine], starts: &[usize]) -> usize {
        let mut repaired = 0;
        for &start in starts {
            for end in starts.iter().copied().filter(|&end| end >= start) {
                for pages in [-1, 1, 2] {
                    let same = lines[start..end].to_vec();
                    repaired += usize::from(repairs(lines, start..end, same, pages));
                }
            }
        }
        repaired
    }

    /// Each kind of change repairs the spans of a map with its notes' line among the body's
    /// lines, and of maps with a page tail, with and without the notes' line.
    #[test]
    fn a_repair_gives_the_spans_of_a_build() {
        for (lines, tail) in [
            (map(), false),
            (with_page_tail(map()), false),
            (with_page_tail(body_map()), true),
        ] {
            let built = PageSpans::build(&lines);
            assert!(
                built.usable(),
                "a row's cells that go back a page keep the spans usable"
            );
            assert_eq!(built.page_tail().is_some(), tail);
            let mut starts: Vec<usize> = built
                .spans
                .iter_from(0)
                .map(|(_, span)| span.lines().start)
                .collect();
            starts.push(lines.len());
            let [longer, added, removed] = repairs_in_place(&lines);
            let moved = repairs_of_moved_pages(&lines, &starts);
            let repaired = [longer, added, removed, moved];
            assert!(
                repaired.iter().all(|&count| count > 10),
                "each kind of change repairs the spans: {repaired:?}"
            );
        }
    }

    /// The pages of the body's last lines move by one while the header lines after the body's
    /// lines, one on each page, keep theirs, as after a layout that added a page before them:
    /// the spans of the moved lines move with them and equal the spans of a build, and a move
    /// that splits the lines of a page's span cannot move it.
    #[test]
    fn a_move_of_the_body_lines_alone_moves_their_spans() {
        let mut lines = map();
        let body_end = lines.len();
        for page in 0..=5 {
            lines.extend(paragraph(LineStory::Header, None, &[page]));
        }
        let built = PageSpans::build(&lines);
        let start_of = |page: usize| built.span(page).map(|span| span.lines).unwrap();
        let mut split = built.clone();
        assert!(
            !split.move_pages(&lines, start_of(5).start + 1..body_end, 1),
            "a move of part of the lines of a page's span"
        );
        let start = start_of(3).start;
        for line in &mut lines[start..body_end] {
            line.page += 1;
        }
        let mut moved = built.clone();
        assert!(moved.move_pages(&lines, start..body_end, 1));
        assert!(moved.usable());
        assert_eq!(moved, PageSpans::build(&lines));
    }

    /// The pages of each run of the lines of a page tail move forward and back: the faults of
    /// the tail follow the order of its pages, as a build of the moved lines gives them.
    #[test]
    fn a_move_of_lines_of_the_page_tail_keeps_its_faults() {
        let lines = with_page_tail(body_map());
        let built = PageSpans::build(&lines);
        let tail = built.page_tail().unwrap();
        let mut faulty = 0;
        for start in tail..=lines.len() {
            for end in start..=lines.len() {
                for pages in [-2isize, -1, 1, 2] {
                    faulty += usize::from(moved_tail_falls(&lines, &built, start..end, pages));
                }
            }
        }
        assert!(faulty > 10, "moves that put a page before an earlier one");
    }

    /// Whether the move of the pages of the lines `range` of `lines`, whose spans are `built`, by
    /// `pages` leaves the map without a page tail; it checks that the spans of the move equal the
    /// spans of a build. A move to a page before the first leaves the lines as they are.
    fn moved_tail_falls(
        lines: &[CompactLine],
        built: &PageSpans,
        range: Range<usize>,
        pages: isize,
    ) -> bool {
        let mut after = lines.to_vec();
        let moved_lines = &mut after[range.clone()];
        if moved_lines
            .iter()
            .any(|line| line.page.checked_add_signed(pages).is_none())
        {
            return false;
        }
        for line in moved_lines {
            line.page = line.page.saturating_add_signed(pages);
        }
        let mut moved = built.clone();
        let label = format!("{range:?} moved {pages}");
        assert!(moved.move_pages(&after, range, pages), "{label}");
        assert_eq!(moved, PageSpans::build(&after), "{label}");
        moved.page_tail().is_none()
    }

    #[test]
    fn a_repair_keeps_no_spans_when_a_paragraph_comes_back() {
        let lines = map();
        // The first paragraph's line in place of a later one splits the first paragraph's lines.
        let back = lines[0].clone();
        let (after, spans) = repaired(&lines, 6..7, vec![back], 0);
        assert!(spans.is_none());
        assert!(!PageSpans::build(&after).usable());
    }

    /// The lines of `pages` pages, each with three body paragraphs of one line, and a page tail
    /// with a header and a footer line on each page.
    fn paged(pages: usize) -> Vec<CompactLine> {
        let mut lines = Vec::new();
        for page in 0..pages {
            for _ in 0..3 {
                lines.extend(paragraph(LineStory::Body, None, &[page]));
            }
        }
        with_page_tail(lines)
    }

    /// The text work so far.
    fn text_work() -> u64 {
        layout_work().text_map_entries_visited
    }

    /// The reads of two pages, of the header and the footer of one of them and of whether the
    /// map has footnotes read the lines of those pages only, on a map of 10 pages and of 100
    /// pages, and give what a read of the whole map gives.
    #[test]
    fn the_reads_of_a_page_read_its_lines_in_the_page_tail_only() {
        let work = [10, 100].map(|pages| reads_of_a_page(pages, 5));
        assert_eq!(work[0], work[1], "the reads' work on 10 and on 100 pages");
    }

    /// The text work of the reads of the pages `page` and the page after it, of the header and
    /// the footer of `page` and of whether the map has footnotes on a map of `pages` pages; it
    /// checks that they give what a read of the whole map gives.
    fn reads_of_a_page(pages: usize, page: usize) -> u64 {
        let stories = [TextStory::Header { page }, TextStory::Footer { page }];
        let lines = paged(pages);
        // A note line on a later page leaves a map without a page tail, whose readers read
        // the whole map.
        let mut noted = lines.clone();
        noted.extend(paragraph(LineStory::Footnote, None, &[pages + 1]));
        let map = TextMap {
            lines,
            ..TextMap::default()
        };
        let whole = TextMap {
            lines: noted,
            ..TextMap::default()
        };
        assert!(map.page_spans().page_tail().is_some());
        assert!(whole.page_spans().page_tail().is_none());
        let before = text_work();
        let read = (
            map.pages(&[page, page + 1]),
            stories.map(|story| map.story(story)),
            map.has_story(TextStory::Footnotes),
        );
        let work = text_work() - before;
        let read_stories: Vec<TextStory> = read.0[0].iter().map(|line| line.story).collect();
        assert_eq!(
            read_stories,
            [
                TextStory::Header { page },
                TextStory::Body,
                TextStory::Body,
                TextStory::Body,
                TextStory::Footer { page }
            ]
        );
        assert_eq!(read.0, whole.pages(&[page, page + 1]));
        assert_eq!(read.1, stories.map(|story| whole.story(story)));
        assert!(!read.2);
        assert!(whole.has_story(TextStory::Footnotes));
        work
    }

    /// The repairs of the page spans for longer lines of a body paragraph and of a header, and
    /// for a header line more, read the lines of their pages only, on a map of 10 pages and of
    /// 100 pages, and give the spans of a build.
    #[test]
    fn a_repair_of_lines_of_one_page_reads_that_page_only() {
        let page = 5;
        let mut work = Vec::new();
        for pages in [10, 100] {
            let mut map = TextMap {
                lines: paged(pages),
                ..TextMap::default()
            };
            let tail = map.page_spans().page_tail().unwrap();
            let before = text_work();
            let body = 3 * page + 1;
            let edit = longer(&map.lines[body..=body]);
            map.replace_lines(body..body + 1, edit);
            let header = tail + 2 * page;
            let edit = longer(&map.lines[header..=header]);
            map.replace_lines(header..header + 1, edit);
            let added = header + 3;
            map.replace_lines(
                added..added,
                paragraph(LineStory::Header, None, &[page + 1]),
            );
            work.push(text_work() - before);
            let built = PageSpans::build(&map.lines);
            assert!(built.page_tail().is_some());
            assert_eq!(map.page_spans.get(), Some(&built), "the repaired spans");
        }
        assert_eq!(work[0], work[1], "the repairs' work on 10 and on 100 pages");
    }

    /// The repairs of the page spans for a paragraph more on a page, as after a split, and for a
    /// paragraph less, as after a join, move the spans of every later page by a line and a
    /// paragraph without a step for each: their work is the same on a map of 10 pages and of 100
    /// pages, and they give the spans of a build.
    #[test]
    fn a_repair_for_a_paragraph_more_or_less_moves_the_later_spans_without_a_step_each() {
        let page = 5;
        let mut work = Vec::new();
        for pages in [10, 100] {
            let mut map = TextMap {
                lines: paged(pages),
                ..TextMap::default()
            };
            assert!(map.page_spans().usable());
            let before = text_work();
            let body = 3 * page + 1;
            map.replace_lines(body..body, paragraph(LineStory::Body, None, &[page]));
            let split_work = text_work() - before;
            let split = PageSpans::build(&map.lines);
            assert_eq!(
                map.page_spans.get(),
                Some(&split),
                "the spans after a split"
            );
            let before = text_work();
            map.replace_lines(body..body + 1, Vec::new());
            work.push(split_work + text_work() - before);
            let joined = PageSpans::build(&map.lines);
            assert!(joined.page_tail().is_some());
            assert_eq!(
                map.page_spans.get(),
                Some(&joined),
                "the spans after a join"
            );
        }
        assert_eq!(work[0], work[1], "the repairs' work on 10 and on 100 pages");
    }

    /// A move of the pages of the body's lines from a page on, as after a layout that added a
    /// page there, moves their spans without a step for each: its work is the same on a map of
    /// 10 pages and of 100 pages, and it gives the spans of a build.
    #[test]
    fn a_move_of_the_pages_from_a_page_on_moves_their_spans_without_a_step_each() {
        let page = 5;
        let mut work = Vec::new();
        for pages in [10, 100] {
            let mut lines = paged(pages);
            let mut spans = PageSpans::build(&lines);
            let start = spans.span(page).map(|span| span.lines.start).unwrap();
            let body_end = 3 * pages;
            for line in &mut lines[start..body_end] {
                line.page += 1;
            }
            let before = text_work();
            assert!(spans.move_pages(&lines, start..body_end, 1));
            work.push(text_work() - before);
            assert!(spans.usable());
            assert_eq!(spans, PageSpans::build(&lines));
        }
        assert_eq!(work[0], work[1], "the move's work on 10 and on 100 pages");
    }
}
