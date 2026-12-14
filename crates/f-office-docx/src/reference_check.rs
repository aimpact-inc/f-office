//! The reference layer of the package check: the references between the parts of a DOCX file
//! and inside them, each fault as a finding with its part and the path of its element. It reads
//! the main document part, the headers, footers, notes and comments that it names, and its
//! styles and numbering parts:
//!
//! - each attribute of the relationships namespace, such as `r:id`, `r:embed` and `r:link`,
//!   names a relationship of its part, and, on an element whose relationship targets one kind
//!   of part, a relationship of that kind's type;
//! - each comment range start, end and reference names a comment of the comments part, and each
//!   comment range has a start and an end;
//! - each `w:numId` other than 0 names a `w:num` of the numbering part;
//! - each `w:pStyle`, `w:rStyle` and `w:tblStyle` names a style of the styles part;
//! - no two `wp:docPr` elements of the document have one `id`, and no two `w:bookmarkStart`
//!   elements one `w:id`.
//!
//! The content of an `mc:Fallback`, which repeats that of its `mc:Choice`, counts for the
//! relationships only.

use std::borrow::Borrow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::Hash;

use f_office_opc::{Error, Package, RelationshipsPart, relationships_part};
use f_office_xml::{Attribute, Document, Element, NamespaceId, NodeId};

use crate::ns;

/// The elements whose relationship targets one kind of part, each with the local name of its
/// attribute in the relationships namespace and the last segments of the relationship types
/// that fit, the first the kind's own.
const FITTING: &[(&str, &str, &str, &[&str])] = &[
    (ns::W, "headerReference", "id", &["header"]),
    (ns::W, "footerReference", "id", &["footer"]),
    (ns::W, "hyperlink", "id", &["hyperlink"]),
    (ns::W, "altChunk", "id", &["aFChunk"]),
    (ns::W, "subDoc", "id", &["subDocument"]),
    (ns::A, "blip", "embed", &["image"]),
    (ns::A, "blip", "link", &["image"]),
    (ns::V, "imagedata", "id", &["image"]),
    (ns::C, "chart", "id", &["chart"]),
    (ns::DGM, "relIds", "dm", &["diagramData"]),
    (ns::DGM, "relIds", "lo", &["diagramLayout"]),
    (ns::DGM, "relIds", "qs", &["diagramQuickStyle"]),
    (ns::DGM, "relIds", "cs", &["diagramColors"]),
    (ns::O, "OLEObject", "id", &["oleObject", "package"]),
];

/// What a finding of the reference layer is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ReferenceFindingKind {
    /// A part that the reference layer reads does not read as XML, so its references are not
    /// checked.
    NotXml,
    /// An attribute of the relationships namespace names a relationship that its part does not
    /// have.
    NoSuchRelationship,
    /// An attribute names a relationship whose type does not fit its element.
    RelationshipTypeMismatch,
    /// A comment range start, end or reference names a comment that the comments part does not
    /// hold.
    NoSuchComment,
    /// A `w:footnoteReference` or `w:endnoteReference` names a note that the footnotes or
    /// endnotes part does not hold.
    NoSuchNote,
    /// A comment range has a start and no end, or an end and no start.
    CommentRangeUnpaired,
    /// A `w:numId` names a list that has no `w:num`.
    NoSuchNumbering,
    /// A `w:pStyle`, `w:rStyle` or `w:tblStyle` names a style that the styles part does not
    /// define.
    NoSuchStyle,
    /// An earlier `wp:docPr` of the document has the same `id`.
    DuplicateDrawingId,
    /// An earlier `w:bookmarkStart` of the document has the same `w:id`.
    DuplicateBookmarkId,
}

impl ReferenceFindingKind {
    /// The kind's name, which stays the same across versions, such as `no-such-style`. A part
    /// that does not read as XML has the name `not-xml` in every layer of the package check.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::NotXml => "not-xml",
            Self::NoSuchRelationship => "no-such-relationship",
            Self::RelationshipTypeMismatch => "relationship-type-mismatch",
            Self::NoSuchComment => "no-such-comment",
            Self::NoSuchNote => "no-such-note",
            Self::CommentRangeUnpaired => "comment-range-unpaired",
            Self::NoSuchNumbering => "no-such-numbering",
            Self::NoSuchStyle => "no-such-style",
            Self::DuplicateDrawingId => "duplicate-drawing-id",
            Self::DuplicateBookmarkId => "duplicate-bookmark-id",
        }
    }
}

/// One fault of the references of a DOCX file that the reference layer of the package check
/// finds.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ReferenceFinding {
    /// The part where the fault lies, as the package writes its name.
    pub part: String,
    /// The path of the element of the part where the fault lies: the steps from the part's
    /// root element, each a qualified name with `[N]`, from 1, when siblings share the name,
    /// such as `w:document/w:body/w:p[3]/w:pPr/w:pStyle`. None for a fault of the whole part.
    pub path: Option<String>,
    /// What the fault is about.
    pub kind: ReferenceFindingKind,
    /// What the rule that the fault breaks is about, where Word's answer to the fault depends
    /// on it: the element that names a comment that the comments part lacks, such as
    /// `w:commentReference`; none for the other kinds.
    pub subject: Option<String>,
    /// What is wrong and how to fix it, in plain words.
    pub message: String,
}

/// The faults of the references of the DOCX package `package` (the reference layer of the
/// package check), in the order of the parts and of their elements, with the comment ranges
/// that lack a start or an end last. A package without a main document, or whose relationships
/// part does not read, has no finding here: the package layer reports it.
///
/// # Errors
///
/// Returns an error when a part that the check reads does not decompress or breaks a limit.
pub(crate) fn check_references(package: &Package) -> Result<Vec<ReferenceFinding>, Error> {
    let Some(main) = main_part(package)? else {
        return Ok(Vec::new());
    };
    let mut findings = Vec::new();
    let parts = read_parts(package, &main, &mut findings)?;
    let mut checker = Checker::new(&parts);
    for part in &parts {
        checker.walk(part);
    }
    findings.extend(checker.finish());
    Ok(findings)
}

/// The role of a part that the reference layer reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// The main document part.
    Main,
    /// A header part.
    Header,
    /// A footer part.
    Footer,
    /// The footnotes part, whose footnotes `w:footnoteReference` elements name.
    Footnotes,
    /// The endnotes part, whose endnotes `w:endnoteReference` elements name.
    Endnotes,
    /// The comments part, whose comments the comment ranges name.
    Comments,
    /// The styles part, whose styles the style references name.
    Styles,
    /// The numbering part, whose lists the `w:numId` elements name.
    Numbering,
}

impl Role {
    /// The role of a part that the main document's relationship of the type `rel_type`
    /// targets, if the layer reads such a part.
    fn of(rel_type: &str) -> Option<Self> {
        match rel_type.rsplit('/').next()? {
            "header" => Some(Self::Header),
            "footer" => Some(Self::Footer),
            "footnotes" => Some(Self::Footnotes),
            "endnotes" => Some(Self::Endnotes),
            "comments" => Some(Self::Comments),
            "styles" => Some(Self::Styles),
            "numbering" => Some(Self::Numbering),
            _ => None,
        }
    }
}

/// A part that the reference layer reads.
struct Read<'p> {
    /// The part's name, as the package writes it.
    name: String,
    /// The part's role.
    role: Role,
    /// The part's XML and root element, when it reads.
    xml: Option<(Document, NodeId)>,
    /// The part's relationships, when its relationships part reads.
    relationships: Option<&'p RelationshipsPart>,
}

/// The name of the main document part, as the package writes it: none when the package names
/// none or lacks it, which the package layer reports.
fn main_part(package: &Package) -> Result<Option<String>, Error> {
    match package.main_document() {
        Ok(name) => Ok(package.part_name(&name).map(str::to_owned)),
        Err(Error::NoMainDocument | Error::Xml(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The relationships of the part `part`: none when its relationships part does not read, which
/// the package layer reports.
fn relationships_of<'p>(
    package: &'p Package,
    part: &str,
) -> Result<Option<&'p RelationshipsPart>, Error> {
    match package.relationships(part) {
        Ok(read) => Ok(Some(read)),
        Err(Error::Xml(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The parts that the layer reads: the main document `main`, then each part of a role that its
/// relationships target, once, in their order, each read, with a finding for each that does not
/// read as XML.
fn read_parts<'p>(
    package: &'p Package,
    main: &str,
    findings: &mut Vec<ReferenceFinding>,
) -> Result<Vec<Read<'p>>, Error> {
    let mut named = vec![(main.to_owned(), Role::Main)];
    if let Some(read) = relationships_of(package, main)? {
        named.extend(read.relationships.iter().filter_map(|rel| {
            let role = Role::of(&rel.rel_type)?;
            let name = package.part_name(&rel.target).filter(|_| !rel.external)?;
            Some((name.to_owned(), role))
        }));
    }
    let mut seen = HashSet::new();
    named.retain(|(name, _)| seen.insert(name.to_ascii_lowercase()));
    (named.into_iter())
        .map(|named| read_part(package, named, findings))
        .collect()
}

/// The part `name` of the role `role`, read, with a finding when it does not read as XML.
fn read_part<'p>(
    package: &'p Package,
    (name, role): (String, Role),
    findings: &mut Vec<ReferenceFinding>,
) -> Result<Read<'p>, Error> {
    let relationships = relationships_of(package, &name)?;
    let xml = match package.read_part(&name)? {
        Some(bytes) => parse(package, &bytes)
            .map_err(|error| findings.push(not_xml(&name, &error)))
            .ok(),
        None => None,
    };
    Ok(Read {
        name,
        role,
        xml,
        relationships,
    })
}

/// The XML part `bytes` of `package`, parsed within its limits with the strict namespaces read
/// as the transitional ones, with its root element.
fn parse(package: &Package, bytes: &[u8]) -> Result<(Document, NodeId), f_office_xml::Error> {
    let doc = Document::parse_with_aliases(bytes, &package.limits().xml, ns::STRICT_ALIASES)?;
    let root = doc.root()?;
    Ok((doc, root))
}

/// The finding of the part `part`, which does not read as XML for `error`.
fn not_xml(part: &str, error: &f_office_xml::Error) -> ReferenceFinding {
    ReferenceFinding {
        part: part.to_owned(),
        path: None,
        kind: ReferenceFindingKind::NotXml,
        subject: None,
        message: format!(
            "the part does not read as XML, so its references are not checked: {error}: write \
             it as well-formed XML"
        ),
    }
}

/// The IDs that one part defines, such as the comments of the comments part.
enum Defined<T> {
    /// The document has no such part.
    NoPart,
    /// The part does not read, which its own finding reports, so no use of an ID is checked.
    Unread,
    /// The part's name and the IDs that it defines.
    Ids(String, HashSet<T>),
}

/// Why an ID that a reference names is not defined.
#[derive(Clone, Copy)]
enum Lack<'d> {
    /// The document has no part that defines such IDs.
    NoPart,
    /// The part, named here, does not define the ID.
    NotIn(&'d str),
}

impl<T: Eq + Hash> Defined<T> {
    /// The IDs of the part of `role` among `parts`, which `ids` reads from its XML.
    fn of(parts: &[Read<'_>], role: Role, ids: fn(&Document, NodeId) -> HashSet<T>) -> Self {
        let Some(part) = parts.iter().find(|part| part.role == role) else {
            return Self::NoPart;
        };
        match &part.xml {
            Some((doc, root)) => Self::Ids(part.name.clone(), ids(doc, *root)),
            None => Self::Unread,
        }
    }

    /// Why the ID `id` is not defined, or none when it is, or when the part does not read.
    fn lacks<Q: Eq + Hash + ?Sized>(&self, id: &Q) -> Option<Lack<'_>>
    where
        T: Borrow<Q>,
    {
        match self {
            Self::NoPart => Some(Lack::NoPart),
            Self::Unread => None,
            Self::Ids(part, ids) => (!ids.contains(id)).then_some(Lack::NotIn(part)),
        }
    }
}

/// The values of the attribute `attribute` of each child element `element` of `root`, both in
/// the WordprocessingML namespace.
fn child_ids(doc: &Document, root: NodeId, (element, attribute): (&str, &str)) -> Vec<String> {
    (doc.child_elements(root))
        .filter(|&child| doc.is(child, ns::W, element))
        .filter_map(|child| doc.attribute(child, Some(ns::W), attribute))
        .map(str::to_owned)
        .collect()
}

/// The IDs of the comments of a comments part.
fn comment_ids(doc: &Document, root: NodeId) -> HashSet<String> {
    child_ids(doc, root, ("comment", "id"))
        .into_iter()
        .collect()
}

/// The IDs of the footnotes of a footnotes part.
fn footnote_ids(doc: &Document, root: NodeId) -> HashSet<String> {
    child_ids(doc, root, ("footnote", "id"))
        .into_iter()
        .collect()
}

/// The IDs of the endnotes of an endnotes part.
fn endnote_ids(doc: &Document, root: NodeId) -> HashSet<String> {
    child_ids(doc, root, ("endnote", "id"))
        .into_iter()
        .collect()
}

/// The IDs of the styles of a styles part.
fn style_ids(doc: &Document, root: NodeId) -> HashSet<String> {
    child_ids(doc, root, ("style", "styleId"))
        .into_iter()
        .collect()
}

/// The IDs of the lists (`w:num`) of a numbering part.
fn list_ids(doc: &Document, root: NodeId) -> HashSet<i64> {
    (child_ids(doc, root, ("num", "numId")).iter())
        .filter_map(|id| id.trim().parse().ok())
        .collect()
}

/// One step of the path of an element: the element, and its place among its siblings.
#[derive(Clone, Copy, Debug)]
struct Step {
    /// The element.
    node: NodeId,
    /// Its place among the sibling elements of its name, from 1, or none when no sibling
    /// shares its name.
    place: Option<usize>,
    /// Whether it is an `mc:Fallback` or lies in one.
    in_fallback: bool,
}

/// The name of an element by which a path tells siblings apart: its namespace and local name.
type NameKey<'d> = (Option<NamespaceId>, &'d str);

/// The name key of the element `node`.
fn name_key(doc: &Document, node: NodeId) -> NameKey<'_> {
    doc.element(node).map_or((None, ""), |element| {
        (element.name.namespace, element.name.local)
    })
}

/// The steps of the child elements of `parent`, in order; each lies in an `mc:Fallback` when
/// `parent` does or when it is one.
fn steps_below(doc: &Document, parent: NodeId, in_fallback: bool) -> Vec<Step> {
    let children: Vec<NodeId> = doc.child_elements(parent).collect();
    let mut totals: HashMap<NameKey<'_>, usize> = HashMap::new();
    for &child in &children {
        *totals.entry(name_key(doc, child)).or_default() += 1;
    }
    let mut seen: HashMap<NameKey<'_>, usize> = HashMap::new();
    (children.into_iter())
        .map(|node| {
            let key = name_key(doc, node);
            let place = seen.entry(key).or_default();
            *place += 1;
            let shared = totals.get(&key).is_some_and(|&total| total > 1);
            Step {
                node,
                place: shared.then_some(*place),
                in_fallback: in_fallback || doc.is(node, ns::MC, "Fallback"),
            }
        })
        .collect()
}

/// The text of the step `step`: the element's name as the part writes it, with its place.
fn step_text(doc: &Document, step: &Step) -> String {
    let mut text =
        doc.element(step.node)
            .map_or_else(String::new, |element| match element.name.prefix {
                Some(prefix) => format!("{prefix}:{}", element.name.local),
                None => element.name.local.to_owned(),
            });
    if let Some(place) = step.place {
        // Writing to a String does not fail.
        let _ = write!(text, "[{place}]");
    }
    text
}

/// The text of the path `path`, its steps joined by `/`.
fn path_text(doc: &Document, path: &[Step]) -> String {
    (path.iter())
        .map(|step| step_text(doc, step))
        .collect::<Vec<_>>()
        .join("/")
}

/// The element that the walk visits, with its part and its path.
struct Here<'h> {
    /// The part's name.
    part: &'h str,
    /// The part's XML.
    doc: &'h Document,
    /// The steps from the root element down to the element.
    path: &'h [Step],
}

impl Here<'_> {
    /// The element.
    fn node(&self) -> Option<NodeId> {
        self.path.last().map(|step| step.node)
    }

    /// The place of the element: its part and the text of its path.
    fn spot(&self) -> Spot {
        Spot {
            part: self.part.to_owned(),
            path: path_text(self.doc, self.path),
        }
    }

    /// The finding of `kind` with `message` at the element.
    fn finding(&self, kind: ReferenceFindingKind, message: String) -> ReferenceFinding {
        self.spot().finding(kind, message)
    }
}

/// The place of an element: its part and the text of its path.
struct Spot {
    /// The part's name.
    part: String,
    /// The path's text.
    path: String,
}

impl Spot {
    /// The finding of `kind` with `message` at this place.
    fn finding(self, kind: ReferenceFindingKind, message: String) -> ReferenceFinding {
        ReferenceFinding {
            part: self.part,
            path: Some(self.path),
            kind,
            subject: None,
            message,
        }
    }
}

/// An element of a comment range.
#[derive(Clone, Copy, Debug)]
enum Mark {
    /// `w:commentRangeStart`.
    Start,
    /// `w:commentRangeEnd`.
    End,
    /// `w:commentReference`.
    Reference,
}

impl Mark {
    /// The element's name.
    const fn element(self) -> &'static str {
        match self {
            Self::Start => "w:commentRangeStart",
            Self::End => "w:commentRangeEnd",
            Self::Reference => "w:commentReference",
        }
    }
}

/// Whether a note reference targets `word/footnotes.xml` or `word/endnotes.xml`.
#[derive(Clone, Copy, Debug)]
enum NoteKind {
    /// `w:footnoteReference`.
    Footnote,
    /// `w:endnoteReference`.
    Endnote,
}

impl NoteKind {
    const fn element(self) -> &'static str {
        match self {
            Self::Footnote => "w:footnoteReference",
            Self::Endnote => "w:endnoteReference",
        }
    }

    const fn part_label(self) -> &'static str {
        match self {
            Self::Footnote => "footnotes",
            Self::Endnote => "endnotes",
        }
    }
}

/// What the layer checks of an element other than its relationships.
#[derive(Clone, Copy, Debug)]
enum Rule {
    /// An element of a comment range names a comment.
    Comment(Mark),
    /// A `w:footnoteReference` or `w:endnoteReference` names a note.
    Note(NoteKind),
    /// `w:numId` names a list.
    List,
    /// An element, named here, names a style.
    Style(&'static str),
    /// `wp:docPr` has an ID of its own.
    Drawing,
    /// `w:bookmarkStart` has an ID of its own.
    Bookmark,
}

impl Rule {
    /// The rule of the element `node`, if one applies.
    fn of(doc: &Document, node: NodeId) -> Option<Self> {
        let element = doc.element(node)?;
        let namespace = doc.namespace_uri(element.name.namespace?);
        match (namespace, element.name.local) {
            (ns::W, "commentRangeStart") => Some(Self::Comment(Mark::Start)),
            (ns::W, "commentRangeEnd") => Some(Self::Comment(Mark::End)),
            (ns::W, "commentReference") => Some(Self::Comment(Mark::Reference)),
            (ns::W, "footnoteReference") => Some(Self::Note(NoteKind::Footnote)),
            (ns::W, "endnoteReference") => Some(Self::Note(NoteKind::Endnote)),
            (ns::W, "numId") => Some(Self::List),
            (ns::W, "pStyle") => Some(Self::Style("w:pStyle")),
            (ns::W, "rStyle") => Some(Self::Style("w:rStyle")),
            (ns::W, "tblStyle") => Some(Self::Style("w:tblStyle")),
            (ns::WP, "docPr") => Some(Self::Drawing),
            (ns::W, "bookmarkStart") => Some(Self::Bookmark),
            _ => None,
        }
    }
}

/// The state of the walk over the parts: what the parts define, the IDs seen, the comment
/// ranges and the findings.
struct Checker {
    /// The findings, in order.
    findings: Vec<ReferenceFinding>,
    /// The comments of the comments part.
    comments: Defined<String>,
    /// The footnotes of the footnotes part.
    footnotes: Defined<String>,
    /// The endnotes of the endnotes part.
    endnotes: Defined<String>,
    /// The lists of the numbering part.
    lists: Defined<i64>,
    /// The styles of the styles part.
    styles: Defined<String>,
    /// The `id` of each `wp:docPr` seen.
    drawings: HashSet<String>,
    /// The `w:id` of each `w:bookmarkStart` seen.
    bookmarks: HashSet<String>,
    /// The first start of each comment range, by its ID.
    starts: BTreeMap<String, Spot>,
    /// The first end of each comment range, by its ID.
    ends: BTreeMap<String, Spot>,
}

impl Checker {
    /// The checker of `parts`, with the IDs that they define.
    fn new(parts: &[Read<'_>]) -> Self {
        Self {
            findings: Vec::new(),
            comments: Defined::of(parts, Role::Comments, comment_ids),
            footnotes: Defined::of(parts, Role::Footnotes, footnote_ids),
            endnotes: Defined::of(parts, Role::Endnotes, endnote_ids),
            lists: Defined::of(parts, Role::Numbering, list_ids),
            styles: Defined::of(parts, Role::Styles, style_ids),
            drawings: HashSet::new(),
            bookmarks: HashSet::new(),
            starts: BTreeMap::new(),
            ends: BTreeMap::new(),
        }
    }

    /// Visits each element of `part` in the order of the part, with its path.
    fn walk(&mut self, part: &Read<'_>) {
        let Some((doc, root)) = &part.xml else {
            return;
        };
        let mut frames = vec![(steps_below(doc, *root, false), 0_usize)];
        let mut path = vec![Step {
            node: *root,
            place: None,
            in_fallback: false,
        }];
        while let Some((steps, next)) = frames.last_mut() {
            let step = steps.get(*next).copied();
            *next += 1;
            let Some(step) = step else {
                frames.pop();
                path.pop();
                continue;
            };
            path.push(step);
            self.visit(part, doc, &path);
            frames.push((steps_below(doc, step.node, step.in_fallback), 0));
        }
    }

    /// Checks the element at the end of `path` in `part`.
    fn visit(&mut self, part: &Read<'_>, doc: &Document, path: &[Step]) {
        let Some(step) = path.last() else {
            return;
        };
        let here = Here {
            part: &part.name,
            doc,
            path,
        };
        if let Some(relationships) = part.relationships {
            self.check_relationships(&here, relationships);
        }
        if step.in_fallback {
            return;
        }
        if let Some(rule) = Rule::of(doc, step.node) {
            self.apply(rule, &here);
        }
    }

    /// Checks each attribute of the relationships namespace of the element `here` against the
    /// relationships of its part.
    fn check_relationships(&mut self, here: &Here<'_>, relationships: &RelationshipsPart) {
        let Some(element) = here.node().and_then(|node| here.doc.element(node)) else {
            return;
        };
        let doc = here.doc;
        let in_namespace = |attribute: &Attribute<'_>| {
            (attribute.name.namespace)
                .is_some_and(|namespace| doc.namespace_uri(namespace) == ns::R)
        };
        for attribute in element.attributes.iter().filter(in_namespace) {
            let found = relationship_finding(here, (&element, &attribute), relationships);
            self.findings.extend(found);
        }
    }

    /// Applies `rule` to the element `here`.
    fn apply(&mut self, rule: Rule, here: &Here<'_>) {
        let Some(node) = here.node() else {
            return;
        };
        let doc = here.doc;
        let w = |local| doc.attribute(node, Some(ns::W), local);
        match rule {
            Rule::Comment(mark) => self.comment(mark, here, w("id")),
            Rule::Note(kind) => self.note(kind, here, w("id")),
            Rule::List => self.list(here, w("val")),
            Rule::Style(element) => self.style(element, here, w("val")),
            Rule::Drawing => self.drawing(here, doc.attribute(node, None, "id")),
            Rule::Bookmark => self.bookmark(here, w("id")),
        }
    }

    /// Checks that the footnote or endnote that `kind` names (`id`) exists in its notes part.
    fn note(&mut self, kind: NoteKind, here: &Here<'_>, id: Option<&str>) {
        let Some(id) = id else {
            return;
        };
        let defined = match kind {
            NoteKind::Footnote => &self.footnotes,
            NoteKind::Endnote => &self.endnotes,
        };
        let Some(lack) = defined.lacks(id) else {
            return;
        };
        let element = kind.element();
        let part_label = kind.part_label();
        let reason = match lack {
            Lack::NoPart => format!("and the document has no {part_label} part"),
            Lack::NotIn(part) => format!("which {part} does not hold"),
        };
        let finding = here.finding(
            ReferenceFindingKind::NoSuchNote,
            format!(
                "{element} names the note {id}, {reason}: add it to the {part_label} part, or \
                 remove the {element}"
            ),
        );
        self.findings.push(ReferenceFinding {
            subject: Some(element.to_owned()),
            ..finding
        });
    }

    /// Notes the element `mark` of the comment range `id`, and checks that the comment exists.
    fn comment(&mut self, mark: Mark, here: &Here<'_>, id: Option<&str>) {
        let Some(id) = id else {
            return;
        };
        let first = match mark {
            Mark::Start => Some(&mut self.starts),
            Mark::End => Some(&mut self.ends),
            Mark::Reference => None,
        };
        if let Some(first) = first {
            first.entry(id.to_owned()).or_insert_with(|| here.spot());
        }
        let Some(lack) = self.comments.lacks(id) else {
            return;
        };
        let element = mark.element();
        let reason = match lack {
            Lack::NoPart => "and the document has no comments part".to_owned(),
            Lack::NotIn(part) => format!("which {part} does not hold"),
        };
        let finding = here.finding(
            ReferenceFindingKind::NoSuchComment,
            format!(
                "{element} names the comment {id}, {reason}: add the comment to the comments \
                 part, or remove the {element}"
            ),
        );
        self.findings.push(ReferenceFinding {
            subject: Some(element.to_owned()),
            ..finding
        });
    }

    /// Checks that the list that a `w:numId` names, `value`, has a `w:num`.
    fn list(&mut self, here: &Here<'_>, value: Option<&str>) {
        let Some(id) = value.and_then(|value| value.trim().parse::<i64>().ok()) else {
            return;
        };
        // 0 names no list; a negative number names none either, and is no valid value.
        if id <= 0 {
            return;
        }
        let Some(lack) = self.lists.lacks(&id) else {
            return;
        };
        let reason = match lack {
            Lack::NoPart => "and the document has no numbering part".to_owned(),
            Lack::NotIn(part) => format!("which has no w:num in {part}"),
        };
        self.findings.push(here.finding(
            ReferenceFindingKind::NoSuchNumbering,
            format!(
                "w:numId names the list {id}, {reason}: name the w:numId of a w:num of the \
                 numbering part, or 0 for no list"
            ),
        ));
    }

    /// Checks that the style that `element` names, `value`, exists.
    fn style(&mut self, element: &str, here: &Here<'_>, value: Option<&str>) {
        let Some(id) = value else {
            return;
        };
        let Some(lack) = self.styles.lacks(id) else {
            return;
        };
        let reason = match lack {
            Lack::NoPart => "and the document has no styles part".to_owned(),
            Lack::NotIn(part) => format!("which {part} does not define"),
        };
        self.findings.push(here.finding(
            ReferenceFindingKind::NoSuchStyle,
            format!(
                "{element} names the style {id}, {reason}: name the w:styleId of a style of the \
                 styles part, or add the style"
            ),
        ));
    }

    /// Checks that no earlier `wp:docPr` has the `id` `id`.
    fn drawing(&mut self, here: &Here<'_>, id: Option<&str>) {
        let Some(id) = id else {
            return;
        };
        if !self.drawings.insert(id.to_owned()) {
            self.findings.push(here.finding(
                ReferenceFindingKind::DuplicateDrawingId,
                format!(
                    "an earlier drawing object of the document has the id {id}: give each \
                     wp:docPr an id of its own"
                ),
            ));
        }
    }

    /// Checks that no earlier `w:bookmarkStart` has the `w:id` `id`.
    fn bookmark(&mut self, here: &Here<'_>, id: Option<&str>) {
        let Some(id) = id else {
            return;
        };
        if !self.bookmarks.insert(id.to_owned()) {
            self.findings.push(here.finding(
                ReferenceFindingKind::DuplicateBookmarkId,
                format!(
                    "an earlier bookmark of the document has the w:id {id}: give each \
                     w:bookmarkStart a w:id of its own, and its w:bookmarkEnd the same"
                ),
            ));
        }
    }

    /// The findings, with one for each comment range that has a start and no end, or an end and
    /// no start.
    fn finish(mut self) -> Vec<ReferenceFinding> {
        let unpaired = |marks: &BTreeMap<String, Spot>, others: &BTreeMap<String, Spot>| {
            (marks.keys())
                .filter(|id| !others.contains_key(*id))
                .cloned()
                .collect::<Vec<String>>()
        };
        let starts = unpaired(&self.starts, &self.ends);
        let ends = unpaired(&self.ends, &self.starts);
        for (ids, marks, (has, lacks)) in [
            (starts, &mut self.starts, (Mark::Start, Mark::End)),
            (ends, &mut self.ends, (Mark::End, Mark::Start)),
        ] {
            for id in ids {
                let Some(spot) = marks.remove(&id) else {
                    continue;
                };
                self.findings.push(spot.finding(
                    ReferenceFindingKind::CommentRangeUnpaired,
                    format!(
                        "the comment range {id} has a {} and no {}: add the {} to the range, or \
                         remove the {}",
                        has.element(),
                        lacks.element(),
                        lacks.element(),
                        has.element()
                    ),
                ));
            }
        }
        self.findings
    }
}

/// The finding of the attribute `attribute` of `element` at `here`, which names a relationship
/// of `relationships`: none when the relationship exists and its type fits the element.
fn relationship_finding(
    here: &Here<'_>,
    (element, attribute): (&Element<'_>, &Attribute<'_>),
    relationships: &RelationshipsPart,
) -> Option<ReferenceFinding> {
    let id = attribute.value;
    let written = match attribute.name.prefix {
        Some(prefix) => format!("{prefix}:{}", attribute.name.local),
        None => attribute.name.local.to_owned(),
    };
    let Some(rel) = relationships.relationships.iter().find(|rel| rel.id == id) else {
        return Some(here.finding(
            ReferenceFindingKind::NoSuchRelationship,
            format!(
                "{written} names the relationship {id}, which {} does not hold: name the ID of a \
                 relationship of that part, or add the relationship",
                relationships_part(here.part)
            ),
        ));
    };
    let fitting = fitting_types(here.doc, element, attribute.name.local)?;
    let last = rel.rel_type.rsplit('/').next().unwrap_or(&rel.rel_type);
    if fitting.contains(&last) {
        return None;
    }
    let own = fitting.first()?;
    Some(here.finding(
        ReferenceFindingKind::RelationshipTypeMismatch,
        format!(
            "{written} names the relationship {id} of the type {}, and this element takes a \
             relationship of the type .../{own}: name a relationship of that type",
            rel.rel_type
        ),
    ))
}

/// The last segments of the relationship types that fit the attribute `local` of `element`,
/// when its relationship targets one kind of part.
fn fitting_types(
    doc: &Document,
    element: &Element<'_>,
    local: &str,
) -> Option<&'static [&'static str]> {
    let namespace = doc.namespace_uri(element.name.namespace?);
    (FITTING.iter())
        .find(|(uri, name, attribute, _)| {
            *uri == namespace && *name == element.name.local && *attribute == local
        })
        .map(|(_, _, _, types)| *types)
}

#[cfg(test)]
mod tests;
