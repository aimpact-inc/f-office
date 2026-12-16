//! The text map of a laid out document: the text of each story by paragraph, and the lines of
//! each page with their range of that text and the edges of their clusters, for a viewer that
//! selects, copies and searches the text of drawn pages.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, OnceLock};

use f_office_units::Length;

use crate::body::ParagraphId;
use crate::body::links::LinkTarget;
use crate::layout::{
    CellFrame, CellPlace, LineStory, LineText, LineTextEnd, LineTurn, PlacedLine, RunSpan,
    StoryPart, TextCluster,
};
use crate::lines::EndHyphen;
use crate::source_span::ParagraphSpans;
use crate::text_blocks::Address;
use crate::text_links::RunMarks;
use crate::work::{self, Counter};

mod page_spans;

use page_spans::{PageSpan, PageSpans};

/// A story of the text map (**Story**): text that reads on by itself, and that a selection
/// stays in. The stories of one page compare in their reading order: the header, the body, the
/// endnotes, the frames, the text boxes, the footnotes and the footer, and the frames and the
/// text boxes each in the order of their layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TextStory {
    /// The header of a page.
    Header {
        /// The index of the page, from 0.
        page: usize,
    },
    /// The main text of the document.
    Body,
    /// The endnotes, in the order of their pages.
    Endnotes,
    /// The content of a frame of the body.
    Frame {
        /// The index of its page, from 0.
        page: usize,
        /// Its number among the frames and text boxes of its page, from 0, in the order of
        /// their layout.
        number: u32,
    },
    /// The text of a text box or a shape.
    TextBox {
        /// The index of its page, from 0.
        page: usize,
        /// Its number among the frames and text boxes of its page, from 0, in the order of
        /// their layout.
        number: u32,
    },
    /// The footnotes, in the order of their pages.
    Footnotes,
    /// The footer of a page.
    Footer {
        /// The index of the page, from 0.
        page: usize,
    },
}

impl TextStory {
    /// The stories that run over the pages of the document; the others lie on one page each.
    pub const RUNNING: [Self; 3] = [Self::Body, Self::Footnotes, Self::Endnotes];

    /// The page of a story that lies on one page; none for a story that runs over the pages.
    const fn own_page(self) -> Option<usize> {
        match self {
            Self::Header { page }
            | Self::Footer { page }
            | Self::Frame { page, .. }
            | Self::TextBox { page, .. } => Some(page),
            Self::Body | Self::Endnotes | Self::Footnotes => None,
        }
    }

    /// The story of a placed line.
    const fn of_placed(line: &PlacedLine) -> Self {
        Self::from_parts(line.page, line.story, line.part)
    }

    /// The story of a compact line. A frame or text box of a header, a footer or a footnote reads
    /// in that story.
    const fn of_compact(line: &CompactLine) -> Self {
        Self::from_parts(line.page, line.story, line.part)
    }

    const fn from_parts(page: usize, story: LineStory, part: StoryPart) -> Self {
        match (story, part) {
            (LineStory::Header, _) => Self::Header { page },
            (LineStory::Footer, _) => Self::Footer { page },
            (LineStory::Footnote, _) => Self::Footnotes,
            (LineStory::Body | LineStory::TextBox, StoryPart::Endnotes) => Self::Endnotes,
            (LineStory::Body | LineStory::TextBox, StoryPart::Frame(number)) => {
                Self::Frame { page, number }
            }
            (LineStory::Body | LineStory::TextBox, StoryPart::TextBox(number)) => {
                Self::TextBox { page, number }
            }
            (LineStory::Body, StoryPart::Own) => Self::Body,
            (LineStory::TextBox, StoryPart::Own) => Self::TextBox { page, number: 0 },
        }
    }
}

/// A paragraph of a story's text (**Story text**): the texts of its laid out lines joined, so
/// that a field gives its shown result, a list label is given as drawn, hidden text is left out
/// and an automatic hyphen is not in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoryParagraph {
    /// What it shows of the paragraph that it lays out before its own text: its address and the
    /// bytes of its list label, with the map of its text to its source.
    pub head: ParagraphHead,
    /// The table cell that it lies in, when it lies in one.
    pub cell: Option<CellPlace>,
    /// Its text: the characters of its glyphs, a tab as `\t`, a line, page or column break as
    /// `\n` and an inline object as U+FFFC.
    pub text: String,
    /// The hyperlinks in its text, in the order of their starts, a link before the links inside
    /// it.
    pub links: Vec<StoryLink>,
    /// The bookmarks that start in it, in order.
    pub bookmarks: Vec<StoryBookmark>,
}

/// What a paragraph of a story's text shows of the paragraph of the document that it lays out,
/// before its own text (**Paragraph head**): the address of that paragraph, the bytes at the
/// start of its text that its list label shows, and how its text shows its page and column
/// breaks; and, for the map between its text and the text of its source, the run spans of its
/// text and the elements that the paragraph and its runs were read from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParagraphHead {
    /// Its address, which every paragraph of a story has but a note separator's.
    pub address: Option<Address>,
    /// The bytes at the start of its text that its list label shows: the label's characters
    /// and the tab, space or gap after them; zero when it shows no label.
    pub label_len: u32,
    /// How its text shows its page and column breaks.
    pub(crate) breaks: BreakText,
    /// The run spans of its text, in order.
    pub(crate) run_spans: Vec<RunSpan>,
    /// The source spans of the paragraph that it lays out and of that paragraph's runs; none
    /// for a paragraph that F-Office made itself.
    pub(crate) source_spans: Option<Arc<ParagraphSpans>>,
}

/// How a paragraph of a story's text shows the page and column breaks of the paragraph of the
/// document that it lays out, as the target treats such a break where the paragraph lies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BreakText {
    /// The break starts a page or a column and shows as the line end that ends its line; but a
    /// page break that ends the paragraph where the document keeps no line for the paragraph
    /// mark after such a break, and, before compatibility mode 15 outside a table cell, a column
    /// break that starts a line take no line and show no text.
    #[default]
    Flow,
    /// The break ends its line as a text-wrapping break does and shows as a line end: in a
    /// header or a footer where the target starts no page or column there.
    LineEnd,
    /// The break does nothing and shows no text: in a table cell where the target gives it no
    /// effect.
    Nothing,
}

/// How the text of a story shows page and column breaks where the target treats them otherwise
/// than in the body's flow (see [`BreakText`]): in a table cell, and in a header or a footer
/// outside table cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BreakTexts {
    /// In a table cell.
    pub(crate) cell: BreakText,
    /// In a header or a footer outside table cells.
    pub(crate) header_footer: BreakText,
}

impl BreakTexts {
    /// How the text of a paragraph of `story` in the table cell `cell`, or in none, shows its
    /// page and column breaks.
    const fn of(self, story: TextStory, cell: Option<CellPlace>) -> BreakText {
        if cell.is_some() {
            self.cell
        } else if matches!(story, TextStory::Header { .. } | TextStory::Footer { .. }) {
            self.header_footer
        } else {
            BreakText::Flow
        }
    }
}

/// Adds the label bytes `label` of a line whose text has `len` bytes to the label bytes
/// `label_len` of its paragraph, of whose text the lines before it give `before` bytes: a label
/// starts the paragraph's text, so a line adds its label only where the lines before it show
/// nothing but the label.
fn add_label(label_len: &mut u32, before: u32, (label, len): (u32, u32)) {
    if *label_len == before {
        *label_len = label_len.saturating_add(label.min(len));
    }
}

/// A hyperlink in a paragraph's story text (**Story link**): the bytes of the text that show
/// it, from its first to its last glyph, where it goes and its tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoryLink {
    /// The first byte of the paragraph's text that shows it.
    pub start_byte: u32,
    /// The byte after the last that shows it.
    pub end_byte: u32,
    /// Where it goes.
    pub target: LinkTarget,
    /// Its tooltip, as the document gives it.
    pub tooltip: Option<String>,
}

impl StoryLink {
    /// The link to `target` with the tooltip `tooltip` that the bytes `start_byte` to
    /// `end_byte` of a paragraph's text show.
    pub(crate) const fn new(
        start_byte: u32,
        end_byte: u32,
        target: LinkTarget,
        tooltip: Option<String>,
    ) -> Self {
        Self {
            start_byte,
            end_byte,
            target,
            tooltip,
        }
    }
}

/// A bookmark that starts in a paragraph's story text (**Story bookmark**), at a byte of it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoryBookmark {
    /// Its name.
    pub name: String,
    /// The byte of the paragraph's text where it starts: the first glyph after its start, or
    /// the end of the text.
    pub offset_byte: u32,
}

impl StoryBookmark {
    /// The bookmark `name` that starts at the byte `offset_byte` of a paragraph's text.
    pub(crate) const fn new(name: String, offset_byte: u32) -> Self {
        Self { name, offset_byte }
    }
}

/// A line of a page's text map: its story and paragraph, its range of the paragraph's text, its
/// line box and its clusters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextLine {
    /// The story that it belongs to.
    pub story: TextStory,
    /// The index of its paragraph among the paragraphs of its story's text.
    pub paragraph: usize,
    /// The first byte of the paragraph's text that it shows.
    pub start: u32,
    /// The byte after the last that it shows.
    pub end: u32,
    /// The top of its line box on the page: of the line, not of its glyphs, so that the boxes of
    /// consecutive lines meet.
    pub top: Length,
    /// The height of its line box.
    pub height: Length,
    /// The offset of its baseline from its top.
    pub baseline: Length,
    /// Its clusters in visual order, from the left, each with its range of the paragraph's text.
    pub clusters: Vec<TextCluster>,
    /// The left edge of its text on the page: its first cluster's left edge, or for a line
    /// without a cluster, such as the line of an empty paragraph, where the line starts after
    /// its indent and alignment.
    pub left: Length,
    /// The left and right edges of its column on the page, the line column: of the page's text
    /// column, or of the text area of the table cell or the text box that holds it. For a
    /// turned line, they are places of its frame.
    pub column: (Length, Length),
    /// For a line of a table cell, the cell.
    pub cell: Option<CellPlace>,
    /// For a line of an upright table cell whose row, or merged region, stands whole on the
    /// page, the cell's frame there.
    pub cell_frame: Option<CellFrame>,
    /// How it ends.
    pub ends: LineTextEnd,
    /// The hyphen that it draws at its end where a word breaks, at an automatic hyphenation
    /// point or a soft hyphen, which the text does not hold.
    pub hyphen: Option<EndHyphen>,
    /// For a line of a frame that turned onto the page, such as a line of a table cell with a
    /// turned text direction, how the frame lies on the page. Its top, left edge and cluster
    /// edges are then places of the frame.
    pub turn: Option<LineTurn>,
}

/// Compact per-line entry retained by [`TextMap`]: keeps only the 9 fields required for reading,
/// selecting, and searching text, dropping layout diagnostics (`steps`, `drawn`, `Fit`, rests).
#[derive(Clone, Debug, PartialEq)]
struct CompactLine {
    paragraph: ParagraphId,
    page: usize,
    story: LineStory,
    part: StoryPart,
    cell: Option<CellPlace>,
    /// The frame of its cell, for a line of an upright table cell that has one.
    frame: Option<Box<CellFrame>>,
    top: Length,
    height: Length,
    baseline: Length,
    text: LineText,
    /// Whether its paragraph waits for the tail reflow (a **waiting line**): the line keeps the
    /// paragraph's text from its last layout, which the story text reads, and lies on no page.
    waits: bool,
}

impl CompactLine {
    fn from_ref(line: &PlacedLine) -> Self {
        Self {
            paragraph: line.paragraph,
            page: line.page,
            story: line.story,
            part: line.part,
            cell: line.cell,
            frame: line.cell_frame.clone(),
            top: line.top,
            height: line.height,
            baseline: line.baseline,
            text: line.text.clone(),
            waits: false,
        }
    }

    fn from_owned(line: PlacedLine) -> Self {
        Self {
            paragraph: line.paragraph,
            page: line.page,
            story: line.story,
            part: line.part,
            cell: line.cell,
            frame: line.cell_frame,
            top: line.top,
            height: line.height,
            baseline: line.baseline,
            text: line.text,
            waits: false,
        }
    }
}

/// Incremental batch of compact lines produced by one [`crate::IncrementalLayout::step`] slice.
#[derive(Clone, Debug, Default)]
pub struct TextMapDelta(Vec<CompactLine>);

impl TextMapDelta {
    /// Whether this delta contains no lines.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Self-contained compact reading-order text index of a laid-out document: holds paragraph
/// addresses, hyperlinks/bookmarks, and compact per-line text/cluster metadata without retaining
/// full [`PlacedLine`] layout diagnostics.
#[derive(Clone, Debug, Default)]
pub struct TextMap {
    addresses: HashMap<ParagraphId, Address>,
    marks: HashMap<ParagraphId, RunMarks>,
    lines: Vec<CompactLine>,
    /// The page spans of the body, which the first reader that needs them builds.
    page_spans: OnceLock<PageSpans>,
    /// How the text shows page and column breaks in table cells, headers and footers.
    breaks: BreakTexts,
}

/// The lines `lines` of a text map in their order, each counted as read when its reader takes
/// it (**Work counter**).
fn counted_lines(lines: &[CompactLine]) -> impl DoubleEndedIterator<Item = &CompactLine> {
    lines
        .iter()
        .inspect(|_| work::count(Counter::TextMapEntriesVisited, 1))
}

impl TextMap {
    /// Initializes an empty [`TextMap`] from precomputed paragraph addresses and marks, ready to
    /// receive [`TextMapDelta`] batches during incremental layout, whose text shows page and
    /// column breaks as `breaks` says.
    pub(crate) fn from_paragraphs(
        (addresses, marks): (
            HashMap<ParagraphId, Address>,
            HashMap<ParagraphId, RunMarks>,
        ),
        breaks: BreakTexts,
    ) -> Self {
        Self {
            addresses,
            marks,
            lines: Vec::new(),
            page_spans: OnceLock::new(),
            breaks,
        }
    }

    /// Converts a newly placed batch of lines into a compact [`TextMapDelta`] without cloning any
    /// lines from earlier slices.
    pub(crate) fn delta_from_placed(placed: Vec<PlacedLine>) -> TextMapDelta {
        let (upright, turned) = turned_apart(placed);
        let mut turned = turned.into_iter().peekable();
        let mut lines = Vec::with_capacity(upright.len() + turned.len());
        for (index, line) in upright.into_iter().enumerate() {
            while let Some((_, before)) = turned.next_if(|&(at, _)| at <= index) {
                lines.push(CompactLine::from_owned(before));
            }
            lines.push(CompactLine::from_owned(line));
        }
        lines.extend(turned.map(|(_, line)| CompactLine::from_owned(line)));
        TextMapDelta(lines)
    }

    /// Appends a [`TextMapDelta`] produced by an incremental layout slice in `O(delta)` time.
    pub fn extend_delta(&mut self, delta: TextMapDelta) {
        let end = self.lines.len();
        self.replace_lines(end..end, delta.0);
    }

    /// Replaces the compact lines in `range` with `new_lines` in place, followed by the body
    /// lines in `range` of the paragraphs `waiting`, which a layout that paused did not lay out,
    /// as waiting lines. Returns the number of lines that take the place of `range`.
    pub(crate) fn splice_lines(
        &mut self,
        range: Range<usize>,
        new_lines: Vec<PlacedLine>,
        waiting: &HashSet<ParagraphId>,
    ) -> usize {
        let end = range.end.min(self.lines.len());
        let start = range.start.min(end);
        let kept: Vec<CompactLine> = if waiting.is_empty() {
            Vec::new()
        } else {
            counted_lines(self.lines.get(start..end).unwrap_or_default())
                .filter(|line| {
                    waiting.contains(&line.paragraph)
                        && TextStory::of_compact(line) == TextStory::Body
                })
                .map(|line| CompactLine {
                    waits: true,
                    ..line.clone()
                })
                .collect()
        };
        let mut replacement = Vec::with_capacity(new_lines.len() + kept.len());
        replacement.extend(new_lines.into_iter().map(CompactLine::from_owned));
        replacement.extend(kept);
        self.replace_lines(start..end, replacement)
    }

    /// Whether the lines in `range` are the lines `lines`, one for one, as the map keeps them.
    pub(crate) fn holds_lines(&self, range: Range<usize>, lines: &[PlacedLine]) -> bool {
        let held = self.lines.get(range).unwrap_or_default();
        held.len() == lines.len()
            && counted_lines(held)
                .zip(lines)
                .all(|(held, line)| *held == CompactLine::from_ref(line))
    }

    /// Whether the body lines among the lines in `range` lie on the pages and have the tops and
    /// heights of the body lines of `lines`, one for one, so that every break across pages that
    /// their boxes decide stays where it was.
    pub(crate) fn same_body_line_boxes(&self, range: Range<usize>, lines: &[PlacedLine]) -> bool {
        let own =
            |story: LineStory, part: StoryPart| story == LineStory::Body && part == StoryPart::Own;
        let end = range.end.min(self.lines.len());
        let start = range.start.min(end);
        let old = counted_lines(self.lines.get(start..end).unwrap_or_default())
            .filter(|line| own(line.story, line.part))
            .map(|line| (line.page, line.top, line.height));
        let new = lines
            .iter()
            .filter(|line| own(line.story, line.part))
            .map(|line| (line.page, line.top, line.height));
        old.eq(new)
    }

    /// Replaces the body lines in `range` with `new_lines` in place while preserving any
    /// interleaved non-body lines (such as footnotes flushed on a leading page break) at the page
    /// boundary after `start_page`. Returns the total number of lines written into `range`.
    pub(crate) fn splice_body_lines(
        &mut self,
        range: Range<usize>,
        start_page: usize,
        new_lines: Vec<PlacedLine>,
    ) -> usize {
        let end = range.end.min(self.lines.len());
        let start = range.start.min(end);
        let preserved: Vec<CompactLine> =
            counted_lines(self.lines.get(start..end).unwrap_or_default())
                .filter(|line| !(line.story == LineStory::Body && line.part == StoryPart::Own))
                .cloned()
                .collect();
        let split = new_lines
            .iter()
            .position(|line| line.page > start_page)
            .unwrap_or(new_lines.len());
        let mut merged = Vec::with_capacity(new_lines.len() + preserved.len());
        let mut iter = new_lines.into_iter().map(CompactLine::from_owned);
        merged.extend(iter.by_ref().take(split));
        merged.extend(preserved);
        merged.extend(iter);
        self.replace_lines(start..end, merged)
    }

    /// Puts `replacement` in the place of the lines `range`, which lies in the map, and repairs
    /// the page spans of the body around them when they were built. Returns the number of lines
    /// of `replacement`.
    fn replace_lines(&mut self, range: Range<usize>, replacement: Vec<CompactLine>) -> usize {
        let count = replacement.len();
        let removed = range.len();
        work::count(Counter::TextMapEntriesVisited, count + removed);
        let repair = self
            .page_spans
            .take()
            .and_then(|spans| spans.open(&self.lines, range.clone(), &replacement));
        self.lines.splice(range, replacement);
        let moved = isize::try_from(count)
            .ok()
            .zip(isize::try_from(removed).ok());
        if let (Some(repair), Some((added, removed))) = (repair, moved)
            && let Some(spans) = repair.close(&self.lines, added - removed)
        {
            let _ = self.page_spans.set(spans);
        }
        count
    }

    /// Moves the pages of the lines in `lines` by `page_delta`, after a reflow that changed the
    /// page count before them, and the page spans of those lines with them.
    pub(crate) fn shift_pages(&mut self, lines: Range<usize>, page_delta: isize) {
        if page_delta == 0 {
            return;
        }
        let Some(moved) = self.lines.get_mut(lines.clone()) else {
            self.page_spans.take();
            return;
        };
        work::count(Counter::TextMapEntriesVisited, moved.len());
        for line in moved {
            line.page = line.page.saturating_add_signed(page_delta);
        }
        if self
            .page_spans
            .get_mut()
            .is_some_and(|spans| !spans.move_pages(&self.lines, lines, page_delta))
        {
            self.page_spans.take();
        }
    }

    /// Puts `new_lines`, the lines of the headers and footers of a new layout of the pages
    /// `pages`, in place of the header and footer lines of those pages, and moves the pages of
    /// the header and footer lines after them by `page_delta`, the pages that the new layout
    /// added. The header and footer lines lie from line `start` on, in the order of their
    /// pages.
    pub(crate) fn splice_header_footer_lines(
        &mut self,
        start: usize,
        pages: Range<usize>,
        new_lines: Vec<PlacedLine>,
        page_delta: isize,
    ) {
        let start = start.min(self.lines.len());
        let lines = self.lines.get(start..).unwrap_or_default();
        let from = start + lines.partition_point(|line| line.page < pages.start);
        let to = start + lines.partition_point(|line| line.page < pages.end);
        let written = self.replace_lines(
            from..to,
            new_lines.into_iter().map(CompactLine::from_owned).collect(),
        );
        self.shift_pages(from + written..self.lines.len(), page_delta);
    }

    /// The page of each line that lies on a page, in the map's order.
    #[cfg(test)]
    pub(crate) fn line_pages(&self) -> impl Iterator<Item = usize> + '_ {
        counted_lines(&self.lines)
            .filter(|line| !line.waits)
            .map(|line| line.page)
    }

    /// Updates only the document address of `id`, leaving its existing hyperlink/bookmark marks
    /// intact.
    pub(crate) fn set_paragraph_address(&mut self, id: ParagraphId, address: Address) {
        self.addresses.insert(id, address);
    }

    /// Registers or updates the address and the hyperlink and bookmark marks of each paragraph
    /// of `addresses`, with its marks of `marks`; a paragraph without marks there loses those
    /// that it had.
    pub(crate) fn upsert_paragraphs(
        &mut self,
        (addresses, mut marks): (
            HashMap<ParagraphId, Address>,
            HashMap<ParagraphId, RunMarks>,
        ),
    ) {
        for (id, address) in addresses {
            match marks.remove(&id) {
                Some(paragraph_marks) => {
                    self.marks.insert(id, paragraph_marks);
                }
                None => {
                    self.marks.remove(&id);
                }
            }
            self.addresses.insert(id, address);
        }
    }

    /// Builds a self-contained [`TextMap`] from `addresses`, `marks`, upright `lines`, and
    /// `turned` lines (as returned by [`turned_apart`]), merged in reading order, whose text
    /// shows page and column breaks as `breaks` says.
    pub(crate) fn new(
        (addresses, marks): (
            HashMap<ParagraphId, Address>,
            HashMap<ParagraphId, RunMarks>,
        ),
        breaks: BreakTexts,
        upright: &[PlacedLine],
        turned: Vec<(usize, PlacedLine)>,
    ) -> Self {
        let mut turned = turned.into_iter().peekable();
        let mut lines = Vec::with_capacity(upright.len() + turned.len());
        for (index, line) in upright.iter().enumerate() {
            while let Some((_, before)) = turned.next_if(|&(at, _)| at <= index) {
                lines.push(CompactLine::from_owned(before));
            }
            lines.push(CompactLine::from_ref(line));
        }
        lines.extend(turned.map(|(_, line)| CompactLine::from_owned(line)));
        Self {
            addresses,
            marks,
            lines,
            page_spans: OnceLock::new(),
            breaks,
        }
    }

    /// The page spans of the body, built at the first call after a change that could not repair
    /// them.
    fn page_spans(&self) -> &PageSpans {
        self.page_spans
            .get_or_init(|| PageSpans::build(&self.lines))
    }

    /// The lines of the map that hold every line of `story`: the lines of its page in the page
    /// tail (**Page tail**) when it lies on one page and the map has a page tail, else every line.
    fn lines_of(&self, story: TextStory) -> &[CompactLine] {
        match (story.own_page(), self.page_spans().page_tail()) {
            (Some(page), Some(tail)) => self.tail_lines(tail, page),
            _ => &self.lines,
        }
    }

    /// The lines on `page` of the page tail that starts at the line `tail`, whose pages do not
    /// fall, from two binary searches.
    fn tail_lines(&self, tail: usize, page: usize) -> &[CompactLine] {
        let lines = self.lines.get(tail..).unwrap_or_default();
        let start = lines.partition_point(|line| line.page < page);
        let end = lines.partition_point(|line| line.page <= page);
        lines.get(start..end).unwrap_or_default()
    }

    /// The lines on `page` in reading order: the header, the body, the endnotes, the frames,
    /// the text boxes, the footnotes and the footer, and the lines of each story in the order
    /// of the layout, with table row cells reading in cell order.
    #[must_use]
    pub fn page(&self, page: usize) -> Vec<TextLine> {
        self.pages(&[page]).pop().unwrap_or_default()
    }

    /// The lines of each page of `pages` in reading order, as [`Self::page`] gives them, from
    /// one read of each story that has a line on one of them, so that a story that runs over
    /// many pages, such as the body, is read once for all of them. A page that `pages` names
    /// twice has its lines at its last place only.
    #[must_use]
    pub fn pages(&self, pages: &[usize]) -> Vec<Vec<TextLine>> {
        if pages.is_empty() {
            return Vec::new();
        }
        let mut min_page = usize::MAX;
        let mut max_page = 0;
        let slots: HashMap<usize, usize> = pages
            .iter()
            .enumerate()
            .map(|(slot, &page)| {
                min_page = min_page.min(page);
                max_page = max_page.max(page);
                (page, slot)
            })
            .collect();
        let mut maps = vec![Vec::new(); pages.len()];
        let spans = self.page_spans();
        let mut stories: Vec<TextStory> = match spans.page_tail() {
            // The body's lines of the pages lie in their page spans, and the lines of every
            // other story of the pages in the pages' lines of the page tail.
            Some(tail) => slots
                .keys()
                .flat_map(|&page| counted_lines(self.tail_lines(tail, page)))
                .map(TextStory::of_compact)
                .chain(
                    slots
                        .keys()
                        .any(|&page| spans.span(page).is_some())
                        .then_some(TextStory::Body),
                )
                .collect(),
            None => counted_lines(&self.lines)
                .filter(|line| {
                    !line.waits
                        && line.page >= min_page
                        && line.page <= max_page
                        && slots.contains_key(&line.page)
                })
                .map(TextStory::of_compact)
                .collect(),
        };
        stories.sort_unstable();
        stories.dedup();
        for story in stories {
            if story == TextStory::Body && spans.usable() {
                self.read_body_pages(spans, &slots, &mut maps);
            } else {
                let lines = self.lines_of(story);
                Self::read_pages_of_story(story, lines, &slots, (min_page, max_page), &mut maps);
            }
        }
        maps
    }

    /// Reads the body lines of the pages in `slots` from their page spans `spans`, which are
    /// usable, in `O(lines of the spans)` time.
    fn read_body_pages(
        &self,
        spans: &PageSpans,
        slots: &HashMap<usize, usize>,
        maps: &mut [Vec<TextLine>],
    ) {
        for (&page, &slot) in slots {
            let (Some(span), Some(map)) = (spans.span(page), maps.get_mut(slot)) else {
                continue;
            };
            self.read_body_page(&span, map);
        }
    }

    /// Reads the body lines of the page of `span` into `map`. It counts the paragraphs of every
    /// body line of the span, also of the lines of another page between, such as the lines of a
    /// cell of a table row that breaks across the pages, and takes the lines of its page. The
    /// last line of a cell's last paragraph ends the cell, as the read of the whole story says.
    fn read_body_page(&self, span: &PageSpan, map: &mut Vec<TextLine>) {
        let mut paragraph = span.first_para;
        let mut current: Option<ParagraphId> = None;
        let mut bytes = 0usize;
        // The line that the page reads last and that ends its paragraph in a cell.
        let mut ending: Option<(usize, CellPlace)> = None;
        for line in counted_lines(self.lines.get(span.lines.clone()).unwrap_or_default())
            .filter(|line| TextStory::of_compact(line) == TextStory::Body)
        {
            match current {
                None => {
                    bytes = span
                        .continued
                        .filter(|&(id, _)| id == line.paragraph)
                        .map_or(0, |(_, bytes)| bytes);
                }
                Some(id) if id != line.paragraph => {
                    mark_cell_end_if_changed(map, ending.take(), line.cell);
                    paragraph += 1;
                    bytes = 0;
                }
                Some(_) => {}
            }
            current = Some(line.paragraph);
            if !line.waits && line.page == span.page {
                let read = text_line(
                    line,
                    &line.text,
                    (TextStory::Body, paragraph),
                    text_offset(bytes),
                );
                ending = (read.ends == LineTextEnd::Paragraph)
                    .then_some(line.cell)
                    .flatten()
                    .map(|cell| (map.len(), cell));
                map.push(read);
            }
            bytes = bytes.saturating_add(line.text.text.len());
        }
        mark_cell_end_if_changed(map, ending, span.next_cell);
    }

    /// Reads the lines of `story` that lie on the pages in `slots` from `lines`, which hold every
    /// line of the story, without constructing [`StoryParagraph`]s or [`TextLine`]s for
    /// unrequested pages.
    fn read_pages_of_story(
        story: TextStory,
        lines: &[CompactLine],
        slots: &HashMap<usize, usize>,
        (min_page, max_page): (usize, usize),
        maps: &mut [Vec<TextLine>],
    ) {
        let mut tracker = ParagraphTracker::new();
        let mut lengths: Vec<usize> = Vec::new();
        let mut cells: Vec<Option<CellPlace>> = Vec::new();
        let mut cell_candidates: Vec<(usize, usize, usize)> = Vec::new();
        for line in counted_lines(lines).filter(|line| TextStory::of_compact(line) == story) {
            let (paragraph, is_new) = tracker.visit(line.paragraph);
            if is_new {
                lengths.push(0);
                cells.push(line.cell);
            }
            let start = lengths.get(paragraph).copied().unwrap_or(0);
            if let Some(len) = lengths.get_mut(paragraph) {
                *len = start.saturating_add(line.text.text.len());
            }
            if !line.waits
                && line.page >= min_page
                && line.page <= max_page
                && let Some(&slot) = slots.get(&line.page)
                && let Some(map) = maps.get_mut(slot)
            {
                let tl = text_line(line, &line.text, (story, paragraph), text_offset(start));
                if tl.ends == LineTextEnd::Paragraph && line.cell.is_some() {
                    cell_candidates.push((slot, map.len(), paragraph));
                }
                map.push(tl);
            }
        }
        for (slot, line_pos, paragraph) in cell_candidates {
            let cell = cells.get(paragraph).copied().flatten();
            let next = cells.get(paragraph + 1).copied().flatten();
            if cell.is_some()
                && next != cell
                && let Some(tl) = maps.get_mut(slot).and_then(|map| map.get_mut(line_pos))
            {
                tl.ends = LineTextEnd::Cell;
            }
        }
    }

    /// Whether `story` has any laid-out line in this text map.
    #[must_use]
    pub fn has_story(&self, story: TextStory) -> bool {
        if story != TextStory::Body
            && story.own_page().is_none()
            && self.page_spans().page_tail().is_some()
        {
            // A map with a page tail has no line of a story that runs over the pages but the
            // body's.
            return false;
        }
        counted_lines(self.lines_of(story)).any(|line| TextStory::of_compact(line) == story)
    }

    /// The total number of paragraphs in `story` together with the `(story_index, StoryParagraph)`
    /// entries matching each address in `addresses`, in the order of `addresses`, without building
    /// unrelated paragraphs. When `hint_pages` is non-empty for `TextStory::Body`, it looks for the
    /// addresses on those pages first, by the page spans, and reads the paragraphs that it finds
    /// whole, before it falls back to a scan of the whole story.
    #[must_use]
    pub fn story_paragraphs_at(
        &self,
        story: TextStory,
        addresses: &[Address],
        hint_pages: &[usize],
    ) -> (usize, Vec<(usize, StoryParagraph)>) {
        if story == TextStory::Body && !addresses.is_empty() && !hint_pages.is_empty() {
            let spans = self.page_spans();
            if spans.usable()
                && let Some(found) = self.body_paragraphs_on(spans, addresses, hint_pages)
            {
                return (spans.paragraphs(), found);
            }
        }
        self.scan_story_paragraphs_at(story, addresses)
    }

    /// The body paragraphs at `addresses`, in their order, with their indices, when each has a
    /// line in the page span of one of `pages`; each read whole by [`Self::story_paragraphs_in`].
    fn body_paragraphs_on(
        &self,
        spans: &PageSpans,
        addresses: &[Address],
        pages: &[usize],
    ) -> Option<Vec<(usize, StoryParagraph)>> {
        let mut found: Vec<Option<usize>> = vec![None; addresses.len()];
        for span in pages.iter().filter_map(|&page| spans.span(page)) {
            for (id, paragraph) in self.span_paragraphs(&span) {
                let slot = self
                    .addresses
                    .get(&id)
                    .and_then(|address| addresses.iter().position(|target| target == address));
                if let Some(entry) = slot.and_then(|slot| found.get_mut(slot)) {
                    entry.get_or_insert(paragraph);
                }
            }
            if found.iter().all(Option::is_some) {
                break;
            }
        }
        let indices: Vec<usize> = found.into_iter().collect::<Option<_>>()?;
        self.body_paragraphs_at_indices(&indices)
    }

    /// The body paragraphs that the lines of `span` hold, in the map's order, each with its
    /// index in the story text.
    fn span_paragraphs<'s>(
        &'s self,
        span: &PageSpan,
    ) -> impl Iterator<Item = (ParagraphId, usize)> + 's {
        let mut last: Option<ParagraphId> = None;
        counted_lines(self.lines.get(span.lines.clone()).unwrap_or_default())
            .filter(|line| TextStory::of_compact(line) == TextStory::Body)
            .filter_map(move |line| {
                let starts = last != Some(line.paragraph);
                last = Some(line.paragraph);
                starts.then_some(line.paragraph)
            })
            .zip(span.first_para..)
    }

    /// The body paragraphs at `indices`, in their order, with their indices, each read whole
    /// by [`Self::story_paragraphs_in`] with the others of its run of consecutive indices; none
    /// when the body lacks one.
    fn body_paragraphs_at_indices(
        &self,
        indices: &[usize],
    ) -> Option<Vec<(usize, StoryParagraph)>> {
        let mut read: HashMap<usize, StoryParagraph> = HashMap::new();
        for run in runs_of(indices) {
            let paragraphs = self.story_paragraphs_in(TextStory::Body, run.clone());
            if paragraphs.len() != run.len() {
                return None;
            }
            read.extend(run.zip(paragraphs));
        }
        indices
            .iter()
            .map(|&index| Some((index, read.get(&index)?.clone())))
            .collect()
    }

    fn scan_story_paragraphs_at(
        &self,
        story: TextStory,
        addresses: &[Address],
    ) -> (usize, Vec<(usize, StoryParagraph)>) {
        let mut tracker = ParagraphTracker::new();
        let mut matched: Vec<Option<MatchedParagraph>> = vec![None; addresses.len()];
        let mut para_to_slot: HashMap<usize, usize> = HashMap::new();
        for line in counted_lines(&self.lines).filter(|line| TextStory::of_compact(line) == story) {
            let (paragraph, is_new) = tracker.visit(line.paragraph);
            if is_new
                && !addresses.is_empty()
                && let Some(addr) = self.addresses.get(&line.paragraph)
                && let Some(slot) = addresses.iter().position(|target| target == addr)
            {
                para_to_slot.insert(paragraph, slot);
                if let Some(entry) = matched.get_mut(slot) {
                    *entry = Some(MatchedParagraph::new(
                        paragraph,
                        line,
                        Some(addr),
                        self.breaks.of(story, line.cell),
                    ));
                }
            }
            if let Some(&slot) = para_to_slot.get(&paragraph)
                && let Some(Some(target)) = matched.get_mut(slot)
            {
                target.push_line(&line.text);
            }
        }
        let out = self.finalize_matched_paragraphs(matched);
        (tracker.count, out)
    }

    fn finalize_matched_paragraphs(
        &self,
        matched: Vec<Option<MatchedParagraph>>,
    ) -> Vec<(usize, StoryParagraph)> {
        matched
            .into_iter()
            .flatten()
            .map(|mut item| {
                if let Some(marks) = self.marks.get(&item.id) {
                    (item.paragraph.links, item.paragraph.bookmarks) =
                        marks.placed(&item.spans, text_offset(item.paragraph.text.len()));
                }
                item.paragraph.head.source_spans = self.source_spans(item.id);
                item.paragraph.head.run_spans = item.spans;
                (item.story_idx, item.paragraph)
            })
            .collect()
    }

    /// The number of the paragraphs of `story`, and the indices of its paragraphs, in the order
    /// of [`Self::story`], from the first through the last that has a line on one of `pages`;
    /// none when no line of the story lies on them. A paragraph that waits for its layout lies
    /// on no page.
    #[must_use]
    pub fn story_paragraphs_on(
        &self,
        story: TextStory,
        pages: &[usize],
    ) -> (usize, Option<Range<usize>>) {
        if story == TextStory::Body {
            let spans = self.page_spans();
            if spans.usable() {
                let on = pages
                    .iter()
                    .filter_map(|&page| spans.span(page))
                    .map(|span| span.first_para..span.last_para + 1)
                    .reduce(|one, other| one.start.min(other.start)..one.end.max(other.end));
                return (spans.paragraphs(), on);
            }
        }
        let wanted: HashSet<usize> = pages.iter().copied().collect();
        let mut tracker = ParagraphTracker::new();
        let mut found: Option<Range<usize>> = None;
        for line in counted_lines(&self.lines).filter(|line| TextStory::of_compact(line) == story) {
            let (paragraph, _) = tracker.visit(line.paragraph);
            if !line.waits && wanted.contains(&line.page) {
                found = Some(found.map_or(paragraph..paragraph + 1, |known| {
                    known.start.min(paragraph)..known.end.max(paragraph + 1)
                }));
            }
        }
        (tracker.count, found)
    }

    /// The paragraphs of `story` at the indices `range`, in the order of [`Self::story`] and as
    /// it gives them, each whole: with its lines on every page and those that wait for their
    /// layout. Fewer than `range` holds when the story has fewer paragraphs.
    #[must_use]
    pub fn story_paragraphs_in(
        &self,
        story: TextStory,
        range: Range<usize>,
    ) -> Vec<StoryParagraph> {
        if range.is_empty() {
            return Vec::new();
        }
        let (from_line, from_paragraph, ordered) = self.read_start(story, range.start);
        let mut tracker = ParagraphTracker::new();
        let mut found: Vec<Option<MatchedParagraph>> = vec![None; range.len()];
        for line in counted_lines(self.lines.get(from_line..).unwrap_or_default())
            .filter(|line| TextStory::of_compact(line) == story)
        {
            let (own, _) = tracker.visit(line.paragraph);
            let paragraph = from_paragraph + own;
            if ordered && paragraph >= range.end {
                break;
            }
            let Some(slot) = paragraph
                .checked_sub(range.start)
                .and_then(|slot| found.get_mut(slot))
            else {
                continue;
            };
            slot.get_or_insert_with(|| {
                MatchedParagraph::new(
                    paragraph,
                    line,
                    self.addresses.get(&line.paragraph),
                    self.breaks.of(story, line.cell),
                )
            })
            .push_line(&line.text);
        }
        self.finalize_matched_paragraphs(found)
            .into_iter()
            .map(|(_, paragraph)| paragraph)
            .collect()
    }

    /// Where a read of the paragraph `paragraph` of `story` and the paragraphs after it starts:
    /// the index of a line of the map, the index of that line's paragraph, and whether each
    /// paragraph of the story is one run of lines there, in the order of the paragraphs, so that
    /// the read can stop at the first paragraph past the ones it wants. The body's page spans
    /// give the latest first line of a page before the paragraph's first line; any other read
    /// starts at the map's first line.
    fn read_start(&self, story: TextStory, paragraph: usize) -> (usize, usize, bool) {
        if story != TextStory::Body {
            return (0, 0, false);
        }
        let spans = self.page_spans();
        if !spans.usable() {
            return (0, 0, false);
        }
        spans.read_start(paragraph).map_or((0, 0, true), |span| {
            (span.lines.start, span.first_para, true)
        })
    }

    /// For each 0-based paragraph index in `paragraphs` within `story`, returns its first laid-out
    /// page index and optional document [`Address`], stopping as soon as every requested paragraph
    /// is found; none for a paragraph that waits for the tail reflow, which lies on no page.
    #[must_use]
    pub fn story_first_pages(
        &self,
        story: TextStory,
        paragraphs: &[usize],
    ) -> Vec<Option<(usize, Option<Address>)>> {
        if paragraphs.is_empty() {
            return Vec::new();
        }
        let mut wanted: HashMap<usize, Vec<usize>> = HashMap::new();
        for (slot, &para_idx) in paragraphs.iter().enumerate() {
            wanted.entry(para_idx).or_default().push(slot);
        }
        let mut out = vec![None; paragraphs.len()];
        let mut tracker = ParagraphTracker::new();
        for line in counted_lines(&self.lines).filter(|line| TextStory::of_compact(line) == story) {
            let (paragraph, _) = tracker.visit(line.paragraph);
            if let Some(slots) = wanted.remove(&paragraph) {
                let info = (!line.waits)
                    .then(|| (line.page, self.addresses.get(&line.paragraph).cloned()));
                for slot in slots {
                    if let Some(entry) = out.get_mut(slot) {
                        entry.clone_from(&info);
                    }
                }
                if wanted.is_empty() {
                    break;
                }
            }
        }
        out
    }

    /// The source spans of the paragraph `id` and of its runs; none for a paragraph that
    /// F-Office made itself.
    fn source_spans(&self, id: ParagraphId) -> Option<Arc<ParagraphSpans>> {
        self.marks.get(&id).and_then(RunMarks::spans).cloned()
    }

    /// The text of `story` by paragraph.
    #[must_use]
    pub fn story(&self, story: TextStory) -> Vec<StoryParagraph> {
        self.read(story).paragraphs
    }

    /// The [`ParagraphHead`] of each paragraph of the text of each story, in the order of the
    /// paragraphs of [`Self::story`], from one read of the lines that copies none of their text;
    /// the stories in the order of their first lines.
    #[must_use]
    pub fn story_heads(&self) -> Vec<(TextStory, Vec<ParagraphHead>)> {
        let mut stories: Vec<(TextStory, Vec<ParagraphHead>)> = Vec::new();
        let mut places: HashMap<TextStory, usize> = HashMap::new();
        // The story place, the index among its heads and the text bytes so far of each
        // paragraph.
        let mut seen: HashMap<(TextStory, ParagraphId), (usize, usize, u32)> = HashMap::new();
        for line in &self.lines {
            let story = TextStory::of_compact(line);
            let len = text_offset(line.text.text.len());
            let (place, index, before) = match seen.entry((story, line.paragraph)) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let place = *places.entry(story).or_insert_with(|| {
                        stories.push((story, Vec::new()));
                        stories.len() - 1
                    });
                    let Some((_, heads)) = stories.get_mut(place) else {
                        continue;
                    };
                    heads.push(ParagraphHead {
                        address: self.addresses.get(&line.paragraph).cloned(),
                        label_len: 0,
                        breaks: self.breaks.of(story, line.cell),
                        run_spans: Vec::new(),
                        source_spans: self.source_spans(line.paragraph),
                    });
                    entry.insert((place, heads.len() - 1, 0))
                }
            };
            if let Some(head) = stories
                .get_mut(*place)
                .and_then(|(_, heads)| heads.get_mut(*index))
            {
                add_label(&mut head.label_len, *before, (line.text.label, len));
                head.run_spans.extend(moved_spans(&line.text.runs, *before));
            }
            *before = before.saturating_add(len);
        }
        stories
    }

    /// Reads the lines of `story` into its paragraphs and text lines. The paragraphs come in the
    /// order of their first lines, so the lines of a paragraph that another paragraph's lines
    /// interrupt still join.
    fn read(&self, story: TextStory) -> Read<'_> {
        let mut read = Read::default();
        let mut indices: HashMap<ParagraphId, usize> = HashMap::new();
        // The paragraph and the run spans of each paragraph of `read`, in its text.
        let mut spans: Vec<(ParagraphId, Vec<RunSpan>)> = Vec::new();
        for line in
            counted_lines(self.lines_of(story)).filter(|line| TextStory::of_compact(line) == story)
        {
            let text = &line.text;
            let paragraph = match indices.entry(line.paragraph) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    read.paragraphs.push(StoryParagraph {
                        head: ParagraphHead {
                            address: self.addresses.get(&line.paragraph).cloned(),
                            breaks: self.breaks.of(story, line.cell),
                            ..ParagraphHead::default()
                        },
                        cell: line.cell,
                        ..StoryParagraph::default()
                    });
                    spans.push((line.paragraph, Vec::new()));
                    *entry.insert(read.paragraphs.len() - 1)
                }
            };
            let Some(own) = read.paragraphs.get_mut(paragraph) else {
                continue;
            };
            let start = text_offset(own.text.len());
            add_label(
                &mut own.head.label_len,
                start,
                (text.label, text_offset(text.text.len())),
            );
            own.text.push_str(&text.text);
            if let Some((_, own_spans)) = spans.get_mut(paragraph) {
                own_spans.extend(moved_spans(&text.runs, start));
            }
            read.lines
                .push((line, text_line(line, text, (story, paragraph), start)));
        }
        for ((id, own_spans), own) in spans.into_iter().zip(&mut read.paragraphs) {
            if let Some(marks) = self.marks.get(&id) {
                (own.links, own.bookmarks) = marks.placed(&own_spans, text_offset(own.text.len()));
            }
            own.head.run_spans = own_spans;
            own.head.source_spans = self.source_spans(id);
        }
        // The last line of a cell's last paragraph ends the cell.
        let cells: Vec<Option<CellPlace>> = read.paragraphs.iter().map(|p| p.cell).collect();
        for (_, text_line) in &mut read.lines {
            let paragraph = text_line.paragraph;
            let cell = cells.get(paragraph).copied().flatten();
            let next = cells.get(paragraph + 1).copied().flatten();
            if text_line.ends == LineTextEnd::Paragraph && cell.is_some() && next != cell {
                text_line.ends = LineTextEnd::Cell;
            }
        }
        read
    }

    /// Builds a pre-indexed lookup over this map so resolving many comment or revision box queries
    /// runs in linear time instead of scanning every line per query.
    pub(crate) fn address_box_index(&self) -> AddressBoxIndex<'_> {
        AddressBoxIndex::build(self)
    }
}

/// Pre-indexed view of a [`TextMap`] for resolving many `(address, needle)` box queries without
/// rescanning all laid-out lines or rebuilding paragraph text per query.
pub(crate) struct AddressBoxIndex<'a> {
    paragraphs: Vec<IndexedParagraph<'a>>,
    by_prefix: HashMap<&'a [crate::text_blocks::AddressStep], Vec<usize>>,
    cache: HashMap<&'a [crate::text_blocks::AddressStep], CachedAddressBoxes>,
}

struct IndexedParagraph<'a> {
    lines: Vec<&'a CompactLine>,
    text: Option<(String, Vec<usize>)>,
}

#[derive(Default)]
struct CachedAddressBoxes {
    whole: Option<Vec<crate::revisions::PageBox>>,
    by_needle: HashMap<Box<str>, Vec<crate::revisions::PageBox>>,
}

impl<'a> AddressBoxIndex<'a> {
    fn build(map: &'a TextMap) -> Self {
        let mut paragraphs: Vec<IndexedParagraph<'a>> = Vec::new();
        let mut by_para_id: HashMap<ParagraphId, usize> = HashMap::new();
        let mut para_ids: Vec<ParagraphId> = Vec::new();
        for line in &map.lines {
            if let Some(para) = by_para_id
                .get(&line.paragraph)
                .copied()
                .and_then(|slot| paragraphs.get_mut(slot))
            {
                para.lines.push(line);
            } else {
                let slot = paragraphs.len();
                by_para_id.insert(line.paragraph, slot);
                para_ids.push(line.paragraph);
                paragraphs.push(IndexedParagraph {
                    lines: vec![line],
                    text: None,
                });
            }
        }
        let mut by_prefix: HashMap<&'a [crate::text_blocks::AddressStep], Vec<usize>> =
            HashMap::new();
        for (slot, para_id) in para_ids.into_iter().enumerate() {
            let Some(addr) = map.addresses.get(&para_id) else {
                continue;
            };
            let steps = addr.steps();
            for len in 1..=steps.len() {
                if let Some(prefix) = steps.get(..len) {
                    by_prefix.entry(prefix).or_default().push(slot);
                }
            }
        }
        Self {
            paragraphs,
            by_prefix,
            cache: HashMap::new(),
        }
    }

    /// Bounding boxes on laid-out pages for the paragraph (or table row) at `address`, optionally
    /// narrowed to the first occurrence of `needle` inside each matching paragraph's text.
    pub(crate) fn boxes(
        &mut self,
        address: &Address,
        needle: Option<&str>,
    ) -> Vec<crate::revisions::PageBox> {
        let Some((&key, slots)) = self.by_prefix.get_key_value(address.steps()) else {
            return Vec::new();
        };
        if let Some(cached) = self.cached_boxes(key, needle) {
            return cached.to_vec();
        }
        let mut boxes = Vec::new();
        for &slot in slots {
            if let Some(para) = self.paragraphs.get_mut(slot) {
                collect_indexed_paragraph_boxes(para, needle, &mut boxes);
            }
        }
        self.store_boxes(key, needle, boxes.clone());
        boxes
    }

    fn cached_boxes(
        &self,
        key: &'a [crate::text_blocks::AddressStep],
        needle: Option<&str>,
    ) -> Option<&[crate::revisions::PageBox]> {
        let entry = self.cache.get(key)?;
        match needle {
            None => entry.whole.as_deref(),
            Some(n) => entry.by_needle.get(n).map(Vec::as_slice),
        }
    }

    fn store_boxes(
        &mut self,
        key: &'a [crate::text_blocks::AddressStep],
        needle: Option<&str>,
        boxes: Vec<crate::revisions::PageBox>,
    ) {
        let entry = self.cache.entry(key).or_default();
        match needle {
            None => entry.whole = Some(boxes),
            Some(n) => {
                entry.by_needle.insert(Box::from(n), boxes);
            }
        }
    }
}

fn collect_indexed_paragraph_boxes(
    para: &mut IndexedParagraph<'_>,
    needle: Option<&str>,
    boxes: &mut Vec<crate::revisions::PageBox>,
) {
    let Some(n) = needle else {
        push_whole_paragraph_boxes(&para.lines, boxes);
        return;
    };
    let (full, offsets) = para.text.get_or_insert_with(|| {
        let mut full = String::new();
        let mut offsets = Vec::with_capacity(para.lines.len());
        for line in &para.lines {
            offsets.push(full.len());
            full.push_str(&line.text.text);
        }
        (full, offsets)
    });
    let Some(start) = full.find(n) else {
        push_whole_paragraph_boxes(&para.lines, boxes);
        return;
    };
    let range = start..start + n.len();
    if range.is_empty() {
        return;
    }
    let first = offsets
        .partition_point(|&offset| offset <= range.start)
        .saturating_sub(1);
    for (line, &line_start) in para
        .lines
        .iter()
        .skip(first)
        .zip(offsets.iter().skip(first))
    {
        if line_start >= range.end {
            break;
        }
        if let Some(found) = line_box_for_range(line, line_start, Some(&range)) {
            boxes.push(found);
        }
    }
}

fn push_whole_paragraph_boxes(lines: &[&CompactLine], boxes: &mut Vec<crate::revisions::PageBox>) {
    for line in lines {
        if let Some(found) = line_box_for_range(line, 0, None) {
            boxes.push(found);
        }
    }
}

fn line_box_for_range(
    line: &CompactLine,
    line_start: usize,
    match_range: Option<&Range<usize>>,
) -> Option<crate::revisions::PageBox> {
    if line.waits {
        return None;
    }
    let line_end = line_start + line.text.text.len();
    if let Some(range) = match_range {
        if range.end <= line_start || range.start >= line_end {
            return None;
        }
        let local_start = range.start.saturating_sub(line_start);
        let local_end = range.end.min(line_end).saturating_sub(line_start);
        if let Some((x, right)) = cluster_x_bounds(&line.text.clusters, local_start, local_end) {
            return Some(crate::revisions::PageBox::new(
                line.page,
                x,
                line.top,
                (right - x).max(Length::ZERO),
                line.height,
            ));
        }
    }
    let x = line.text.left;
    let right = line
        .text
        .clusters
        .iter()
        .map(|c| c.right)
        .max()
        .unwrap_or(x);
    Some(crate::revisions::PageBox::new(
        line.page,
        x,
        line.top,
        (right - x).max(Length::ZERO),
        line.height,
    ))
}

fn cluster_x_bounds(
    clusters: &[TextCluster],
    local_start: usize,
    local_end: usize,
) -> Option<(Length, Length)> {
    let mut min_x: Option<Length> = None;
    let mut max_x: Option<Length> = None;
    for cluster in clusters {
        let c_start = usize::try_from(cluster.start).unwrap_or(usize::MAX);
        let c_end = usize::try_from(cluster.end).unwrap_or(usize::MAX);
        if c_end > local_start && c_start < local_end {
            min_x = Some(min_x.map_or(cluster.left, |m| m.min(cluster.left)));
            max_x = Some(max_x.map_or(cluster.right, |m| m.max(cluster.right)));
        }
    }
    Some((min_x?, max_x?))
}

/// The paragraphs and the text lines of one story, each line with the compact line that it is
/// read from.
#[derive(Default)]
struct Read<'a> {
    paragraphs: Vec<StoryParagraph>,
    lines: Vec<(&'a CompactLine, TextLine)>,
}

/// The text line of `line`, whose text `text` starts at `start` in the text of the paragraph
/// `paragraph` of `story`.
fn text_line(
    line: &CompactLine,
    text: &LineText,
    (story, paragraph): (TextStory, usize),
    start: u32,
) -> TextLine {
    TextLine {
        story,
        paragraph,
        start,
        end: start + text_offset(text.text.len()),
        top: line.top,
        height: line.height,
        baseline: line.baseline,
        clusters: text
            .clusters
            .iter()
            .map(|cluster| TextCluster {
                start: start + cluster.start,
                end: start + cluster.end,
                ..*cluster
            })
            .collect(),
        left: text.left,
        column: text.column,
        cell: line.cell,
        cell_frame: line.frame.as_deref().copied(),
        ends: text.end,
        hyphen: text.hyphen,
        turn: text.turn.as_deref().copied(),
    }
}

/// The upright lines of `lines`, the lines of a layout pass in the order of the layout, and its
/// turned lines, each with the index among the upright lines of the line before which it reads.
/// The layout turns the turned cells of a row one after another, after its upright cells, so
/// the lines of a turned cell read before the first earlier line of their story in a later cell
/// of the row; with no such line, where the layout placed them.
///
/// The upright lines stay in the buffer of `lines`, so that a layout of many lines is not held
/// twice.
pub(crate) fn turned_apart(
    mut lines: Vec<PlacedLine>,
) -> (Vec<PlacedLine>, Vec<(usize, PlacedLine)>) {
    // For each turned line, how many upright lines the layout placed before it: the turned
    // lines of one run have the same number, and those of a later run a greater one.
    let mut uprights = 0;
    let mut starts = Vec::new();
    for line in &lines {
        if line.upright() {
            uprights += 1;
        } else {
            starts.push(uprights);
        }
    }
    let taken: Vec<PlacedLine> = lines.extract_if(.., |line| !line.upright()).collect();
    let mut turned: Vec<(usize, PlacedLine)> = Vec::new();
    let mut run: Vec<PlacedLine> = Vec::new();
    let mut run_start = None;
    for (line, start) in taken.into_iter().zip(starts) {
        if let Some(earlier) = run_start.filter(|&earlier| earlier != start) {
            let before = lines.get(..earlier).unwrap_or(&[]);
            turned.extend(place_run(before, std::mem::take(&mut run)));
        }
        run_start = Some(start);
        run.push(line);
    }
    if let Some(start) = run_start {
        turned.extend(place_run(lines.get(..start).unwrap_or(&[]), run));
    }
    turned.sort_by_key(|&(before, _)| before);
    (lines, turned)
}

/// The lines of `run`, turned lines that the layout placed one after another after the
/// upright lines `upright`, each with the index of the upright line before which it reads. A
/// line of a table nested in a turned cell reads with the cell, the cell of the run's table
/// that the last line before it, or else the first line after it, lies in: the outer table,
/// which starts before the tables nested in it, has the run's least number.
fn place_run(upright: &[PlacedLine], run: Vec<PlacedLine>) -> Vec<(usize, PlacedLine)> {
    let outer = run
        .iter()
        .filter_map(|line| line.cell)
        .map(|cell| cell.table)
        .min();
    let of_outer = |line: &PlacedLine| {
        line.cell
            .filter(|cell| Some(cell.table) == outer)
            .map(|cell| (cell, TextStory::of_placed(line)))
    };
    let mut frame = run.iter().find_map(of_outer);
    let mut found: Option<((CellPlace, TextStory), usize)> = None;
    let mut placed = Vec::with_capacity(run.len());
    for line in run {
        frame = of_outer(&line).or(frame);
        let before = match (frame, found) {
            (Some(cell), Some((known, before))) if known == cell => before,
            (Some(cell), _) => {
                let before = before_later_cells(upright, cell);
                found = Some((cell, before));
                before
            }
            (None, _) => upright.len(),
        };
        placed.push((before, line));
    }
    placed
}

/// The index among `upright` of the first line of `story` in a later cell of the row of `cell`
/// than `cell`, searched back from the end to the first line of an earlier row of its table;
/// the end when there is none.
fn before_later_cells(upright: &[PlacedLine], (cell, story): (CellPlace, TextStory)) -> usize {
    let mut before = upright.len();
    for (index, other) in upright.iter().enumerate().rev() {
        let Some(other_cell) = other.cell.filter(|_| TextStory::of_placed(other) == story) else {
            continue;
        };
        if other_cell.table == cell.table && other_cell.row < cell.row {
            break;
        }
        if other_cell.table == cell.table
            && other_cell.row == cell.row
            && other_cell.column > cell.column
        {
            before = index;
        }
    }
    before
}

/// Accumulator for a single matched paragraph while reading a subset of a story.
#[derive(Clone)]
struct MatchedParagraph {
    story_idx: usize,
    id: ParagraphId,
    paragraph: StoryParagraph,
    spans: Vec<RunSpan>,
}

impl MatchedParagraph {
    /// The paragraph at `story_idx` of its story, whose first line is `line`, at `addr`, whose
    /// text shows its page and column breaks as `breaks` says.
    fn new(
        story_idx: usize,
        line: &CompactLine,
        addr: Option<&Address>,
        breaks: BreakText,
    ) -> Self {
        Self {
            story_idx,
            id: line.paragraph,
            paragraph: StoryParagraph {
                head: ParagraphHead {
                    address: addr.cloned(),
                    breaks,
                    ..ParagraphHead::default()
                },
                cell: line.cell,
                ..StoryParagraph::default()
            },
            spans: Vec::new(),
        }
    }

    fn push_line(&mut self, text: &LineText) {
        let start = text_offset(self.paragraph.text.len());
        add_label(
            &mut self.paragraph.head.label_len,
            start,
            (text.label, text_offset(text.text.len())),
        );
        self.paragraph.text.push_str(&text.text);
        self.spans.extend(moved_spans(&text.runs, start));
    }
}

/// Marks `prev_cell_line` as [`LineTextEnd::Cell`] when the following paragraph belongs to a
/// different cell (or leaves the table).
fn mark_cell_end_if_changed(
    map: &mut [TextLine],
    prev_cell_line: Option<(usize, CellPlace)>,
    next_cell: Option<CellPlace>,
) {
    if let Some((line_pos, cell)) = prev_cell_line
        && next_cell != Some(cell)
        && let Some(tl) = map.get_mut(line_pos)
    {
        tl.ends = LineTextEnd::Cell;
    }
}

/// Assigns stable reading-order paragraph indices to distinct [`ParagraphId`]s within one story,
/// caching the previous line's ID so consecutive lines of a paragraph avoid a hash lookup.
struct ParagraphTracker {
    indices: HashMap<ParagraphId, usize>,
    last: Option<(ParagraphId, usize)>,
    count: usize,
}

impl ParagraphTracker {
    fn new() -> Self {
        Self {
            indices: HashMap::new(),
            last: None,
            count: 0,
        }
    }

    fn visit(&mut self, id: ParagraphId) -> (usize, bool) {
        if let Some((last_id, last_idx)) = self.last
            && last_id == id
        {
            return (last_idx, false);
        }
        let (idx, is_new) = match self.indices.entry(id) {
            Entry::Occupied(entry) => (*entry.get(), false),
            Entry::Vacant(entry) => {
                let idx = self.count;
                self.count += 1;
                entry.insert(idx);
                (idx, true)
            }
        };
        self.last = Some((id, idx));
        (idx, is_new)
    }
}

/// The run spans `spans` of a line's text, moved to the place `start` of its paragraph's text
/// where the line's text starts.
fn moved_spans(spans: &[RunSpan], start: u32) -> impl Iterator<Item = RunSpan> + '_ {
    spans.iter().map(move |span| RunSpan {
        start: span.start.saturating_add(start),
        end: span.end.saturating_add(start),
        run: span.run,
    })
}

/// A byte offset of the text of a line or a paragraph, which is far shorter than 2^32 bytes.
pub(crate) fn text_offset(bytes: usize) -> u32 {
    u32::try_from(bytes).unwrap_or(u32::MAX)
}

/// The runs of consecutive indices of `indices`, in order, with each index once.
fn runs_of(indices: &[usize]) -> Vec<Range<usize>> {
    let mut sorted = indices.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut runs: Vec<Range<usize>> = Vec::new();
    for index in sorted {
        match runs.last_mut() {
            Some(run) if run.end == index => run.end += 1,
            _ => runs.push(index..index + 1),
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use crate::EditableLayoutEngine;
    use crate::blank::{BlankDocument, PageSize};
    use crate::layout::LineTextEnd;
    use crate::text_blocks::{Address, AddressStep};
    use crate::text_map::TextStory;
    use crate::{ArtPictures, Options};
    use f_office_fonts::FontDb;
    use f_office_opc::{Limits, write_new_package};

    fn test_fonts() -> FontDb {
        let mut db = FontDb::new();
        for path in [
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ] {
            if let Ok(bytes) = std::fs::read(path) {
                let _ = db.add_font(bytes);
            }
        }
        db
    }

    fn build_docx(body_xml: &str) -> Vec<u8> {
        let blank = BlankDocument {
            page: PageSize::Letter,
            ..BlankDocument::default()
        };
        let parts: Vec<(&str, String)> = blank
            .parts()
            .unwrap()
            .into_iter()
            .map(|(name, xml)| {
                if name == "word/document.xml" {
                    (name, xml.replacen("<w:p/>", body_xml, 1))
                } else {
                    (name, xml)
                }
            })
            .collect();
        let slices: Vec<(&str, &[u8])> = parts.iter().map(|(n, s)| (*n, s.as_bytes())).collect();
        write_new_package(&slices, &Limits::default()).unwrap()
    }

    fn assert_text_map_indexed_parity(tm: &super::TextMap, pages: usize) {
        assert_spans_match_a_build(tm);
        let full = tm.read(TextStory::Body);
        let all_pages: Vec<usize> = (0..pages).collect();
        let got_pages = tm.pages(&all_pages);
        for (p, got_page) in got_pages.iter().enumerate().take(pages) {
            let expected_lines: Vec<_> = full
                .lines
                .iter()
                .filter(|(line, _)| !line.waits && line.page == p)
                .map(|(_, tl)| tl.clone())
                .collect();
            assert_eq!(*got_page, expected_lines, "page {p} lines mismatch");
            assert_eq!(tm.page(p), expected_lines, "single page {p} mismatch");
        }
        assert!(
            got_pages
                .iter()
                .flatten()
                .any(|tl| tl.ends == LineTextEnd::Cell),
            "expected table cell end marker"
        );
        assert_story_lookups_parity(tm, &full, &all_pages);
        assert_range_readers_match_the_full_read(tm, &full, pages);
    }

    /// The paragraphs of the body that have a line on each page, on each two pages apart, and
    /// the paragraphs of each range of up to three indices, as the read of the whole story gives
    /// them.
    fn assert_range_readers_match_the_full_read(
        tm: &super::TextMap,
        full: &super::Read<'_>,
        pages: usize,
    ) {
        let on = |wanted: &[usize]| {
            let indices: Vec<usize> = full
                .lines
                .iter()
                .filter(|(line, _)| !line.waits && wanted.contains(&line.page))
                .map(|(_, text_line)| text_line.paragraph)
                .collect();
            Some(*indices.iter().min()?..*indices.iter().max()? + 1)
        };
        for page in 0..pages {
            assert_eq!(
                tm.story_paragraphs_on(TextStory::Body, &[page]),
                (full.paragraphs.len(), on(&[page])),
                "the paragraphs on page {page}"
            );
            let apart = [page, page + 2];
            assert_eq!(
                tm.story_paragraphs_on(TextStory::Body, &apart),
                (full.paragraphs.len(), on(&apart)),
                "the paragraphs on pages {apart:?}"
            );
        }
        let count = full.paragraphs.len();
        for start in 0..count {
            for len in 1..=3 {
                let end = (start + len).min(count);
                assert_eq!(
                    tm.story_paragraphs_in(TextStory::Body, start..end),
                    full.paragraphs[start..end],
                    "the paragraphs {start}..{end}"
                );
            }
        }
        assert_eq!(
            tm.story_paragraphs_in(TextStory::Body, 0..count + 2),
            full.paragraphs,
            "a range past the story gives the story's paragraphs"
        );
    }

    /// A body whose first paragraph runs over four pages, with and without a table row whose
    /// second cell's lines go back to an earlier page: the page spans stay usable, and the
    /// readers of a range of paragraphs and of the paragraphs on pages give what the read of the
    /// whole story gives.
    #[test]
    fn the_range_readers_match_the_full_read_with_and_without_a_row_across_pages() {
        use std::fmt::Write;

        let fonts = test_fonts();
        let art = ArtPictures::default();
        for table in [false, true] {
            let mut body = String::from(concat!(
                "<w:p>",
                "<w:r><w:t>First</w:t></w:r>",
                r#"<w:r><w:br w:type="page"/></w:r>"#,
                "<w:r><w:t>second</w:t></w:r>",
                r#"<w:r><w:br w:type="page"/></w:r>"#,
                r#"<w:r><w:br w:type="page"/></w:r>"#,
                "<w:r><w:t>fourth</w:t></w:r>",
                "</w:p>",
            ));
            if table {
                body.push_str("<w:tbl><w:tr><w:tc>");
                for i in 0..70 {
                    let _ = write!(body, "<w:p><w:r><w:t>Long cell {i:02}</w:t></w:r></w:p>");
                }
                body.push_str("</w:tc><w:tc><w:p><w:r><w:t>Short cell</w:t></w:r></w:p></w:tc>");
                body.push_str("</w:tr></w:tbl>");
            }
            for i in 0..70 {
                let _ = write!(body, "<w:p><w:r><w:t>After {i:02}</w:t></w:r></w:p>");
            }
            let engine = EditableLayoutEngine::open_bytes(
                &build_docx(&body),
                Options::default(),
                (&fonts, &art),
                None,
            )
            .unwrap();
            let tm = engine.text_map();
            assert!(
                tm.page_spans().usable(),
                "a row's second cell going back a page keeps the page spans usable"
            );
            let full = tm.read(TextStory::Body);
            assert_range_readers_match_the_full_read(tm, &full, engine.pages().len());
        }
    }

    /// The page spans of `tm`, which a layout's changes of the map repaired, are those that a
    /// build from its lines gives.
    fn assert_spans_match_a_build(tm: &super::TextMap) {
        let spans = tm.page_spans();
        if spans.usable() {
            assert_eq!(
                *spans,
                super::PageSpans::build(&tm.lines),
                "repaired page spans"
            );
        }
    }

    /// A table of `rows` rows of four cells with a paragraph each, with the text of `edits`
    /// added to its cells, whose row `tall` holds in its first cell so many paragraphs that the
    /// row breaks across pages.
    fn breaking_rows_table(rows: usize, tall: usize, edits: &[(usize, usize, &str)]) -> String {
        use std::fmt::Write;

        let mut xml = String::from(concat!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/></w:tblPr>"#,
            r#"<w:tblGrid><w:gridCol w:w="2340"/><w:gridCol w:w="2340"/>"#,
            r#"<w:gridCol w:w="2340"/><w:gridCol w:w="2340"/></w:tblGrid>"#,
        ));
        for row in 0..rows {
            xml.push_str("<w:tr>");
            for column in 0..4 {
                let added: String = edits
                    .iter()
                    .filter(|&&(r, c, _)| (r, c) == (row, column))
                    .map(|&(_, _, text)| text)
                    .collect();
                xml.push_str(r#"<w:tc><w:tcPr><w:tcW w:w="2340" w:type="dxa"/></w:tcPr>"#);
                if row == tall && column == 0 {
                    for line in 0..70 {
                        let _ = write!(xml, "<w:p><w:r><w:t>Line {line:02}</w:t></w:r></w:p>");
                    }
                }
                let _ = write!(
                    xml,
                    concat!(
                        "<w:p><w:r><w:t xml:space=\"preserve\">Cell {row:02} {column}: words ",
                        "over a few lines{added}</w:t></w:r></w:p></w:tc>"
                    ),
                    row = row,
                    column = column,
                    added = added
                );
            }
            xml.push_str("</w:tr>");
        }
        xml.push_str("</w:tbl>");
        xml
    }

    /// A body with a table with a row that breaks across pages, before other paragraphs:
    /// the page spans stay usable, the readers give what the read of the whole story gives, and
    /// after edits of cells, with and without a viewport horizon that makes paragraphs wait,
    /// the repaired spans equal a build.
    #[test]
    fn page_spans_of_rows_that_break_across_pages_survive_cell_edits() {
        use std::fmt::Write;

        let fonts = test_fonts();
        let art = ArtPictures::default();
        let (rows, tall) = (8, 3);
        for horizon in [None, Some(1)] {
            let mut body = String::from("<w:p><w:r><w:t>Heading</w:t></w:r></w:p>");
            body.push_str(&breaking_rows_table(rows, tall, &[]));
            for i in 0..60 {
                let _ = write!(body, "<w:p><w:r><w:t>After {i:02}</w:t></w:r></w:p>");
            }
            let mut engine = EditableLayoutEngine::open_bytes(
                &build_docx(&body),
                Options::default(),
                (&fonts, &art),
                None,
            )
            .unwrap();
            engine.set_viewport_horizon(horizon);
            let body_pages: Vec<usize> = engine
                .text_map()
                .lines
                .iter()
                .filter(|line| super::TextStory::of_compact(line) == TextStory::Body)
                .map(|line| line.page)
                .collect();
            assert!(
                body_pages.windows(2).any(|pair| pair[1] < pair[0]),
                "a row breaks across pages, so a cell's lines go back a page"
            );
            assert!(engine.text_map().page_spans().usable());
            assert_text_map_indexed_parity(engine.text_map(), engine.pages().len());
            let mut edits: Vec<(usize, usize, &str)> = Vec::new();
            for (row, column, text) in [
                (0, 0, " and more"),
                (
                    tall,
                    2,
                    " with many more words that make the cell longer by a few lines",
                ),
                (tall + 1, 1, " and more words that make the cell longer"),
                (rows - 1, 3, " ending"),
                (tall, 2, ""),
            ] {
                edits.push((row, column, text));
                engine
                    .update_table(1, &breaking_rows_table(rows, tall, &edits), (&fonts, &art))
                    .unwrap();
                assert!(
                    engine.text_map().page_spans.get().is_some(),
                    "the edit of row {row} repaired the page spans (horizon {horizon:?})"
                );
                assert_text_map_indexed_parity(engine.text_map(), engine.pages().len());
            }
        }
    }

    fn assert_story_lookups_parity(
        tm: &super::TextMap,
        full: &super::Read<'_>,
        all_pages: &[usize],
    ) {
        let target_addrs = [
            Address::top(AddressStep::Paragraph(NonZeroUsize::new(1).unwrap())),
            Address::top(AddressStep::Paragraph(NonZeroUsize::new(20).unwrap())),
            Address::top(AddressStep::Paragraph(NonZeroUsize::new(60).unwrap())),
        ];
        let (total_hint, matched_hint) =
            tm.story_paragraphs_at(TextStory::Body, &target_addrs, all_pages);
        let (total_full, matched_full) =
            tm.story_paragraphs_at(TextStory::Body, &target_addrs, &[]);
        assert_eq!(total_hint, full.paragraphs.len());
        assert_eq!(total_full, full.paragraphs.len());
        assert_eq!(matched_hint, matched_full);
        for (story_idx, para) in matched_hint {
            assert_eq!(para, full.paragraphs[story_idx]);
        }
        let query_indices = [0, 10, full.paragraphs.len() - 1];
        let first_pages = tm.story_first_pages(TextStory::Body, &query_indices);
        for (&q, got) in query_indices.iter().zip(first_pages) {
            let expected_page = full
                .lines
                .iter()
                .find(|(_, tl)| tl.paragraph == q)
                .map(|(l, _)| l.page);
            assert_eq!(got.map(|(p, _)| p), expected_page);
        }
    }

    #[test]
    fn indexed_pages_story_paragraphs_and_first_pages_match_full_read_across_tables_and_edits() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let mut body = String::new();
        for i in 0..45 {
            use std::fmt::Write;
            let _ = write!(
                body,
                "<w:p><w:r><w:t>Paragraph {i:02}: multi-page body text with enough lines to cross pages cleanly.</w:t></w:r></w:p>"
            );
        }
        body.push_str(concat!(
            "<w:tbl><w:tr>",
            "<w:tc><w:p><w:r><w:t>Cell A</w:t></w:r></w:p></w:tc>",
            "<w:tc><w:p><w:r><w:t>Cell B</w:t></w:r></w:p></w:tc>",
            "</w:tr></w:tbl>",
        ));
        for i in 45..95 {
            use std::fmt::Write;
            let _ = write!(
                body,
                "<w:p><w:r><w:t>After table {i:02}: repeated text across later pages.</w:t></w:r></w:p>"
            );
        }
        let bytes = build_docx(&body);
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        let page_count = engine.pages().len();
        assert!(page_count >= 2);
        assert_text_map_indexed_parity(engine.text_map(), page_count);

        let edited = "<w:p><w:r><w:t>Paragraph 05: edited on same page.</w:t></w:r></w:p>";
        let upd = engine.update_paragraph(5, edited, (&fonts, &art)).unwrap();
        assert!(upd.fast_path);
        assert_text_map_indexed_parity(engine.text_map(), engine.pages().len());

        let split = [
            "<w:p><w:r><w:t>Paragraph 10 part one</w:t></w:r></w:p>".to_owned(),
            "<w:p><w:r><w:t>Paragraph 10 part two</w:t></w:r></w:p>".to_owned(),
        ];
        engine
            .splice_body_paragraphs(10, 1, &split, (&fonts, &art))
            .unwrap();
        assert_text_map_indexed_parity(engine.text_map(), engine.pages().len());
    }

    fn naive_address_boxes(
        tm: &super::TextMap,
        address: &Address,
        needle: Option<&str>,
    ) -> Vec<crate::revisions::PageBox> {
        let mut by_para: Vec<(crate::body::ParagraphId, Vec<&super::CompactLine>)> = Vec::new();
        for line in &tm.lines {
            if !tm
                .addresses
                .get(&line.paragraph)
                .is_some_and(|addr| addr.steps().starts_with(address.steps()))
            {
                continue;
            }
            if let Some((_, list)) = by_para.iter_mut().find(|(id, _)| *id == line.paragraph) {
                list.push(line);
            } else {
                by_para.push((line.paragraph, vec![line]));
            }
        }
        let mut boxes = Vec::new();
        for (_, lines) in by_para {
            let mut full = String::new();
            let mut offsets = Vec::with_capacity(lines.len());
            for line in &lines {
                offsets.push(full.len());
                full.push_str(&line.text.text);
            }
            let match_range = needle.and_then(|n| {
                let start = full.find(n)?;
                Some(start..start + n.len())
            });
            for (line, &line_start) in lines.iter().zip(&offsets) {
                if let Some(found) =
                    super::line_box_for_range(line, line_start, match_range.as_ref())
                {
                    boxes.push(found);
                }
            }
        }
        boxes
    }

    #[test]
    fn address_box_index_matches_naive_scan_across_page_breaks_and_table_rows() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let body = concat!(
            "<w:p>",
            r#"<w:r><w:br w:type="page"/></w:r>"#,
            "<w:r><w:t>alpha</w:t></w:r>",
            r#"<w:r><w:br w:type="page"/></w:r>"#,
            r#"<w:r><w:br w:type="page"/></w:r>"#,
            "<w:r><w:t>alpha omega</w:t></w:r>",
            "</w:p>",
            "<w:tbl><w:tr>",
            "<w:tc><w:p><w:r><w:t>cell one</w:t></w:r></w:p></w:tc>",
            "<w:tc><w:p><w:r><w:t>cell two</w:t></w:r></w:p></w:tc>",
            "</w:tr></w:tbl>",
        );
        let bytes = build_docx(body);
        let engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        let tm = engine.text_map();
        let mut index = tm.address_box_index();
        let p1 = Address::top(AddressStep::Paragraph(NonZeroUsize::new(1).unwrap()));
        let row1 = Address::top(AddressStep::Table(NonZeroUsize::new(1).unwrap()))
            .then(AddressStep::Row(NonZeroUsize::new(1).unwrap()));
        let missing = Address::top(AddressStep::Paragraph(NonZeroUsize::new(99).unwrap()));

        for (addr, needle) in [
            (&p1, Some("alpha")),
            (&p1, Some("alpha")),
            (&p1, Some("omega")),
            (&p1, Some("not-present")),
            (&p1, Some("")),
            (&p1, None),
            (&row1, None),
            (&row1, Some("cell")),
            (&missing, Some("alpha")),
        ] {
            assert_eq!(
                index.boxes(addr, needle),
                naive_address_boxes(tm, addr, needle),
                "mismatch for {addr:?} needle={needle:?}"
            );
        }
    }
}
