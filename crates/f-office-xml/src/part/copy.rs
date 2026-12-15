//! A copy of a node of a part at another place ([`XmlPart::copy_node`]), with all that it holds
//! or as an element without children, and the qualified name that an element of a namespace
//! takes at a place ([`XmlPart::qualified_name`]).

use super::write::{closed, push, tag_name};
use super::{NodeKey, XmlPart};
use crate::{Error, qualified};

impl XmlPart {
    /// Puts a copy of the node `node` at `index` among the children of the element `parent`,
    /// and gives the copy's key: with all that the node holds when `deep`, else, for an
    /// element, the element with its attributes and no children. The copy is written as the
    /// node's bytes in the current version; when a prefix that it uses binds another namespace
    /// at `parent` than at the node's place, or none, the copy carries a declaration of the
    /// prefix as the node had it, so that it means what the node means. Every node of the copy
    /// has a new key.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoSuchNode`] for a node outside an element of the current version or a
    /// `parent` that is no element of it, [`Error::OutOfRange`] for an index past the children,
    /// and [`Error::TooDeep`] or [`Error::TooManyNodes`] when the part would break its limits.
    pub fn copy_node(
        &mut self,
        node: NodeKey,
        deep: bool,
        parent: NodeKey,
        index: usize,
    ) -> Result<NodeKey, Error> {
        let old_parent = self
            .parent(node)
            .filter(|_| self.attached(node))
            .ok_or(Error::NoSuchNode)?;
        let mut markup = Vec::new();
        if deep {
            self.write_node(node, &mut markup);
        } else {
            self.write_shallow(node, &mut markup);
        }
        let carried = self.carried(node, old_parent, parent);
        let xml = String::from_utf8(markup).map_err(|_| Error::NotUtf8("UTF-8".to_owned()))?;
        let xml = with_declarations(&xml, &carried);
        let keys = self.replace_children(parent, index..index, &xml)?;
        keys.first().copied().ok_or(Error::NoSuchNode)
    }

    /// The qualified name with which an element of the namespace `namespace` and the local name
    /// `local` is written among the children of the element `at`: the local name for the
    /// default namespace, else the prefix that binds the namespace there; `None` when no prefix
    /// binds it there.
    #[must_use]
    pub fn qualified_name(&self, at: NodeKey, namespace: &str, local: &str) -> Option<String> {
        let mut seen: Vec<&str> = Vec::new();
        let mut element = Some(at);
        while let Some(key) = element {
            for (prefix, uri) in self.declarations(key) {
                if seen.contains(&prefix) {
                    continue;
                }
                seen.push(prefix);
                if self.shared.alias(uri) == namespace {
                    let prefix = (!prefix.is_empty()).then_some(prefix);
                    return Some(qualified(prefix, local));
                }
            }
            element = self.parent(key);
        }
        None
    }

    /// Writes the element `key` with its attributes and without its children, or the text
    /// node `key` with its text.
    fn write_shallow(&self, key: NodeKey, out: &mut Vec<u8>) {
        let Some(view) = self.view(key) else { return };
        if !view.is_element() {
            self.write_node(key, out);
            return;
        }
        let source = view.source;
        let span = source.span(view.id);
        let tag_end = source.start_tag_end(view.id);
        let empty_tag = source.empty_tag(view.id);
        match view
            .element_edit()
            .filter(|edit| !edit.attributes.is_empty() || !edit.declarations.is_empty())
        {
            Some(edit) => super::write::write_start_tag(&view, edit, false, out),
            None => push(out, &closed(source.bytes(span.start..tag_end), false)),
        }
        if !empty_tag {
            push(out, format!("</{}>", tag_name(source, view.id)).as_bytes());
        }
    }
}

/// The markup `xml` of one node with the namespace declarations `declarations`, each a prefix
/// (`""` for the default namespace) and its URI, added to its start tag after its name.
fn with_declarations(xml: &str, declarations: &[(String, String)]) -> String {
    if declarations.is_empty() || !xml.starts_with('<') {
        return xml.to_owned();
    }
    let name_end = xml
        .char_indices()
        .skip(1)
        .find(|(_, ch)| ch.is_whitespace() || *ch == '/' || *ch == '>')
        .map_or(xml.len(), |(at, _)| at);
    let mut out = String::with_capacity(xml.len() + 64);
    out.push_str(&xml[..name_end]);
    for (prefix, uri) in declarations {
        let name = if prefix.is_empty() {
            "xmlns".to_owned()
        } else {
            format!("xmlns:{prefix}")
        };
        out.push(' ');
        out.push_str(&name);
        out.push_str("=\"");
        out.push_str(&crate::escaped(uri));
        out.push('"');
    }
    out.push_str(&xml[name_end..]);
    out
}
