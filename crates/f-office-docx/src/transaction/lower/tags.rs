//! The tags of an element as its bytes write them: where its start tag ends and its end tag
//! starts, the two tags themselves, and the element with its name changed, each byte between
//! them as written.

use std::ops::Range;

/// The index of the `<` that starts the end tag of the element whose span in `bytes` is
/// `span`, which has one: the last `</` of the span, since no text holds a bare `<`.
pub(crate) fn end_tag_start(bytes: &[u8], span: &Range<usize>) -> usize {
    bytes
        .get(span.clone())
        .and_then(|element| element.windows(2).rposition(|pair| pair == b"</"))
        .map_or(span.end, |at| span.start + at)
}

/// The index after the `>` that ends the start tag at `start`, outside quoted attribute
/// values.
pub(crate) fn start_tag_end(bytes: &[u8], start: usize) -> usize {
    let mut quote = None;
    for (index, &byte) in bytes.iter().enumerate().skip(start) {
        match (quote, byte) {
            (None, b'"' | b'\'') => quote = Some(byte),
            (Some(open), _) if byte == open => quote = None,
            (None, b'>') => return index + 1,
            _ => {}
        }
    }
    bytes.len()
}

/// The start tag and the end tag of the element whose span in `bytes` is `span`, as written;
/// for an empty element written as one tag, that tag as a start tag and an end tag of its name,
/// or of `w:local` when the tag gives none.
pub(crate) fn open_and_close_tags(
    bytes: &[u8],
    span: &Range<usize>,
    w: &str,
    local: &str,
) -> (String, String) {
    let open_end = start_tag_end(bytes, span.start);
    if open_end == span.end && bytes.get(open_end.saturating_sub(2)) == Some(&b'/') {
        let open_no_slash = slice_str(bytes, span.start..open_end.saturating_sub(2)).trim_end();
        let name = open_no_slash
            .trim_start_matches('<')
            .split(|c: char| c.is_whitespace())
            .next()
            .filter(|s| !s.is_empty())
            .map_or_else(|| format!("{w}:{local}"), str::to_owned);
        return (format!("{open_no_slash}>"), format!("</{name}>"));
    }
    let open_tag = slice_str(bytes, span.start..open_end).to_owned();
    let close_start = end_tag_start(bytes, span);
    let close_tag = slice_str(bytes, close_start..span.end).to_owned();
    (open_tag, close_tag)
}

/// Renames an element's start and end tag local name from `from` to `to` while preserving its
/// namespace prefix, attributes, and inner bytes verbatim.
pub(crate) fn rename_element_tags(
    bytes: &[u8],
    span: &Range<usize>,
    from: &str,
    to: &str,
) -> String {
    let raw = slice_str(bytes, span.clone());
    let open_end = start_tag_end(bytes, span.start).saturating_sub(span.start);
    let open_part = raw.get(..open_end).unwrap_or_default();
    let rest = raw.get(open_end..).unwrap_or_default();
    let renamed_open = replace_tag_local(open_part, from, to);
    if rest.is_empty() {
        return renamed_open;
    }
    let close_start = end_tag_start(bytes, span).saturating_sub(span.start);
    let body = raw.get(open_end..close_start).unwrap_or_default();
    let close_part = raw.get(close_start..).unwrap_or_default();
    let renamed_close = replace_tag_local(close_part, from, to);
    format!("{renamed_open}{body}{renamed_close}")
}

/// Replaces the local name `from` with `to` in an opening or closing XML tag.
fn replace_tag_local(tag: &str, from: &str, to: &str) -> String {
    let prefix_len = if tag.starts_with("</") { 2 } else { 1 };
    let after = tag.get(prefix_len..).unwrap_or_default();
    let name_end = after
        .find(|c: char| c.is_whitespace() || matches!(c, '/' | '>'))
        .unwrap_or(after.len());
    let qname = after.get(..name_end).unwrap_or_default();
    let tail = after.get(name_end..).unwrap_or_default();
    let new_qname = match qname.split_once(':') {
        Some((pfx, local)) if local == from => format!("{pfx}:{to}"),
        None if qname == from => to.to_owned(),
        _ => qname.to_owned(),
    };
    let lead = tag.get(..prefix_len).unwrap_or("<");
    format!("{lead}{new_qname}{tail}")
}

/// The bytes of `range` of `bytes` as text; empty when they are no UTF-8 text.
pub(crate) fn slice_str(bytes: &[u8], range: Range<usize>) -> &str {
    bytes
        .get(range)
        .and_then(|s| std::str::from_utf8(s).ok())
        .unwrap_or_default()
}
