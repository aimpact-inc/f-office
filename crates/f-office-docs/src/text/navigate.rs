//! Keyboard caret and selection navigation over a story's paragraphs and laid-out lines.

use f_office::TextStory;

use super::units::graphemes;
use super::{Line, StoryOffset, TextPlace, Texts};

/// Keyboard caret movement unit used by [`crate::Viewer::move_caret`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaretMove {
    /// Move left by one extended grapheme cluster (or to the end of the previous paragraph).
    GraphemeLeft,
    /// Move right by one extended grapheme cluster (or to the start of the next paragraph).
    GraphemeRight,
    /// Move left to the start of the previous word.
    WordLeft,
    /// Move right to the start of the next word.
    WordRight,
    /// Move to the start of the current visual line (`Home`).
    LineStart,
    /// Move to the end of the current visual line (`End`).
    LineEnd,
    /// Move up one visual line, preserving the horizontal goal coordinate.
    LineUp,
    /// Move down one visual line, preserving the horizontal goal coordinate.
    LineDown,
    /// Move to the start of the current paragraph, or previous paragraph if already at offset 0.
    ParagraphUp,
    /// Move to the start of the next paragraph (or end of the last paragraph).
    ParagraphDown,
    /// Move to the start of the active story (`Ctrl+Home`).
    StoryStart,
    /// Move to the end of the active story (`Ctrl+End`).
    StoryEnd,
}

/// Visual line reference paired with its 0-based page index.
struct VisualLine<'a> {
    page: usize,
    line: &'a Line,
}

impl Texts {
    /// Computes the next [`TextPlace`] when moving from `place` by `motion`, updating `goal_x`
    /// (in page points) for consecutive vertical line moves.
    pub(crate) fn move_place(
        &self,
        place: TextPlace,
        motion: CaretMove,
        goal_x: &mut Option<f64>,
    ) -> TextPlace {
        if !matches!(motion, CaretMove::LineUp | CaretMove::LineDown) {
            *goal_x = None;
        }
        match motion {
            CaretMove::GraphemeLeft => self.move_grapheme(place, false),
            CaretMove::GraphemeRight => self.move_grapheme(place, true),
            CaretMove::WordLeft => self.move_word(place, false),
            CaretMove::WordRight => self.move_word(place, true),
            CaretMove::LineStart => self.move_line_edge(place, false),
            CaretMove::LineEnd => self.move_line_edge(place, true),
            CaretMove::LineUp => self.move_line_vertical(place, false, goal_x),
            CaretMove::LineDown => self.move_line_vertical(place, true, goal_x),
            CaretMove::ParagraphUp => self.move_paragraph(place, false),
            CaretMove::ParagraphDown => self.move_paragraph(place, true),
            CaretMove::StoryStart => self.story_edge(place.story, false),
            CaretMove::StoryEnd => self.story_edge(place.story, true),
        }
    }

    fn move_grapheme(&self, place: TextPlace, forward: bool) -> TextPlace {
        let paragraphs = self.paragraphs(place.story);
        let Some(para) = paragraphs.get(place.at.paragraph) else {
            return place;
        };
        let bounds = graphemes(&para.text);
        let cur = place.at.offset as usize;
        if forward {
            if let Some(&next) = bounds.iter().find(|&&b| b > cur) {
                return plain_place(place.story, place.at.paragraph, next);
            }
            if place.at.paragraph + 1 < paragraphs.len() {
                return plain_place(place.story, place.at.paragraph + 1, 0);
            }
            return place;
        }
        if let Some(&prev) = bounds.iter().rev().find(|&&b| b < cur) {
            return plain_place(place.story, place.at.paragraph, prev);
        }
        if let Some(prev_p) = place.at.paragraph.checked_sub(1) {
            let len = paragraphs.get(prev_p).map_or(0, |p| p.text.len());
            return plain_place(place.story, prev_p, len);
        }
        place
    }

    fn move_word(&self, place: TextPlace, forward: bool) -> TextPlace {
        let paragraphs = self.paragraphs(place.story);
        let Some(para) = paragraphs.get(place.at.paragraph) else {
            return place;
        };
        let cur = place.at.offset as usize;
        let next_off = if forward {
            next_word_start(&para.text, cur)
        } else {
            prev_word_start(&para.text, cur)
        };
        if next_off != cur {
            return plain_place(place.story, place.at.paragraph, next_off);
        }
        self.move_grapheme(place, forward)
    }

    fn move_paragraph(&self, place: TextPlace, forward: bool) -> TextPlace {
        let paragraphs = self.paragraphs(place.story);
        if paragraphs.is_empty() {
            return place;
        }
        if forward {
            if place.at.paragraph + 1 < paragraphs.len() {
                return plain_place(place.story, place.at.paragraph + 1, 0);
            }
            let last = paragraphs.len() - 1;
            let len = paragraphs.get(last).map_or(0, |p| p.text.len());
            return plain_place(place.story, last, len);
        }
        if place.at.offset > 0 {
            return plain_place(place.story, place.at.paragraph, 0);
        }
        if let Some(prev) = place.at.paragraph.checked_sub(1) {
            return plain_place(place.story, prev, 0);
        }
        place
    }

    fn story_edge(&self, story: TextStory, end: bool) -> TextPlace {
        let range = self.story_range(story);
        TextPlace {
            story,
            at: if end { range.end } else { range.start },
            line_end: false,
        }
    }

    fn move_line_edge(&self, place: TextPlace, end: bool) -> TextPlace {
        let lines = self.story_visual_lines(place.story);
        let Some(idx) = find_visual_line_index(&lines, place) else {
            return self.fallback_para_edge(place, end);
        };
        let Some(vline) = lines.get(idx) else {
            return place;
        };
        let target = if end {
            vline.line.text_end()
        } else {
            vline.line.start
        };
        vline.line.place(target)
    }

    fn fallback_para_edge(&self, place: TextPlace, end: bool) -> TextPlace {
        let len = self.paragraph_text(place.story, place.at.paragraph).len();
        plain_place(place.story, place.at.paragraph, if end { len } else { 0 })
    }

    fn move_line_vertical(
        &self,
        place: TextPlace,
        down: bool,
        goal_x: &mut Option<f64>,
    ) -> TextPlace {
        let lines = self.story_visual_lines(place.story);
        let Some(idx) = find_visual_line_index(&lines, place) else {
            return self.move_paragraph(place, down);
        };
        let x = if let Some(saved) = *goal_x {
            saved
        } else {
            let measured = self
                .caret(place.story, place.at, place.line_end, |_| true)
                .map_or_else(
                    || lines.get(idx).map_or(0.0, |v| v.line.left),
                    |box_pt| box_pt.left,
                );
            *goal_x = Some(measured);
            measured
        };
        // The next line in the layout's order can lie beside the caret's line, such as a line of
        // the next cell of a table row, where the goal column hits the caret's own place again:
        // the move goes on to the first line whose hit gives another place.
        let mut target_idx = idx;
        loop {
            target_idx = if down {
                target_idx + 1
            } else {
                let Some(prev) = target_idx.checked_sub(1) else {
                    return self.story_edge(place.story, false);
                };
                prev
            };
            let Some(target) = lines.get(target_idx) else {
                return self.story_edge(place.story, down);
            };
            let mid_y = f64::midpoint(target.line.top, target.line.bottom);
            let next = self
                .hit(target.page, (x, mid_y), Some(place.story))
                .unwrap_or_else(|| target.line.place(target.line.start));
            if next != place {
                return next;
            }
        }
    }

    fn story_visual_lines(&self, story: TextStory) -> Vec<VisualLine<'_>> {
        let mut out = Vec::new();
        for (page, lines) in self.given_pages() {
            for line in lines {
                if line.story == story {
                    out.push(VisualLine { page, line });
                }
            }
        }
        out
    }
}

fn find_visual_line_index(lines: &[VisualLine<'_>], place: TextPlace) -> Option<usize> {
    let matches_line = |v: &VisualLine<'_>| {
        v.line.paragraph == place.at.paragraph
            && v.line.start <= place.at.offset
            && place.at.offset <= v.line.text_end()
    };
    let mut iter = lines.iter().enumerate().filter(|(_, v)| matches_line(v));
    let (first_idx, first) = iter.next()?;
    match iter.next() {
        Some((second_idx, _)) if place.line_end == (first.line.text_end() != place.at.offset) => {
            Some(second_idx)
        }
        _ => Some(first_idx),
    }
}

fn plain_place(story: TextStory, paragraph: usize, offset: usize) -> TextPlace {
    TextPlace {
        story,
        at: StoryOffset {
            paragraph,
            offset: super::text_offset(offset),
        },
        line_end: false,
    }
}

/// Word-class classifier matching Word for Windows Ctrl+Left / Ctrl+Right stops:
/// alphanumeric runs, punctuation runs, and whitespace.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Space,
    Word,
    Punct,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Space
    } else if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

fn next_word_start(text: &str, offset: usize) -> usize {
    let Some(suffix) = text.get(offset..) else {
        return offset;
    };
    let mut chars = suffix.char_indices();
    let Some((_, first)) = chars.next() else {
        return offset;
    };
    let start_class = char_class(first);
    for (rel, ch) in chars {
        let cls = char_class(ch);
        if start_class == CharClass::Space {
            if cls != CharClass::Space {
                return offset + rel;
            }
        } else if cls != start_class {
            if cls == CharClass::Space {
                return skip_spaces_after(text, offset + rel);
            }
            return offset + rel;
        }
    }
    text.len()
}

fn skip_spaces_after(text: &str, from: usize) -> usize {
    let Some(rest) = text.get(from..) else {
        return text.len();
    };
    for (rel, ch) in rest.char_indices() {
        if !ch.is_whitespace() {
            return from + rel;
        }
    }
    text.len()
}

fn prev_word_start(text: &str, offset: usize) -> usize {
    let Some(prefix) = text.get(..offset) else {
        return offset;
    };
    let mut iter = prefix.char_indices().rev().peekable();
    while iter.peek().is_some_and(|&(_, c)| c.is_whitespace()) {
        iter.next();
    }
    let Some((last_idx, last_ch)) = iter.next() else {
        return 0;
    };
    let target_class = char_class(last_ch);
    let mut start = last_idx;
    for (idx, ch) in iter {
        if char_class(ch) != target_class {
            break;
        }
        start = idx;
    }
    start
}
