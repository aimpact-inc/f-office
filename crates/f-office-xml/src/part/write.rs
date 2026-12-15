//! The bytes of a version of a part. A node that no edit changed, with all that it holds, is
//! written as its source's bytes; an element whose descendant changed keeps its tags as written;
//! an element with changed attributes or carried declarations keeps every byte of its start tag
//! but those of the changed attributes; and an edited text node keeps the bytes of its unchanged
//! pieces as written.

use std::ops::Range;

use super::names::source_has;
use super::text::{self, Piece, TextMap};
use super::{AttributeChange, Edit, ElementEdit, NodeKey, NodeView, Source, XmlPart};
use crate::{ArenaKind, NodeId, qualified};

impl XmlPart {
    /// The bytes of the current version of the part: the bytes as read for a version without
    /// edits.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let original = &self.shared.original;
        if !self.is_edited() {
            crate::work::written(original.bytes.len());
            return original.bytes.to_vec();
        }
        let mut out = Vec::with_capacity(original.bytes.len());
        let out = &mut out;
        let mut cursor = 0;
        for id in &original.document.top {
            let span = original.span(*id);
            push(out, original.bytes(cursor..span.start));
            self.write_node(original.key(*id), out);
            cursor = span.end;
        }
        push(out, original.bytes(cursor..original.bytes.len()));
        std::mem::take(out)
    }

    /// The bytes of the node `key` in the current version, with all that it holds, as
    /// [`Self::to_bytes`] writes them; none for a key of no node. The declarations of the
    /// namespaces that its ancestors bind are not among them.
    #[must_use]
    pub fn node_bytes(&self, key: NodeKey) -> Vec<u8> {
        let mut out = Vec::new();
        self.write_node(key, &mut out);
        out
    }

    pub(super) fn write_node(&self, key: NodeKey, out: &mut Vec<u8>) {
        let Some(view) = self.view(key) else { return };
        if !view.changed {
            push(out, view.source.bytes(view.source.span(view.id)));
            return;
        }
        match view.edit {
            Edit::Text(pieces) => write_text(view.source, view.id, pieces, out),
            Edit::None | Edit::Element(_) => self.write_element(key, &view, out),
        }
    }

    fn write_element(&self, key: NodeKey, view: &NodeView<'_>, out: &mut Vec<u8>) {
        let source = view.source;
        let span = source.span(view.id);
        let tag_end = source.start_tag_end(view.id);
        let empty_tag = source.empty_tag(view.id);
        let open = !empty_tag || self.child_count(key) > 0;
        let edit = view.element_edit();
        match edit.filter(|edit| !edit.attributes.is_empty() || !edit.declarations.is_empty()) {
            Some(edit) => write_start_tag(view, edit, open, out),
            None => push(
                out,
                &closed(source.bytes(span.start..tag_end), empty_tag && open),
            ),
        }
        if !open {
            return;
        }
        if edit.is_some_and(|edit| edit.children.is_some()) {
            for child in self.children(key) {
                self.write_node(child, out);
            }
        } else {
            self.write_source_content(source, view.id, out);
        }
        if empty_tag {
            push(out, format!("</{}>", tag_name(source, view.id)).as_bytes());
        } else {
            push(out, source.bytes(end_tag_start(source, view.id)..span.end));
        }
    }

    /// The content of the element `id` of `source` with its source's children, each written as
    /// its node stands, and every byte between them as written.
    fn write_source_content(&self, source: &Source, id: NodeId, out: &mut Vec<u8>) {
        let mut cursor = source.start_tag_end(id);
        for child in source.document.children(id) {
            let span = source.span(*child);
            push(out, source.bytes(cursor..span.start));
            self.write_node(source.key(*child), out);
            cursor = span.end;
        }
        push(out, source.bytes(cursor..end_tag_start(source, id)));
    }
}

/// Appends `bytes` to `out`. A carriage return at the end of `out` is text, as every tag ends
/// with `>`, and it is a line end that the reader would join to a line feed at the start of
/// `bytes`, which an edit put after it: it is written as a reference to the line feed that it
/// reads as.
pub(super) fn push(out: &mut Vec<u8>, bytes: &[u8]) {
    crate::work::written(bytes.len());
    if out.last() == Some(&b'\r') && bytes.first() == Some(&b'\n') {
        out.pop();
        out.extend_from_slice(b"&#10;");
    }
    out.extend_from_slice(bytes);
}

/// The start tag `tag` as written, or with its `/>` written as `>` when `open`.
pub(super) fn closed(tag: &[u8], open: bool) -> Vec<u8> {
    match tag.strip_suffix(b"/>").filter(|_| open) {
        Some(head) => [head, b">"].concat(),
        None => tag.to_vec(),
    }
}

/// Where the end tag of the element `id` starts: at the last `<` of its span, as no end tag
/// holds one; the end of the span for an empty-element tag.
fn end_tag_start(source: &Source, id: NodeId) -> usize {
    let span = source.span(id);
    let tag_end = source.start_tag_end(id);
    source
        .bytes(tag_end..span.end)
        .iter()
        .rposition(|byte| *byte == b'<')
        .map_or(span.end, |at| tag_end + at)
}

/// The qualified name of the element `id` of `source`.
pub(super) fn tag_name(source: &Source, id: NodeId) -> String {
    source
        .document
        .element(id)
        .map_or_else(String::new, |element| {
            qualified(element.name.prefix, element.name.local)
        })
}

/// The start tag of an element with changed attributes or carried declarations: its bytes as
/// written, but a removed attribute left out with the space before it, a changed value written
/// in the place of the old one between the same quotation marks, and the added attributes and
/// carried declarations after the last attribute as written.
pub(super) fn write_start_tag(
    view: &NodeView<'_>,
    edit: &ElementEdit,
    open: bool,
    out: &mut Vec<u8>,
) {
    let source = view.source;
    let document = &source.document;
    let span = source.span(view.id);
    let tag_end = source.start_tag_end(view.id);
    let mut cursor = span.start;
    let mut insert_at = span.start + 1 + tag_name(source, view.id).len();
    let attrs = match document.nodes.get(view.id.0 as usize).map(|node| node.kind) {
        Some(ArenaKind::Element { attrs, .. }) => document.attrs.get(attrs.bounds()).unwrap_or(&[]),
        _ => &[],
    };
    for attribute in attrs {
        let Some(place) = attribute.place else {
            continue;
        };
        let value = place.value.start as usize..place.value.end as usize;
        insert_at = insert_at.max(value.end + 1);
        let name = attribute.view(&document.strings).name;
        let namespace = name.namespace.map(|id| document.namespace_uri(id));
        let Some(change) = edit
            .attributes
            .iter()
            .find(|change| change.is(namespace, name.local))
        else {
            continue;
        };
        cursor = splice_attribute(source, cursor, place.start as usize, &value, change, out);
    }
    push(out, source.bytes(cursor..insert_at.max(cursor)));
    for change in &edit.attributes {
        if let Some(value) = &change.value
            && !source_has(view, change.namespace.as_deref(), &change.local)
        {
            push_attribute(
                &qualified(change.prefix.as_deref(), &change.local),
                value,
                out,
            );
        }
    }
    for (prefix, uri) in &edit.declarations {
        let name = if prefix.is_empty() {
            "xmlns".to_owned()
        } else {
            format!("xmlns:{prefix}")
        };
        push_attribute(&name, uri, out);
    }
    push(
        out,
        &closed(
            source.bytes(insert_at.max(cursor)..tag_end),
            view.source.empty_tag(view.id) && open,
        ),
    );
}

/// Writes the bytes from `cursor` to the attribute at `start` whose value lies at `value`, with
/// the attribute's change, and gives where the bytes as written go on.
fn splice_attribute(
    source: &Source,
    cursor: usize,
    start: usize,
    value: &Range<usize>,
    change: &AttributeChange,
    out: &mut Vec<u8>,
) -> usize {
    match &change.value {
        None => {
            push(out, source.bytes(cursor..start));
            value.end + 1
        }
        Some(new) => {
            push(out, source.bytes(cursor..value.start));
            let quote = source
                .bytes(value.start - 1..value.start)
                .first()
                .map_or('"', |byte| char::from(*byte));
            push(out, text::written_value(new, quote).as_bytes());
            value.end
        }
    }
}

/// Writes ` name="value"`.
fn push_attribute(name: &str, value: &str, out: &mut Vec<u8>) {
    push(
        out,
        format!(" {name}=\"{}\"", text::written_value(value, '"')).as_bytes(),
    );
}

/// Writes the text node `id` of `source` with the pieces `pieces`: each source piece as its
/// bytes were written where the text node's bytes map to its text, and new text escaped.
fn write_text(source: &Source, id: NodeId, pieces: &[Piece], out: &mut Vec<u8>) {
    let decoded = source.document.text(id).unwrap_or_default();
    let map = TextMap::new(source.bytes(source.span(id)), decoded);
    for piece in pieces {
        match (piece, &map) {
            (Piece::New(new), _) => push(out, text::written_text(new).as_bytes()),
            (Piece::Source(range), Some(map)) => map.write(range, decoded.len(), out),
            (Piece::Source(range), None) => {
                push(
                    out,
                    text::written_text(decoded.get(range.clone()).unwrap_or_default()).as_bytes(),
                );
            }
        }
    }
}
