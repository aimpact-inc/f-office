//! The text of a text node after edits, as pieces of its source's text and of new text, and the
//! map between a source text node's decoded text and its bytes as written, through which the
//! unchanged pieces keep their references, CDATA sections and line ends as written.
//!
//! The decoded text that the reader gives is not the bytes: `A &amp; B` is five characters from
//! nine bytes. The map cuts a text node's bytes into segments: plain bytes, which decode to
//! themselves; one reference or one line end (`\r\n` or `\r`), which decodes to one character
//! and is written whole; and a CDATA section, whose content decodes to itself.

use std::ops::Range;
use std::sync::Arc;

use super::write::push as push_bytes;
use crate::Error;

/// One piece of an edited text node's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Piece {
    /// A range of the source text node's decoded text, in bytes.
    Source(Range<usize>),
    /// New text.
    New(Arc<str>),
}

impl Piece {
    fn len(&self) -> usize {
        match self {
            Self::Source(range) => range.len(),
            Self::New(text) => text.len(),
        }
    }

    /// The piece's first `at` bytes and the rest.
    fn split(&self, at: usize) -> (Self, Self) {
        match self {
            Self::Source(range) => {
                let middle = range.start + at;
                (
                    Self::Source(range.start..middle),
                    Self::Source(middle..range.end),
                )
            }
            Self::New(text) => {
                let (left, right) = text.split_at(at.min(text.len()));
                (Self::New(Arc::from(left)), Self::New(Arc::from(right)))
            }
        }
    }
}

/// The text of `pieces`, whose source pieces read `source`.
pub(super) fn text_of(pieces: &[Piece], source: &str) -> String {
    let mut out = String::new();
    for piece in pieces {
        match piece {
            Piece::Source(range) => out.push_str(source.get(range.clone()).unwrap_or_default()),
            Piece::New(text) => out.push_str(text),
        }
    }
    out
}

/// The pieces of `pieces` with the decoded bytes `range` of their text, `text` of which is
/// `current`, replaced by `text`.
///
/// # Errors
///
/// Returns [`Error::OutOfRange`] for a range past the text or off the boundaries of its
/// characters.
pub(super) fn replaced(
    pieces: &[Piece],
    current: &str,
    range: &Range<usize>,
    text: &str,
) -> Result<Vec<Piece>, Error> {
    if range.start > range.end
        || !current.is_char_boundary(range.start)
        || !current.is_char_boundary(range.end)
    {
        return Err(Error::OutOfRange);
    }
    let mut out = Vec::with_capacity(pieces.len() + 2);
    let mut at = 0;
    let mut inserted = false;
    for piece in pieces {
        let end = at + piece.len();
        if range.start > at {
            push(&mut out, piece.split(range.start.min(end) - at).0);
        }
        if !inserted && range.start <= end {
            push(&mut out, Piece::New(Arc::from(text)));
            inserted = true;
        }
        if range.end < end {
            push(&mut out, piece.split(range.end.max(at) - at).1);
        }
        at = end;
    }
    if !inserted {
        push(&mut out, Piece::New(Arc::from(text)));
    }
    Ok(out)
}

/// Appends `piece` to `pieces`, joined to the piece before when both are new text or both are
/// adjacent ranges of the source; an empty piece adds nothing.
fn push(pieces: &mut Vec<Piece>, piece: Piece) {
    if piece.len() == 0 {
        return;
    }
    match (pieces.last_mut(), piece) {
        (Some(Piece::Source(last)), Piece::Source(next)) if last.end == next.start => {
            last.end = next.end;
        }
        (Some(Piece::New(last)), Piece::New(next)) => {
            *last = Arc::from(format!("{last}{next}"));
        }
        (_, piece) => pieces.push(piece),
    }
}

/// How one segment of a text node's bytes decodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// Bytes that decode to themselves.
    Plain,
    /// One reference or one line end, which decodes to one character.
    Unit,
    /// A CDATA section, whose content decodes to itself.
    CData,
}

/// One segment of a text node's bytes: the decoded bytes that it gives and its bytes as
/// written, counted from the text node's first byte.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Segment {
    decoded: Range<usize>,
    written: Range<usize>,
    form: Form,
}

/// The start of a CDATA section.
const CDATA_START: &str = "<![CDATA[";

/// The end of a CDATA section.
const CDATA_END: &str = "]]>";

/// The map of a text node's bytes `written` to its decoded text, or `None` when the bytes do not
/// decode to `decoded`, the text that the reader gave: then no piece keeps its bytes.
pub(super) struct TextMap<'w> {
    written: &'w str,
    segments: Vec<Segment>,
}

impl<'w> TextMap<'w> {
    pub(super) fn new(written: &'w [u8], decoded: &str) -> Option<Self> {
        let written = std::str::from_utf8(written).ok()?;
        let mut segments = Vec::new();
        let mut text = String::with_capacity(written.len());
        let mut at = 0;
        while at < written.len() {
            let start = text.len();
            let (length, form) = segment(written.get(at..)?, &mut text)?;
            segments.push(Segment {
                decoded: start..text.len(),
                written: at..at + length,
                form,
            });
            at += length;
        }
        (text == decoded).then_some(Self { written, segments })
    }

    /// Writes the decoded bytes `range` as their bytes were written: whole segments as they
    /// stand, a part of plain bytes as they stand and a part of a CDATA section in a section of
    /// its own.
    pub(super) fn write(&self, range: &Range<usize>, total: usize, out: &mut Vec<u8>) {
        for segment in &self.segments {
            let decoded = &segment.decoded;
            let empty_here = decoded.is_empty()
                && range.start <= decoded.start
                && (decoded.start < range.end || range.end == total);
            if !empty_here && (decoded.end <= range.start || decoded.start >= range.end) {
                continue;
            }
            let from = range.start.max(decoded.start);
            let to = range.end.min(decoded.end);
            let whole = from == decoded.start && to == decoded.end;
            let written = &segment.written;
            let part = |offset: usize| written.start + offset + (from - decoded.start);
            let bytes = match (whole, segment.form) {
                (true, _) => self.written.get(written.clone()),
                (false, Form::Plain) => self.written.get(part(0)..part(to - from)),
                (false, Form::CData) => {
                    let inner = self
                        .written
                        .get(part(CDATA_START.len())..part(CDATA_START.len() + to - from));
                    push_bytes(out, CDATA_START.as_bytes());
                    push_bytes(out, inner.unwrap_or_default().as_bytes());
                    push_bytes(out, CDATA_END.as_bytes());
                    continue;
                }
                (false, Form::Unit) => None,
            };
            push_bytes(out, bytes.unwrap_or_default().as_bytes());
        }
    }
}

/// The first segment of the bytes `rest` of a text node: its length and its form, with the text
/// that it decodes to pushed onto `text`.
fn segment(rest: &str, text: &mut String) -> Option<(usize, Form)> {
    if let Some(content) = rest.strip_prefix(CDATA_START) {
        let end = content.find(CDATA_END)?;
        text.push_str(content.get(..end)?);
        return Some((CDATA_START.len() + end + CDATA_END.len(), Form::CData));
    }
    if rest.starts_with('&') {
        let end = rest.find(';')?;
        text.push(reference(rest.get(1..end)?)?);
        return Some((end + 1, Form::Unit));
    }
    if rest.starts_with('\r') {
        text.push('\n');
        return Some((if rest.starts_with("\r\n") { 2 } else { 1 }, Form::Unit));
    }
    let end = rest.find(['&', '\r', '<']).unwrap_or(rest.len());
    text.push_str(rest.get(..end).filter(|plain| !plain.is_empty())?);
    Some((end, Form::Plain))
}

/// The character of the reference whose name is `name`: a character reference or one of the
/// five entities that XML predefines.
fn reference(name: &str) -> Option<char> {
    let code = if let Some(hex) = name.strip_prefix("#x") {
        u32::from_str_radix(hex, 16).ok()?
    } else if let Some(decimal) = name.strip_prefix('#') {
        decimal.parse().ok()?
    } else {
        return crate::predefined_entity(name).and_then(|text| text.chars().next());
    };
    char::from_u32(code)
}

/// `text` written as the content of an element: [`crate::escaped`], with a carriage return as a
/// character reference, which the reader would otherwise read as a line end.
pub(super) fn written_text(text: &str) -> String {
    crate::escaped(text).replace('\r', "&#13;")
}

/// `value` written as an attribute value between the quotation marks `quote`, so that the
/// reader's normalization of attribute values gives `value` back.
pub(super) fn written_value(value: &str, quote: char) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if quote == '"' => out.push_str("&quot;"),
            '\'' if quote == '\'' => out.push_str("&apos;"),
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Checks that XML 1.0 can hold each character of `text` (its production `Char`).
///
/// # Errors
///
/// Returns [`Error::NotXmlCharacter`] with the first character that it cannot hold.
pub(super) fn check_characters(text: &str) -> Result<(), Error> {
    match text.chars().find(|ch| {
        let code = u32::from(*ch);
        (code < 0x20 && !matches!(ch, '\t' | '\n' | '\r')) || code == 0xFFFE || code == 0xFFFF
    }) {
        Some(ch) => Err(Error::NotXmlCharacter(ch)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Piece, TextMap, replaced, text_of, written_text, written_value};
    use crate::Error;

    fn apply(
        pieces: &[Piece],
        source: &str,
        range: std::ops::Range<usize>,
        text: &str,
    ) -> Vec<Piece> {
        let current = text_of(pieces, source);
        let out = replaced(pieces, &current, &range, text).unwrap();
        let mut expected = current;
        expected.replace_range(range, text);
        assert_eq!(text_of(&out, source), expected);
        out
    }

    #[test]
    fn replaces_ranges_and_keeps_the_rest_as_source_pieces() {
        let source = "A & B";
        let pieces = vec![Piece::Source(0..5)];
        let pieces = apply(&pieces, source, 2..3, "and");
        assert_eq!(
            pieces,
            [
                Piece::Source(0..2),
                Piece::New(Arc::from("and")),
                Piece::Source(3..5)
            ]
        );
        let pieces = apply(&pieces, source, 2..5, "&");
        assert_eq!(
            pieces,
            [
                Piece::Source(0..2),
                Piece::New(Arc::from("&")),
                Piece::Source(3..5)
            ]
        );
        let pieces = apply(&pieces, source, 3..3, "&");
        assert_eq!(
            pieces,
            [
                Piece::Source(0..2),
                Piece::New(Arc::from("&&")),
                Piece::Source(3..5)
            ]
        );
        let pieces = apply(&pieces, source, 0..0, "x");
        let pieces = apply(&pieces, source, 0..text_of(&pieces, source).len(), "");
        assert_eq!(pieces, []);
        let pieces = apply(&pieces, source, 0..0, "é");
        assert_eq!(replaced(&pieces, "é", &(1..2), ""), Err(Error::OutOfRange));
        assert_eq!(replaced(&pieces, "é", &(0..3), ""), Err(Error::OutOfRange));
    }

    #[test]
    fn inserts_at_every_boundary_of_pieces() {
        let source = "abcdef";
        let mut pieces = vec![Piece::Source(0..6)];
        for at in [6, 3, 0, 4, 9] {
            pieces = apply(&pieces, source, at..at, "-");
        }
        assert_eq!(text_of(&pieces, source), "-abc--def--");
    }

    #[test]
    fn maps_references_cdata_and_line_ends() {
        let written = "a &amp;\r\nb&#x1F600;<![CDATA[<c>]]>\rd&#233;";
        let decoded = "a &\nb\u{1F600}<c>\nd\u{e9}";
        let map = TextMap::new(written.as_bytes(), decoded).unwrap();
        let total = decoded.len();
        let mut out = Vec::new();
        map.write(&(0..total), total, &mut out);
        assert_eq!(String::from_utf8(out).unwrap(), written);
        let mut out = Vec::new();
        let start = decoded.find('<').unwrap();
        map.write(&(start + 1..start + 2), total, &mut out);
        assert_eq!(String::from_utf8(out).unwrap(), "<![CDATA[c]]>");
        assert!(TextMap::new(b"a&amp;", "a&b").is_none());
        assert!(TextMap::new(b"a&bogus;", "a").is_none());
    }

    #[test]
    fn writes_text_and_values_that_read_back() {
        assert_eq!(written_text("a<&>\"\r"), "a&lt;&amp;&gt;&quot;&#13;");
        assert_eq!(written_value("a'b\"\t\n", '\''), "a&apos;b\"&#9;&#10;");
        assert_eq!(written_value("a'b\"", '"'), "a'b&quot;");
    }
}
