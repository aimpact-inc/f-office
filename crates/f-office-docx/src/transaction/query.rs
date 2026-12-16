//! What an editor reads of a document's source without changing it (**Source query**): the
//! plain text of the body or of a range, its word count, the ranges that a search finds, the
//! page setup of a section, the stories that the source holds, and in `format` the formatting
//! of a caret or a selection, the tab stops of a paragraph and the theme's fonts and colors.

use f_office_units::Length;
use f_office_xml::{NodeKey, XmlPart};

pub(super) mod format;

use super::{EditPosition, EditRange, PageOrientation, SourceDocument};
use crate::ns::W;
use crate::params::{COLUMN_SPACE, DEFAULT_HEADER_DISTANCE, DEFAULT_MARGIN, DEFAULT_PAGE_SIZE};
use crate::sources::StoryKey;
use crate::text::OBJECT_REPLACEMENT;
use crate::text_source::{Affinity, is_other_story};

pub(crate) use format::Formats;

/// The counts of the words, characters, paragraphs and lines of a document's body or of a
/// selection (**Word count**), as the Word count dialog and pill show them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct WordCount {
    /// The number of pages: 1 here, which a caller with a layout replaces with its count.
    pub pages: usize,
    /// The number of words, each a run of characters between white space.
    pub words: usize,
    /// The number of characters other than white space.
    pub chars_no_spaces: usize,
    /// The number of characters, white space among them.
    pub chars_with_spaces: usize,
    /// The number of paragraphs.
    pub paragraphs: usize,
    /// The number of lines: each paragraph's, and one more for each line break in it.
    pub lines: usize,
}

/// What Find and Replace looks for (**Find query**).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FindQuery {
    /// The text to find.
    pub needle: String,
    /// Whether a match must have the case of each letter of the needle.
    pub match_case: bool,
    /// Whether a match must start and end at word boundaries.
    pub whole_word: bool,
}

impl FindQuery {
    /// The query for `needle`, of any case and at any place.
    #[must_use]
    pub const fn new(needle: String) -> Self {
        Self {
            needle,
            match_case: false,
            whole_word: false,
        }
    }

    /// The query with `match_case`.
    #[must_use]
    pub const fn with_match_case(mut self, match_case: bool) -> Self {
        self.match_case = match_case;
        self
    }

    /// The query with `whole_word`.
    #[must_use]
    pub const fn with_whole_word(mut self, whole_word: bool) -> Self {
        self.whole_word = whole_word;
        self
    }
}

/// The page size, orientation, margins and columns of a section, in twips (**Page setup**), as
/// the section's properties (`w:sectPr`) give them and Word's Page Setup dialog shows them; a
/// value that the section does not give is Word's default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PageSetup {
    /// The page width (`w:pgSz/@w:w`).
    pub width_twips: i32,
    /// The page height (`w:pgSz/@w:h`).
    pub height_twips: i32,
    /// The page orientation (`w:pgSz/@w:orient`).
    pub orientation: PageOrientation,
    /// The top margin (`w:pgMar/@w:top`).
    pub margin_top_twips: i32,
    /// The bottom margin (`w:pgMar/@w:bottom`).
    pub margin_bottom_twips: i32,
    /// The left margin (`w:pgMar/@w:left`).
    pub margin_left_twips: i32,
    /// The right margin (`w:pgMar/@w:right`).
    pub margin_right_twips: i32,
    /// The distance of the header from the top of the page (`w:pgMar/@w:header`).
    pub header_twips: i32,
    /// The distance of the footer from the bottom of the page (`w:pgMar/@w:footer`).
    pub footer_twips: i32,
    /// The extra space for binding at the inner side of each page (`w:pgMar/@w:gutter`).
    pub gutter_twips: i32,
    /// The number of columns, at least 1 (`w:cols/@w:num`, or the number of its `w:col`).
    pub columns: u8,
    /// The space between columns (`w:cols/@w:space`).
    pub column_space_twips: i32,
}

impl Default for PageSetup {
    /// US Letter, upright, with one-inch margins, half-inch header and footer distances, no
    /// gutter and one column, as Word takes a section that says nothing.
    fn default() -> Self {
        let (width, height) = DEFAULT_PAGE_SIZE;
        Self {
            width_twips: whole_twips(width).unwrap_or_default(),
            height_twips: whole_twips(height).unwrap_or_default(),
            orientation: PageOrientation::Portrait,
            margin_top_twips: whole_twips(DEFAULT_MARGIN).unwrap_or_default(),
            margin_bottom_twips: whole_twips(DEFAULT_MARGIN).unwrap_or_default(),
            margin_left_twips: whole_twips(DEFAULT_MARGIN).unwrap_or_default(),
            margin_right_twips: whole_twips(DEFAULT_MARGIN).unwrap_or_default(),
            header_twips: whole_twips(DEFAULT_HEADER_DISTANCE).unwrap_or_default(),
            footer_twips: whole_twips(DEFAULT_HEADER_DISTANCE).unwrap_or_default(),
            gutter_twips: 0,
            columns: 1,
            column_space_twips: whole_twips(COLUMN_SPACE).unwrap_or_default(),
        }
    }
}

impl SourceDocument {
    /// The text of the body's paragraphs in reading order ([`Self::paragraphs`]), or of the
    /// part of them that `range` covers, each paragraph's text ([`Self::text`]) after a line feed
    /// (`\n`) from the one before: an object in its text line, such as a picture, stands in it
    /// as U+FFFC. A range whose ends name no paragraph of the body, or no boundary of a
    /// character of their paragraph's text, has no text.
    #[must_use]
    pub fn plain_text(&self, range: Option<EditRange>) -> String {
        self.texts(range).join("\n")
    }

    /// The counts of the words, characters, paragraphs and lines of the body, or of the text
    /// that `range` covers when it covers some.
    #[must_use]
    pub fn word_count(&self, range: Option<EditRange>) -> WordCount {
        let range = range.filter(|range| range.start != range.end);
        let mut counts = WordCount {
            pages: 1,
            ..WordCount::default()
        };
        let mut texts = self.texts(range);
        if range.is_some_and(|range| range.ends_at_paragraph_start()) && texts.len() > 1 {
            texts.pop();
        }
        for text in texts {
            counts.add_paragraph(&text);
        }
        counts
    }

    /// The ranges of the body's paragraphs, in reading order, whose text `query` finds, or of
    /// those that lie wholly in `within`, as Word finds in a selection: none for an empty
    /// needle, or for a range whose ends name no paragraph of the body. A match lies in one
    /// paragraph, and the text around it decides whether it is a whole word.
    #[must_use]
    pub fn find(&self, query: &FindQuery, within: Option<EditRange>) -> Vec<EditRange> {
        if query.needle.is_empty() {
            return Vec::new();
        }
        let paragraphs = match within {
            None => self.paragraphs(),
            Some(range) => self.paragraphs_of(range).unwrap_or_default(),
        };
        let mut found = Vec::new();
        for paragraph in paragraphs {
            let Ok(map) = self.text(paragraph) else {
                continue;
            };
            let matches = find_in_text(map.text(), query)
                .into_iter()
                .map(|(start, end)| {
                    EditRange::new(
                        EditPosition::new(paragraph, start, Affinity::After),
                        EditPosition::new(paragraph, end, Affinity::Before),
                    )
                })
                .filter(|found| within.is_none_or(|range| lies_in(*found, range)));
            found.extend(matches);
        }
        found
    }

    /// The page setup of the section that holds `at`: that of the first section properties of
    /// a paragraph at or after `at`'s paragraph in the body (`w:pPr/w:sectPr`), or else of the
    /// body's own (`w:body/w:sectPr`).
    #[must_use]
    pub fn page_setup(&self, at: EditPosition) -> PageSetup {
        let part = self.main();
        section_of(part, at.paragraph)
            .map_or_else(PageSetup::default, |section| read_page_setup(part, section))
    }

    /// The stories of the source: its body.
    #[must_use]
    pub fn stories(&self) -> Vec<StoryKey> {
        vec![StoryKey::Body]
    }

    /// The text of each paragraph that `range` covers, in reading order, cut at its ends; of
    /// every paragraph of the body without a range.
    fn texts(&self, range: Option<EditRange>) -> Vec<String> {
        let paragraphs = match range {
            None => self.paragraphs(),
            Some(range) => match self.paragraphs_of(range) {
                Ok(paragraphs) => paragraphs,
                Err(_) => return Vec::new(),
            },
        };
        let last = paragraphs.len();
        let mut texts = Vec::new();
        for (index, &paragraph) in paragraphs.iter().enumerate() {
            let Ok(map) = self.text(paragraph) else {
                continue;
            };
            let text = map.text();
            let start = range
                .filter(|_| index == 0)
                .map_or(0, |range| range.start.offset);
            let end = range
                .filter(|_| index + 1 == last)
                .map_or(text.len(), |range| range.end.offset);
            let Some(piece) = text.get(start..end) else {
                return Vec::new();
            };
            texts.push(piece.to_owned());
        }
        texts
    }
}

impl WordCount {
    /// Adds the paragraph whose text is `text`, whose objects in their text lines count as no
    /// word and no character.
    pub fn add_paragraph(&mut self, text: &str) {
        let text: String = text
            .chars()
            .filter(|&ch| ch != OBJECT_REPLACEMENT)
            .collect();
        self.paragraphs += 1;
        self.words += text.split_whitespace().count();
        self.chars_with_spaces += text.chars().count();
        self.chars_no_spaces += text.chars().filter(|c| !c.is_whitespace()).count();
        self.lines += text.chars().filter(|&c| c == '\n').count() + 1;
    }
}

impl std::ops::AddAssign for WordCount {
    /// Adds each count of `other` to the same count of these.
    fn add_assign(&mut self, other: Self) {
        self.pages += other.pages;
        self.words += other.words;
        self.chars_no_spaces += other.chars_no_spaces;
        self.chars_with_spaces += other.chars_with_spaces;
        self.paragraphs += other.paragraphs;
        self.lines += other.lines;
    }
}

/// The byte ranges `(start, end)` of `text` that `query` finds, in order and apart.
pub(crate) fn find_in_text(text: &str, query: &FindQuery) -> Vec<(usize, usize)> {
    let mut results = Vec::new();
    if query.match_case {
        let mut cursor = 0usize;
        while let Some(slice) = text.get(cursor..) {
            let Some(rel) = slice.find(&query.needle) else {
                break;
            };
            let start = cursor + rel;
            let end = start + query.needle.len();
            if !query.whole_word || is_word_boundary(text, start, end) {
                results.push((start, end));
            }
            cursor = end.max(start + 1);
        }
    } else {
        find_case_insensitive(text, &query.needle, query.whole_word, &mut results);
    }
    results
}

/// Pushes to `out` the byte ranges of `text` that `needle` finds in any case, at word
/// boundaries when `whole_word`.
fn find_case_insensitive(
    text: &str,
    needle: &str,
    whole_word: bool,
    out: &mut Vec<(usize, usize)>,
) {
    let needle_chars: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle_chars.is_empty() {
        return;
    }
    let char_starts: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0usize;
    while i < char_starts.len() {
        if let Some(end_byte) = match_ci_at(&char_starts, i, text.len(), &needle_chars) {
            let start_byte = char_starts.get(i).map_or(0, |&(b, _)| b);
            if !whole_word || is_word_boundary(text, start_byte, end_byte) {
                out.push((start_byte, end_byte));
                while char_starts.get(i).is_some_and(|&(b, _)| b < end_byte) {
                    i += 1;
                }
                continue;
            }
        }
        i += 1;
    }
}

/// The byte after a match of the lower-case `needle_chars` that starts at the character
/// `start_idx` of `char_starts`, the characters of a text of `total_len` bytes; none when they
/// do not match there.
fn match_ci_at(
    char_starts: &[(usize, char)],
    start_idx: usize,
    total_len: usize,
    needle_chars: &[char],
) -> Option<usize> {
    let mut idx = start_idx;
    let mut matched = 0usize;
    while matched < needle_chars.len() {
        let &(_, ch) = char_starts.get(idx)?;
        for lower in ch.to_lowercase() {
            if needle_chars.get(matched) != Some(&lower) {
                return None;
            }
            matched += 1;
        }
        idx += 1;
    }
    Some(char_starts.get(idx).map_or(total_len, |&(b, _)| b))
}

/// Whether the range `found`, which lies in one paragraph of `range`, lies wholly in `range`.
fn lies_in(found: EditRange, range: EditRange) -> bool {
    let paragraph = found.start.paragraph;
    (paragraph != range.start.paragraph || found.start.offset >= range.start.offset)
        && (paragraph != range.end.paragraph || found.end.offset <= range.end.offset)
}

/// Whether no letter or digit stands right before `start` or right after `end` in `text`.
fn is_word_boundary(text: &str, start: usize, end: usize) -> bool {
    let left_ok = text
        .get(..start)
        .and_then(|s| s.chars().next_back())
        .is_none_or(|c| !c.is_alphanumeric());
    let right_ok = text
        .get(end..)
        .and_then(|s| s.chars().next())
        .is_none_or(|c| !c.is_alphanumeric());
    left_ok && right_ok
}

/// The section properties (`w:sectPr`) of the section that holds `paragraph`: those of the
/// first paragraph at or after it in the body, outside tables and other stories, that ends a
/// section, or else the body's own; none for a part without a body. The walk starts at the
/// paragraph, or at the outermost table that holds it, and reads only the blocks after it.
pub(in crate::transaction) fn section_of(part: &XmlPart, paragraph: NodeKey) -> Option<NodeKey> {
    let root = part.root_element().ok()?;
    let body = part
        .children(root)
        .find(|&child| part.is(child, W, "body"))?;
    let Some(start) = section_walk_start(part, body, paragraph) else {
        return part
            .children(body)
            .find(|&child| part.is(child, W, "sectPr"));
    };
    if let Some(section) = section_within(part, body, start) {
        return Some(section);
    }
    let mut node = start;
    while node != body {
        let parent = part.parent(node)?;
        let mut after = part.children(parent);
        after.find(|&child| child == node)?;
        if let Some(section) = after.find_map(|sibling| section_within(part, body, sibling)) {
            return Some(section);
        }
        node = parent;
    }
    None
}

/// Where the search for the section of `paragraph` within `body` starts: the outermost table
/// that holds it, or else the paragraph; none when another story holds it or `body` does not.
fn section_walk_start(part: &XmlPart, body: NodeKey, paragraph: NodeKey) -> Option<NodeKey> {
    let mut start = paragraph;
    let mut node = paragraph;
    loop {
        let parent = part.parent(node)?;
        if parent == body {
            return Some(start);
        }
        if is_other_story(part, parent) {
            return None;
        }
        if part.is(parent, W, "tbl") {
            start = parent;
        }
        node = parent;
    }
}

/// The first section properties at or within `node` in reading order, outside tables and other
/// stories: those of a paragraph that ends a section, or the body's own when `node` is them.
fn section_within(part: &XmlPart, body: NodeKey, node: NodeKey) -> Option<NodeKey> {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        let Some(name) = part.name(node) else {
            continue;
        };
        match (name.namespace == Some(W)).then_some(name.local) {
            Some("p") => {
                if let Some(section) = paragraph_section(part, node) {
                    return Some(section);
                }
            }
            Some("tbl") => {}
            Some("sectPr") if part.parent(node) == Some(body) => return Some(node),
            _ if is_other_story(part, node) => {}
            _ => {
                let mut children: Vec<NodeKey> = part.children(node).collect();
                children.reverse();
                stack.extend(children);
            }
        }
    }
    None
}

/// The section properties of `paragraph`'s own properties (`w:pPr/w:sectPr`), if any.
fn paragraph_section(part: &XmlPart, paragraph: NodeKey) -> Option<NodeKey> {
    let properties = part
        .children(paragraph)
        .find(|&child| part.is(child, W, "pPr"))?;
    part.children(properties)
        .find(|&child| part.is(child, W, "sectPr"))
}

/// The page setup that the section properties `section` give.
fn read_page_setup(part: &XmlPart, section: NodeKey) -> PageSetup {
    let mut setup = PageSetup::default();
    let child = |local| {
        part.children(section)
            .find(|&child| part.is(child, W, local))
    };
    let twips = |node: Option<NodeKey>, name: &str, slot: &mut i32| {
        if let Some(value) = node
            .and_then(|node| part.attribute(node, Some(W), name))
            .and_then(crate::lengths::twips)
            .and_then(whole_twips)
        {
            *slot = value;
        }
    };
    let size = child("pgSz");
    twips(size, "w", &mut setup.width_twips);
    twips(size, "h", &mut setup.height_twips);
    if size.and_then(|size| part.attribute(size, Some(W), "orient")) == Some("landscape") {
        setup.orientation = PageOrientation::Landscape;
    }
    let margins = child("pgMar");
    twips(margins, "top", &mut setup.margin_top_twips);
    twips(margins, "bottom", &mut setup.margin_bottom_twips);
    twips(margins, "left", &mut setup.margin_left_twips);
    twips(margins, "right", &mut setup.margin_right_twips);
    twips(margins, "header", &mut setup.header_twips);
    twips(margins, "footer", &mut setup.footer_twips);
    twips(margins, "gutter", &mut setup.gutter_twips);
    if let Some(columns) = child("cols") {
        let listed = part
            .children(columns)
            .filter(|&column| part.is(column, W, "col"))
            .count();
        let number = part
            .attribute(columns, Some(W), "num")
            .and_then(|number| number.parse::<u8>().ok())
            .filter(|&number| number >= 1);
        setup.columns = number
            .or_else(|| u8::try_from(listed).ok().filter(|&listed| listed >= 1))
            .unwrap_or(1);
        twips(Some(columns), "space", &mut setup.column_space_twips);
    }
    setup
}

/// `length` in whole twips, rounded to the nearest; none beyond the range of an `i32`.
fn whole_twips(length: Length) -> Option<i32> {
    i32::try_from(length.div_round(Length::UNITS_PER_TWIP).units()).ok()
}
