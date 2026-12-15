//! Property tests of the part on generated parts and sequences of edits, from fixed seeds. After
//! each edit, the written part reads back as the tree that the part gives, within its limits; a
//! failed edit changes nothing; an earlier version keeps its bytes; and the first edit of a text
//! node changes only that node's bytes.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use super::{NodeKey, XmlPart};
use crate::{Document, Error, Limits, NodeId, NodeKind};

/// A generator of numbers from a seed (`SplitMix64`).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, count: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(count.max(1)).unwrap()).unwrap()
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

const URIS: [&str; 4] = ["urn:a", "urn:b", "urn:c", "urn:d"];
const PREFIXES: [&str; 4] = ["p", "q", "w", "x"];
const LOCALS: [&str; 5] = ["e", "f", "r", "t", "val"];

/// Pieces of text as written, which read as XML text.
const WRITTEN_TEXT: [&str; 18] = [
    "a",
    "b c",
    "&amp;",
    "&lt;",
    "&gt;",
    "&quot;",
    "&apos;",
    "&#x1F600;",
    "&#233;",
    "e\u{301}",
    "\u{1F600}",
    "\r\n",
    "\r",
    "\n",
    "\t",
    "<![CDATA[x<y]]>",
    "<![CDATA[]]>",
    "\u{65e5}\u{672c}",
];

/// Pieces of new text, as the reader gives text.
const NEW_TEXT: [&str; 13] = [
    "a",
    "&",
    "<",
    ">",
    "\"",
    "'",
    "\u{1F600}",
    "e\u{301}",
    "\r",
    "\n",
    "\t",
    " ",
    "]]>",
];

/// Values of new attributes.
const VALUES: [&str; 6] = ["1", "a b", "x&y", "'q'", "\"d\"", "\t\n<"];

/// Writes generated XML.
struct Writer<'r> {
    rng: &'r mut Rng,
    /// The prefixes declared in scope, other than the default.
    scope: Vec<String>,
    nodes: usize,
}

impl Writer<'_> {
    fn text(&mut self) -> String {
        (0..=self.rng.below(3))
            .map(|_| *self.rng.pick(&WRITTEN_TEXT))
            .collect()
    }

    fn name(&mut self) -> String {
        let local = self.rng.pick(&LOCALS);
        match self
            .rng
            .chance(60)
            .then(|| self.scope.clone())
            .filter(|scope| !scope.is_empty())
        {
            Some(scope) => format!("{}:{local}", self.rng.pick(&scope)),
            None => (*local).to_owned(),
        }
    }

    fn declarations(&mut self) -> String {
        let mut out = String::new();
        for _ in 0..self.rng.below(3) {
            let prefix = *self.rng.pick(&PREFIXES);
            let uri = *self.rng.pick(&URIS);
            if out.contains(&format!("xmlns:{prefix}=")) {
                continue;
            }
            write!(out, " xmlns:{prefix}=\"{uri}\"").unwrap();
            if !self.scope.iter().any(|known| known == prefix) {
                self.scope.push(prefix.to_owned());
            }
        }
        if self.rng.chance(15) {
            write!(out, " xmlns=\"{}\"", self.rng.pick(&URIS)).unwrap();
        } else if self.rng.chance(5) {
            out.push_str(" xmlns=\"\"");
        }
        out
    }

    fn attributes(&mut self) -> String {
        let mut out = String::new();
        let mut used: Vec<String> = Vec::new();
        for _ in 0..self.rng.below(3) {
            let local = *self.rng.pick(&LOCALS);
            let name = match self
                .rng
                .chance(50)
                .then(|| self.scope.clone())
                .filter(|scope| !scope.is_empty())
            {
                Some(scope) => format!("{}:{local}", self.rng.pick(&scope)),
                None => local.to_owned(),
            };
            // Two prefixes of one namespace, or one name twice, would make the same attribute.
            if used
                .iter()
                .any(|known| known.rsplit(':').next() == Some(local))
            {
                continue;
            }
            used.push(name.clone());
            let quote = if self.rng.chance(30) { '\'' } else { '"' };
            write!(out, " {name}={quote}v&amp;{}{quote}", self.rng.below(9)).unwrap();
        }
        out
    }

    fn element(&mut self, depth: usize) -> String {
        self.nodes += 1;
        let mark = self.scope.len();
        let declarations = self.declarations();
        let name = self.name();
        let attributes = self.attributes();
        if depth == 0 || self.rng.chance(25) {
            self.scope.truncate(mark);
            return format!("<{name}{declarations}{attributes}/>");
        }
        let mut content = String::new();
        for _ in 0..self.rng.below(4) {
            content.push_str(&self.node(depth - 1));
        }
        self.scope.truncate(mark);
        format!("<{name}{declarations}{attributes}>{content}</{name}>")
    }

    fn node(&mut self, depth: usize) -> String {
        match self.rng.below(10) {
            0..=4 => self.element(depth),
            5..=8 => {
                self.nodes += 1;
                self.text()
            }
            _ => {
                self.nodes += 1;
                "<!--c-->".to_owned()
            }
        }
    }
}

/// A generated part.
fn generated(rng: &mut Rng) -> String {
    let mut writer = Writer {
        rng,
        scope: Vec::new(),
        nodes: 0,
    };
    let declarations = PREFIXES
        .iter()
        .take(2)
        .fold(String::new(), |mut out, prefix| {
            write!(out, " xmlns:{prefix}=\"{}\"", URIS[0]).unwrap();
            out
        });
    writer.scope = PREFIXES
        .iter()
        .take(2)
        .map(|prefix| (*prefix).to_owned())
        .collect();
    let mut content = String::new();
    for _ in 0..4 {
        content.push_str(&writer.node(4));
    }
    format!("<?xml version=\"1.0\"?>\r\n<p:root{declarations}>{content}</p:root>")
}

/// A tree as a reader sees it, to compare: elements with their namespace, local name and
/// attributes other than declarations, text with adjacent text joined and empty text left out.
#[derive(Debug, PartialEq, Eq)]
enum Tree {
    Element {
        namespace: Option<String>,
        local: String,
        attributes: Vec<(Option<String>, String, String)>,
        children: Vec<Tree>,
    },
    Text(String),
    Other,
}

fn push(children: &mut Vec<Tree>, tree: Tree) {
    match (children.last_mut(), tree) {
        (_, Tree::Text(text)) if text.is_empty() => {}
        (Some(Tree::Text(last)), Tree::Text(text)) => last.push_str(&text),
        (_, tree) => children.push(tree),
    }
}

fn of_document(document: &Document, id: NodeId) -> Tree {
    match document.kind(id).unwrap() {
        NodeKind::Element(element) => {
            let mut attributes: Vec<_> = element
                .attributes
                .iter()
                .filter(|attribute| {
                    attribute.name.prefix != Some("xmlns")
                        && !(attribute.name.prefix.is_none() && attribute.name.local == "xmlns")
                })
                .map(|attribute| {
                    (
                        attribute
                            .name
                            .namespace
                            .map(|ns| document.namespace_uri(ns).to_owned()),
                        attribute.name.local.to_owned(),
                        attribute.value.to_owned(),
                    )
                })
                .collect();
            attributes.sort();
            let mut children = Vec::new();
            for child in document.children(id) {
                push(&mut children, of_document(document, *child));
            }
            Tree::Element {
                namespace: element
                    .name
                    .namespace
                    .map(|ns| document.namespace_uri(ns).to_owned()),
                local: element.name.local.to_owned(),
                attributes,
                children,
            }
        }
        NodeKind::Text(text) => Tree::Text(text.to_owned()),
        NodeKind::Other(_) => Tree::Other,
    }
}

fn of_part(part: &XmlPart, key: NodeKey) -> Tree {
    if let Some(text) = part.text(key) {
        return Tree::Text(text.into_owned());
    }
    let Some(name) = part.name(key) else {
        return Tree::Other;
    };
    let mut attributes: Vec<_> = part
        .attributes(key)
        .iter()
        .map(|attribute| {
            (
                attribute.name.namespace.map(str::to_owned),
                attribute.name.local.to_owned(),
                attribute.value.to_owned(),
            )
        })
        .collect();
    attributes.sort();
    let mut children = Vec::new();
    for child in part.children(key) {
        push(&mut children, of_part(part, child));
    }
    Tree::Element {
        namespace: name.namespace.map(str::to_owned),
        local: name.local.to_owned(),
        attributes,
        children,
    }
}

/// Every node of the current version's tree below the root element, in document order.
fn nodes(part: &XmlPart) -> Vec<NodeKey> {
    let mut out = Vec::new();
    let mut stack = vec![part.root_element().unwrap()];
    while let Some(key) = stack.pop() {
        out.push(key);
        let children: Vec<_> = part.children(key).collect();
        stack.extend(children.into_iter().rev());
    }
    out
}

/// Checks that the written part reads back, within its limits, as the tree that it gives.
fn check(part: &XmlPart, limits: &Limits, context: &str) {
    let bytes = part.to_bytes();
    let written = String::from_utf8_lossy(&bytes);
    let document = Document::parse(&bytes, limits)
        .unwrap_or_else(|error| panic!("{context}: {error}\n{written}"));
    assert!(
        document.undeclared_prefixes().is_empty(),
        "{context}\n{written}"
    );
    let root = part.root_element().unwrap();
    let expected = of_part(part, root);
    assert_eq!(
        of_document(&document, document.root().unwrap()),
        expected,
        "{context}\n{written}"
    );
    let made = part.document_of(root).unwrap();
    let top = made.root().unwrap();
    assert_eq!(
        of_document(&made, top),
        expected,
        "{context}: document_of\n{written}"
    );
    check_made_keys(part, &made, top);
}

/// Checks that each element of `made`, a document of a version of `part`, has the key of an
/// element of the part with its name.
fn check_made_keys(part: &XmlPart, made: &Document, id: NodeId) {
    let key = made.key(id).unwrap();
    if let Some(element) = made.element(id) {
        assert_eq!(
            part.name(key).map(|name| name.local),
            Some(element.name.local)
        );
    } else {
        assert_eq!(part.name(key), None);
    }
    for child in made.children(id) {
        check_made_keys(part, made, *child);
    }
}

/// One random edit; `Ok(None)` when the drawn edit has no place in this part.
fn edit(part: &mut XmlPart, rng: &mut Rng) -> Result<Option<String>, Error> {
    let all = nodes(part);
    let node = *rng.pick(&all);
    match rng.below(6) {
        0 | 1 => edit_text(part, rng, &all),
        2 => insert(part, rng, node),
        3 => {
            let count = part.child_count(node);
            let start = rng.below(count + 1);
            let end = start + rng.below(count - start + 1);
            part.replace_children(node, start..end, "")?;
            Ok(Some(format!("remove {start}..{end}")))
        }
        4 => {
            let target = *rng.pick(&all);
            let index = rng.below(part.child_count(target) + 1);
            part.move_node(node, target, index)?;
            Ok(Some(format!("move {node:?} to {target:?} at {index}")))
        }
        _ => attribute(part, rng, node),
    }
}

fn edit_text(part: &mut XmlPart, rng: &mut Rng, all: &[NodeKey]) -> Result<Option<String>, Error> {
    let texts: Vec<NodeKey> = all
        .iter()
        .copied()
        .filter(|key| part.text(*key).is_some())
        .collect();
    if texts.is_empty() {
        return Ok(None);
    }
    let node = *rng.pick(&texts);
    let current = part.text(node).unwrap().into_owned();
    let boundaries: Vec<usize> = (0..=current.len())
        .filter(|at| current.is_char_boundary(*at))
        .collect();
    let start = *rng.pick(&boundaries);
    let ends: Vec<usize> = boundaries
        .iter()
        .copied()
        .filter(|at| *at >= start)
        .collect();
    let end = *rng.pick(&ends);
    let new: String = (0..rng.below(3)).map(|_| *rng.pick(&NEW_TEXT)).collect();
    part.replace_text(node, start..end, &new)?;
    let mut expected = current;
    expected.replace_range(start..end, &new);
    assert_eq!(part.text(node).unwrap(), expected);
    Ok(Some(format!("text {node:?} {start}..{end} {new:?}")))
}

fn insert(part: &mut XmlPart, rng: &mut Rng, node: NodeKey) -> Result<Option<String>, Error> {
    if part.name(node).is_none() {
        return Ok(None);
    }
    let scope: Vec<String> = part
        .namespaces_in_scope(node)
        .into_iter()
        .filter(|(prefix, _)| !prefix.is_empty())
        .map(|(prefix, _)| prefix)
        .collect();
    let mut writer = Writer {
        rng,
        scope,
        nodes: 0,
    };
    let xml: String = (0..=writer.rng.below(2)).map(|_| writer.node(2)).collect();
    let count = part.child_count(node);
    let start = writer.rng.below(count + 1);
    let end = start + writer.rng.below(count - start + 1).min(1);
    part.replace_children(node, start..end, &xml)?;
    Ok(Some(format!("insert {xml:?} at {node:?} {start}..{end}")))
}

fn attribute(part: &mut XmlPart, rng: &mut Rng, node: NodeKey) -> Result<Option<String>, Error> {
    if part.name(node).is_none() {
        return Ok(None);
    }
    let in_scope: Vec<(String, String)> = part
        .namespaces_in_scope(node)
        .into_iter()
        .filter(|(prefix, uri)| !prefix.is_empty() && !uri.is_empty())
        .collect();
    let namespace = (rng.chance(50) && !in_scope.is_empty()).then(|| rng.pick(&in_scope).1.clone());
    let local = *rng.pick(&LOCALS);
    if rng.chance(30) {
        part.remove_attribute(node, namespace.as_deref(), local)?;
        assert_eq!(part.attribute(node, namespace.as_deref(), local), None);
        return Ok(Some(format!("remove attribute {namespace:?} {local}")));
    }
    let value = *rng.pick(&VALUES);
    part.set_attribute(node, namespace.as_deref(), local, value)?;
    assert_eq!(
        part.attribute(node, namespace.as_deref(), local),
        Some(value)
    );
    Ok(Some(format!(
        "set attribute {namespace:?} {local}={value:?}"
    )))
}

/// The counts of what the edits of the property test did, by kind.
type Counts = BTreeMap<String, usize>;

fn count(counts: &mut Counts, kind: &str) {
    *counts.entry(kind.to_owned()).or_insert(0) += 1;
}

/// The namespace declarations that `bytes` hold.
fn declarations_in(bytes: &[u8]) -> usize {
    bytes
        .windows(6)
        .filter(|window| *window == b"xmlns:" || *window == b"xmlns=")
        .count()
}

/// The kind of a done edit, from the words that start its description.
fn kind_of(done: &str) -> String {
    let words = if done.starts_with("remove attribute") || done.starts_with("set") {
        2
    } else {
        1
    };
    done.split(' ').take(words).collect::<Vec<_>>().join(" ")
}

/// One random edit of `part`, checked: a done edit reads back as the part's tree, and a failed
/// edit leaves the bytes as they were.
fn checked_edit(
    part: &mut XmlPart,
    rng: &mut Rng,
    limits: &Limits,
    context: &str,
    counts: &mut Counts,
) {
    let before = part.to_bytes();
    match edit(part, rng) {
        Ok(Some(done)) => {
            check(part, limits, &format!("{context}: {done}"));
            count(counts, &kind_of(&done));
            if done.starts_with("move")
                && declarations_in(&part.to_bytes()) > declarations_in(&before)
            {
                count(counts, "move carrying a declaration");
            }
        }
        Ok(None) => {}
        Err(error) => {
            count(counts, &format!("refused: {error:?}"));
            assert_eq!(
                part.to_bytes(),
                before,
                "{context}: a failed edit changed the part"
            );
        }
    }
}

/// Reads the part of `seed`, makes 40 checked edits, keeps some versions on the way, and checks
/// that each kept version keeps its bytes and that the first one comes back by its root.
fn run_seed(seed: u64, limits: &Limits, counts: &mut Counts) {
    let mut rng = Rng(seed);
    let xml = generated(&mut rng);
    let Ok(mut part) = XmlPart::parse(Arc::from(xml.as_bytes()), limits, &[]) else {
        count(counts, "part over the limits");
        return;
    };
    assert_eq!(part.to_bytes(), xml.as_bytes());
    check(&part, limits, &format!("seed {seed}"));
    let mut versions: Vec<(XmlPart, Vec<u8>)> = Vec::new();
    for step in 0..40 {
        checked_edit(
            &mut part,
            &mut rng,
            limits,
            &format!("seed {seed} step {step}"),
            counts,
        );
        if rng.chance(20) {
            versions.push((part.clone(), part.to_bytes()));
        }
        let largest = counts.entry("largest tree".to_owned()).or_insert(0);
        *largest = (*largest).max(part.root.nodes);
    }
    for (version, bytes) in &versions {
        assert_eq!(
            &version.to_bytes(),
            bytes,
            "seed {seed}: a kept version changed"
        );
    }
    if let Some((version, bytes)) = versions.first() {
        part.restore(version.root().clone()).unwrap();
        assert_eq!(
            &part.to_bytes(),
            bytes,
            "seed {seed}: the restored version differs"
        );
    }
}

#[test]
fn every_version_reads_back_as_the_tree_that_it_gives() {
    let limits = Limits {
        max_depth: 7,
        max_nodes: 36,
    };
    let mut counts = Counts::new();
    for seed in 0..300 {
        run_seed(seed, &limits, &mut counts);
    }
    eprintln!("{counts:#?}");
    let kinds = [
        ("text", 100),
        ("insert", 100),
        ("remove", 100),
        ("move", 100),
        ("set attribute", 100),
        ("remove attribute", 100),
        ("move carrying a declaration", 100),
        ("refused: TooDeep", 10),
        ("refused: TooManyNodes", 10),
    ];
    let few: Vec<_> = kinds
        .iter()
        .filter(|(kind, least)| counts.get(*kind).copied().unwrap_or(0) < *least)
        .collect();
    assert!(
        few.is_empty(),
        "too few edits of the kinds {few:?}: {counts:?}"
    );
}

#[test]
fn a_first_text_edit_changes_only_its_node_bytes() {
    for seed in 0..300 {
        let mut rng = Rng(1_000 + seed);
        let xml = generated(&mut rng);
        let mut part = XmlPart::parse(Arc::from(xml.as_bytes()), &Limits::default(), &[]).unwrap();
        let all = nodes(&part);
        let texts: Vec<NodeKey> = all
            .into_iter()
            .filter(|key| part.text(*key).is_some())
            .collect();
        if texts.is_empty() {
            continue;
        }
        let node = *rng.pick(&texts);
        let span = part.source_span(node).unwrap();
        edit_text(&mut part, &mut rng, &[node]).unwrap();
        let out = part.to_bytes();
        assert_eq!(
            out[..span.start],
            xml.as_bytes()[..span.start],
            "seed {seed}"
        );
        let tail = xml.len() - span.end;
        assert_eq!(
            out[out.len() - tail..],
            xml.as_bytes()[span.end..],
            "seed {seed}"
        );
    }
}
