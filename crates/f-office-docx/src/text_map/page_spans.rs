//! The page spans of the body's text in a text map: for each page, the run of the map's lines
//! from its first through its last body line, with the paragraphs at both ends, so that a reader
//! of a page or of a range of paragraphs reads only those lines. A layout that replaces some lines
//! repairs the spans around them: the spans before keep their values, the spans after move by
//! the lines, paragraphs and pages that the new lines add, and only the pages of the replaced
//! lines are read again.
//!
//! The spans need each paragraph's lines to be one run of the body's lines, which holds where a
//! table row breaks across pages too: the map gives the lines of each cell together, so its pages
//! go back from one cell to the next, and the span of a page can hold lines of the next page.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use super::{CompactLine, TextStory};
use crate::body::ParagraphId;
use crate::layout::CellPlace;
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
}

/// The page spans of the body of a text map, in the order of their pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PageSpans {
    /// Whether the lines of each paragraph of the body are one run of the body's lines, as the
    /// readers of the spans need.
    contiguous: bool,
    /// Whether the spans are in the order of their pages, each page once. A repair before the
    /// pages after it move can leave them out of order until the move.
    ordered: bool,
    /// The lines of the stories other than the body.
    other_lines: usize,
    /// The number of the body's paragraphs, with those that wait for their layout.
    paragraphs: usize,
    spans: Vec<PageSpan>,
    /// The paragraphs of the body.
    members: HashSet<ParagraphId>,
}

/// A repair of the page spans for a replacement of the lines `replaced` of a text map, which
/// [`PageSpans::open`] makes from the lines before the replacement and [`Repair::close`] ends on
/// the lines after it.
pub(super) struct Repair {
    spans: PageSpans,
    /// The lines that the repair reads again, before the replacement: from the first line of a
    /// page span, or the map's start, to the first line of a page span or the map's end.
    window: Range<usize>,
    /// The number of the spans before the window.
    before: usize,
    /// The index in the spans of the first span after the window.
    after: usize,
    /// The paragraph of the window's first line and its bytes before it, when its lines start
    /// before the window, and the number of the paragraphs that start before the window.
    seed: (Option<(ParagraphId, usize)>, usize),
    /// The lines of the other stories in the window before the replacement.
    window_other_lines: usize,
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
        let other_lines = builder.other_lines;
        let contiguous = builder.contiguous;
        let (spans, members) = builder.finish(None);
        Self {
            contiguous,
            ordered: true,
            other_lines,
            paragraphs,
            spans,
            members,
        }
    }

    /// Whether the readers may use the spans.
    pub(super) const fn usable(&self) -> bool {
        self.contiguous && self.ordered
    }

    /// Whether the map holds lines of other stories than the body.
    pub(super) const fn has_other_stories(&self) -> bool {
        self.other_lines > 0
    }

    /// The number of the body's paragraphs, with those that wait for their layout.
    pub(super) const fn paragraphs(&self) -> usize {
        self.paragraphs
    }

    /// The page span of `page`, none for a page without body lines. The spans must be usable.
    pub(super) fn span(&self, page: usize) -> Option<&PageSpan> {
        let at = self
            .spans
            .binary_search_by_key(&page, |span| span.page)
            .ok()?;
        self.spans.get(at)
    }

    /// The span from whose first line a read of the paragraphs from `paragraph` on starts: the
    /// one whose first line lies latest among those whose first line's paragraph comes before
    /// `paragraph`, or is `paragraph` and starts there. The spans must be usable; none when no
    /// span qualifies, and a read then starts at the map's first line.
    pub(super) fn read_start(&self, paragraph: usize) -> Option<&PageSpan> {
        self.spans
            .iter()
            .filter(|span| {
                span.first_para < paragraph
                    || (span.first_para == paragraph && span.continued.is_none())
            })
            .max_by_key(|span| span.lines.start)
    }

    /// Moves the pages of the spans whose lines lie in `lines` by `pages`, after the pages of
    /// those lines moved; returns false when a span holds lines both in `lines` and outside
    /// them, whose page the move splits.
    pub(super) fn move_pages(&mut self, lines: Range<usize>, pages: isize) -> bool {
        if !self.contiguous {
            return true;
        }
        work::count(Counter::TextMapEntriesVisited, self.spans.len());
        for span in &mut self.spans {
            if span.lines.end <= lines.start || span.lines.start >= lines.end {
                continue;
            }
            if span.lines.start < lines.start || span.lines.end > lines.end {
                return false;
            }
            span.page = span.page.saturating_add_signed(pages);
        }
        self.ordered = in_page_order(&self.spans);
        true
    }

    /// The repair of the spans for a replacement of the lines `replaced` of `lines`, which are
    /// the lines before it; none when the spans cannot be repaired and must be built again.
    pub(super) fn open(mut self, lines: &[CompactLine], replaced: Range<usize>) -> Option<Repair> {
        if !self.usable() {
            return None;
        }
        let window = self.window_of(lines.len(), replaced);
        work::count(
            Counter::TextMapEntriesVisited,
            self.spans.len() + window.len(),
        );
        let before = self
            .spans
            .iter()
            .take_while(|span| span.lines.start < window.start)
            .count();
        let after = self.spans.len()
            - self
                .spans
                .iter()
                .rev()
                .take_while(|span| span.lines.start >= window.end)
                .count();
        let between = self.spans.get(before..after)?;
        if between
            .iter()
            .any(|span| !window.contains(&span.lines.start))
        {
            return None;
        }
        let seed = match self
            .spans
            .iter()
            .find(|span| span.lines.start == window.start)
        {
            Some(span) => (
                span.continued,
                span.first_para + usize::from(span.continued.is_some()),
            ),
            None if window.start == 0 => (None, 0),
            None => return None,
        };
        let kept = seed.0.map(|(id, _)| id);
        let mut window_other_lines = 0;
        for line in lines.get(window.clone())? {
            if TextStory::of_compact(line) == TextStory::Body {
                if Some(line.paragraph) != kept {
                    self.members.remove(&line.paragraph);
                }
            } else {
                window_other_lines += 1;
            }
        }
        Some(Repair {
            spans: self,
            window,
            before,
            after,
            seed,
            window_other_lines,
        })
    }

    /// The lines that a repair for the replacement of `replaced` reads again: from the latest
    /// first line of a span at or before the replacement, moved back past each span that holds
    /// lines on both sides of it, to the first span after the replacement whose first line no
    /// span holds lines on both sides of, or the map's end of `len` lines.
    fn window_of(&self, len: usize, replaced: Range<usize>) -> Range<usize> {
        let mut start = self
            .spans
            .iter()
            .map(|span| span.lines.start)
            .filter(|&first| first <= replaced.start)
            .max()
            .unwrap_or(0);
        while let Some(earlier) = self
            .spans
            .iter()
            .filter(|span| span.lines.start < start && span.lines.end > start)
            .map(|span| span.lines.start)
            .min()
        {
            start = earlier;
        }
        let mut end = replaced.end;
        while let Some(later) = self
            .spans
            .iter()
            .filter(|span| span.lines.start < end && span.lines.end > end)
            .map(|span| span.lines.end)
            .max()
        {
            end = later;
        }
        let end = self
            .spans
            .iter()
            .map(|span| span.lines.start)
            .filter(|&first| first >= end)
            .min()
            .unwrap_or(len);
        start..end.max(start)
    }
}

impl Repair {
    /// The spans after the replacement, from `lines`, the lines after it, in which the lines
    /// from the window's end on moved by `moved` lines; none when they must be built again.
    pub(super) fn close(self, lines: &[CompactLine], moved: isize) -> Option<PageSpans> {
        let Self {
            mut spans,
            window,
            before,
            after,
            seed,
            window_other_lines,
        } = self;
        let end = window.end.checked_add_signed(moved)?;
        work::count(
            Counter::TextMapEntriesVisited,
            end.saturating_sub(window.start) + spans.spans.len(),
        );
        let builder = Builder::read(
            seed,
            &spans.members,
            lines.get(window.start..end)?,
            window.start,
        )?;
        let tail = match spans.spans.get(after) {
            Some(first) => Some(TailStart::of(first, lines, moved, &builder)?),
            None => None,
        };
        let next_after = next_cell_after(lines, end, builder.last_id);
        let mut tail_spans: Vec<PageSpan> = spans.spans.split_off(after);
        spans.spans.truncate(before);
        builder.mark_next_cells(&mut spans.spans, next_after);
        let (count, other_lines) = (builder.count, builder.other_lines);
        let (window_spans, seen) = builder.finish(next_after);
        spans.paragraphs = match tail {
            Some(tail) => {
                let paragraphs = tail.shift(&mut tail_spans, moved)?;
                spans.members.insert(tail.id);
                spans.paragraphs.checked_add_signed(paragraphs)?
            }
            None => count,
        };
        spans.members.extend(seen);
        spans.other_lines = spans.other_lines.saturating_sub(window_other_lines) + other_lines;
        if !follows(&spans.spans, window_spans.first().or(tail_spans.first())) {
            return None;
        }
        spans.spans.extend(window_spans);
        spans.spans.extend(tail_spans);
        spans.ordered = in_page_order(&spans.spans);
        Some(spans)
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
    /// The first paragraph of the tail whose first span is `first`, in `lines`, where the tail's
    /// lines moved by `moved`, after `builder` read the window; none when a paragraph of the
    /// window comes back in the tail.
    fn of(
        first: &PageSpan,
        lines: &[CompactLine],
        moved: isize,
        builder: &Builder<'_>,
    ) -> Option<Self> {
        let id = lines
            .get(first.lines.start.checked_add_signed(moved)?)?
            .paragraph;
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

    /// Moves the spans of `tail` by `moved` lines and gives the first its paragraph, and the
    /// later spans of the same paragraph its bytes before them; returns the paragraphs by which
    /// the tail moved.
    fn shift(&self, tail: &mut [PageSpan], moved: isize) -> Option<isize> {
        let (first, rest) = tail.split_first_mut()?;
        let paragraphs =
            isize::try_from(self.first_para).ok()? - isize::try_from(first.first_para).ok()?;
        let bytes = continued_bytes(self.continued)? - continued_bytes(first.continued)?;
        first.shift(moved, paragraphs)?;
        first.continued = self.continued;
        for span in rest {
            span.shift(moved, paragraphs)?;
            if let Some((continuing, before)) = span.continued.as_mut()
                && *continuing == self.id
            {
                *before = before.checked_add_signed(bytes)?;
            }
        }
        Some(paragraphs)
    }
}

impl PageSpan {
    /// Moves the span by `moved` lines and `paragraphs` paragraphs.
    fn shift(&mut self, moved: isize, paragraphs: isize) -> Option<()> {
        self.lines = self.lines.start.checked_add_signed(moved)?
            ..self.lines.end.checked_add_signed(moved)?;
        self.first_para = self.first_para.checked_add_signed(paragraphs)?;
        self.last_para = self.last_para.checked_add_signed(paragraphs)?;
        Some(())
    }
}

/// The bytes before a page of a paragraph that it continues, 0 for none.
fn continued_bytes(continued: Option<(ParagraphId, usize)>) -> Option<isize> {
    isize::try_from(continued.map_or(0, |(_, bytes)| bytes)).ok()
}

/// Whether `next`, the span after `spans`, has a later page than their last.
fn follows(spans: &[PageSpan], next: Option<&PageSpan>) -> bool {
    match (spans.last(), next) {
        (Some(last), Some(next)) => last.page < next.page,
        _ => true,
    }
}

/// The cell of the first body line of `lines` from `from` on whose paragraph is not `last`.
fn next_cell_after(
    lines: &[CompactLine],
    from: usize,
    last: Option<ParagraphId>,
) -> Option<CellPlace> {
    lines
        .get(from..)?
        .iter()
        .filter(|line| TextStory::of_compact(line) == TextStory::Body)
        .find(|line| Some(line.paragraph) != last)
        .and_then(|line| line.cell)
}

/// Whether each span of `spans` has a later page than the span before it.
fn in_page_order(spans: &[PageSpan]) -> bool {
    spans.windows(2).all(|pair| match pair {
        [one, other] => one.page < other.page,
        _ => true,
    })
}

/// A reader of body lines in the map's order that makes their page spans.
struct Builder<'a> {
    contiguous: bool,
    other_lines: usize,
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

    /// Takes the next line, the map's line `index`: a waiting line counts in its paragraph and
    /// lies on no page.
    fn visit(&mut self, index: usize, line: &CompactLine) {
        if TextStory::of_compact(line) != TextStory::Body {
            self.other_lines += 1;
            return;
        }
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
        });
    }

    /// The spans in the order of their pages, and the paragraphs that the read lines hold.
    /// `next_after` is the cell of the paragraph after the last read paragraph.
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
        (self.spans, self.seen)
    }

    /// Gives each span of `spans`, which end before the read lines, whose next paragraph starts
    /// in the read lines or is the paragraph after them the cell of that paragraph, with
    /// `next_after` the cell of the paragraph after them.
    fn mark_next_cells(&self, spans: &mut [PageSpan], next_after: Option<CellPlace>) {
        for span in spans
            .iter_mut()
            .filter(|span| span.last_para + 1 >= self.base)
        {
            span.next_cell = self.cell_of(span.last_para + 1, next_after);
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
    use crate::text_map::CompactLine;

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

    /// The lines after `replacement` takes the place of `range` of `lines` and the pages of the
    /// lines after it move by `pages`, with the page spans of `lines` repaired for it; none when
    /// the repair gives no usable spans.
    fn repaired(
        lines: &[CompactLine],
        range: Range<usize>,
        replacement: Vec<CompactLine>,
        pages: isize,
    ) -> (Vec<CompactLine>, Option<PageSpans>) {
        let repair = PageSpans::build(lines).open(lines, range.clone());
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
            if spans
                .as_mut()
                .is_some_and(|spans| !spans.move_pages(from..after.len(), pages))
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
    /// and counts the repairs that gave usable spans: of longer lines, of an added paragraph
    /// and of a removed line.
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

    #[test]
    fn a_repair_gives_the_spans_of_a_build() {
        let lines = map();
        let built = PageSpans::build(&lines);
        assert!(
            built.usable(),
            "a row's cells that go back a page keep the spans usable"
        );
        let mut starts: Vec<usize> = built.spans.iter().map(|span| span.lines.start).collect();
        starts.push(lines.len());
        let [longer, added, removed] = repairs_in_place(&lines);
        let moved = repairs_of_moved_pages(&lines, &starts);
        let repaired = [longer, added, removed, moved];
        assert!(
            repaired.iter().all(|&count| count > 10),
            "each kind of change repairs the spans: {repaired:?}"
        );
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
        let start_of = |page: usize| built.span(page).map(|span| span.lines.clone()).unwrap();
        let mut split = built.clone();
        assert!(
            !split.move_pages(start_of(5).start + 1..body_end, 1),
            "a move of part of the lines of a page's span"
        );
        let start = start_of(3).start;
        for line in &mut lines[start..body_end] {
            line.page += 1;
        }
        let mut moved = built.clone();
        assert!(moved.move_pages(start..body_end, 1));
        assert!(moved.usable());
        assert_eq!(moved, PageSpans::build(&lines));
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
}
