//! The search of a document's text (**Text search**): one rule for where a query stands in the
//! text of a story, with Unicode full case folding, and the matches of a laid out document in
//! the reading order of its pages, with their boxes on the page.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use f_office_paint::Turn;
use icu_casemap::CaseMapper;

use crate::{Address, Document, Length, LineTurn, TextLine, TextStory};

/// The most characters of a paragraph's text that a match's snippet holds on each side of the
/// match.
const SNIPPET_SIDE_CHARACTERS: usize = 36;

/// The character of an inline object in the story text.
const OBJECT: char = '\u{FFFC}';

/// How a text search compares its query with the text (**Search options**).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SearchOptions {
    /// Whether each character must match as it is. Without it the search compares the full
    /// case folds of the query and the text, so that `über` finds `Über` and `strasse` finds
    /// `Straße`.
    pub case_sensitive: bool,
    /// Whether a match needs a character that is not a letter, a digit or `_`, or the end of
    /// the paragraph's text, on each side.
    pub whole_word: bool,
}

/// The query of a text search, prepared once for every text that it searches (**Search
/// query**): its text, full case folded unless case counts, and its options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    /// The text that the search looks for, in the form of the text that it compares.
    needle: String,
    options: SearchOptions,
}

impl SearchQuery {
    /// The query `query` with `options`.
    #[must_use]
    pub fn new(query: &str, options: SearchOptions) -> Self {
        let needle = if options.case_sensitive {
            query.to_owned()
        } else {
            folded(query).text.into_owned()
        };
        Self { needle, options }
    }

    /// Whether it finds nothing, as an empty query does.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.needle.is_empty()
    }

    /// The byte ranges of `text` where the query stands, from the start of `text`, none
    /// overlapping another. A match crosses the line breaks and wraps of a paragraph's text, and
    /// starts and ends between two characters of `text`: a character whose case fold is longer
    /// than one character, such as `ß`, matches only as a whole.
    #[must_use]
    pub fn find_in(&self, text: &str) -> Vec<Range<usize>> {
        if self.needle.is_empty() {
            return Vec::new();
        }
        let compared = if self.options.case_sensitive {
            Compared {
                text: Cow::Borrowed(text),
                bounds: None,
            }
        } else {
            folded(text)
        };
        let mut found = Vec::new();
        let mut cursor = 0;
        while let Some(at) = (compared.text.get(cursor..)).and_then(|rest| rest.find(&self.needle))
        {
            let start = cursor + at;
            let end = start + self.needle.len();
            let range = (compared.original(start))
                .zip(compared.original(end))
                .map(|(start, end)| start..end)
                .filter(|range| !self.options.whole_word || is_whole_word(text, range));
            match range {
                Some(range) => {
                    found.push(range);
                    cursor = end;
                }
                None => cursor = next_boundary(&compared.text, start),
            }
        }
        found
    }
}

/// The text that a search compares, and for a case folded text each boundary between the folds
/// of the characters of the original text, from the start to the end, with the boundary of the
/// original text that it comes from.
struct Compared<'a> {
    text: Cow<'a, str>,
    bounds: Option<Vec<(usize, usize)>>,
}

impl Compared<'_> {
    /// The offset of the original text that the offset `at` of the compared text comes from,
    /// when a character of the original text starts or ends its fold there.
    fn original(&self, at: usize) -> Option<usize> {
        let Some(bounds) = &self.bounds else {
            return Some(at);
        };
        let index = bounds.binary_search_by_key(&at, |&(own, _)| own).ok()?;
        bounds.get(index).map(|&(_, original)| original)
    }
}

/// `text` with full case folding, with the bounds of the folds of its characters.
fn folded(text: &str) -> Compared<'_> {
    let mapper = CaseMapper::new();
    let mut folded = String::with_capacity(text.len());
    let mut bounds = Vec::with_capacity(text.len() + 1);
    bounds.push((0, 0));
    let mut buffer = [0; 4];
    for (at, character) in text.char_indices() {
        folded.push_str(&mapper.fold_string(character.encode_utf8(&mut buffer)));
        bounds.push((folded.len(), at + character.len_utf8()));
    }
    Compared {
        text: Cow::Owned(folded),
        bounds: Some(bounds),
    }
}

/// The offset of the character after the one at `at` in `text`, or its end.
fn next_boundary(text: &str, at: usize) -> usize {
    (text.get(at..))
        .and_then(|rest| rest.chars().next())
        .map_or(text.len(), |character| at + character.len_utf8())
}

/// Whether the characters right before and right after `range` of `text` are not word
/// characters.
fn is_whole_word(text: &str, range: &Range<usize>) -> bool {
    let word = |character: char| character.is_alphanumeric() || character == '_';
    let before = (text.get(..range.start)).and_then(|before| before.chars().next_back());
    let after = (text.get(range.end..)).and_then(|after| after.chars().next());
    !before.is_some_and(word) && !after.is_some_and(word)
}

/// A stretch of a story's text where a search query stands (**Text match**), on the page where
/// it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextMatch {
    /// Its story.
    pub story: TextStory,
    /// The index of its paragraph among the paragraphs of the story text, counted from 0.
    pub paragraph: usize,
    /// The address of its paragraph, none for a note separator.
    pub address: Option<Address>,
    /// The first byte of the paragraph's text that it covers.
    pub start: u32,
    /// The byte after the last that it covers.
    pub end: u32,
    /// The index of the page where it starts, counted from 0.
    pub page: usize,
    /// The boxes of its text on that page, one for each of its lines there that shows a part of
    /// it, in the order of the lines.
    pub boxes: Vec<MatchBox>,
    /// The text around it in its paragraph on one line: at most 36 characters on each side, an
    /// ellipsis where the paragraph goes on, and each run of white space and inline objects as
    /// one space.
    pub snippet: String,
}

/// An upright box of a page that a text match covers on one line (**Match box**), from the
/// page's top left corner: for a line of a turned frame, the smallest upright box that holds the
/// turned box of the match's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MatchBox {
    /// Its left edge.
    pub left: Length,
    /// Its top edge.
    pub top: Length,
    /// Its width.
    pub width: Length,
    /// Its height.
    pub height: Length,
}

/// The lines of each paragraph of each story: each line's page, its index in the page's text
/// map and the line.
type ParagraphLines = HashMap<(TextStory, usize), Vec<(usize, usize, TextLine)>>;

impl Document {
    /// Every text match of `query` in the stories of the text maps: the body, the headers and
    /// footers, the notes, the frames and the text boxes. The matches come in the reading order
    /// of the pages, by the line where each starts, and a match may cross the lines and pages of
    /// one paragraph but not two paragraphs.
    #[must_use]
    pub fn search(&self, query: &SearchQuery) -> Vec<TextMatch> {
        if query.is_empty() {
            return Vec::new();
        }
        let pages: Vec<usize> = (0..self.page_count()).collect();
        let mut stories = Vec::new();
        let mut lines = ParagraphLines::new();
        for (page, map) in self.text_maps(&pages).into_iter().enumerate() {
            for (index, line) in map.into_iter().enumerate() {
                if !stories.contains(&line.story) {
                    stories.push(line.story);
                }
                (lines.entry((line.story, line.paragraph)).or_default()).push((page, index, line));
            }
        }
        let mut found = Vec::new();
        for story in stories {
            for (paragraph, own) in self.story_text(story).into_iter().enumerate() {
                let Some(lines) = lines.get(&(story, paragraph)) else {
                    continue;
                };
                for range in query.find_in(&own.text) {
                    let place = TextPlace {
                        story,
                        paragraph,
                        address: own.head.address.as_ref(),
                        text: &own.text,
                    };
                    found.extend(text_match(&place, range, lines));
                }
            }
        }
        found.sort_by_key(|(line, _)| *line);
        found.into_iter().map(|(_, found)| found).collect()
    }
}

/// The paragraph of a match.
struct TextPlace<'a> {
    story: TextStory,
    paragraph: usize,
    address: Option<&'a Address>,
    text: &'a str,
}

/// The match of `range` of the paragraph at `place`, whose lines are `lines`, with the page and
/// the index in its text map of the line where it starts; none when no line shows it.
fn text_match(
    place: &TextPlace<'_>,
    range: Range<usize>,
    lines: &[(usize, usize, TextLine)],
) -> Option<((usize, usize), TextMatch)> {
    let start = u32::try_from(range.start).ok()?;
    let end = u32::try_from(range.end).ok()?;
    let mut shown = (lines.iter())
        .filter(|(_, _, line)| line.end > start && line.start < end)
        .peekable();
    let &&(page, index, _) = shown.peek()?;
    let boxes = shown
        .filter(|&&(on, _, _)| on == page)
        .filter_map(|(_, _, line)| match_box(line, start, end))
        .collect();
    Some((
        (page, index),
        TextMatch {
            story: place.story,
            paragraph: place.paragraph,
            address: place.address.cloned(),
            start,
            end,
            page,
            boxes,
            snippet: snippet(place.text, range),
        },
    ))
}

/// The box of the text from `start` to `end` that `line` shows, none when none of its clusters
/// shows a part of it.
fn match_box(line: &TextLine, start: u32, end: u32) -> Option<MatchBox> {
    let (left, right) = (line.clusters.iter())
        .filter(|cluster| cluster.end > start && cluster.start < end)
        .map(|cluster| {
            (
                cluster.left.min(cluster.right),
                cluster.left.max(cluster.right),
            )
        })
        .reduce(|(left, right), (one, other)| (left.min(one), right.max(other)))?;
    let (top, bottom) = (line.top, line.top + line.height.max(Length::ZERO));
    let Some(turn) = line.turn else {
        return Some(MatchBox {
            left,
            top,
            width: right - left,
            height: bottom - top,
        });
    };
    let corners = [(left, top), (right, top), (left, bottom), (right, bottom)]
        .map(|corner| page_point(&turn, corner));
    let least = |pick: fn(&(Length, Length)) -> Length| corners.iter().map(pick).min();
    let most = |pick: fn(&(Length, Length)) -> Length| corners.iter().map(pick).max();
    let (left, top) = (least(|c| c.0)?, least(|c| c.1)?);
    Some(MatchBox {
        left,
        top,
        width: most(|c| c.0)? - left,
        height: most(|c| c.1)? - top,
    })
}

/// The point of the page where the point `(x, y)` of a turned line's frame lands.
fn page_point(turn: &LineTurn, (x, y): (Length, Length)) -> (Length, Length) {
    let scale = i64::from(Turn::SCALE);
    let (dx, dy) = (x - turn.from.0, y - turn.from.1);
    let entries = turn.turn;
    (
        turn.to.0
            + (dx * i64::from(entries.xx) + dy * i64::from(entries.xy)).div_toward_zero(scale),
        turn.to.1
            + (dx * i64::from(entries.yx) + dy * i64::from(entries.yy)).div_toward_zero(scale),
    )
}

/// The snippet of the match `range` of `text` ([`TextMatch::snippet`]).
fn snippet(text: &str, range: Range<usize>) -> String {
    let before = text.get(..range.start).unwrap_or_default();
    let from = (before.char_indices().rev())
        .nth(SNIPPET_SIDE_CHARACTERS - 1)
        .map_or(0, |(at, _)| at);
    let after = text.get(range.end..).unwrap_or_default();
    let to = (after.char_indices())
        .nth(SNIPPET_SIDE_CHARACTERS)
        .map_or(text.len(), |(at, _)| range.end + at);
    let words: Vec<&str> = (text.get(from..to).unwrap_or_default())
        .split(|character: char| character.is_whitespace() || character == OBJECT)
        .filter(|word| !word.is_empty())
        .collect();
    let mut snippet = String::new();
    if from > 0 {
        snippet.push('…');
    }
    snippet.push_str(&words.join(" "));
    if to < text.len() {
        snippet.push('…');
    }
    snippet
}

#[cfg(test)]
mod tests;
