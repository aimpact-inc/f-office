//! The text of the document as the engine's text map gives it: text places in its stories, the
//! selection's units, the hit test of a point, the highlight boxes of a text range, its copy
//! text, and search. A place names a story, a paragraph and a byte of the paragraph's text, so a
//! selection follows the reading order and not the order in which a page is painted.

mod boxes;
mod hit;
mod links;
pub(crate) mod navigate;
mod reading;
mod search;
mod table_lines;
mod units;

use std::num::NonZeroUsize;
use std::ops::Range;

use f_office::{
    Address, AddressStep, CellFrame, CellPlace, LineTextEnd, LineTurn, StoryParagraph, TextLine,
    TextStory,
};
use f_office_paint::Turn;

pub use crate::text::links::PageLink;
pub use crate::text::navigate::CaretMove;
pub use crate::text::reading::ReadingParagraph;
pub(crate) use crate::text::search::Found;
pub use crate::text::table_lines::{TableLine, TableLineKind};
use crate::text::units::needs_dictionaries;
pub use crate::text::units::{DictionaryError, Unit, Words};

/// A place in the text of one story (**Story offset**): a paragraph's index in the story text
/// and a byte offset in the paragraph's text. Offsets compare in the order of the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StoryOffset {
    /// The paragraph's index among the paragraphs of the story text, counted from 0.
    pub paragraph: usize,
    /// The byte offset in the paragraph's text.
    pub offset: u32,
}

/// A place in the document's text (**Text place**): a story and an offset in its text, always
/// on a grapheme cluster's boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextPlace {
    /// The story.
    pub story: TextStory,
    /// The offset in the story's text.
    pub at: StoryOffset,
    /// At a wrap, where one line ends and the next starts at the same offset, whether the place
    /// belongs to the end of the line before and not to the start of the next.
    pub line_end: bool,
}

/// A stretch of one story's text from `start` to `end` (**Text range**).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextRange {
    /// The story.
    pub story: TextStory,
    /// Where it starts.
    pub start: StoryOffset,
    /// Where it ends, at or after `start`.
    pub end: StoryOffset,
}

impl TextRange {
    /// The text between two places of one story, in either order; none for places of two
    /// stories.
    #[must_use]
    pub fn between(a: TextPlace, b: TextPlace) -> Option<Self> {
        (a.story == b.story).then(|| Self {
            story: a.story,
            start: a.at.min(b.at),
            end: a.at.max(b.at),
        })
    }

    /// Whether it holds no text.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    /// The places where it starts and where it ends, each at the start of a line at a wrap.
    #[must_use]
    pub(crate) const fn places(self) -> (TextPlace, TextPlace) {
        (
            TextPlace {
                story: self.story,
                at: self.start,
                line_end: false,
            },
            TextPlace {
                story: self.story,
                at: self.end,
                line_end: false,
            },
        )
    }
}

/// A box on a page, in points from the page's top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageBox {
    /// The page's index, counted from 0.
    pub page: usize,
    /// The left edge.
    pub left: f64,
    /// The top edge.
    pub top: f64,
    /// The width.
    pub width: f64,
    /// The height.
    pub height: f64,
}

/// A text cluster of a line, its edges in points.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cluster {
    start: u32,
    end: u32,
    left: f64,
    right: f64,
    /// Whether its text runs from right to left, so that its left edge is its end.
    right_to_left: bool,
}

impl Cluster {
    /// The offset of its text at its left edge, or at its right edge when `right` is set.
    const fn edge(&self, right: bool) -> u32 {
        if right == self.right_to_left {
            self.start
        } else {
            self.end
        }
    }
}

/// How the frame of a turned line lies on the page, in points: a point of the frame lands at
/// `to` plus its offset from `from` turned by the matrix of `xx`, `yx`, `xy` and `yy`, as the
/// engine's line turn says.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FrameTurn {
    from: (f64, f64),
    to: (f64, f64),
    xx: f64,
    yx: f64,
    xy: f64,
    yy: f64,
}

impl FrameTurn {
    fn new(turn: &LineTurn) -> Self {
        let entry = |value: i32| f64::from(value) / f64::from(Turn::SCALE);
        Self {
            from: (turn.from.0.points_f64(), turn.from.1.points_f64()),
            to: (turn.to.0.points_f64(), turn.to.1.points_f64()),
            xx: entry(turn.turn.xx),
            yx: entry(turn.turn.yx),
            xy: entry(turn.turn.xy),
            yy: entry(turn.turn.yy),
        }
    }

    /// The point of the page where the frame's point `(x, y)` lands.
    fn page_point(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let (u, v) = (x - self.from.0, y - self.from.1);
        (
            self.to.0 + self.xx * u + self.xy * v,
            self.to.1 + self.yx * u + self.yy * v,
        )
    }

    /// The point of the frame that lands on the page's point `(x, y)`; the point itself for a
    /// turn that flattens the frame.
    fn frame_point(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let determinant = self.xx * self.yy - self.xy * self.yx;
        if determinant.abs() < f64::EPSILON {
            return (x, y);
        }
        let (dx, dy) = (x - self.to.0, y - self.to.1);
        (
            self.from.0 + (self.yy * dx - self.xy * dy) / determinant,
            self.from.1 + (self.xx * dy - self.yx * dx) / determinant,
        )
    }
}

/// The frame of a table cell on its page, in points ([`CellFrame`]): the grid lines on its left
/// and right, the top of its first row and the bottom of its last, and its number of rows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
    rows: usize,
    outside_rule: f64,
}

impl Frame {
    fn new(frame: CellFrame) -> Self {
        Self {
            left: frame.left.points_f64(),
            right: frame.right.points_f64(),
            top: frame.top.points_f64(),
            bottom: frame.bottom.points_f64(),
            rows: frame.rows,
            outside_rule: frame.outside_rule.points_f64(),
        }
    }
}

/// A line of a page's text map, its box in points: on the page, or for a turned line in its
/// frame.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    story: TextStory,
    paragraph: usize,
    start: u32,
    end: u32,
    top: f64,
    bottom: f64,
    /// The left edge of its text, where a line without a cluster stands.
    left: f64,
    /// The left and right edges of its column: of the page's text column, or of the text area
    /// of the table cell or the text box that holds it.
    column: (f64, f64),
    /// The top and bottom of the band of the page that the line takes for a point that lies in
    /// its column (**Line band**): its line box, or for a line of an upright table cell the
    /// cell's rows ([`hit::cell_bands`]).
    band: (f64, f64),
    /// Its clusters in visual order, without the empty cluster of a break that ends it.
    clusters: Vec<Cluster>,
    ends: LineTextEnd,
    /// For a line of a table cell, the cell.
    cell: Option<CellPlace>,
    /// For a line of an upright table cell whose row stands whole on the page, the cell's
    /// frame there ([`Frame`]).
    frame: Option<Frame>,
    /// For a turned line, how its frame lies on the page.
    turn: Option<FrameTurn>,
}

impl Line {
    fn new(line: &TextLine) -> Self {
        let breaks = matches!(
            line.ends,
            LineTextEnd::LineBreak | LineTextEnd::PageBreak | LineTextEnd::ColumnBreak
        );
        let drawn = line.clusters.iter().filter(|cluster| {
            !(breaks && cluster.end == line.end && cluster.left == cluster.right)
        });
        let mut clusters: Vec<Cluster> = drawn
            .map(|cluster| Cluster {
                start: cluster.start,
                end: cluster.end,
                left: cluster.left.points_f64(),
                right: cluster.right.points_f64(),
                right_to_left: false,
            })
            .collect();
        mark_right_to_left(&mut clusters);
        let top = line.top.points_f64();
        let bottom = top + line.height.points_f64();
        Self {
            story: line.story,
            paragraph: line.paragraph,
            start: line.start,
            end: line.end,
            top,
            bottom,
            left: line.left.points_f64(),
            column: (line.column.0.points_f64(), line.column.1.points_f64()),
            band: (top, bottom),
            clusters,
            ends: line.ends,
            cell: line.cell,
            frame: line.cell_frame.map(Frame::new),
            turn: line.turn.as_ref().map(FrameTurn::new),
        }
    }

    /// A [`StoryOffset`] in this line's paragraph at byte offset `offset`.
    const fn at(&self, offset: u32) -> StoryOffset {
        StoryOffset {
            paragraph: self.paragraph,
            offset,
        }
    }

    /// The point of its frame, or of the page for an upright line, that lies on the page's
    /// point `point`.
    fn own_point(&self, point: (f64, f64)) -> (f64, f64) {
        self.turn.map_or(point, |turn| turn.frame_point(point))
    }

    /// The box on page `page` of the stretch of its line box from `left` to `right`: for a
    /// turned line the smallest upright box that holds the stretch's box as its frame turns.
    fn page_box(&self, page: usize, (left, right): (f64, f64)) -> PageBox {
        let Some(turn) = self.turn else {
            return PageBox {
                page,
                left,
                top: self.top,
                width: right - left,
                height: self.bottom - self.top,
            };
        };
        let corners = [
            (left, self.top),
            (right, self.top),
            (left, self.bottom),
            (right, self.bottom),
        ]
        .map(|corner| turn.page_point(corner));
        let least =
            |pick: fn(&(f64, f64)) -> f64| corners.iter().map(pick).fold(f64::MAX, f64::min);
        let most = |pick: fn(&(f64, f64)) -> f64| corners.iter().map(pick).fold(f64::MIN, f64::max);
        let (x0, y0) = (least(|c| c.0), least(|c| c.1));
        PageBox {
            page,
            left: x0,
            top: y0,
            width: most(|c| c.0) - x0,
            height: most(|c| c.1) - y0,
        }
    }

    /// The offset where its text ends: before the break that ends it, if one does.
    const fn text_end(&self) -> u32 {
        match self.ends {
            LineTextEnd::LineBreak | LineTextEnd::PageBreak | LineTextEnd::ColumnBreak => {
                self.end.saturating_sub(1)
            }
            _ => self.end,
        }
    }

    /// The left and right edge of its clusters, or its left edge twice for a line without one.
    fn span(&self) -> (f64, f64) {
        match (self.clusters.first(), self.clusters.last()) {
            (Some(first), Some(last)) => (first.left, last.right),
            _ => (self.left, self.left),
        }
    }

    /// The place at `offset` of its paragraph.
    fn place(&self, offset: u32) -> TextPlace {
        TextPlace {
            story: self.story,
            at: StoryOffset {
                paragraph: self.paragraph,
                offset,
            },
            line_end: self.ends == LineTextEnd::Wrap && offset == self.end,
        }
    }
}

/// Marks the clusters, in visual order, whose text runs from right to left.
///
/// Adjacent byte ranges identify each directional run unambiguously, so the boundary clusters of
/// an embedded LTR run inside an RTL paragraph (or vice versa) keep their own direction instead
/// of inheriting the jump across the run boundary. When neither neighbor is byte-adjacent (for
/// example across an omitted format character), order of start offsets breaks the tie.
fn mark_right_to_left(clusters: &mut [Cluster]) {
    for index in 0..clusters.len() {
        let Some(current) = clusters.get(index) else {
            continue;
        };
        let (start, end) = (current.start, current.end);
        let before = index
            .checked_sub(1)
            .and_then(|at| clusters.get(at))
            .map(|c| (c.start, c.end));
        let next = clusters.get(index + 1).map(|c| (c.start, c.end));
        let rtl_link =
            before.is_some_and(|(s, _)| s == end) || next.is_some_and(|(_, e)| e == start);
        let ltr_link =
            before.is_some_and(|(_, e)| e == start) || next.is_some_and(|(s, _)| s == end);
        let rtl = if rtl_link == ltr_link {
            next.is_some_and(|(s, _)| s < start) || before.is_some_and(|(s, _)| s > start)
        } else {
            rtl_link
        };
        if let Some(cluster) = clusters.get_mut(index) {
            cluster.right_to_left = rtl;
        }
    }
}

/// The text that the viewer has of each page and story.
#[derive(Clone, Debug, Default)]
pub(crate) struct Texts {
    /// The lines of each page's text map in reading order, none for a page that the shell has
    /// not given.
    pages: Vec<Option<Vec<Line>>>,
    /// The story text of each story that the shell gave, in the order in which it gave them.
    stories: Vec<(TextStory, Vec<StoryParagraph>)>,
    /// The word segmenter of a double click.
    words: Words,
    /// Number of stored paragraphs across all stories that hold a dictionary-segmented script.
    dictionary_paragraphs: usize,
    /// Whether a story text holds a script whose words only a dictionary finds.
    dictionary_text: bool,
}

impl Texts {
    /// No text of `count` pages.
    pub(crate) fn new(count: usize) -> Self {
        Self {
            pages: vec![None; count],
            ..Self::default()
        }
    }

    /// Takes the word segmenter of a double click.
    pub(crate) fn set_words(&mut self, words: Words) {
        self.words = words;
    }

    /// Whether a story text holds a script whose words only a dictionary finds, and the word
    /// segmenter has no dictionaries.
    pub(crate) const fn needs_dictionaries(&self) -> bool {
        self.dictionary_text && !self.words.has_dictionaries()
    }

    /// Takes the text map of `page`.
    pub(crate) fn set_page(&mut self, page: usize, lines: &[TextLine]) {
        if let Some(slot) = self.pages.get_mut(page) {
            let mut built: Vec<Line> = lines.iter().map(Line::new).collect();
            hit::cell_bands(lines, &mut built);
            *slot = Some(built);
        }
    }

    /// Resizes page text-map slots and clears cached maps for any `invalidated` pages. When every
    /// page text map has been cleared (such as on a full relayout), drops cached per-page stories
    /// so headers, footers, frames, and text boxes reload fresh text.
    pub(crate) fn sync_pages(&mut self, count: usize, invalidated: &[usize]) {
        self.pages.resize(count, None);
        for &idx in invalidated {
            if let Some(slot) = self.pages.get_mut(idx) {
                *slot = None;
            }
        }
        if self.pages.iter().all(Option::is_none) {
            let mut dropped = 0;
            self.stories.retain(|(story, paragraphs)| {
                let keep = TextStory::RUNNING.contains(story);
                if !keep {
                    dropped += count_dictionary_paragraphs(paragraphs);
                }
                keep
            });
            self.dictionary_paragraphs = self.dictionary_paragraphs.saturating_sub(dropped);
            self.dictionary_text = self.dictionary_paragraphs > 0;
        }
    }

    /// Forgets the text map of every page, and with them the per-page stories, as
    /// [`Self::sync_pages`] does when it clears them all.
    pub(crate) fn forget_pages(&mut self) {
        let all: Vec<usize> = (0..self.pages.len()).collect();
        self.sync_pages(self.pages.len(), &all);
    }

    /// Whether the shell gave the text map of `page`.
    pub(crate) fn has_page(&self, page: usize) -> bool {
        self.pages.get(page).is_some_and(Option::is_some)
    }

    /// Number of stored paragraphs in `story`, or `0` if `story` has not been given.
    pub(crate) fn story_len(&self, story: TextStory) -> usize {
        self.paragraphs(story).len()
    }

    /// Takes the story text of `story`, in place of any that it had.
    pub(crate) fn set_story(&mut self, story: TextStory, paragraphs: Vec<StoryParagraph>) {
        let added = count_dictionary_paragraphs(&paragraphs);
        if let Some((_, slot)) = self.stories.iter_mut().find(|(known, _)| *known == story) {
            let removed = count_dictionary_paragraphs(slot);
            self.dictionary_paragraphs = self.dictionary_paragraphs.saturating_sub(removed) + added;
            *slot = paragraphs;
        } else {
            self.dictionary_paragraphs += added;
            self.stories.push((story, paragraphs));
        }
        self.dictionary_text = self.dictionary_paragraphs > 0;
    }

    /// Replaces `range` of `story`'s paragraphs in place with `replacement`, updating dictionary
    /// tracking incrementally and, when the paragraph count changes, shifting the paragraph
    /// steps of the addresses of the body's later paragraphs in `container`, the steps of the
    /// body (none) or of the cell whose paragraph count the splice changes
    /// ([`shift_paragraph_address`]), and the paragraphs of the given pages' lines of `story`
    /// after `range`, so that a page that the splice did not change reads the same paragraphs.
    /// Returns `false` if `story` is absent or `range` is out of bounds.
    pub(crate) fn splice_story(
        &mut self,
        story: TextStory,
        range: Range<usize>,
        replacement: Vec<StoryParagraph>,
        container: &[AddressStep],
    ) -> bool {
        let Some((_, slot)) = self.stories.iter_mut().find(|(known, _)| *known == story) else {
            return false;
        };
        if range.start > range.end || range.end > slot.len() {
            return false;
        }
        let Some(removed_slice) = slot.get(range.clone()) else {
            return false;
        };
        let removed_dict = count_dictionary_paragraphs(removed_slice);
        let added_dict = count_dictionary_paragraphs(&replacement);
        let delta = isize::try_from(replacement.len())
            .ok()
            .zip(isize::try_from(range.len()).ok())
            .map_or(0, |(added, removed)| added - removed);
        let tail_start = range.start + replacement.len();
        let moved_from = range.end;
        slot.splice(range, replacement);
        if story == TextStory::Body
            && delta != 0
            && let Some(tail) = slot.get_mut(tail_start..)
        {
            for paragraph in tail {
                // The paragraphs of a cell follow each other, with those of the tables in it.
                if !shift_paragraph_address(paragraph, container, delta) {
                    break;
                }
            }
        }
        if delta != 0 {
            let lines = self
                .pages
                .iter_mut()
                .flatten()
                .flat_map(|lines| lines.iter_mut());
            for line in lines.filter(|line| line.story == story && line.paragraph >= moved_from) {
                line.paragraph = line.paragraph.saturating_add_signed(delta);
            }
        }
        self.dictionary_paragraphs =
            self.dictionary_paragraphs.saturating_sub(removed_dict) + added_dict;
        self.dictionary_text = self.dictionary_paragraphs > 0;
        true
    }

    /// The lines of `page`'s text map, none for a page that the shell has not given.
    fn lines(&self, page: usize) -> &[Line] {
        self.pages
            .get(page)
            .and_then(Option::as_deref)
            .unwrap_or_default()
    }

    /// The pages whose text map the shell gave, with their lines.
    fn given_pages(&self) -> impl Iterator<Item = (usize, &[Line])> {
        self.pages
            .iter()
            .enumerate()
            .filter_map(|(page, lines)| Some((page, lines.as_deref()?)))
    }

    fn paragraphs(&self, story: TextStory) -> &[StoryParagraph] {
        self.stories
            .iter()
            .find(|(known, _)| *known == story)
            .map_or(&[], |(_, paragraphs)| paragraphs.as_slice())
    }

    /// The top of the first line on `page` of the body paragraph at `address`, in points from
    /// the page's top, none when the viewer lacks the page's text map or the paragraph has no
    /// line on it that is not turned.
    pub(crate) fn paragraph_top(&self, page: usize, address: &Address) -> Option<f64> {
        let paragraph = (self.paragraphs(TextStory::Body).iter())
            .position(|paragraph| paragraph.head.address.as_ref() == Some(address))?;
        self.lines(page)
            .iter()
            .find(|line| {
                line.story == TextStory::Body && line.paragraph == paragraph && line.turn.is_none()
            })
            .map(|line| line.top)
    }

    fn paragraph_text(&self, story: TextStory, paragraph: usize) -> &str {
        self.paragraphs(story)
            .get(paragraph)
            .map_or("", |paragraph| paragraph.text.as_str())
    }

    /// The whole text of `story`.
    pub(crate) fn story_range(&self, story: TextStory) -> TextRange {
        let paragraphs = self.paragraphs(story);
        let end = paragraphs
            .len()
            .checked_sub(1)
            .map_or_else(StoryOffset::default, |last| StoryOffset {
                paragraph: last,
                offset: text_offset(paragraphs.get(last).map_or(0, |p| p.text.len())),
            });
        TextRange {
            story,
            start: StoryOffset::default(),
            end,
        }
    }

    /// The text of `range` as a copy gives it: each paragraph ends with a line break, the
    /// paragraphs of the cells of one table row are separated by a tab, and a soft wrap adds
    /// nothing.
    pub(crate) fn text(&self, range: TextRange) -> String {
        let paragraphs = self.paragraphs(range.story);
        let mut text = String::new();
        for index in range.start.paragraph..=range.end.paragraph {
            let Some(paragraph) = paragraphs.get(index) else {
                break;
            };
            if index > range.start.paragraph {
                text.push(separator(
                    index.checked_sub(1).and_then(|at| paragraphs.get(at)),
                    paragraph,
                ));
            }
            let from = if index == range.start.paragraph {
                range.start.offset as usize
            } else {
                0
            };
            let to = if index == range.end.paragraph {
                range.end.offset as usize
            } else {
                paragraph.text.len()
            };
            text.push_str(paragraph.text.get(from..to).unwrap_or_default());
        }
        text
    }
}

/// What a copy puts between the paragraph `before` and the paragraph `after`: a tab between
/// two cells of one table row, and else a line break.
fn separator(before: Option<&StoryParagraph>, after: &StoryParagraph) -> char {
    match (before.and_then(|paragraph| paragraph.cell), after.cell) {
        (Some(a), Some(b)) if a.table == b.table && a.row == b.row && a.column != b.column => '\t',
        _ => '\n',
    }
}

/// Number of paragraphs in `paragraphs` that hold a script requiring word dictionaries.
fn count_dictionary_paragraphs(paragraphs: &[StoryParagraph]) -> usize {
    paragraphs
        .iter()
        .filter(|paragraph| needs_dictionaries(&paragraph.text))
        .count()
}

/// Shifts by `delta` the paragraph step of the address of `paragraph` when the paragraph lies
/// right in the body or the cell whose steps are `container`, empty for the body: the paragraph
/// steps there count the paragraphs before it. Returns false when the paragraph has an address
/// outside that container and the tables in it: the paragraphs of a cell end there, and every
/// paragraph of the body lies in the body.
fn shift_paragraph_address(
    paragraph: &mut StoryParagraph,
    container: &[AddressStep],
    delta: isize,
) -> bool {
    let Some(address) = &mut paragraph.head.address else {
        return true;
    };
    let Some(inner) = address.steps().strip_prefix(container) else {
        return false;
    };
    let shifted = match inner {
        [AddressStep::Paragraph(n)] => n
            .get()
            .checked_add_signed(delta)
            .and_then(NonZeroUsize::new),
        _ => None,
    };
    if let Some(shifted) = shifted {
        let step = AddressStep::Paragraph(shifted);
        *address = match container.split_first() {
            None => Address::top(step),
            Some((&first, rest)) => rest
                .iter()
                .fold(Address::top(first), |address, &step| address.then(step))
                .then(step),
        };
    }
    true
}

/// A byte offset of a paragraph's text as the text map counts it.
fn text_offset(offset: usize) -> u32 {
    u32::try_from(offset).unwrap_or(u32::MAX)
}

#[cfg(test)]
pub(crate) mod tests;
