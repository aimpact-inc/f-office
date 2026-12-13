//! The units by which a selection grows: grapheme clusters, words, sentences and paragraphs.

use std::fmt;
use std::rc::Rc;

use icu_provider_blob::BlobDataProvider;
use icu_segmenter::options::{SentenceBreakInvariantOptions, WordBreakInvariantOptions};
use icu_segmenter::{GraphemeClusterSegmenter, SentenceSegmenter, WordSegmenter};

use super::{StoryOffset, TextPlace, Texts, text_offset};

/// The blocks of the scripts that do not separate their words, whose words Unicode text
/// segmentation finds only with a dictionary: Thai, Lao, Burmese, Khmer, Japanese kana and the
/// Han ideographs of Chinese and Japanese.
const DICTIONARY_BLOCKS: &[(char, char)] = &[
    ('\u{0E00}', '\u{0EFF}'),   // Thai and Lao
    ('\u{1000}', '\u{109F}'),   // Myanmar
    ('\u{1780}', '\u{17FF}'),   // Khmer
    ('\u{19E0}', '\u{19FF}'),   // Khmer Symbols
    ('\u{3040}', '\u{30FF}'),   // Hiragana and Katakana
    ('\u{31F0}', '\u{31FF}'),   // Katakana Phonetic Extensions
    ('\u{3400}', '\u{4DBF}'),   // CJK Unified Ideographs Extension A
    ('\u{4E00}', '\u{9FFF}'),   // CJK Unified Ideographs
    ('\u{A9E0}', '\u{A9FF}'),   // Myanmar Extended-B
    ('\u{AA60}', '\u{AA7F}'),   // Myanmar Extended-A
    ('\u{F900}', '\u{FAFF}'),   // CJK Compatibility Ideographs
    ('\u{FF66}', '\u{FF9F}'),   // Halfwidth Katakana
    ('\u{20000}', '\u{3134F}'), // CJK Unified Ideographs Extensions B to G
];

/// Whether `text` holds a character of a script whose words only a dictionary finds.
pub(super) fn needs_dictionaries(text: &str) -> bool {
    text.chars().any(|ch| {
        DICTIONARY_BLOCKS
            .iter()
            .any(|&(first, last)| (first..=last).contains(&ch))
    })
}

/// The word segmenter of a double click (**Word dictionaries**): Unicode's word rules, with
/// the dictionaries of the scripts that do not separate their words once a shell gives them.
/// Without them, a double click in such a script selects a run of the script. The dictionaries
/// are an ICU4X data blob of about 3 MB, which a shell loads only for a document that needs
/// them ([`Viewer::needs_dictionaries`](crate::Viewer::needs_dictionaries)).
#[derive(Clone, Debug)]
pub struct Words {
    segmenter: Rc<WordSegmenter>,
    dictionaries: bool,
}

/// Why [`Words::with_dictionaries`] refused a blob.
#[derive(Debug)]
pub struct DictionaryError(icu_provider::DataError);

impl fmt::Display for DictionaryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the word dictionaries cannot be read: {}", self.0)
    }
}

impl std::error::Error for DictionaryError {}

impl Default for Words {
    fn default() -> Self {
        Self {
            segmenter: Rc::new(rules()),
            dictionaries: false,
        }
    }
}

impl Words {
    /// The word rules with the dictionaries of `blob`, an ICU4X data blob of this ICU4X version
    /// with the dictionaries of the markers `SegmenterDictionaryAutoV2` and
    /// `SegmenterDictionaryExtendedV2`.
    ///
    /// # Errors
    ///
    /// Returns an error when `blob` is no such blob.
    pub fn with_dictionaries(blob: Vec<u8>) -> Result<Self, DictionaryError> {
        let provider = BlobDataProvider::try_new_from_blob(blob.into_boxed_slice())
            .map_err(DictionaryError)?;
        let mut segmenter = rules();
        segmenter
            .load_dictionary_with_buffer_provider(&provider)
            .map_err(DictionaryError)?;
        Ok(Self {
            segmenter: Rc::new(segmenter),
            dictionaries: true,
        })
    }

    /// The word rules with the dictionaries of ICU4X's compiled data.
    #[cfg(test)]
    pub(crate) fn compiled() -> Self {
        Self {
            segmenter: Rc::new(
                WordSegmenter::new_dictionary(WordBreakInvariantOptions::default())
                    .static_to_owned(),
            ),
            dictionaries: true,
        }
    }

    /// Whether it has the dictionaries.
    #[must_use]
    pub const fn has_dictionaries(&self) -> bool {
        self.dictionaries
    }

    /// The word segments of `text` by Unicode text segmentation: each segment's start and end,
    /// and whether it is a word and not spaces or punctuation.
    fn segments(&self, text: &str) -> Vec<(usize, usize, bool)> {
        let mut segments = Vec::new();
        let mut start = 0;
        for (end, kind) in self
            .segmenter
            .as_borrowed()
            .segment_str(text)
            .iter_with_word_type()
        {
            if end > start {
                segments.push((start, end, kind.is_word_like()));
            }
            start = end;
        }
        segments
    }
}

/// The word segmenter of Unicode's word rules, with no dictionary.
fn rules() -> WordSegmenter {
    WordSegmenter::new_for_non_complex_scripts(WordBreakInvariantOptions::default())
        .static_to_owned()
}

/// The unit by which a press and a drag select (**Selection unit**).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    /// A grapheme cluster, as a press and drag selects.
    #[default]
    Grapheme,
    /// A word and the spaces after it, as a double click selects.
    Word,
    /// A sentence and the spaces after it, as a click with the command key selects.
    Sentence,
    /// A paragraph, as a triple click selects.
    Paragraph,
}

impl Unit {
    /// The unit of a press that is the `clicks`th of quick clicks in one place, with the
    /// command key held or not: one click selects a sentence with the command key, and a
    /// grapheme cluster without it.
    #[must_use]
    pub const fn of_press(clicks: u32, command: bool) -> Self {
        match clicks {
            0 | 1 if command => Self::Sentence,
            0 | 1 => Self::Grapheme,
            2 => Self::Word,
            _ => Self::Paragraph,
        }
    }
}

/// The byte offsets of the grapheme cluster boundaries of `text`, from 0 to its length.
pub(super) fn graphemes(text: &str) -> Vec<usize> {
    GraphemeClusterSegmenter::new().segment_str(text).collect()
}

/// The word around the byte `offset` of `text`: the segment of `words` that holds it, or the
/// last one at the end, and after a word the spaces that follow it, as Word selects a word.
fn word_around(words: &Words, text: &str, offset: usize) -> (usize, usize) {
    let segments = words.segments(text);
    let Some(at) = segments
        .iter()
        .position(|&(_, end, _)| offset < end)
        .or_else(|| segments.len().checked_sub(1))
    else {
        return (offset, offset);
    };
    let Some(&(start, mut end, word)) = segments.get(at) else {
        return (offset, offset);
    };
    if word {
        for &(from, to, _) in segments.iter().skip(at + 1) {
            if !text
                .get(from..to)
                .is_some_and(|gap| gap.chars().all(|ch| ch == ' '))
            {
                break;
            }
            end = to;
        }
    }
    (start, end)
}

/// The sentence around the byte `offset` of `text` by Unicode's sentence rules, which end a
/// sentence after the spaces that follow it: the sentence that holds the offset, or the last
/// one at the end.
fn sentence_around(text: &str, offset: usize) -> (usize, usize) {
    let bounds: Vec<usize> = SentenceSegmenter::new(SentenceBreakInvariantOptions::default())
        .segment_str(text)
        .collect();
    let mut sentences = bounds.iter().zip(bounds.iter().skip(1));
    let last = sentences.clone().next_back();
    sentences
        .find(|&(_, &end)| offset < end)
        .or(last)
        .map_or((offset, offset), |(&start, &end)| (start, end))
}

impl Texts {
    /// The range of `unit` that holds `place`: the place itself for a grapheme cluster. A
    /// paragraph, and the last sentence of a paragraph, end at the start of the next
    /// paragraph, as Unicode's sentence rules count a paragraph's end in the sentence before
    /// it.
    pub(crate) fn unit_range(&self, place: TextPlace, unit: Unit) -> (StoryOffset, StoryOffset) {
        let at = place.at;
        let paragraph = |offset: usize| StoryOffset {
            paragraph: at.paragraph,
            offset: text_offset(offset),
        };
        let text = self.paragraph_text(place.story, at.paragraph);
        let next = at.paragraph + 1;
        let end_of_paragraph = if next < self.paragraphs(place.story).len() {
            StoryOffset {
                paragraph: next,
                offset: 0,
            }
        } else {
            paragraph(text.len())
        };
        match unit {
            Unit::Grapheme => (at, at),
            Unit::Word => {
                let (start, end) = word_around(&self.words, text, at.offset as usize);
                (paragraph(start), paragraph(end))
            }
            Unit::Sentence => {
                let (start, end) = sentence_around(text, at.offset as usize);
                let end = if end < text.len() {
                    paragraph(end)
                } else {
                    end_of_paragraph
                };
                (paragraph(start), end)
            }
            Unit::Paragraph => (paragraph(0), end_of_paragraph),
        }
    }
}
