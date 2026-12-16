//! The text of a paragraph as its source holds it, and the map between that text and the XML
//! that holds it (**Text source map**). One walk reads it for the edits of `foffice`, on the part
//! as read, and for the editor, on a version of an editable part: the text of its `w:t`
//! elements as the layout reads them, a tab or a break as one character, an object in its text
//! line as one object replacement character, the elements without text between them, and the containers of runs whose edges a range of text may not cross. It is
//! the text of the paragraph with its tracked changes accepted: deleted text and properties are
//! no text of it.

use f_office_xml::{NodeKey, XmlPart};

use crate::body::{ElementText, alternate_branch, read_text_element};
use crate::ns::{M, MC, W, WP, XML};
use crate::revisions::MarkupMode;
use crate::source_tree::{SourceTree, text_nodes};
use crate::text::OBJECT_REPLACEMENT;

#[cfg(test)]
mod tests;

/// The elements that stand in the text as one character, which a match may not cross.
const ONE_CHARACTER: [(&str, char); 4] =
    [("tab", '\t'), ("ptab", '\t'), ("br", '\n'), ("cr", '\n')];

/// The elements that have no text in the paragraph, which a match may not cross.
const NO_TEXT: [&str; 8] = [
    "instrText",
    "fldChar",
    "sym",
    "footnoteReference",
    "endnoteReference",
    "commentReference",
    "noBreakHyphen",
    "softHyphen",
];

/// The elements that hold runs, whose edges a match may not cross: a match across a
/// hyperlink's edge would split the link.
const CONTAINERS: [&str; 5] = ["hyperlink", "sdt", "smartTag", "fldSimple", "customXml"];

/// The elements of a paragraph whose content is no text of it: properties and revision history
/// records.
const SKIPPED: [&str; 16] = [
    "pPr",
    "rPr",
    "sdtPr",
    "sdtEndPr",
    "rPrChange",
    "pPrChange",
    "sectPrChange",
    "tblPrChange",
    "tblPrExChange",
    "tblGridChange",
    "trPrChange",
    "tcPrChange",
    "numberingChange",
    "cellIns",
    "cellDel",
    "cellMerge",
];

/// Which content of a paragraph's tracked changes is text of it, as the reader reads the
/// paragraph in a markup mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Changes {
    /// Inserted and moved-in content is text, deleted and moved-away content is not.
    Accepted,
    /// Inserted, moved-in, deleted and moved-away content are all text.
    Shown,
    /// Deleted and moved-away content is text, inserted and moved-in content is not.
    Rejected,
}

impl Changes {
    /// The changes that the reader reads as text in `mode`.
    pub(crate) const fn of(mode: MarkupMode) -> Self {
        match mode {
            MarkupMode::NoMarkup | MarkupMode::SimpleMarkup => Self::Accepted,
            MarkupMode::AllMarkup => Self::Shown,
            MarkupMode::Original => Self::Rejected,
        }
    }

    /// Whether the content of the element `local` of a tracked change is text of the paragraph.
    fn keeps(self, local: &str) -> bool {
        match crate::authors::InlineChange::of(local) {
            Some(change) if change.removed() => self != Self::Accepted,
            Some(_) => self != Self::Rejected,
            None => true,
        }
    }
}

/// The elements whose content is another story or an object.
const OTHER_STORIES: [(&str, &str); 4] = [
    (W, "drawing"),
    (W, "pict"),
    (W, "object"),
    (MC, "AlternateContent"),
];

/// Whether `node` is an element whose content is another story or an object.
pub(crate) fn is_other_story<T: SourceTree>(tree: &T, node: T::Node) -> bool {
    OTHER_STORIES
        .iter()
        .any(|(namespace, local)| tree.is(node, namespace, local))
}

/// Whether the object or other story `node` stands in its text line, where the layout shows it
/// as one object, as the reader reads it: a `w:drawing` that holds an inline drawing
/// (`wp:inline`), a `w:pict` or a `w:object` whose shape stands in its line, and alternate
/// content whose branch that F-Office shows holds one. A floating one stands out of the line,
/// at its place on the page.
fn stands_in_line<T: SourceTree>(tree: &T, node: T::Node) -> bool {
    if tree.is(node, W, "drawing") {
        return tree
            .element_children(node)
            .any(|child| tree.is(child, WP, "inline"));
    }
    if tree.is(node, MC, "AlternateContent") {
        return alternate_branch(tree, node).is_some_and(|branch| {
            tree.element_children(branch)
                .any(|child| is_other_story(tree, child) && stands_in_line(tree, child))
        });
    }
    crate::vml::stands_in_line(tree, node)
}

/// Enclosing insertion wrapper (`w:ins` or `w:moveTo`) for a live text piece.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InsContext<N> {
    pub(crate) node: N,
    pub(crate) id: String,
    pub(crate) author: String,
    pub(crate) date: Option<String>,
    pub(crate) local: &'static str,
}

/// One `w:t` element of a paragraph, with its read text, raw boundaries, enclosing run,
/// enclosing insertion wrapper (if any), and the containers that hold it.
pub(crate) struct Piece<N> {
    pub(crate) node: N,
    /// Enclosing `w:r` element, if present.
    pub(crate) run: Option<N>,
    /// Enclosing `w:ins` or `w:moveTo` element, if present.
    pub(crate) enclosing_ins: Option<InsContext<N>>,
    /// Where its read text starts in the paragraph's text, in bytes.
    pub(crate) start: usize,
    pub(crate) elem: ElementText,
    /// The containers that hold it, from the outermost.
    pub(crate) containers: Vec<N>,
}

impl<N> Piece<N> {
    /// Where its read text ends in the paragraph's text, in bytes.
    pub(crate) fn end(&self) -> usize {
        self.start + self.elem.text.len()
    }
}

/// An element that a match may not cross, where it stands in the paragraph's text.
pub(crate) struct Stop<N> {
    /// Where it stands, in bytes.
    pub(crate) at: usize,
    /// The bytes that it takes in the text: one character's, or none.
    pub(crate) width: usize,
    pub(crate) element: &'static str,
    /// The element, or for a literal tab in a `w:t` that preserves space, the `w:t`.
    pub(crate) node: N,
}

/// An operation on a range of a paragraph's text where it stands in the paragraph's walk (a
/// **placed cut**): the range that it replaces (empty for an addition), the indexes of the first
/// and the last piece that it touches, its order among the cuts at one place, its operation and
/// its new text.
pub(crate) struct PlacedCut<'o> {
    /// The range of the paragraph's text that it replaces, in bytes.
    pub(crate) range: std::ops::Range<usize>,
    /// The index of the first piece that it touches.
    pub(crate) piece: usize,
    /// The index of the last piece that it touches.
    pub(crate) last_piece: usize,
    /// Its order among the cuts at one place: an addition after a range first, then an addition
    /// before a range, then a change of a range.
    pub(crate) order: u8,
    /// The index of its operation in its list, from 0.
    pub(crate) edit: usize,
    /// Its new text.
    pub(crate) with: &'o str,
}

/// The text of a paragraph as the replaces see it (accepted-text projection).
pub(crate) struct Walk<N> {
    pub(crate) text: String,
    pub(crate) pieces: Vec<Piece<N>>,
    pub(crate) stops: Vec<Stop<N>>,
    /// Whether the paragraph holds an equation, whose text the walk leaves out: the text block
    /// shows it as the reader reads the math, such as a matrix's entries one after the other,
    /// which is no text of a `w:t`.
    pub(crate) equations: bool,
}

/// Where a walk is in the paragraph: the space rule, the run and insertion that hold it, and the
/// containers around it.
struct Context<'c, N> {
    preserve: bool,
    changes: Changes,
    run: Option<N>,
    ins: Option<&'c InsContext<N>>,
}

impl<N: Copy + Eq + std::fmt::Debug> Walk<N> {
    /// The walk of the paragraph `paragraph` of `tree`, inside which `xml:space="preserve"`
    /// holds when `preserve` does, whose text holds the content of the tracked changes that
    /// `changes` keeps.
    pub(crate) fn of<T: SourceTree<Node = N>>(
        tree: &T,
        paragraph: N,
        preserve: bool,
        changes: Changes,
    ) -> Self {
        let mut walk = Self {
            text: String::new(),
            pieces: Vec::new(),
            stops: Vec::new(),
            equations: false,
        };
        let context = Context {
            preserve,
            changes,
            run: None,
            ins: None,
        };
        walk.visit(tree, paragraph, &context, &mut Vec::new());
        walk
    }

    fn visit<T: SourceTree<Node = N>>(
        &mut self,
        tree: &T,
        node: N,
        context: &Context<'_, N>,
        containers: &mut Vec<N>,
    ) {
        let preserve = match tree.attribute(node, Some(XML), "space") {
            Some(space) => space == "preserve",
            None => context.preserve,
        };
        let inner = Context {
            preserve,
            ..*context
        };
        for child in tree.element_children(node) {
            self.visit_element(tree, child, &inner, containers);
        }
    }

    fn visit_element<T: SourceTree<Node = N>>(
        &mut self,
        tree: &T,
        node: N,
        context: &Context<'_, N>,
        containers: &mut Vec<N>,
    ) {
        let shown_deletion = context.changes != Changes::Accepted && tree.is(node, W, "delText");
        if tree.is(node, W, "t") || shown_deletion {
            self.push_text(tree, node, context, containers);
            return;
        }
        if self.visit_leaf_or_skip(tree, node, context.changes) {
            return;
        }
        if tree.is(node, W, "ins") || tree.is(node, W, "moveTo") {
            let ins = ins_context(tree, node);
            let inner = Context {
                ins: Some(&ins),
                ..*context
            };
            self.visit(tree, node, &inner, containers);
        } else if tree.is(node, W, "r") {
            let inner = Context {
                run: Some(node),
                ..*context
            };
            self.visit(tree, node, &inner, containers);
        } else {
            let local = tree.local_name(node).unwrap_or("");
            let is_container = CONTAINERS.contains(&local) && tree.is(node, W, local);
            if is_container {
                containers.push(node);
            }
            self.visit(tree, node, context, containers);
            if is_container {
                containers.pop();
            }
        }
    }

    /// Handles leaf stop elements and skipped elements, and the content of the tracked changes
    /// that `changes` does not keep, returning `true` if handled.
    fn visit_leaf_or_skip<T: SourceTree<Node = N>>(
        &mut self,
        tree: &T,
        node: N,
        changes: Changes,
    ) -> bool {
        if let Some((element, character)) = ONE_CHARACTER
            .iter()
            .find(|(name, _)| tree.is(node, W, name))
        {
            self.stop(element, character.len_utf8(), node);
            self.text.push(*character);
            return true;
        }
        if let Some(element) = NO_TEXT.iter().find(|name| tree.is(node, W, name)) {
            self.stop(element, 0, node);
            return true;
        }
        if changes != Changes::Accepted && tree.is(node, W, "delInstrText") {
            self.stop("instrText", 0, node);
            return true;
        }
        if tree.is(node, M, "oMath") || tree.is(node, M, "oMathPara") {
            self.equations = true;
            self.stop("oMath", 0, node);
            return true;
        }
        if is_other_story(tree, node) {
            self.object(tree, node);
            return true;
        }
        let local = tree.local_name(node).unwrap_or("");
        SKIPPED.iter().any(|name| tree.is(node, W, name))
            || (!changes.keeps(local) && tree.is(node, W, local))
    }

    fn push_text<T: SourceTree<Node = N>>(
        &mut self,
        tree: &T,
        node: N,
        context: &Context<'_, N>,
        containers: &[N],
    ) {
        let elem = read_text_element(tree, node, context.preserve);
        let start = self.text.len();
        if elem.preserve {
            for (offset, _) in elem.text.match_indices('\t') {
                self.stops.push(Stop {
                    at: start + offset,
                    width: 1,
                    element: element_name("tab"),
                    node,
                });
            }
        }
        self.text.push_str(&elem.text);
        self.pieces.push(Piece {
            node,
            run: context.run,
            enclosing_ins: context.ins.cloned(),
            start,
            elem,
            containers: containers.to_vec(),
        });
    }

    /// Adds the walk `next`, of the paragraph whose content follows this one's, after this one.
    fn append(&mut self, next: Self) {
        let shift = self.text.len();
        self.text.push_str(&next.text);
        self.pieces.extend(next.pieces.into_iter().map(|mut piece| {
            piece.start += shift;
            piece
        }));
        self.stops.extend(next.stops.into_iter().map(|mut stop| {
            stop.at += shift;
            stop
        }));
        self.equations |= next.equations;
    }

    /// Adds the object or other story `node` as a stop: one object replacement character where
    /// it stands in its text line ([`stands_in_line`]), and no text where it floats.
    fn object<T: SourceTree<Node = N>>(&mut self, tree: &T, node: N) {
        let element = tree.local_name(node).unwrap_or("drawing");
        if stands_in_line(tree, node) {
            self.stop(element, OBJECT_REPLACEMENT.len_utf8(), node);
            self.text.push(OBJECT_REPLACEMENT);
        } else {
            self.stop(element, 0, node);
        }
    }

    fn stop(&mut self, element: &str, width: usize, node: N) {
        let element = element_name(element);
        self.stops.push(Stop {
            at: self.text.len(),
            width,
            element,
            node,
        });
    }
}

/// Builds an [`InsContext`] for a `<w:ins>` or `<w:moveTo>` element.
fn ins_context<T: SourceTree>(tree: &T, node: T::Node) -> InsContext<T::Node> {
    InsContext {
        node,
        id: tree.attribute(node, Some(W), "id").unwrap_or("").to_owned(),
        author: tree
            .attribute(node, Some(W), "author")
            .unwrap_or("")
            .to_owned(),
        date: tree.attribute(node, Some(W), "date").map(str::to_owned),
        local: if tree.is(node, W, "ins") {
            "ins"
        } else {
            "moveTo"
        },
    }
}

/// The qualified name of a WordprocessingML element of the lists above, for a message.
pub(crate) fn element_name(local: &str) -> &'static str {
    const NAMES: [&str; 21] = [
        "w:tab",
        "w:ptab",
        "w:br",
        "w:cr",
        "w:instrText",
        "w:fldChar",
        "w:sym",
        "w:footnoteReference",
        "w:endnoteReference",
        "w:commentReference",
        "w:noBreakHyphen",
        "w:softHyphen",
        "w:drawing",
        "w:object",
        "w:hyperlink",
        "w:sdt",
        "w:smartTag",
        "w:fldSimple",
        "w:customXml",
        "w:t",
        "m:oMath",
    ];
    let local = local.trim_start_matches("w:");
    NAMES
        .iter()
        .find(|name| name.get(2..) == Some(local))
        .copied()
        .unwrap_or("w:drawing")
}

/// Which side of a boundary a position of a paragraph's text takes where two places of its
/// source meet there, such as the end of one `w:t` and the start of the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Affinity {
    /// The place before the boundary: the end of what comes before it.
    Before,
    /// The place after the boundary: the start of what comes after it.
    After,
}

/// A place in the source of a paragraph's text (**Source position**).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SourcePosition {
    /// In the text of a text node of a `w:t` element: the byte offset in that node's text.
    Text {
        /// The text node.
        node: NodeKey,
        /// The byte offset in its text, on a boundary of its characters.
        offset: usize,
    },
    /// Before or after an element that stands in the text as one character or as none, such
    /// as a `w:tab`, a `w:br` or a `w:drawing`, where no text of a `w:t` meets the place.
    Beside {
        /// The element.
        element: NodeKey,
        /// Whether the place is after the element.
        after: bool,
    },
    /// The end of the content of a paragraph that holds no text and no such element.
    Empty {
        /// The paragraph.
        paragraph: NodeKey,
    },
}

/// The text of a paragraph of a version of an editable part, with the map between the bytes of
/// that text and the places of its source (**Text source map**).
#[non_exhaustive]
pub struct TextSourceMap {
    paragraph: NodeKey,
    walk: Walk<NodeKey>,
    /// The text nodes of each piece's `w:t`, in order, with where each starts in the `w:t`'s
    /// text.
    nodes: Vec<Vec<(NodeKey, usize)>>,
}

impl std::fmt::Debug for TextSourceMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextSourceMap")
            .field("paragraph", &self.paragraph)
            .field("text", &self.walk.text)
            .finish_non_exhaustive()
    }
}

impl TextSourceMap {
    /// The map of the paragraph `paragraph` of the current version of `part`, whose text holds
    /// the content of its tracked changes that a reader shows in `markup`.
    #[must_use]
    pub fn of(part: &XmlPart, paragraph: NodeKey, markup: MarkupMode) -> Self {
        Self::build(part, &[paragraph], paragraph, Changes::of(markup))
    }

    /// The map of the paragraph whose content the paragraphs `segments` of the current version
    /// of `part` give, in order, as a paragraph whose deleted mark joins it to the next one
    /// gives its content to that one; the last is the paragraph's own element. `None` for no
    /// segments.
    #[must_use]
    pub fn of_segments(part: &XmlPart, segments: &[NodeKey], markup: MarkupMode) -> Option<Self> {
        let paragraph = *segments.last()?;
        Some(Self::build(part, segments, paragraph, Changes::of(markup)))
    }

    /// The map of the paragraph `paragraph`, whose content its `segments` give.
    fn build(part: &XmlPart, segments: &[NodeKey], paragraph: NodeKey, changes: Changes) -> Self {
        let mut walk = Walk {
            text: String::new(),
            pieces: Vec::new(),
            stops: Vec::new(),
            equations: false,
        };
        for segment in segments {
            let preserve = inherited_preserve(part, *segment);
            walk.append(Walk::of(part, *segment, preserve, changes));
        }
        let nodes = walk
            .pieces
            .iter()
            .map(|piece| {
                let mut at = 0;
                text_nodes(part, piece.node)
                    .into_iter()
                    .map(|node| {
                        let start = at;
                        at += part.text(node).map_or(0, |text| text.len());
                        (node, start)
                    })
                    .collect()
            })
            .collect();
        Self {
            paragraph,
            walk,
            nodes,
        }
    }

    /// The paragraph.
    #[must_use]
    pub const fn paragraph(&self) -> NodeKey {
        self.paragraph
    }

    /// The walk of the paragraph's text: its pieces of text and the elements between them.
    pub(crate) const fn walk(&self) -> &Walk<NodeKey> {
        &self.walk
    }

    /// The text nodes of the piece `index`, in order, each with where it starts in the text of
    /// its `w:t` as written.
    pub(crate) fn piece_nodes(&self, index: usize) -> &[(NodeKey, usize)] {
        self.nodes.get(index).map_or(&[], Vec::as_slice)
    }

    /// The paragraph's text: the text of its `w:t` elements as the layout reads them, a tab as
    /// `\t`, a break as `\n` and an object in its text line as U+FFFC, with its tracked changes
    /// accepted.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.walk.text
    }

    /// The place of the source at the byte `at` of the text, on a boundary of its characters,
    /// taking the side `affinity` where two places meet; `None` past the end of the text or off
    /// a boundary of its characters.
    #[must_use]
    pub fn position(&self, at: usize, affinity: Affinity) -> Option<SourcePosition> {
        if !self.walk.text.is_char_boundary(at) {
            return None;
        }
        let pieces = self.walk.pieces.iter().enumerate();
        let mut touching = pieces.filter(|(_, piece)| piece.start <= at && at <= piece.end());
        let found = match affinity {
            Affinity::Before => touching.next(),
            Affinity::After => touching.next_back(),
        };
        if let Some((index, piece)) = found {
            return self.in_piece(index, piece, at);
        }
        Some(self.beside(at, affinity))
    }

    /// The byte of the text at the place `position` of the source; `None` for a place outside
    /// the paragraph's text.
    #[must_use]
    pub fn offset(&self, position: SourcePosition) -> Option<usize> {
        match position {
            SourcePosition::Text { node, offset } => self.text_offset(node, offset),
            SourcePosition::Beside { element, after } => {
                let stop = self.walk.stops.iter().find(|stop| stop.node == element)?;
                Some(stop.at + if after { stop.width } else { 0 })
            }
            SourcePosition::Empty { paragraph } => {
                (paragraph == self.paragraph && self.walk.text.is_empty()).then_some(0)
            }
        }
    }

    /// The place in the piece `index` at the byte `at` of the text.
    fn in_piece(&self, index: usize, piece: &Piece<NodeKey>, at: usize) -> Option<SourcePosition> {
        let trimmed = piece.elem.raw_offset(at - piece.start);
        let raw = piece.elem.lead + trimmed;
        let nodes = self.nodes.get(index)?;
        let (node, start) = nodes
            .iter()
            .rev()
            .find(|(_, start)| *start <= raw)
            .or_else(|| nodes.first())?;
        Some(SourcePosition::Text {
            node: *node,
            offset: raw - start,
        })
    }

    /// The place beside an element at the byte `at` of the text, where no text of a `w:t`
    /// meets it.
    fn beside(&self, at: usize, affinity: Affinity) -> SourcePosition {
        let stops = &self.walk.stops;
        let before = stops.iter().rev().find(|stop| stop.at + stop.width == at);
        let after = stops.iter().find(|stop| stop.at == at);
        let chosen = match affinity {
            Affinity::Before => before
                .map(|stop| (stop, true))
                .or(after.map(|stop| (stop, false))),
            Affinity::After => after
                .map(|stop| (stop, false))
                .or(before.map(|stop| (stop, true))),
        };
        chosen.map_or(
            SourcePosition::Empty {
                paragraph: self.paragraph,
            },
            |(stop, after)| SourcePosition::Beside {
                element: stop.node,
                after,
            },
        )
    }

    /// The byte of the text at the byte `offset` of the text node `node`.
    fn text_offset(&self, node: NodeKey, offset: usize) -> Option<usize> {
        let (index, start) = self.nodes.iter().enumerate().find_map(|(index, nodes)| {
            let (_, start) = nodes.iter().find(|(key, _)| *key == node)?;
            Some((index, *start))
        })?;
        let piece = self.walk.pieces.get(index)?;
        let trimmed = (start + offset)
            .saturating_sub(piece.elem.lead)
            .min(piece.elem.trimmed.len());
        Some(piece.start + piece.elem.text_offset(trimmed))
    }
}

/// Whether `xml:space="preserve"` holds at the element `node` of `part` from its ancestors.
pub(crate) fn inherited_preserve(part: &XmlPart, node: NodeKey) -> bool {
    let mut at = part.parent(node);
    while let Some(element) = at {
        if let Some(space) = part.attribute(element, Some(XML), "space") {
            return space == "preserve";
        }
        at = part.parent(element);
    }
    false
}
