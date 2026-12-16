//! The comment anchors of a main part: where each stands in the text, how a part is read
//! without them, and where they go in a redline.
//!
//! A place in the text is a paragraph, by its place among the main part's paragraphs in
//! document order, and the number of the paragraph's text units before it. A text unit is a
//! character of a `w:t` or `w:delText`, or an element that stands in the text as one
//! character, such as a tab, a break, a drawing or an equation. A drawing's text boxes hold
//! paragraphs of their own, which follow the drawing's paragraph in document order. A redline
//! is read in one of two views: with every change accepted, where a deleted paragraph mark
//! joins its paragraph to the next one, and with every change rejected, where an inserted one
//! does.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

use f_office_xml::{Document as XmlDoc, Error as XmlError, NodeId, NodeKey, XmlPart, escaped};

use super::super::markup::{Names, place, replace_node, slice, start_tag};
use super::super::{M_NS, W_NS};

/// The namespace of markup compatibility, whose `mc:AlternateContent` holds a choice and a
/// fallback of the same content.
const MC_NS: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

/// The elements that stand in a paragraph's text as one character and hold no paragraph.
const ONE_UNIT: [&str; 11] = [
    "tab",
    "ptab",
    "br",
    "cr",
    "noBreakHyphen",
    "softHyphen",
    "sym",
    "footnoteReference",
    "endnoteReference",
    "pgNum",
    "contentPart",
];

/// The elements that stand in a paragraph's text as one character and may hold paragraphs of
/// their own, in text boxes.
const HOLDERS: [&str; 3] = ["drawing", "pict", "object"];

/// The elements that hold no text of a paragraph: properties and field codes.
const NO_TEXT: [&str; 13] = [
    "pPr",
    "rPr",
    "sectPr",
    "tblPr",
    "tblGrid",
    "trPr",
    "tcPr",
    "tblPrEx",
    "sdtPr",
    "sdtEndPr",
    "instrText",
    "delInstrText",
    "fldChar",
];

/// The kind of a comment anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// A comment's range start, `w:commentRangeStart`.
    Start,
    /// A comment's range end, `w:commentRangeEnd`.
    End,
    /// A run with a comment's reference, `w:commentReference`.
    Reference,
}

impl Kind {
    const ALL: [(&'static str, Self); 3] = [
        ("commentRangeStart", Self::Start),
        ("commentRangeEnd", Self::End),
        ("commentReference", Self::Reference),
    ];

    fn of(doc: &XmlDoc, node: NodeId) -> Option<Self> {
        (Self::ALL.iter())
            .find(|(local, _)| doc.is(node, W_NS, local))
            .map(|&(_, kind)| kind)
    }

    fn local(self) -> &'static str {
        (Self::ALL.iter())
            .find(|(_, kind)| *kind == self)
            .map_or("commentReference", |&(local, _)| local)
    }
}

/// A place in the text of a main part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub(super) paragraph: usize,
    pub(super) offset: usize,
}

/// A comment anchor taken out of a main part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Anchor {
    pub(super) kind: Kind,
    /// The comment's ID.
    pub(super) id: String,
    pub(super) place: Place,
    /// The run properties of a reference's run, as the main part writes them.
    pub(super) properties: Option<String>,
}

impl Anchor {
    /// The anchor's markup for the comment `id`, with the names `names`.
    pub(super) fn markup(&self, names: &Names, id: &str) -> String {
        match self.kind {
            Kind::Start | Kind::End => names.with_id(self.kind.local(), id),
            Kind::Reference => {
                let prefix = &names.prefix;
                format!(
                    "<{prefix}r>{}{}</{prefix}r>",
                    self.properties.as_deref().unwrap_or_default(),
                    names.with_id("commentReference", id)
                )
            }
        }
    }
}

/// Which text of a main part a walk reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum View {
    /// The text with every change accepted, which is all the text of a part without changes.
    Accepted,
    /// The text with every change rejected.
    Rejected,
}

/// One text unit: an element, or the character `char` of the text of a `w:t` or `w:delText`;
/// with the run that holds it and the element that holds the run.
#[derive(Clone, Copy, Debug)]
struct Unit {
    node: NodeId,
    char: usize,
    run: Option<(NodeId, NodeId)>,
}

/// A paragraph of a view: its `w:p` and its text units. A paragraph whose mark the view
/// removes is dropped, and its units go to the next paragraph.
struct Paragraph {
    node: NodeId,
    units: Vec<Unit>,
    dropped: bool,
}

/// A comment anchor that a walk found: the paragraph that holds it, if one does, and the
/// number of that paragraph's units before it; and the number of paragraphs that began before
/// it.
struct Found {
    node: NodeId,
    kind: Kind,
    paragraph: Option<usize>,
    offset: usize,
    began: usize,
    run: Option<NodeId>,
}

/// A walk over a main part in one view.
struct Walk<'d> {
    doc: &'d XmlDoc,
    view: View,
    paragraphs: Vec<Paragraph>,
    /// The paragraphs that hold the node being read, innermost last; none inside an element
    /// that stands as one unit, outside the paragraphs of its text boxes.
    open: Vec<Option<usize>>,
    /// The units of a dropped paragraph, for the next paragraph.
    carried: Vec<Unit>,
    run: Option<(NodeId, NodeId)>,
    found: Vec<Found>,
}

impl<'d> Walk<'d> {
    fn of(doc: &'d XmlDoc, view: View) -> Option<Self> {
        let root = doc.root().ok()?;
        let mut walk = Self {
            doc,
            view,
            paragraphs: Vec::new(),
            open: Vec::new(),
            carried: Vec::new(),
            run: None,
            found: Vec::new(),
        };
        walk.visit(root, root);
        Some(walk)
    }

    fn children(&mut self, node: NodeId) {
        for &child in self.doc.children(node) {
            self.visit(child, node);
        }
    }

    fn visit(&mut self, node: NodeId, parent: NodeId) {
        let doc = self.doc;
        let Some(element) = doc.element(node) else {
            return;
        };
        let local = element.name.local;
        if doc.is(node, M_NS, "oMath") || doc.is(node, M_NS, "oMathPara") {
            self.unit(node, 0);
            return;
        }
        if doc.is(node, MC_NS, "AlternateContent") && self.run.is_some() {
            self.holder(node);
            return;
        }
        if doc.is(node, W_NS, local) {
            self.word(node, parent, local);
        } else {
            self.children(node);
        }
    }

    /// The WordprocessingML element `node`, of the local name `local`, in `parent`.
    fn word(&mut self, node: NodeId, parent: NodeId, local: &str) {
        if self.hidden(node, local) {
            return;
        }
        match local {
            "p" => self.paragraph(node),
            "r" => {
                let outer = self.run.replace((node, parent));
                self.children(node);
                self.run = outer;
            }
            "t" | "delText" => {
                let count = self.doc.text_content(node).chars().count();
                for char in 0..count {
                    self.unit(node, char);
                }
            }
            _ => self.other(node, local),
        }
    }

    /// Whether the view leaves out the WordprocessingML element `node` of the local name
    /// `local`: an insertion when it rejects, a deletion when it accepts, and a row that it
    /// removes.
    fn hidden(&self, node: NodeId, local: &str) -> bool {
        match local {
            "ins" | "moveTo" => self.view == View::Rejected,
            "del" | "moveFrom" => self.view == View::Accepted,
            "tr" => self.row_removed(node),
            _ => false,
        }
    }

    /// A WordprocessingML element `node`, of the local name `local`, that is no paragraph, run
    /// or text.
    fn other(&mut self, node: NodeId, local: &str) {
        if HOLDERS.contains(&local) {
            self.holder(node);
        } else if ONE_UNIT.contains(&local) {
            self.unit(node, 0);
        } else if !NO_TEXT.contains(&local) {
            match Kind::of(self.doc, node) {
                Some(kind) => self.anchor(node, kind),
                None => self.children(node),
            }
        }
    }

    fn unit(&mut self, node: NodeId, char: usize) {
        let run = self.run;
        if let Some(&Some(index)) = self.open.last()
            && let Some(paragraph) = self.paragraphs.get_mut(index)
        {
            paragraph.units.push(Unit { node, char, run });
        }
    }

    /// An element that stands as one unit, and the paragraphs of its text boxes.
    fn holder(&mut self, node: NodeId) {
        self.unit(node, 0);
        self.open.push(None);
        let outer = self.run.take();
        self.children(node);
        self.run = outer;
        self.open.pop();
    }

    fn paragraph(&mut self, node: NodeId) {
        let index = self.paragraphs.len();
        let units = std::mem::take(&mut self.carried);
        self.paragraphs.push(Paragraph {
            node,
            units,
            dropped: false,
        });
        self.open.push(Some(index));
        let outer = self.run.take();
        for &child in self.doc.children(node) {
            if !self.doc.is(child, W_NS, "pPr") {
                self.visit(child, node);
            }
        }
        self.run = outer;
        self.open.pop();
        if self.mark_removed(node)
            && let Some(paragraph) = self.paragraphs.get_mut(index)
        {
            self.carried = std::mem::take(&mut paragraph.units);
            paragraph.dropped = true;
        }
    }

    fn anchor(&mut self, node: NodeId, kind: Kind) {
        let paragraph = self.open.last().copied().flatten();
        let offset = (paragraph.and_then(|index| self.paragraphs.get(index)))
            .map_or(0, |held| held.units.len());
        self.found.push(Found {
            node,
            kind,
            paragraph,
            offset,
            began: self.paragraphs.len(),
            run: self.run.map(|(run, _)| run),
        });
    }

    /// The change marks that the view removes with their content.
    fn removed(&self) -> [&'static str; 2] {
        match self.view {
            View::Accepted => ["del", "moveFrom"],
            View::Rejected => ["ins", "moveTo"],
        }
    }

    fn mark_removed(&self, paragraph: NodeId) -> bool {
        let doc = self.doc;
        doc.child(paragraph, W_NS, "pPr")
            .and_then(|properties| doc.child(properties, W_NS, "rPr"))
            .is_some_and(|mark| {
                (self.removed().iter()).any(|local| doc.child(mark, W_NS, local).is_some())
            })
    }

    fn row_removed(&self, row: NodeId) -> bool {
        let doc = self.doc;
        doc.child(row, W_NS, "trPr").is_some_and(|properties| {
            (self.removed().iter()).any(|local| doc.child(properties, W_NS, local).is_some())
        })
    }

    /// The paragraphs that the view keeps.
    fn kept(self) -> Vec<Paragraph> {
        let mut paragraphs: Vec<Paragraph> = (self.paragraphs.into_iter())
            .filter(|paragraph| !paragraph.dropped)
            .collect();
        if let Some(last) = paragraphs.last_mut() {
            last.units.extend(self.carried);
        }
        paragraphs
    }
}

/// The comment anchors of the main part `part` as read, in document order, and the part
/// without them; `None` when it holds none. An anchor between paragraphs goes to the next
/// paragraph's start when it starts a range, else to the previous paragraph's end. A reference
/// run that holds nothing but its properties and the reference goes with it.
///
/// # Errors
///
/// Returns [`XmlError`] when an anchor cannot be taken out of the part.
pub(super) fn take_out(part: &XmlPart) -> Result<Option<(XmlPart, Vec<Anchor>)>, XmlError> {
    let doc = part.original();
    let Some(walk) = Walk::of(doc, View::Accepted) else {
        return Ok(None);
    };
    if walk.found.is_empty() {
        return Ok(None);
    }
    let lengths: Vec<usize> = (walk.paragraphs.iter())
        .map(|paragraph| paragraph.units.len())
        .collect();
    let mut anchors = Vec::with_capacity(walk.found.len());
    let mut removed: Vec<(Range<usize>, NodeId)> = Vec::with_capacity(walk.found.len());
    for found in &walk.found {
        let run = found.run.filter(|&run| {
            let mut content =
                (doc.child_elements(run)).filter(|&child| !doc.is(child, W_NS, "rPr"));
            found.kind == Kind::Reference
                && content.next() == Some(found.node)
                && content.next().is_none()
        });
        let node = run.unwrap_or(found.node);
        removed.push((doc.span(node)?, node));
        let Some(id) = doc.attribute(found.node, Some(W_NS), "id") else {
            continue;
        };
        let properties = (found.kind == Kind::Reference)
            .then(|| found.run.and_then(|run| doc.child(run, W_NS, "rPr")))
            .flatten()
            .and_then(|properties| slice(part, properties));
        anchors.push(Anchor {
            kind: found.kind,
            id: id.to_owned(),
            place: place_of(found, &lengths),
            properties,
        });
    }
    removed.sort_by_key(|(span, _)| (span.start, Reverse(span.end)));
    let mut without = part.clone();
    let mut at = 0;
    for (span, node) in removed {
        if span.start < at {
            continue;
        }
        replace_node(&mut without, part.key(node), "")?;
        at = span.end;
    }
    Ok(Some((without, anchors)))
}

/// The place of the anchor `found` among paragraphs of the unit counts `lengths`.
fn place_of(found: &Found, lengths: &[usize]) -> Place {
    if let Some(paragraph) = found.paragraph {
        return Place {
            paragraph,
            offset: found.offset,
        };
    }
    let next = Place {
        paragraph: found.began,
        offset: 0,
    };
    let previous = found.began.checked_sub(1).map(|paragraph| Place {
        paragraph,
        offset: lengths.get(paragraph).copied().unwrap_or_default(),
    });
    match (found.kind, previous) {
        (Kind::Start, _) if found.began < lengths.len() => next,
        (_, Some(previous)) => previous,
        _ => next,
    }
}

/// A point of a part where anchors go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Point {
    /// Before the node.
    Before(NodeId),
    /// After the node.
    After(NodeId),
    /// Inside the run `run`, before the character `char` of its content element `child`,
    /// counted without the run's properties.
    InRun {
        run: NodeId,
        child: usize,
        char: usize,
    },
    /// Inside the empty paragraph `paragraph`, which the part writes as one empty-element
    /// tag.
    InEmpty(NodeId),
}

/// The order of points in a part: the byte offset of a point before or after a node, else of
/// the start of the run or paragraph that holds it, then its place inside that run.
pub(super) type Key = (usize, usize, usize, usize);

/// The paragraphs of a redline's main part in one view, to place anchors in.
pub(super) struct Layout<'d> {
    doc: &'d XmlDoc,
    paragraphs: Vec<Paragraph>,
}

impl<'d> Layout<'d> {
    pub(super) fn of(doc: &'d XmlDoc, view: View) -> Option<Self> {
        let paragraphs = Walk::of(doc, view)?.kept();
        Some(Self { doc, paragraphs })
    }

    /// The point where an anchor of the kind `kind` at the place `place` of the view's text
    /// goes. A range start goes before the place's unit, and before a change mark that begins
    /// with it; a range end or reference goes after the unit before the place, inside the
    /// change mark that holds that unit. A place past the end of the text goes to its end.
    pub(super) fn point(&self, place: Place, kind: Kind) -> Option<Point> {
        let last = self.paragraphs.len().checked_sub(1)?;
        let paragraph = self.paragraphs.get(place.paragraph.min(last))?;
        let units = &paragraph.units;
        let offset = if place.paragraph > last {
            units.len()
        } else {
            place.offset.min(units.len())
        };
        let before = units.get(offset);
        let after = offset.checked_sub(1).and_then(|at| units.get(at));
        Some(match (kind, before, after) {
            (Kind::Start, Some(unit), _) => self.before(unit, true),
            (_, _, Some(unit)) => self.after(unit),
            (_, Some(unit), None) => self.before(unit, false),
            (_, None, None) => self.inside(paragraph.node),
        })
    }

    /// The content elements of `run`: its child elements without its properties.
    fn content(&self, run: NodeId) -> Vec<NodeId> {
        (self.doc.child_elements(run))
            .filter(|&child| !self.doc.is(child, W_NS, "rPr"))
            .collect()
    }

    /// The point before `unit`, outside a change mark that begins with it when `hoist`.
    fn before(&self, unit: &Unit, hoist: bool) -> Point {
        let doc = self.doc;
        let Some((run, holder)) = unit.run else {
            return Point::Before(unit.node);
        };
        let content = self.content(run);
        match content.iter().position(|&child| child == unit.node) {
            Some(child) if child > 0 || unit.char > 0 => Point::InRun {
                run,
                child,
                char: unit.char,
            },
            _ => {
                let mark = ["ins", "del", "moveTo", "moveFrom"]
                    .iter()
                    .any(|local| doc.is(holder, W_NS, local));
                let first = doc.child_elements(holder).next() == Some(run);
                Point::Before(if hoist && mark && first { holder } else { run })
            }
        }
    }

    /// The point after `unit`, in the element that holds its run.
    fn after(&self, unit: &Unit) -> Point {
        let doc = self.doc;
        let Some((run, _)) = unit.run else {
            return Point::After(unit.node);
        };
        let content = self.content(run);
        let chars = if doc.is(unit.node, W_NS, "t") || doc.is(unit.node, W_NS, "delText") {
            doc.text_content(unit.node).chars().count()
        } else {
            1
        };
        let last_char = unit.char + 1 >= chars;
        match content.iter().position(|&child| child == unit.node) {
            Some(child) if !last_char => Point::InRun {
                run,
                child,
                char: unit.char + 1,
            },
            Some(child) if child + 1 < content.len() => Point::InRun {
                run,
                child: child + 1,
                char: 0,
            },
            _ => Point::After(run),
        }
    }

    /// The point at the start of the content of the paragraph `paragraph`, which has no text.
    fn inside(&self, paragraph: NodeId) -> Point {
        let doc = self.doc;
        if let Some(properties) = doc.child(paragraph, W_NS, "pPr") {
            return Point::After(properties);
        }
        match doc.children(paragraph).first() {
            Some(&first) => Point::Before(first),
            None => Point::InEmpty(paragraph),
        }
    }

    /// The order of `point` in the part.
    pub(super) fn key(&self, point: Point) -> Key {
        let start = |node| self.doc.span(node).map_or(0, |span| span.start);
        let end = |node| self.doc.span(node).map_or(0, |span| span.end);
        match point {
            Point::Before(node) => (start(node), 0, 0, 0),
            Point::After(node) => (end(node), 0, 0, 0),
            Point::InRun { run, child, char } => (start(run), 1, child, char),
            Point::InEmpty(paragraph) => (start(paragraph), 1, 0, 0),
        }
    }
}

/// One edit of the children of an element of a part, which holds anchors.
enum Edit<'m> {
    /// The run at the place splits at its cuts (content element, character, markup), with the
    /// markup of each cut between the pieces.
    Split(NodeId, Vec<(usize, usize, &'m str)>),
    /// The markup goes in at the place.
    Insert(String),
}

/// `part`, the main part, with the markup of each point of `placed` written at it, in the order
/// of `placed`.
///
/// Each point names an element and a place among its children in the part as read, and the
/// markups of one place go in together, in the order of `placed`. The edits run from the last
/// element of the part as read to the first, and from the last place of an element to the
/// first, so that an edit changes no place of an edit after it; at one place the run splits
/// before the markup goes in before it. A run that splits is read as the edits before left
/// it, with the anchors in the text boxes inside it.
///
/// # Errors
///
/// Returns [`XmlError`] when a point has no place in the part, or when an edit cannot be made.
pub(super) fn written(part: &XmlPart, placed: &[(Point, String)]) -> Result<XmlPart, XmlError> {
    let mut inserted: HashMap<(NodeKey, usize), String> = HashMap::new();
    let mut runs: HashMap<NodeId, Vec<(usize, usize, &str)>> = HashMap::new();
    for (point, markup) in placed {
        let at = match *point {
            Point::Before(node) => place(part, part.key(node))?,
            Point::After(node) => {
                let (parent, index) = place(part, part.key(node))?;
                (parent, index + 1)
            }
            Point::InEmpty(paragraph) => (part.key(paragraph), 0),
            Point::InRun { run, child, char } => {
                runs.entry(run).or_default().push((child, char, markup));
                continue;
            }
        };
        inserted.entry(at).or_default().push_str(markup);
    }
    let mut edits: Vec<((NodeKey, usize), Edit<'_>)> = (inserted.into_iter())
        .map(|(at, markup)| (at, Edit::Insert(markup)))
        .collect();
    for (run, cuts) in runs {
        edits.push((place(part, part.key(run))?, Edit::Split(run, cuts)));
    }
    let start = |key: NodeKey| part.source_span(key).map_or(0, |span| span.start);
    edits.sort_by_key(|((parent, index), edit)| {
        (
            Reverse(start(*parent)),
            Reverse(*index),
            matches!(edit, Edit::Insert(_)),
        )
    });
    let mut out = part.clone();
    for ((parent, index), edit) in edits {
        let (range, markup) = match edit {
            Edit::Insert(markup) => (index..index, markup),
            Edit::Split(run, cuts) => (
                index..index + 1,
                split_run(&out, run, &cuts).ok_or(XmlError::NoSuchNode)?,
            ),
        };
        out.replace_children(parent, range, &markup)?;
    }
    Ok(out)
}

/// The run `run` of the part as read, as `part` now writes it, split at the cuts `cuts`
/// (content element, character, markup), with the markup of each cut between the pieces. Each
/// piece keeps the run's start tag and properties.
fn split_run(part: &XmlPart, run: NodeId, cuts: &[(usize, usize, &str)]) -> Option<String> {
    let doc = part.original();
    let names = Names::of(doc, run);
    let prefix = &names.prefix;
    let open = start_tag(part, run)?;
    let properties = (doc.child(run, W_NS, "rPr"))
        .and_then(|properties| slice(part, properties))
        .unwrap_or_default();
    let content: Vec<NodeId> = (doc.child_elements(run))
        .filter(|&child| !doc.is(child, W_NS, "rPr"))
        .collect();
    let mut out = format!("{open}{properties}");
    for (index, &child) in content.iter().enumerate() {
        let mut here: Vec<(usize, &str)> = (cuts.iter())
            .filter(|(at, _, _)| *at == index)
            .map(|&(_, char, markup)| (char, markup))
            .collect();
        here.sort_by_key(|&(char, _)| char);
        let text_local = ["t", "delText"]
            .into_iter()
            .find(|local| doc.is(child, W_NS, local));
        let Some(local) = text_local.filter(|_| here.iter().any(|&(char, _)| char > 0)) else {
            for (_, markup) in here {
                let _ = write!(out, "</{prefix}r>{markup}{open}{properties}");
            }
            out.push_str(&slice(part, child)?);
            continue;
        };
        let text: Vec<char> = doc.text_content(child).chars().collect();
        let mut from = 0;
        for (char, markup) in here {
            let piece: String = text.get(from..char)?.iter().collect();
            if !piece.is_empty() {
                out.push_str(&text_element(prefix, local, &piece));
            }
            let _ = write!(out, "</{prefix}r>{markup}{open}{properties}");
            from = char;
        }
        let rest: String = text.get(from..)?.iter().collect();
        out.push_str(&text_element(prefix, local, &rest));
    }
    let _ = write!(out, "</{prefix}r>");
    Some(out)
}

fn text_element(prefix: &str, local: &str, text: &str) -> String {
    format!(
        "<{prefix}{local} xml:space=\"preserve\">{}</{prefix}{local}>",
        escaped(text)
    )
}

#[cfg(test)]
mod tests;
