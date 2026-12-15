//! The text map of a laid out document: the text of each story by paragraph, and the lines of
//! each page with their range of that text and the edges of their clusters, for a viewer that
//! selects, copies and searches the text of drawn pages.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::OnceLock;

use f_office_units::Length;

use crate::body::ParagraphId;
use crate::body::links::LinkTarget;
use crate::layout::{
    CellPlace, LineStory, LineText, LineTextEnd, LineTurn, PlacedLine, RunSpan, StoryPart,
    TextCluster,
};
use crate::lines::EndHyphen;
use crate::text_blocks::Address;
use crate::text_links::RunMarks;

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
        /// Its number among the frames and text boxes of the document, in the order of their
        /// layout.
        number: u32,
    },
    /// The text of a text box or a shape.
    TextBox {
        /// The index of its page, from 0.
        page: usize,
        /// Its number among the frames and text boxes of the document, in the order of their
        /// layout.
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
    /// Its address, which every paragraph of a story has but a note separator's.
    pub address: Option<Address>,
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
    /// The bytes at the start of its text that its list label shows: the label's characters
    /// and the tab, space or gap after them; zero when it shows no label.
    pub label_len: u32,
    /// How its text shows its page and column breaks.
    pub(crate) breaks: BreakText,
}

impl StoryParagraph {
    /// Its [`ParagraphHead`].
    #[must_use]
    pub fn head(&self) -> ParagraphHead {
        ParagraphHead {
            address: self.address.clone(),
            label_len: self.label_len,
            breaks: self.breaks,
        }
    }
}

/// What a paragraph of a story's text shows of the paragraph of the document that it lays out,
/// before its own text (**Paragraph head**): the address of that paragraph, the bytes at the
/// start of its text that its list label shows, and how its text shows its page and column
/// breaks.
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
#[derive(Clone, Debug)]
struct CompactLine {
    paragraph: ParagraphId,
    page: usize,
    story: LineStory,
    part: StoryPart,
    cell: Option<CellPlace>,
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

/// Lazily built page-span index for `TextStory::Body` enabling `O(lines_on_page)` page and
/// single-paragraph lookups when body paragraphs are contiguous and page-monotonic.
#[derive(Clone, Debug)]
struct BodyPageSpan {
    lines: Range<usize>,
    first_para: usize,
    continued: Option<(ParagraphId, usize)>,
    next_page_cell: Option<CellPlace>,
}

#[derive(Clone, Debug)]
struct BodyPageIndex {
    fast: bool,
    has_non_body: bool,
    total_paragraphs: usize,
    pages: Vec<BodyPageSpan>,
}

/// Self-contained compact reading-order text index of a laid-out document: holds paragraph
/// addresses, hyperlinks/bookmarks, and compact per-line text/cluster metadata without retaining
/// full [`PlacedLine`] layout diagnostics.
#[derive(Clone, Debug, Default)]
pub struct TextMap {
    addresses: HashMap<ParagraphId, Address>,
    marks: HashMap<ParagraphId, RunMarks>,
    lines: Vec<CompactLine>,
    body_index: OnceLock<BodyPageIndex>,
    /// How the text shows page and column breaks in table cells, headers and footers.
    breaks: BreakTexts,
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
            body_index: OnceLock::new(),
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
        self.body_index.take();
        self.lines.extend(delta.0);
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
        self.body_index.take();
        let end = range.end.min(self.lines.len());
        let start = range.start.min(end);
        let kept: Vec<CompactLine> = if waiting.is_empty() {
            Vec::new()
        } else {
            self.lines
                .get(start..end)
                .unwrap_or_default()
                .iter()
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
        let count = new_lines.len() + kept.len();
        let replacement = new_lines
            .into_iter()
            .map(CompactLine::from_owned)
            .chain(kept);
        self.lines.splice(start..end, replacement);
        count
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
        let preserved: Vec<CompactLine> = self
            .lines
            .get(start..end)
            .unwrap_or_default()
            .iter()
            .filter(|line| !(line.story == LineStory::Body && line.part == StoryPart::Own))
            .cloned()
            .collect();
        let keep_index =
            self.can_keep_body_index_on_splice(start..end, start_page, &new_lines, &preserved);
        if preserved.is_empty() {
            let count = new_lines.len();
            let old_len = end - start;
            let replacement = new_lines.into_iter().map(CompactLine::from_owned);
            self.lines.splice(start..end, replacement);
            if keep_index {
                self.shift_body_index_after_same_page_splice(start_page, old_len, count);
            } else {
                self.body_index.take();
            }
            return count;
        }
        self.body_index.take();
        let split = new_lines
            .iter()
            .position(|line| line.page > start_page)
            .unwrap_or(new_lines.len());
        let mut merged = Vec::with_capacity(new_lines.len() + preserved.len());
        let mut iter = new_lines.into_iter().map(CompactLine::from_owned);
        merged.extend(iter.by_ref().take(split));
        merged.extend(preserved);
        merged.extend(iter);
        let count = merged.len();
        self.lines.splice(start..end, merged);
        count
    }

    fn can_keep_body_index_on_splice(
        &self,
        range: Range<usize>,
        page: usize,
        new_lines: &[PlacedLine],
        preserved: &[CompactLine],
    ) -> bool {
        if !preserved.is_empty() || range.is_empty() || new_lines.is_empty() {
            return false;
        }
        let Some(idx) = self.body_index.get() else {
            return false;
        };
        if !idx.fast {
            return false;
        }
        let Some(span) = idx.pages.get(page) else {
            return false;
        };
        if range.start < span.lines.start || range.end > span.lines.end {
            return false;
        }
        let Some(old_slice) = self.lines.get(range.clone()) else {
            return false;
        };
        let Some(pid) = old_slice.first().map(|line| line.paragraph) else {
            return false;
        };
        let old_ok = old_slice.iter().all(|line| {
            line.page == page
                && line.paragraph == pid
                && TextStory::of_compact(line) == TextStory::Body
        });
        let new_ok = new_lines.iter().all(|line| {
            line.page == page
                && line.paragraph == pid
                && TextStory::of_placed(line) == TextStory::Body
        });
        if !old_ok || !new_ok {
            return false;
        }
        let prev_same = range
            .start
            .checked_sub(1)
            .and_then(|i| self.lines.get(i))
            .is_some_and(|line| line.paragraph == pid);
        let next_same = self
            .lines
            .get(range.end)
            .is_some_and(|line| line.paragraph == pid);
        !prev_same && !next_same
    }

    fn shift_body_index_after_same_page_splice(
        &mut self,
        page: usize,
        old_len: usize,
        new_len: usize,
    ) {
        let Some(delta) = isize::try_from(new_len)
            .ok()
            .zip(isize::try_from(old_len).ok())
            .map(|(n, o)| n - o)
        else {
            self.body_index.take();
            return;
        };
        if delta == 0 {
            return;
        }
        let Some(idx) = self.body_index.get_mut() else {
            return;
        };
        if let Some(span) = idx.pages.get_mut(page) {
            span.lines.end = span.lines.end.saturating_add_signed(delta);
        }
        if let Some(tail) = idx.pages.get_mut(page + 1..) {
            for span in tail {
                if !span.lines.is_empty() {
                    span.lines.start = span.lines.start.saturating_add_signed(delta);
                    span.lines.end = span.lines.end.saturating_add_signed(delta);
                }
            }
        }
    }

    /// Moves the pages of the lines in `lines` by `page_delta`, after a reflow that changed the
    /// page count before them.
    pub(crate) fn shift_pages(&mut self, lines: Range<usize>, page_delta: isize) {
        if page_delta == 0 {
            return;
        }
        self.body_index.take();
        if let Some(moved) = self.lines.get_mut(lines) {
            for line in moved {
                line.page = line.page.saturating_add_signed(page_delta);
            }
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
        self.body_index.take();
        let start = start.min(self.lines.len());
        let lines = self.lines.get(start..).unwrap_or_default();
        let from = start + lines.partition_point(|line| line.page < pages.start);
        let to = start + lines.partition_point(|line| line.page < pages.end);
        let written = new_lines.len();
        self.lines
            .splice(from..to, new_lines.into_iter().map(CompactLine::from_owned));
        self.shift_pages(from + written..self.lines.len(), page_delta);
    }

    /// The page of each line that lies on a page, in the map's order.
    #[cfg(test)]
    pub(crate) fn line_pages(&self) -> impl Iterator<Item = usize> + '_ {
        self.lines
            .iter()
            .filter(|line| !line.waits)
            .map(|line| line.page)
    }

    /// Updates only the document address of `id`, leaving its existing hyperlink/bookmark marks
    /// intact.
    pub(crate) fn set_paragraph_address(&mut self, id: ParagraphId, address: Address) {
        self.addresses.insert(id, address);
    }

    /// Registers or updates the address and hyperlink/bookmark marks of a paragraph.
    pub(crate) fn upsert_paragraph_meta(
        &mut self,
        id: ParagraphId,
        address: Address,
        marks: Option<RunMarks>,
    ) {
        self.addresses.insert(id, address);
        match marks {
            Some(m) => {
                self.marks.insert(id, m);
            }
            None => {
                self.marks.remove(&id);
            }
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
            body_index: OnceLock::new(),
            breaks,
        }
    }

    fn body_index(&self) -> &BodyPageIndex {
        self.body_index.get_or_init(|| self.build_body_index())
    }

    fn build_body_index(&self) -> BodyPageIndex {
        let mut builder = BodyIndexBuilder::default();
        for (line_idx, line) in self.lines.iter().enumerate() {
            builder.visit(line_idx, line);
        }
        builder.finish()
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
        let idx = self.body_index();
        if idx.fast && !idx.has_non_body {
            self.read_body_pages_indexed(idx, &slots, &mut maps);
            return maps;
        }
        let mut stories: Vec<TextStory> = self
            .lines
            .iter()
            .filter(|line| {
                !line.waits
                    && line.page >= min_page
                    && line.page <= max_page
                    && slots.contains_key(&line.page)
            })
            .map(TextStory::of_compact)
            .collect();
        stories.sort_unstable();
        stories.dedup();
        for story in stories {
            if story == TextStory::Body && idx.fast {
                self.read_body_pages_indexed(idx, &slots, &mut maps);
            } else {
                self.read_pages_of_story(story, &slots, (min_page, max_page), &mut maps);
            }
        }
        maps
    }

    /// Reads `TextStory::Body` lines only for the pages in `slots` using `BodyPageIndex` in
    /// `O(lines_on_requested_pages)` time.
    fn read_body_pages_indexed(
        &self,
        idx: &BodyPageIndex,
        slots: &HashMap<usize, usize>,
        maps: &mut [Vec<TextLine>],
    ) {
        for (&page, &slot) in slots {
            let Some(span) = idx.pages.get(page).filter(|span| !span.lines.is_empty()) else {
                continue;
            };
            let Some(map) = maps.get_mut(slot) else {
                continue;
            };
            self.read_one_body_page_indexed(page, span, map);
        }
    }

    fn read_one_body_page_indexed(
        &self,
        page: usize,
        span: &BodyPageSpan,
        map: &mut Vec<TextLine>,
    ) {
        let mut para_idx = span.first_para;
        let mut cur_id: Option<ParagraphId> = None;
        let mut cur_bytes = 0usize;
        let mut prev_cell_line: Option<(usize, CellPlace)> = None;
        for line in self
            .lines
            .get(span.lines.clone())
            .unwrap_or_default()
            .iter()
            .filter(|line| line.page == page && TextStory::of_compact(line) == TextStory::Body)
        {
            if cur_id != Some(line.paragraph) {
                if cur_id.is_none() {
                    cur_bytes = span
                        .continued
                        .filter(|&(id, _)| id == line.paragraph)
                        .map_or(0, |(_, bytes)| bytes);
                } else {
                    mark_cell_end_if_changed(map, prev_cell_line.take(), line.cell);
                    para_idx += 1;
                    cur_bytes = 0;
                }
                cur_id = Some(line.paragraph);
            }
            let tl = text_line(
                line,
                &line.text,
                (TextStory::Body, para_idx),
                text_offset(cur_bytes),
            );
            cur_bytes = cur_bytes.saturating_add(line.text.text.len());
            prev_cell_line = (tl.ends == LineTextEnd::Paragraph)
                .then_some(line.cell)
                .flatten()
                .map(|cell| (map.len(), cell));
            map.push(tl);
        }
        mark_cell_end_if_changed(map, prev_cell_line, span.next_page_cell);
    }

    /// Reads the lines of `story` that lie on the pages in `slots` without constructing
    /// [`StoryParagraph`]s or [`TextLine`]s for unrequested pages.
    fn read_pages_of_story(
        &self,
        story: TextStory,
        slots: &HashMap<usize, usize>,
        (min_page, max_page): (usize, usize),
        maps: &mut [Vec<TextLine>],
    ) {
        let mut tracker = ParagraphTracker::new();
        let mut lengths: Vec<usize> = Vec::new();
        let mut cells: Vec<Option<CellPlace>> = Vec::new();
        let mut cell_candidates: Vec<(usize, usize, usize)> = Vec::new();
        for line in self
            .lines
            .iter()
            .filter(|line| TextStory::of_compact(line) == story)
        {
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
        self.lines
            .iter()
            .any(|line| TextStory::of_compact(line) == story)
    }

    /// The total number of paragraphs in `story` together with the `(story_index, StoryParagraph)`
    /// entries matching each address in `addresses`, in the order of `addresses`, without building
    /// unrelated paragraphs. When `hint_pages` is non-empty for `TextStory::Body`, checks only
    /// those pages first via the cached page index before falling back to a full story scan.
    #[must_use]
    pub fn story_paragraphs_at(
        &self,
        story: TextStory,
        addresses: &[Address],
        hint_pages: &[usize],
    ) -> (usize, Vec<(usize, StoryParagraph)>) {
        if story == TextStory::Body && !addresses.is_empty() && !hint_pages.is_empty() {
            let idx = self.body_index();
            if idx.fast
                && let Some(fast) = self.read_body_paragraphs_indexed(idx, addresses, hint_pages)
            {
                return (idx.total_paragraphs, fast);
            }
        }
        self.scan_story_paragraphs_at(story, addresses)
    }

    fn scan_story_paragraphs_at(
        &self,
        story: TextStory,
        addresses: &[Address],
    ) -> (usize, Vec<(usize, StoryParagraph)>) {
        let mut tracker = ParagraphTracker::new();
        let mut matched: Vec<Option<MatchedParagraph>> = vec![None; addresses.len()];
        let mut para_to_slot: HashMap<usize, usize> = HashMap::new();
        for line in self
            .lines
            .iter()
            .filter(|line| TextStory::of_compact(line) == story)
        {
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
                        addr,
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
                (item.story_idx, item.paragraph)
            })
            .collect()
    }

    /// Reads `addresses` strictly from `hint_pages` using `BodyPageIndex`, returning `None` if
    /// any target paragraph is missing from `hint_pages` or crosses a page boundary outside them.
    fn read_body_paragraphs_indexed(
        &self,
        idx: &BodyPageIndex,
        addresses: &[Address],
        hint_pages: &[usize],
    ) -> Option<Vec<(usize, StoryParagraph)>> {
        let mut matched: Vec<Option<MatchedParagraph>> = vec![None; addresses.len()];
        let mut found = 0usize;
        for &page in hint_pages {
            let Some(span) = idx.pages.get(page).filter(|span| !span.lines.is_empty()) else {
                continue;
            };
            let next_cont = idx
                .pages
                .get(page + 1)
                .and_then(|next| next.continued)
                .map(|(id, _)| id);
            if !self.scan_body_page_for_addresses(
                page,
                span,
                next_cont,
                addresses,
                &mut matched,
                &mut found,
            ) {
                return None;
            }
            if found == addresses.len() {
                break;
            }
        }
        (found == addresses.len()).then(|| self.finalize_matched_paragraphs(matched))
    }

    fn scan_body_page_for_addresses(
        &self,
        page: usize,
        span: &BodyPageSpan,
        next_cont: Option<ParagraphId>,
        addresses: &[Address],
        matched: &mut [Option<MatchedParagraph>],
        found: &mut usize,
    ) -> bool {
        let prev_cont = span.continued.map(|(id, _)| id);
        let mut para_idx = span.first_para;
        let mut cur_id: Option<ParagraphId> = None;
        let mut cur_slot: Option<usize> = None;
        for line in self
            .lines
            .get(span.lines.clone())
            .unwrap_or_default()
            .iter()
            .filter(|line| line.page == page && TextStory::of_compact(line) == TextStory::Body)
        {
            if cur_id != Some(line.paragraph) {
                if cur_id.is_some() {
                    para_idx += 1;
                }
                cur_id = Some(line.paragraph);
                match self.match_indexed_line(
                    (para_idx, line),
                    (prev_cont, next_cont),
                    addresses,
                    matched,
                    found,
                ) {
                    IndexedLineMatch::CrossesPage => return false,
                    IndexedLineMatch::Skip => cur_slot = None,
                    IndexedLineMatch::Slot(slot) => cur_slot = Some(slot),
                }
            }
            if let Some(slot) = cur_slot
                && let Some(Some(target)) = matched.get_mut(slot)
            {
                target.push_line(&line.text);
            }
        }
        true
    }

    fn match_indexed_line(
        &self,
        (para_idx, line): (usize, &CompactLine),
        (prev_cont, next_cont): (Option<ParagraphId>, Option<ParagraphId>),
        addresses: &[Address],
        matched: &mut [Option<MatchedParagraph>],
        found: &mut usize,
    ) -> IndexedLineMatch {
        let Some(addr) = self.addresses.get(&line.paragraph) else {
            return IndexedLineMatch::Skip;
        };
        let Some(slot) = addresses.iter().position(|target| target == addr) else {
            return IndexedLineMatch::Skip;
        };
        if prev_cont == Some(line.paragraph) || next_cont == Some(line.paragraph) {
            return IndexedLineMatch::CrossesPage;
        }
        if let Some(entry) = matched.get_mut(slot)
            && entry.is_none()
        {
            *found += 1;
            *entry = Some(MatchedParagraph::new(
                para_idx,
                line,
                addr,
                self.breaks.of(TextStory::Body, line.cell),
            ));
        }
        IndexedLineMatch::Slot(slot)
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
        for line in self
            .lines
            .iter()
            .filter(|line| TextStory::of_compact(line) == story)
        {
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
                    });
                    entry.insert((place, heads.len() - 1, 0))
                }
            };
            if let Some(head) = stories
                .get_mut(*place)
                .and_then(|(_, heads)| heads.get_mut(*index))
            {
                add_label(&mut head.label_len, *before, (line.text.label, len));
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
        for line in self
            .lines
            .iter()
            .filter(|line| TextStory::of_compact(line) == story)
        {
            let text = &line.text;
            let paragraph = match indices.entry(line.paragraph) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    read.paragraphs.push(StoryParagraph {
                        address: self.addresses.get(&line.paragraph).cloned(),
                        cell: line.cell,
                        breaks: self.breaks.of(story, line.cell),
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
                &mut own.label_len,
                start,
                (text.label, text_offset(text.text.len())),
            );
            own.text.push_str(&text.text);
            if let Some((_, own_spans)) = spans.get_mut(paragraph) {
                own_spans.extend(text.runs.iter().map(|span| RunSpan {
                    start: span.start.saturating_add(start),
                    end: span.end.saturating_add(start),
                    run: span.run,
                }));
            }
            read.lines
                .push((line, text_line(line, text, (story, paragraph), start)));
        }
        for ((id, own_spans), own) in spans.iter().zip(&mut read.paragraphs) {
            if let Some(marks) = self.marks.get(id) {
                (own.links, own.bookmarks) = marks.placed(own_spans, text_offset(own.text.len()));
            }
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

/// Result of matching a body line against target addresses inside an indexed page span.
enum IndexedLineMatch {
    Skip,
    Slot(usize),
    CrossesPage,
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
    fn new(story_idx: usize, line: &CompactLine, addr: &Address, breaks: BreakText) -> Self {
        Self {
            story_idx,
            id: line.paragraph,
            paragraph: StoryParagraph {
                address: Some(addr.clone()),
                cell: line.cell,
                breaks,
                ..StoryParagraph::default()
            },
            spans: Vec::new(),
        }
    }

    fn push_line(&mut self, text: &LineText) {
        let start = text_offset(self.paragraph.text.len());
        add_label(
            &mut self.paragraph.label_len,
            start,
            (text.label, text_offset(text.text.len())),
        );
        self.paragraph.text.push_str(&text.text);
        self.spans.extend(text.runs.iter().map(|span| RunSpan {
            start: span.start.saturating_add(start),
            end: span.end.saturating_add(start),
            run: span.run,
        }));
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

/// Incremental builder for [`BodyPageIndex`].
struct BodyIndexBuilder {
    fast: bool,
    has_non_body: bool,
    seen: HashSet<ParagraphId>,
    last_id: Option<ParagraphId>,
    last_page: usize,
    para_count: usize,
    para_bytes: usize,
    para_lines: usize,
    para_cells: Vec<Option<CellPlace>>,
    pages: Vec<BodyPageSpan>,
    page_last_para: Vec<Option<usize>>,
}

impl Default for BodyIndexBuilder {
    fn default() -> Self {
        Self {
            fast: true,
            has_non_body: false,
            seen: HashSet::new(),
            last_id: None,
            last_page: 0,
            para_count: 0,
            para_bytes: 0,
            para_lines: 0,
            para_cells: Vec::new(),
            pages: Vec::new(),
            page_last_para: Vec::new(),
        }
    }
}

impl BodyIndexBuilder {
    /// Takes the next line: a waiting line counts in its paragraph and lies on no page.
    fn visit(&mut self, line_idx: usize, line: &CompactLine) {
        if TextStory::of_compact(line) != TextStory::Body {
            self.has_non_body = true;
            return;
        }
        if !line.waits && self.para_count > 0 && line.page < self.last_page {
            self.fast = false;
        }
        self.advance_paragraph(line);
        if !line.waits {
            self.record_page_line(line_idx, line);
            self.last_page = line.page;
        }
        self.para_bytes = self.para_bytes.saturating_add(line.text.text.len());
        self.para_lines += 1;
    }

    fn advance_paragraph(&mut self, line: &CompactLine) {
        if self.last_id == Some(line.paragraph) {
            return;
        }
        if !self.seen.insert(line.paragraph) {
            self.fast = false;
        }
        self.last_id = Some(line.paragraph);
        self.para_count += 1;
        self.para_bytes = 0;
        self.para_lines = 0;
        self.para_cells.push(line.cell);
    }

    fn record_page_line(&mut self, line_idx: usize, line: &CompactLine) {
        let cur_para = self.para_count - 1;
        if self.pages.len() <= line.page {
            self.pages.resize(
                line.page + 1,
                BodyPageSpan {
                    lines: 0..0,
                    first_para: 0,
                    continued: None,
                    next_page_cell: None,
                },
            );
            self.page_last_para.resize(line.page + 1, None);
        }
        if let Some(span) = self.pages.get_mut(line.page) {
            if span.lines.is_empty() {
                span.lines = line_idx..line_idx + 1;
                span.first_para = cur_para;
                if self.para_lines > 0 {
                    span.continued = Some((line.paragraph, self.para_bytes));
                }
            } else {
                span.lines.end = line_idx + 1;
            }
        }
        if let Some(last) = self.page_last_para.get_mut(line.page) {
            *last = Some(cur_para);
        }
    }

    fn finish(mut self) -> BodyPageIndex {
        if self.fast {
            for (span, last_para) in self.pages.iter_mut().zip(self.page_last_para) {
                if let Some(last) = last_para {
                    span.next_page_cell = self.para_cells.get(last + 1).copied().flatten();
                }
            }
        }
        BodyPageIndex {
            fast: self.fast,
            has_non_body: self.has_non_body,
            total_paragraphs: self.para_count,
            pages: self.pages,
        }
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

/// A byte offset of the text of a line or a paragraph, which is far shorter than 2^32 bytes.
pub(crate) fn text_offset(bytes: usize) -> u32 {
    u32::try_from(bytes).unwrap_or(u32::MAX)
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
        let full = tm.read(TextStory::Body);
        let all_pages: Vec<usize> = (0..pages).collect();
        let got_pages = tm.pages(&all_pages);
        for (p, got_page) in got_pages.iter().enumerate().take(pages) {
            let expected_lines: Vec<_> = full
                .lines
                .iter()
                .filter(|(line, _)| line.page == p)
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
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art)).unwrap();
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
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art)).unwrap();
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
