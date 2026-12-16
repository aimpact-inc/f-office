//! The words of a paragraph's text that the editor's commands find: the start of the word before
//! a place and of the word after it, as `Ctrl+Backspace` and `Ctrl+Delete` delete to them, and
//! the word that holds a place, which the formatting at a caret and the link's text take.

/// The place where `Ctrl+Backspace` / `Option+Backspace` deletes to from `offset` of `text`,
/// using the same punctuation-aware word stops as `CaretMove::WordLeft`.
pub(super) fn previous_word_start(text: &str, offset: usize) -> usize {
    crate::text::navigate::prev_word_start(text, offset)
}

/// The place where `Ctrl+Delete` / `Option+Delete` deletes to from `offset` of `text`,
/// using the same punctuation-aware word stops as `CaretMove::WordRight`.
pub(super) fn next_word_start(text: &str, offset: usize) -> usize {
    crate::text::navigate::next_word_start(text, offset)
}

/// The bytes of the word of letters and digits of `text` that holds `offset`: from the first of
/// the letters and digits that run back from it to the last that run on from it.
pub(super) fn word_at(text: &str, offset: usize) -> std::ops::Range<usize> {
    let (Some(prefix), Some(suffix)) = (text.get(..offset), text.get(offset..)) else {
        return offset..offset;
    };
    let mut start = offset;
    for (byte, ch) in prefix.char_indices().rev() {
        if !ch.is_alphanumeric() {
            break;
        }
        start = byte;
    }
    let mut end = offset;
    for (byte, ch) in suffix.char_indices() {
        if !ch.is_alphanumeric() {
            break;
        }
        end = offset + byte + ch.len_utf8();
    }
    start..end
}

/// Whether a letter or a digit stands right before `offset` of `text` and right after it: the
/// left and the right side.
pub(super) fn word_sides(text: &str, offset: usize) -> (bool, bool) {
    let left = text
        .get(..offset)
        .and_then(|before| before.chars().next_back())
        .is_some_and(char::is_alphanumeric);
    let right = text
        .get(offset..)
        .and_then(|after| after.chars().next())
        .is_some_and(char::is_alphanumeric);
    (left, right)
}

/// The place of the character boundary of `text` before `offset`, or `None` at its start.
pub(super) fn previous_boundary(text: &str, offset: usize) -> Option<usize> {
    let ch = text.get(..offset)?.chars().next_back()?;
    Some(offset - ch.len_utf8())
}

/// The place of the character boundary of `text` after `offset`, or `None` at its end.
pub(super) fn next_boundary(text: &str, offset: usize) -> Option<usize> {
    let ch = text.get(offset..)?.chars().next()?;
    Some(offset + ch.len_utf8())
}

#[cfg(test)]
mod tests {
    use super::{next_word_start, previous_word_start, word_at, word_sides};

    #[test]
    fn word_deletes_match_punctuation_aware_word_navigation() {
        let text = "one two, three";
        assert_eq!(previous_word_start(text, 9), 7);
        assert_eq!(previous_word_start(text, 7), 4);
        assert_eq!(previous_word_start(text, 0), 0);
        assert_eq!(next_word_start(text, 4), 7);
        assert_eq!(next_word_start(text, 7), 9);
        assert_eq!(next_word_start(text, 9), 14);
    }

    #[test]
    fn the_word_at_a_place_runs_over_letters_and_digits() {
        let text = "a b2c, d";
        assert_eq!(word_at(text, 3), 2..5);
        assert_eq!(word_at(text, 5), 2..5);
        assert_eq!(word_sides(text, 3), (true, true));
        assert_eq!(word_sides(text, 5), (true, false));
        assert_eq!(word_sides(text, 6), (false, false));
    }
}
