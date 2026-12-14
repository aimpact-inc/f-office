//! The walk of the schema layer over one XML part: from the root element down, each element
//! against its type, with markup compatibility applied on the way (ISO/IEC 29500-3). An element
//! or attribute of a namespace that a part declares ignorable, or of Word's own extensions, is
//! passed over; `mc:AlternateContent` counts as the content of its `mc:Fallback`, in its place.

use std::collections::HashMap;
use std::sync::OnceLock;

use f_office_xml::{Attribute, Document, NamespaceId, NodeId, NodeKind};

use crate::automaton::{ChildName, Leaf, Model, Most, Outcome, Run};
use crate::model::{Complex, ComplexId, Content, Decl, Ns, Process, SimpleId, TypeRef};
use crate::tables::{COMPLEX, ELEMENTS, NAMESPACES};
use crate::values;
use crate::{SchemaFinding, SchemaFindingKind};

/// The namespace of markup compatibility.
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

/// The namespace of WordprocessingML.
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// The elements of WordprocessingML that must hold a child beyond their properties although
/// their content models allow none, each its local name, the local names of its properties and
/// the local name of the child that it needs: the text of the specification requires a
/// block-level element in a table cell (ECMA-376 Part 1, 17.4.66), and Word does not open a
/// table row without a cell either.
const NOT_EMPTY: &[(&str, &[&str], &str)] =
    &[("tc", &["tcPr"], "p"), ("tr", &["tblPrEx", "trPr"], "tc")];

/// Maximum page width/height in twips accepted without silent clamping by Microsoft Word for
/// Windows (22 inches = 31,680 twips; 31,681 twips is clamped to 1584.00 pt).
const MAX_WORD_PAGE_TWIPS: u64 = 31_680;

/// Maximum nested `<w:tbl>` depth opened cleanly by Microsoft Word for Windows (depth 20 opens
/// cleanly; depth 32+ hangs past 90 s).
const MAX_WORD_TABLE_NESTING: usize = 20;

/// The namespace of the attributes of XML Schema's instances, such as `xsi:type`.
const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";

/// The start of the namespaces of Word's own extensions, such as
/// `http://schemas.microsoft.com/office/word/2010/wordml`, which the schemas do not define and
/// the check does not read.
const EXTENSIONS: &str = "http://schemas.microsoft.com/office/";

/// The most characters of a value that a message quotes.
const QUOTED_CHARACTERS: usize = 40;

/// The findings of the schema layer in the XML part `doc`, in the order of its elements: none
/// when the schemas do not declare the part's root element, such as for a part of Word's own
/// extensions.
#[must_use]
pub fn check(doc: &Document) -> Vec<SchemaFinding> {
    let Ok(root) = doc.root() else {
        return Vec::new();
    };
    let mut walk = Walk {
        doc,
        root,
        findings: Vec::new(),
        known: HashMap::new(),
        stack: Vec::new(),
        table_depth: 0,
    };
    walk.scan_illegal_xml_chars(root);
    let outer = Scope::default();
    let own = walk.own_scope(root, &outer);
    let scope = own.as_ref().unwrap_or(&outer);
    if let Some(decl) = walk.name(root, scope).and_then(global) {
        walk.element(root, decl.ty, scope);
    }
    walk.findings
}

/// The compiled model of the complex type `id`, if it has element content: compiled on its
/// first use and kept.
fn model(id: ComplexId) -> Option<&'static Model> {
    static MODELS: OnceLock<Vec<OnceLock<Option<Model>>>> = OnceLock::new();
    let models = MODELS.get_or_init(|| COMPLEX.iter().map(|_| OnceLock::new()).collect());
    let slot = models.get(usize::from(id))?;
    slot.get_or_init(|| match &COMPLEX.get(usize::from(id))?.content {
        Content::Elements(term) | Content::Mixed(term) => Some(Model::compile(term)),
        Content::Empty | Content::Text(_) => None,
    })
    .as_ref()
}

/// The global declaration of the element `name`.
fn global(name: ChildName<'_>) -> Option<&'static Decl> {
    let key = (name.ns?, name.local);
    let found = ELEMENTS.binary_search_by(|decl| (decl.ns, decl.local).cmp(&(Some(key.0), key.1)));
    found.ok().and_then(|index| ELEMENTS.get(index))
}

/// The usual qualified name of the name `local` of the namespace `ns`.
fn usual(ns: Option<Ns>, local: &str) -> String {
    match ns.and_then(|ns| NAMESPACES.get(usize::from(ns.0))) {
        Some(namespace) => format!("{}:{local}", namespace.prefix),
        None => local.to_owned(),
    }
}

/// The value `value` as a message quotes it: cut after [`QUOTED_CHARACTERS`] characters.
fn quoted(value: &str) -> String {
    if value.chars().count() <= QUOTED_CHARACTERS {
        return value.to_owned();
    }
    let cut: String = value.chars().take(QUOTED_CHARACTERS).collect();
    format!("{cut}…")
}

/// The namespaces that markup compatibility makes ignorable at an element.
#[derive(Clone, Debug, Default)]
struct Scope<'d> {
    /// The URIs of the ignorable namespaces.
    ignorable: Vec<&'d str>,
}

/// What a name's namespace makes of the element or attribute.
#[derive(Clone, Copy, Debug)]
enum Space<'d> {
    /// A namespace of the schemas.
    Known(Ns),
    /// No namespace.
    None,
    /// The namespace of markup compatibility.
    Compatibility,
    /// A namespace that the check passes over: ignorable, Word's own, or that of XML Schema's
    /// instances.
    Passed,
    /// Any other namespace.
    Unknown(&'d str),
}

/// What the walk reads among the children of an element, with `mc:AlternateContent` replaced
/// by the content of its `mc:Fallback`.
#[derive(Clone, Copy, Debug)]
enum Item<'d> {
    /// A child element, with the `mc:AlternateContent` and the `mc:Fallback` that it lies in.
    Element(NodeId, Option<(NodeId, NodeId)>),
    /// Text.
    Text(&'d str),
}

/// The walk over one part.
struct Walk<'d> {
    /// The part.
    doc: &'d Document,
    /// Its root element.
    root: NodeId,
    /// The findings so far.
    findings: Vec<SchemaFinding>,
    /// The place in the table of each namespace of the part, if it has one.
    known: HashMap<NamespaceId, Option<Ns>>,
    /// The elements from below the root down to the element that the walk reads.
    stack: Vec<NodeId>,
    /// Current nesting depth of `<w:tbl>` elements along `stack`.
    table_depth: usize,
}

/// Whether `ch` is forbidden by XML 1.0 (Section 2.2 `Char` production): control characters
/// `U+0000..=U+001F` other than TAB (`0x09`), LF (`0x0A`), and CR (`0x0D`).
const fn is_illegal_xml_control_char(ch: char) -> bool {
    let code = ch as u32;
    code < 0x20 && !matches!(ch, '\t' | '\n' | '\r')
}

impl<'d> Walk<'d> {
    /// Scans every element, attribute value, and text node under `node` for XML 1.0 illegal
    /// control characters (which Microsoft Word rejects with Text Recovery).
    fn scan_illegal_xml_chars(&mut self, node: NodeId) {
        if let Some(element) = self.doc.element(node) {
            for attr in &element.attributes {
                if let Some(bad) = attr.value.chars().find(|&c| is_illegal_xml_control_char(c)) {
                    self.finding(
                        &[],
                        SchemaFindingKind::ValueInvalid,
                        "xml:control-char".to_owned(),
                        format!(
                            "attribute `{}` contains illegal XML 1.0 control character U+{:04X}, \
                             which Microsoft Word rejects with Text Recovery: remove it",
                            attr.name.local, bad as u32
                        ),
                    );
                }
            }
        }
        for &child in self.doc.children(node) {
            match self.doc.kind(child) {
                Some(NodeKind::Text(t)) => {
                    if let Some(bad) = t.chars().find(|&c| is_illegal_xml_control_char(c)) {
                        self.finding(
                            &[],
                            SchemaFindingKind::ValueInvalid,
                            "xml:control-char".to_owned(),
                            format!(
                                "text contains illegal XML 1.0 control character U+{:04X}, \
                                 which Microsoft Word rejects with Text Recovery: remove it",
                                bad as u32
                            ),
                        );
                    }
                }
                Some(NodeKind::Element(_)) => {
                    self.stack.push(child);
                    self.scan_illegal_xml_chars(child);
                    self.stack.pop();
                }
                _ => {}
            }
        }
    }

    /// Checks Word-for-Windows page-size bounds (`w:pgSz/@w:w` and `@w:h` <= 31,680 twips = 22 in).
    fn check_page_size_bounds(&mut self, node: NodeId) {
        if !self.doc.is(node, W, "pgSz") {
            return;
        }
        for attr in ["w", "h"] {
            let Some(raw) = self.doc.attribute(node, Some(W), attr) else {
                continue;
            };
            let Ok(twips) = raw.trim().parse::<u64>() else {
                continue;
            };
            if twips > MAX_WORD_PAGE_TWIPS {
                self.finding(
                    &[],
                    SchemaFindingKind::ValueInvalid,
                    format!("w:pgSz/@w:{attr}"),
                    format!(
                        "`w:pgSz/@w:{attr}` is {twips} twips, above Microsoft Word's \
                         {MAX_WORD_PAGE_TWIPS}-twip (22 in) ceiling: clamp it to at most \
                         {MAX_WORD_PAGE_TWIPS}"
                    ),
                );
            }
        }
    }

    /// Reads the element `node` as of the type `ty`.
    fn element(&mut self, node: NodeId, ty: TypeRef, scope: &Scope<'d>) {
        self.check_page_size_bounds(node);
        let is_table = self.doc.is(node, W, "tbl");
        if is_table {
            self.table_depth += 1;
            if self.table_depth == MAX_WORD_TABLE_NESTING + 1 {
                self.finding(
                    &[],
                    SchemaFindingKind::ChildUnexpected,
                    "w:tbl/nesting".to_owned(),
                    format!(
                        "nested `w:tbl` depth exceeds Microsoft Word's safe ceiling of \
                         {MAX_WORD_TABLE_NESTING} levels (deeper nesting hangs Word): flatten \
                         nested tables"
                    ),
                );
            }
        }
        match ty {
            TypeRef::Unchecked => {}
            TypeRef::Simple(id) => {
                self.attributes(node, None, scope);
                self.no_elements(node, Some(id), scope);
            }
            TypeRef::Complex(id) => {
                if let Some(complex) = COMPLEX.get(usize::from(id)) {
                    self.attributes(node, Some(complex), scope);
                    match &complex.content {
                        Content::Empty => self.no_elements(node, None, scope),
                        Content::Text(text) => self.no_elements(node, Some(*text), scope),
                        Content::Elements(_) => self.children(node, id, false, scope),
                        Content::Mixed(_) => self.children(node, id, true, scope),
                    }
                }
            }
        }
        if is_table {
            self.table_depth = self.table_depth.saturating_sub(1);
        }
    }

    /// The place in the table of the namespace `id`, if it has one.
    fn known(&mut self, id: NamespaceId) -> Option<Ns> {
        let doc = self.doc;
        *self.known.entry(id).or_insert_with(|| {
            let uri = doc.namespace_uri(id);
            let index = NAMESPACES
                .iter()
                .position(|namespace| namespace.uri == uri)?;
            u8::try_from(index).ok().map(Ns)
        })
    }

    /// What the namespace `namespace` of a name makes of it in `scope`.
    fn space(&mut self, namespace: Option<NamespaceId>, scope: &Scope<'d>) -> Space<'d> {
        let Some(id) = namespace else {
            return Space::None;
        };
        if let Some(ns) = self.known(id) {
            return Space::Known(ns);
        }
        let uri = self.doc.namespace_uri(id);
        if uri == MC {
            Space::Compatibility
        } else if uri == XSI || uri.starts_with(EXTENSIONS) || scope.ignorable.contains(&uri) {
            Space::Passed
        } else {
            Space::Unknown(uri)
        }
    }

    /// The name of the element `node` for a content model, when its namespace is one of the
    /// schemas or none.
    fn name(&mut self, node: NodeId, scope: &Scope<'d>) -> Option<ChildName<'d>> {
        let element = self.doc.element(node)?;
        let uri = element
            .name
            .namespace
            .map_or("", |id| self.doc.namespace_uri(id));
        let ns = match self.space(element.name.namespace, scope) {
            Space::Known(ns) => Some(ns),
            Space::None => None,
            Space::Compatibility | Space::Passed | Space::Unknown(_) => return None,
        };
        Some(ChildName {
            ns,
            uri,
            local: element.name.local,
        })
    }

    /// The name of the element `node` when the walk passes over its namespace: ignorable,
    /// Word's own, or that of XML Schema's instances. Such an element fills the place of a
    /// wildcard where the content model has one, and is passed over otherwise.
    fn passed(&mut self, node: NodeId, scope: &Scope<'d>) -> Option<ChildName<'d>> {
        let element = self.doc.element(node)?;
        let namespace = element.name.namespace?;
        matches!(self.space(Some(namespace), scope), Space::Passed).then(|| ChildName {
            ns: None,
            uri: self.doc.namespace_uri(namespace),
            local: element.name.local,
        })
    }

    /// The scope of the element `node` in `outer`, when its `mc:Ignorable` adds namespaces;
    /// none when it is `outer`.
    fn own_scope(&self, node: NodeId, outer: &Scope<'d>) -> Option<Scope<'d>> {
        let list = self.doc.attribute(node, Some(MC), "Ignorable")?;
        let mut scope = outer.clone();
        for prefix in list.split_whitespace() {
            if let Some(uri) = self.doc.prefix_namespace(node, prefix) {
                scope.ignorable.push(uri);
            }
        }
        Some(scope)
    }

    /// The name of the element `node` as the part writes it.
    fn written(&self, node: NodeId) -> String {
        self.doc
            .element(node)
            .map_or_else(String::new, |element| match element.name.prefix {
                Some(prefix) => format!("{prefix}:{}", element.name.local),
                None => element.name.local.to_owned(),
            })
    }

    /// The name of the element `node` in the usual prefix of its namespace.
    fn usual_name(&mut self, node: NodeId) -> String {
        let Some(element) = self.doc.element(node) else {
            return String::new();
        };
        match element.name.namespace.and_then(|id| self.known(id)) {
            Some(ns) => usual(Some(ns), element.name.local),
            None => self.written(node),
        }
    }

    /// The path of the element at the end of the walk's elements and `more`, from the root
    /// element.
    fn path(&self, more: &[NodeId]) -> String {
        let mut parent = self.root;
        let mut steps = vec![self.written(self.root)];
        for &node in self.stack.iter().chain(more) {
            steps.push(self.step(parent, node));
            parent = node;
        }
        steps.join("/")
    }

    /// The step of the child `node` of `parent`: its name as written, with its place among the
    /// children of its name when it shares the name.
    fn step(&self, parent: NodeId, node: NodeId) -> String {
        let key = |id: NodeId| {
            self.doc
                .element(id)
                .map(|e| (e.name.namespace, e.name.local))
        };
        let mine = key(node);
        let siblings: Vec<NodeId> = (self.doc.child_elements(parent))
            .filter(|&id| key(id) == mine)
            .collect();
        let text = self.written(node);
        match siblings.iter().position(|&id| id == node) {
            Some(place) if siblings.len() > 1 => format!("{text}[{}]", place + 1),
            _ => text,
        }
    }

    /// Adds the finding of `kind` about `subject` at the element of `more`, with `message`.
    fn finding(
        &mut self,
        more: &[NodeId],
        kind: SchemaFindingKind,
        subject: String,
        message: String,
    ) {
        let path = self.path(more);
        self.findings.push(SchemaFinding {
            path,
            kind,
            subject,
            message,
        });
    }

    /// The items among the children of `node`.
    fn items(&mut self, node: NodeId) -> Vec<Item<'d>> {
        let mut items = Vec::new();
        for &child in self.doc.children(node) {
            match self.doc.kind(child) {
                Some(NodeKind::Text(text)) => items.push(Item::Text(text)),
                Some(NodeKind::Element(_)) if self.doc.is(child, MC, "AlternateContent") => {
                    self.alternate_content(child, None, &mut items);
                }
                Some(NodeKind::Element(_)) => items.push(Item::Element(child, None)),
                _ => {}
            }
        }
        items
    }

    /// Adds the items of the `mc:Fallback` of the `mc:AlternateContent` `node` to `items`, the
    /// fallback of an outer one being `outer`, with a finding when it lacks its form.
    fn alternate_content(
        &mut self,
        node: NodeId,
        outer: Option<(NodeId, NodeId)>,
        items: &mut Vec<Item<'d>>,
    ) {
        let route = outer.map_or_else(Vec::new, |(ac, fallback)| vec![ac, fallback]);
        self.alternate_form(node, &route);
        let Some(fallback) = self.doc.child(node, MC, "Fallback") else {
            return;
        };
        let place = outer.or(Some((node, fallback)));
        for &child in self.doc.children(fallback) {
            match self.doc.kind(child) {
                Some(NodeKind::Text(text)) => items.push(Item::Text(text)),
                Some(NodeKind::Element(_)) if self.doc.is(child, MC, "AlternateContent") => {
                    self.alternate_content(child, place, items);
                }
                Some(NodeKind::Element(_)) => items.push(Item::Element(child, place)),
                _ => {}
            }
        }
    }

    /// Adds a finding when the `mc:AlternateContent` `node`, at the end of `route`, does not
    /// hold one or more `mc:Choice`, each with `Requires`, then at most one `mc:Fallback`.
    fn alternate_form(&mut self, node: NodeId, route: &[NodeId]) {
        let mut choices = 0;
        let mut fallback = false;
        let mut fits = true;
        for child in self.doc.child_elements(node) {
            if self.doc.is(child, MC, "Choice") && !fallback {
                choices += 1;
                fits &= self.doc.attribute(child, None, "Requires").is_some();
                self.declared_prefixes(child, "Requires", &[route, &[node, child]].concat());
            } else if self.doc.is(child, MC, "Fallback") && choices > 0 && !fallback {
                fallback = true;
            } else {
                fits = false;
            }
        }
        if !fits || choices == 0 {
            let message = "`mc:AlternateContent` must hold one or more `mc:Choice`, each with \
                           `Requires`, and then at most one `mc:Fallback`: write it in that form";
            let more = [route, &[node]].concat();
            self.finding(
                &more,
                SchemaFindingKind::AlternateContent,
                "mc:AlternateContent".to_owned(),
                message.to_owned(),
            );
        }
    }

    /// Adds a finding for each prefix of the attribute `attribute` of the element `node`, at
    /// the end of the walk's elements and `more`, that no declaration binds.
    fn declared_prefixes(&mut self, node: NodeId, attribute: &str, more: &[NodeId]) {
        let Some(list) = self
            .doc
            .attribute(node, None, attribute)
            .or_else(|| self.doc.attribute(node, Some(MC), attribute))
        else {
            return;
        };
        for item in list.split_whitespace() {
            let prefix = item.split_once(':').map_or(item, |(prefix, _)| prefix);
            if self.doc.prefix_namespace(node, prefix).is_none() {
                let message = format!(
                    "`{attribute}` names the prefix `{prefix}`, which no namespace declaration \
                     binds: declare the prefix, or take it out of the list"
                );
                self.finding(
                    more,
                    SchemaFindingKind::PrefixUndeclared,
                    format!("mc:{attribute}"),
                    message,
                );
            }
        }
    }

    /// Reads the attributes of the element `node` against the declarations of `complex`, none
    /// for an element of a simple type.
    fn attributes(&mut self, node: NodeId, complex: Option<&'static Complex>, scope: &Scope<'d>) {
        let Some(element) = self.doc.element(node) else {
            return;
        };
        for attribute in element.attributes {
            let name = attribute.name;
            if name.prefix == Some("xmlns") || (name.prefix.is_none() && name.local == "xmlns") {
                continue;
            }
            match self.space(name.namespace, scope) {
                Space::Compatibility => self.compatibility_attribute(node, attribute),
                Space::Passed => {}
                Space::Unknown(uri) => self.unknown_namespace_attribute(node, attribute, uri),
                Space::Known(ns) => self.declared_attribute(node, complex, Some(ns), attribute),
                Space::None => self.declared_attribute(node, complex, None, attribute),
            }
        }
        if let Some(complex) = complex {
            self.required_attributes(node, complex);
        }
    }

    /// Reads the markup compatibility attribute `attribute` of the element `node`.
    fn compatibility_attribute(&mut self, node: NodeId, attribute: Attribute<'d>) {
        match attribute.name.local {
            "Ignorable" | "ProcessContent" | "PreserveElements" | "PreserveAttributes" => {
                self.declared_prefixes(node, attribute.name.local, &[]);
            }
            "MustUnderstand" => {
                self.declared_prefixes(node, "MustUnderstand", &[]);
                self.understood(node, attribute.value);
            }
            _ => {
                let element = self.written(node);
                let subject = format!("{}/@mc:{}", self.usual_name(node), attribute.name.local);
                let message = format!(
                    "`{element}` has no attribute `{}`: remove it",
                    attribute_written(attribute)
                );
                self.finding(&[], SchemaFindingKind::AttributeUnknown, subject, message);
            }
        }
    }

    /// Adds a finding for each namespace of the list `list` of `mc:MustUnderstand` of the
    /// element `node` that the check does not understand.
    fn understood(&mut self, node: NodeId, list: &str) {
        for prefix in list.split_whitespace() {
            let Some(uri) = self.doc.prefix_namespace(node, prefix) else {
                continue;
            };
            let known = NAMESPACES.iter().any(|namespace| namespace.uri == uri);
            if !known && !uri.starts_with(EXTENSIONS) {
                let message = format!(
                    "`mc:MustUnderstand` names the namespace `{uri}`, which is neither a namespace \
                     of the schemas nor one of Word's: take its prefix out of the list"
                );
                self.finding(
                    &[],
                    SchemaFindingKind::NamespaceUnknown,
                    uri.to_owned(),
                    message,
                );
            }
        }
    }

    /// Adds the finding of the attribute `attribute` of the element `node`, of the unknown
    /// namespace `uri`: an attribute that the element's type does not declare, whose subject
    /// names the namespace by its URI in braces, such as `w:p/@{urn:example}extra`.
    fn unknown_namespace_attribute(&mut self, node: NodeId, attribute: Attribute<'d>, uri: &str) {
        let subject = format!(
            "{}/@{{{uri}}}{}",
            self.usual_name(node),
            attribute.name.local
        );
        let message = format!(
            "`{}` has the attribute `{}` of the namespace `{uri}`, which is neither a namespace of \
             the schemas nor ignorable: remove it, or name its prefix in `mc:Ignorable`",
            self.written(node),
            attribute_written(attribute)
        );
        self.finding(&[], SchemaFindingKind::AttributeUnknown, subject, message);
    }

    /// Adds the finding of the element `what`, at the end of the walk's elements and `more`, of
    /// the unknown namespace `uri`.
    fn unknown_namespace(&mut self, more: &[NodeId], what: &str, uri: &str) {
        let message = format!(
            "`{what}` is of the namespace `{uri}`, which is neither a namespace of the schemas \
             nor ignorable: remove it, or name its prefix in `mc:Ignorable`"
        );
        self.finding(
            more,
            SchemaFindingKind::NamespaceUnknown,
            uri.to_owned(),
            message,
        );
    }

    /// Reads the attribute `attribute` of the namespace `ns` of the element `node` against the
    /// declarations of `complex`.
    fn declared_attribute(
        &mut self,
        node: NodeId,
        complex: Option<&'static Complex>,
        ns: Option<Ns>,
        attribute: Attribute<'d>,
    ) {
        let local = attribute.name.local;
        let decl = complex.and_then(|complex| {
            (complex.attributes.iter()).find(|decl| decl.ns == ns && decl.local == local)
        });
        let element = self.written(node);
        let subject = format!("{}/@{}", self.usual_name(node), usual(ns, local));
        let Some(decl) = decl else {
            let message = format!(
                "`{element}` has no attribute `{}`: remove it",
                attribute_written(attribute)
            );
            self.finding(&[], SchemaFindingKind::AttributeUnknown, subject, message);
            return;
        };
        if !values::allows(decl.ty, attribute.value) {
            let message = format!(
                "`{}` is not a value of `{}` of `{element}`, which takes {} (`{}`)",
                quoted(attribute.value),
                attribute_written(attribute),
                values::describe(decl.ty),
                values::name(decl.ty)
            );
            self.finding(&[], SchemaFindingKind::ValueInvalid, subject, message);
        }
    }

    /// Adds a finding for each attribute that `complex` requires and the element `node` lacks.
    fn required_attributes(&mut self, node: NodeId, complex: &'static Complex) {
        for decl in complex.attributes.iter().filter(|decl| decl.required) {
            let uri = decl
                .ns
                .and_then(|ns| NAMESPACES.get(usize::from(ns.0)))
                .map(|n| n.uri);
            if self.doc.attribute(node, uri, decl.local).is_none() {
                let name = usual(decl.ns, decl.local);
                let message = format!(
                    "`{}` needs the attribute `{name}`: add it",
                    self.written(node)
                );
                let subject = format!("{}/@{name}", self.usual_name(node));
                self.finding(&[], SchemaFindingKind::AttributeMissing, subject, message);
            }
        }
    }

    /// Reads the children of the element `node`, of a type with no element content: the text
    /// against the simple type `text`, or no text at all when none.
    fn no_elements(&mut self, node: NodeId, text: Option<SimpleId>, scope: &Scope<'d>) {
        let mut value = String::new();
        for item in self.items(node) {
            match item {
                Item::Text(part) => value.push_str(part),
                Item::Element(child, place) => {
                    if self.name(child, scope).is_some() {
                        self.unexpected(node, child, place);
                    } else {
                        self.not_read(child, place, scope);
                    }
                }
            }
        }
        match text {
            Some(id) if !values::allows(id, &value) => {
                let element = self.written(node);
                let message = format!(
                    "`{}` is not a value of the text of `{element}`, which takes {} (`{}`)",
                    quoted(&value),
                    values::describe(id),
                    values::name(id)
                );
                let subject = self.usual_name(node);
                self.finding(&[], SchemaFindingKind::ValueInvalid, subject, message);
            }
            None if !value.trim().is_empty() => self.text_unexpected(node),
            _ => {}
        }
    }

    /// Adds the finding of text in the element `node`, whose content does not allow it.
    fn text_unexpected(&mut self, node: NodeId) {
        let element = self.written(node);
        let message = format!(
            "`{element}` holds text, which its content does not allow: remove the text, or put \
             it in a child element that holds text"
        );
        let subject = self.usual_name(node);
        self.finding(&[], SchemaFindingKind::TextUnexpected, subject, message);
    }

    /// Adds the finding of a child element that the walk does not read for its namespace, if
    /// that namespace is unknown, or of an element of markup compatibility out of its place.
    fn not_read(&mut self, child: NodeId, place: Option<(NodeId, NodeId)>, scope: &Scope<'d>) {
        let Some(element) = self.doc.element(child) else {
            return;
        };
        let more = route(place, child);
        match self.space(element.name.namespace, scope) {
            Space::Unknown(uri) => self.unknown_namespace(&more, &self.written(child), uri),
            Space::Compatibility => {
                let name = self.written(child);
                let message = format!(
                    "`{name}` stands outside the `mc:AlternateContent` that it belongs in: put it \
                     in one, or remove it"
                );
                self.finding(
                    &more,
                    SchemaFindingKind::AlternateContent,
                    format!("mc:{}", element.name.local),
                    message,
                );
            }
            Space::Known(_) | Space::None | Space::Passed => {}
        }
    }

    /// Reads the children of the element `node` of the complex type `id`, by its model, with
    /// text between them when `mixed`.
    fn children(&mut self, node: NodeId, id: ComplexId, mixed: bool, scope: &Scope<'d>) {
        let Some(model) = model(id) else {
            return;
        };
        let mut run = model.run();
        let mut previous: Option<NodeId> = None;
        let mut text = false;
        for item in self.items(node) {
            let (child, place) = match item {
                Item::Text(part) => {
                    text |= !part.trim().is_empty();
                    continue;
                }
                Item::Element(child, place) => (child, place),
            };
            let Some(name) = self.name(child, scope) else {
                match self.passed(child, scope) {
                    Some(passed) => run.fill(passed),
                    None => self.foreign(node, (child, place), &mut run, scope),
                }
                continue;
            };
            match run.step(name) {
                Outcome::Fits(leaf) => {
                    self.descend(child, place, leaf, name, scope);
                    previous = Some(child);
                }
                Outcome::FitsAfter(missing, leaf) => {
                    self.missing(node, &missing, Some(child));
                    self.descend(child, place, leaf, name, scope);
                    previous = Some(child);
                }
                Outcome::Order => self.order(node, child, place, previous),
                Outcome::Repeated(most) => self.repeated(node, child, place, most),
                Outcome::Unexpected => self.unexpected(node, child, place),
            }
        }
        if text && !mixed {
            self.text_unexpected(node);
        }
        let missing = run.finish();
        if !missing.is_empty() {
            self.missing(node, &missing, None);
        }
        self.not_empty(node);
    }

    /// Adds the finding of the element `node` of [`NOT_EMPTY`] that holds no child element
    /// beyond its properties.
    fn not_empty(&mut self, node: NodeId) {
        let doc = self.doc;
        let Some(&(local, properties, needed)) =
            (NOT_EMPTY.iter()).find(|(local, ..)| doc.is(node, W, local))
        else {
            return;
        };
        let holds = doc.children(node).iter().any(|&child| {
            matches!(doc.kind(child), Some(NodeKind::Element(_)))
                && !properties.iter().any(|own| doc.is(child, W, own))
        });
        if !holds {
            let message = format!(
                "`{}` holds nothing but its properties, and Word does not open such a file: add \
                 a `w:{needed}`",
                self.written(node)
            );
            let subject = format!("w:{local}/w:{needed}");
            self.finding(&[], SchemaFindingKind::ChildMissing, subject, message);
        }
    }

    /// Reads the child `child`, in the fallback `place`, of the element `node`, whose name the
    /// walk does not read for its namespace: an element of an unknown namespace that a wildcard
    /// of the run `run` admits and reads laxly or not at all is content, such as an extension
    /// in DrawingML's `a:ext`; any other gets the finding of [`Self::not_read`].
    fn foreign(
        &mut self,
        node: NodeId,
        (child, place): (NodeId, Option<(NodeId, NodeId)>),
        run: &mut Run<'_>,
        scope: &Scope<'d>,
    ) {
        let doc = self.doc;
        let admitted = doc.element(child).and_then(|element| {
            let namespace = element.name.namespace?;
            if !matches!(self.space(Some(namespace), scope), Space::Unknown(_)) {
                return None;
            }
            let name = ChildName {
                ns: None,
                uri: doc.namespace_uri(namespace),
                local: element.name.local,
            };
            match run.step(name) {
                Outcome::Fits(Leaf::Any(wildcard)) => Some((wildcard, Vec::new())),
                Outcome::FitsAfter(missing, Leaf::Any(wildcard)) => Some((wildcard, missing)),
                _ => None,
            }
        });
        match admitted {
            Some((wildcard, missing)) if !matches!(wildcard.process, Process::Strict) => {
                if !missing.is_empty() {
                    self.missing(node, &missing, Some(child));
                }
            }
            _ => self.not_read(child, place, scope),
        }
    }

    /// Reads the child `child` of the name `name`, in the fallback `place`, by the leaf `leaf`
    /// that it fits.
    fn descend(
        &mut self,
        child: NodeId,
        place: Option<(NodeId, NodeId)>,
        leaf: Leaf,
        name: ChildName<'_>,
        scope: &Scope<'d>,
    ) {
        let ty = match leaf {
            Leaf::Element(decl) => decl.ty,
            Leaf::Any(wildcard) => match (wildcard.process, global(name)) {
                (Process::Skip, _) | (Process::Lax, None) => return,
                (Process::Strict | Process::Lax, Some(decl)) => decl.ty,
                (Process::Strict, None) => {
                    let parent = self.stack.last().copied().unwrap_or(self.root);
                    self.unexpected(parent, child, place);
                    return;
                }
            },
        };
        let more = route(place, child);
        let depth = self.stack.len();
        self.stack.extend(more);
        let own = self.own_scope(child, scope);
        self.element(child, ty, own.as_ref().unwrap_or(scope));
        self.stack.truncate(depth);
    }

    /// Adds the finding of the elements `missing` that the element `node` lacks before its
    /// child `before`, or at its end when none.
    fn missing(&mut self, node: NodeId, missing: &[Leaf], before: Option<NodeId>) {
        let names: Vec<String> = missing.iter().map(|leaf| leaf_name(*leaf)).collect();
        let element = self.written(node);
        let list = names
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", then ");
        let place = before.map_or_else(
            || "at its end".to_owned(),
            |child| format!("before `{}`", self.written(child)),
        );
        let message = format!("`{element}` needs {list} {place}: add it");
        let subject = format!(
            "{}/{}",
            self.usual_name(node),
            names.first().map_or("", String::as_str)
        );
        self.finding(&[], SchemaFindingKind::ChildMissing, subject, message);
    }

    /// Adds the finding of the child `child`, in the fallback `place`, that belongs before the
    /// earlier child `previous` of the element `node`.
    fn order(
        &mut self,
        node: NodeId,
        child: NodeId,
        place: Option<(NodeId, NodeId)>,
        previous: Option<NodeId>,
    ) {
        let name = self.written(child);
        let earlier = previous.map_or_else(
            || "an earlier child".to_owned(),
            |p| format!("`{}`", self.written(p)),
        );
        let message = format!(
            "`{name}` must come before {earlier} in `{}`: move it to its place in the order of \
             the schema",
            self.written(node)
        );
        let subject = format!("{}/{}", self.usual_name(node), self.usual_name(child));
        self.finding(
            &route(place, child),
            SchemaFindingKind::ChildOrder,
            subject,
            message,
        );
    }

    /// Adds the finding of the child `child`, in the fallback `place`, that occurs in the
    /// element `node` more often than `most`.
    fn repeated(
        &mut self,
        node: NodeId,
        child: NodeId,
        place: Option<(NodeId, NodeId)>,
        most: Most,
    ) {
        let times = match most {
            Most::Times(1) => "once".to_owned(),
            Most::Times(times) => format!("{times} times"),
            Most::Unbounded => "so often".to_owned(),
        };
        let message = format!(
            "`{}` allows `{}` at most {times}: remove the extra ones",
            self.written(node),
            self.written(child)
        );
        let subject = format!("{}/{}", self.usual_name(node), self.usual_name(child));
        self.finding(
            &route(place, child),
            SchemaFindingKind::ChildRepeated,
            subject,
            message,
        );
    }

    /// Adds the finding of the child `child`, in the fallback `place`, that the content of the
    /// element `node` does not allow.
    fn unexpected(&mut self, node: NodeId, child: NodeId, place: Option<(NodeId, NodeId)>) {
        let message = format!(
            "`{}` does not allow `{}`: remove it, or move it into an element that allows it",
            self.written(node),
            self.written(child)
        );
        let subject = format!("{}/{}", self.usual_name(node), self.usual_name(child));
        self.finding(
            &route(place, child),
            SchemaFindingKind::ChildUnexpected,
            subject,
            message,
        );
    }
}

/// The elements from a child of an element down to `child`: the `mc:AlternateContent` and the
/// `mc:Fallback` of `place`, then `child`.
fn route(place: Option<(NodeId, NodeId)>, child: NodeId) -> Vec<NodeId> {
    match place {
        Some((ac, fallback)) => vec![ac, fallback, child],
        None => vec![child],
    }
}

/// The usual name of the element or wildcard of `leaf`.
fn leaf_name(leaf: Leaf) -> String {
    match leaf {
        Leaf::Element(decl) => usual(decl.ns, decl.local),
        Leaf::Any(_) => "an element".to_owned(),
    }
}

/// The name of the attribute `attribute` as the part writes it.
fn attribute_written(attribute: Attribute<'_>) -> String {
    match attribute.name.prefix {
        Some(prefix) => format!("{prefix}:{}", attribute.name.local),
        None => attribute.name.local.to_owned(),
    }
}
