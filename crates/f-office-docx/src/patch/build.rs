//! The XML that the typed payloads write, made from the bytes of the elements next to it: a new
//! paragraph, the places in an element where new XML goes, and its text.

use std::ops::Range;

use f_office_xml::{Document, Error as XmlError, Fragment, Limits as XmlLimits, NodeId, escaped};

use super::PatchFault;
use super::styles::Styles;
use super::tree::Tree;
use crate::ns::{self, W};
use crate::text_source::is_other_story;

/// A new paragraph and the style that it names, if any.
pub(super) struct Built {
    /// The paragraph's XML.
    pub(super) xml: String,
    /// The ID of the style of its `w:pStyle`, if it has one.
    pub(super) style: Option<String>,
}

/// The new paragraph of a picture next to `node`, a paragraph when `paragraph` holds, else a
/// table, with the style that follows the paragraph's style, as Word's Enter gives it, and one
/// run whose content `content` makes with the prefix of WordprocessingML: no run when it is
/// empty.
pub(super) fn paragraph(
    main: &Tree<'_>,
    styles: &Styles,
    (node, paragraph): (NodeId, bool),
    content: &dyn Fn(&str) -> String,
) -> Result<Built, PatchFault> {
    let w = prefix(main.doc, node)?;
    let doc = main.doc;
    let properties = paragraph.then(|| doc.child(node, W, "pPr")).flatten();
    let own = properties
        .and_then(|ppr| doc.child(ppr, W, "pStyle"))
        .and_then(|style| doc.attribute(style, Some(W), "val"))
        .map(str::to_owned)
        .or_else(|| {
            paragraph
                .then(|| styles.default_paragraph().map(str::to_owned))
                .flatten()
        });
    let followed = own
        .as_deref()
        .and_then(|own| styles.next(own))
        .map(str::to_owned)
        .or_else(|| own.clone());
    let style = followed;
    let kept = paragraph && style == own;
    let written = style.filter(|id| Some(id.as_str()) != styles.default_paragraph());
    let reference = written
        .as_deref()
        .map(|id| format!(r#"<{w}:pStyle {w}:val="{}"/>"#, escaped(id)));
    let copied = properties.map(|ppr| {
        copy_children(main, ppr, &|child| {
            ["pStyle", "sectPr", "pPrChange"]
                .iter()
                .any(|local| doc.is(child, W, local))
        })
    });
    let inner = format!(
        "{}{}",
        reference.unwrap_or_default(),
        copied.unwrap_or_default()
    );
    let ppr = if inner.is_empty() {
        String::new()
    } else {
        format!("<{w}:pPr>{inner}</{w}:pPr>")
    };
    let inner = content(&w);
    let run = if inner.is_empty() {
        String::new()
    } else {
        let formatting = kept
            .then(|| first_run_properties(main, node))
            .flatten()
            .unwrap_or_default();
        format!("<{w}:r>{formatting}{inner}</{w}:r>")
    };
    Ok(Built {
        xml: format!("<{w}:p>{ppr}{run}</{w}:p>"),
        style: written,
    })
}

/// The content of a run with `text`: a `w:t` for each piece between tabs, and a `w:tab` for
/// each tab.
pub(super) fn run_text(w: &str, text: &str) -> String {
    text.split('\t')
        .map(|piece| {
            if piece.is_empty() {
                String::new()
            } else {
                text_element(w, piece)
            }
        })
        .collect::<Vec<String>>()
        .join(&format!("<{w}:tab/>"))
}

/// A `w:t` element with `text`, which keeps its white space at its ends.
pub(super) fn text_element(w: &str, text: &str) -> String {
    if text.is_empty() {
        return format!("<{w}:t/>");
    }
    let space = if text.starts_with(char::is_whitespace)
        || text.ends_with(char::is_whitespace)
        || text.contains('\t')
    {
        r#" xml:space="preserve""#
    } else {
        ""
    };
    format!("<{w}:t{space}>{}</{w}:t>", escaped(text))
}

/// The bytes of the run properties of the first run of the paragraph `node`, if it has them.
pub(super) fn first_run_properties(main: &Tree<'_>, node: NodeId) -> Option<String> {
    let doc = main.doc;
    let mut stack = vec![node];
    while let Some(current) = stack.pop() {
        if doc.is(current, W, "r") {
            return doc
                .child(current, W, "rPr")
                .map(|rpr| main.text(main.span(rpr)));
        }
        if current != node && is_other_story(doc, current) {
            continue;
        }
        let children: Vec<NodeId> = doc.child_elements(current).collect();
        stack.extend(children.into_iter().rev());
    }
    None
}

/// The bytes of the child nodes of `node` as written, without the child elements for which
/// `skip` holds.
pub(super) fn copy_children(
    main: &Tree<'_>,
    node: NodeId,
    skip: &dyn Fn(NodeId) -> bool,
) -> String {
    let doc = main.doc;
    doc.children(node)
        .iter()
        .filter(|&&child| doc.element(child).is_none() || !skip(child))
        .map(|&child| main.text(main.span(child)))
        .collect()
}

/// The prefix of the WordprocessingML element `node`, which the new elements next to it or in
/// it take.
pub(super) fn prefix(doc: &Document, node: NodeId) -> Result<String, PatchFault> {
    doc.element(node)
        .and_then(|element| element.name.prefix.map(str::to_owned))
        .ok_or(PatchFault::NoPrefix)
}

/// Checks that `xml` parses as the content of the parent of `node`.
pub(super) fn check_fragment(main: &Tree<'_>, node: NodeId, xml: &str) -> Result<(), PatchFault> {
    parses_in(main, main.parent(node), xml)
}

/// Checks that `xml` parses as the content of `node`.
pub(super) fn check_content(main: &Tree<'_>, node: NodeId, xml: &str) -> Result<(), PatchFault> {
    parses_in(main, Some(node), xml)
}

/// Checks that `xml` parses with the namespaces in scope at `scope`.
fn parses_in(main: &Tree<'_>, scope: Option<NodeId>, xml: &str) -> Result<(), PatchFault> {
    let scope = scope.map_or_else(Vec::new, |node| main.doc.namespaces_in_scope(node));
    fragment(xml, &scope, &XmlLimits::default())
        .map(drop)
        .map_err(PatchFault::NewXml)
}

/// Parses `xml` as content at which the namespace declarations `in_scope` are in scope, with
/// each Strict namespace read as its Transitional twin, as the engine reads each part: Word
/// reads the two spellings alike in a document of either form.
pub(super) fn fragment(
    xml: &str,
    in_scope: &[(String, String)],
    limits: &XmlLimits,
) -> Result<Fragment, XmlError> {
    Document::parse_fragment_with_aliases(xml.as_bytes(), in_scope, ns::STRICT_ALIASES, limits)
}

/// Whether `node` holds the reference of a footnote or an endnote.
pub(super) fn holds_note_reference(doc: &Document, node: NodeId) -> bool {
    let mut stack = vec![node];
    while let Some(current) = stack.pop() {
        if doc.is(current, W, "footnoteReference") || doc.is(current, W, "endnoteReference") {
            return true;
        }
        stack.extend(doc.child_elements(current));
    }
    false
}

/// The splice that puts `xml` first in the content of the paragraph `node`, after its
/// properties: after its `w:pPr`, after its start tag, or in place of an empty element, which
/// becomes a start tag and an end tag around it.
pub(super) fn insert_after_properties(
    main: &Tree<'_>,
    node: NodeId,
    xml: &str,
) -> (Range<usize>, String) {
    let span = main.span(node);
    if let Some(wrapped) = wrap_empty(main.bytes, &span, xml) {
        return (span, wrapped);
    }
    let point = main.doc.child(node, W, "pPr").map_or_else(
        || start_tag_end(main.bytes, span.start),
        |ppr| main.span(ppr).end,
    );
    (point..point, xml.to_owned())
}

/// The splice that puts `xml` last in the content of the element whose span in `bytes` is
/// `span`: before its end tag, or in place of an empty element, which becomes a start tag and
/// an end tag around it.
pub(super) fn insert_last(bytes: &[u8], span: Range<usize>, xml: &str) -> (Range<usize>, String) {
    if let Some(wrapped) = wrap_empty(bytes, &span, xml) {
        return (span, wrapped);
    }
    let end = end_tag_start(bytes, &span);
    (end..end, xml.to_owned())
}

/// The content of the element whose span in `bytes` is `span`, after its child `after` when it
/// has one: from the end of that child, or of the start tag, to the start of the end tag; none
/// for an empty element, which has no end tag.
pub(super) fn content_after(
    bytes: &[u8],
    span: &Range<usize>,
    after: Option<Range<usize>>,
) -> Option<Range<usize>> {
    let open = start_tag_end(bytes, span.start);
    if open == span.end {
        return None;
    }
    let start = after.map_or(open, |child| child.end);
    Some(start..end_tag_start(bytes, span))
}

/// An empty element (`<w:p/>`) whose span in `bytes` is `span`, written again as a start tag
/// and an end tag around `xml`; none for an element with an end tag.
pub(super) fn wrap_empty(bytes: &[u8], span: &Range<usize>, xml: &str) -> Option<String> {
    let end = start_tag_end(bytes, span.start);
    if end != span.end || bytes.get(end.saturating_sub(2)) != Some(&b'/') {
        return None;
    }
    let open = String::from_utf8_lossy(bytes.get(span.start..end - 2)?).into_owned();
    let name = open
        .trim_start_matches('<')
        .split(|c: char| c.is_whitespace())
        .next()
        .unwrap_or_default()
        .to_owned();
    Some(format!("{}>{xml}</{name}>", open.trim_end()))
}

/// The index of the `<` that starts the end tag of the element whose span in `bytes` is
/// `span`, which has one: the last `</` of the span, since no text holds a bare `<`.
pub(super) fn end_tag_start(bytes: &[u8], span: &Range<usize>) -> usize {
    bytes
        .get(span.clone())
        .and_then(|element| element.windows(2).rposition(|pair| pair == b"</"))
        .map_or(span.end, |at| span.start + at)
}

/// The index after the `>` that ends the start tag at `start`, outside quoted attribute
/// values.
pub(super) fn start_tag_end(bytes: &[u8], start: usize) -> usize {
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
