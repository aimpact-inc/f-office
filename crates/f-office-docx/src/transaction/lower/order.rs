//! What the edits of properties share: the order of the children of each element of properties
//! in the schemas of ECMA-376 Part 1, a child set or removed at its place in that order, the
//! paragraphs of a range in the order of the document, and the runs of a range, split where the
//! range starts and ends.

use std::fmt::Write as _;
use std::ops::Range;

use f_office_xml::{NodeKey, escaped};

use super::super::markup::{index_in_parent, w_child, w_name};
use super::super::{EditRange, Refusal};
use super::{Work, first_key, piece_of, segments};
use crate::ns::W;
use crate::text_source::{Affinity, SourcePosition, TextSourceMap, is_other_story};

/// The children of a run's properties and of a paragraph mark's properties (`w:rPr`), in the
/// order of `CT_ParaRPr` (ECMA-376 Part 1, 17.3.1.29): the tracked changes of a mark, the
/// properties of `EG_RPrBase`, then the record of earlier properties.
pub(super) const RUN: &[&str] = &[
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
    "rPrChange",
];

/// The children of a paragraph's properties (`w:pPr`), in the order of `CT_PPr` (ECMA-376
/// Part 1, 17.3.1.26): those of `CT_PPrBase`, then the mark's properties, the section's end and
/// the record of earlier properties.
pub(super) const PARAGRAPH: &[&str] = &[
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "framePr",
    "widowControl",
    "numPr",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "bidi",
    "adjustRightInd",
    "snapToGrid",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "suppressOverlap",
    "jc",
    "textDirection",
    "textAlignment",
    "textboxTightWrap",
    "outlineLvl",
    "divId",
    "cnfStyle",
    "rPr",
    "sectPr",
    "pPrChange",
];

/// The children of a paragraph's borders (`w:pBdr`), in the order of `CT_PBdr` (ECMA-376
/// Part 1, 17.3.1.24).
pub(super) const PARAGRAPH_BORDERS: &[&str] = &["top", "left", "bottom", "right", "between", "bar"];

/// The children of a list reference (`w:numPr`), in the order of `CT_NumPr` (ECMA-376 Part 1,
/// 17.3.1.19).
pub(super) const LIST_REFERENCE: &[&str] = &["ilvl", "numId", "numberingChange", "ins"];

/// The children of a section's properties (`w:sectPr`), in the order of `CT_SectPr` (ECMA-376
/// Part 1, 17.6.17): the references to headers and footers, the section's properties, then the
/// record of earlier properties.
pub(super) const SECTION: &[&str] = &[
    "headerReference",
    "footerReference",
    "footnotePr",
    "endnotePr",
    "type",
    "pgSz",
    "pgMar",
    "paperSrc",
    "pgBorders",
    "lnNumType",
    "pgNumType",
    "cols",
    "formProt",
    "vAlign",
    "noEndnote",
    "titlePg",
    "textDirection",
    "bidi",
    "rtlGutter",
    "docGrid",
    "printerSettings",
    "sectPrChange",
];

/// The children of a cell's properties (`w:tcPr`), in the order of `CT_TcPr` (ECMA-376 Part 1,
/// 17.4.70).
pub(super) const CELL: &[&str] = &[
    "cnfStyle",
    "tcW",
    "gridSpan",
    "hMerge",
    "vMerge",
    "tcBorders",
    "shd",
    "noWrap",
    "tcMar",
    "textDirection",
    "tcFitText",
    "vAlign",
    "hideMark",
    "headers",
    "cellIns",
    "cellDel",
    "cellMerge",
    "tcPrChange",
];

/// The children of a cell's borders (`w:tcBorders`), in the order of `CT_TcBorders` in the
/// schemas of ECMA-376 Part 1, where `start` and `end` are the names of `left` and `right` in the
/// strict schema.
pub(super) const CELL_BORDERS: &[&str] = &[
    "top", "start", "left", "bottom", "end", "right", "insideH", "insideV", "tl2br", "tr2bl",
];

/// The children of a row (`w:tr`) before its cells, in the order of `CT_Row` (ECMA-376 Part 1,
/// 17.4.79).
pub(super) const ROW: &[&str] = &["tblPrEx", "trPr"];

/// The children of a row's properties (`w:trPr`), in the order of `CT_TrPr` in the schemas of
/// ECMA-376 Part 1: the properties, which may come in any order and stay where they are, then the
/// tracked changes of the row and the record of earlier properties.
pub(super) const ROW_PROPERTIES: &[&str] = &[
    "cnfStyle",
    "divId",
    "gridBefore",
    "gridAfter",
    "wBefore",
    "wAfter",
    "cantSplit",
    "trHeight",
    "tblHeader",
    "tblCellSpacing",
    "jc",
    "hidden",
    "ins",
    "del",
    "trPrChange",
];

/// The elements that hold a story, at which the walk of a range's paragraphs stops.
const STORY_ROOTS: [&str; 7] = [
    "body",
    "txbxContent",
    "hdr",
    "ftr",
    "footnote",
    "endnote",
    "comment",
];

/// The prefix with its colon of the qualified name `name` of a WordprocessingML element, which
/// its attributes take: an attribute of a namespace needs a prefix.
pub(super) fn w_prefix(name: &str) -> Result<String, Refusal> {
    name.split_once(':')
        .map(|(prefix, _)| format!("{prefix}:"))
        .ok_or_else(|| Refusal::Xml(f_office_xml::Error::UnboundNamespace(W.to_owned())))
}

/// Whether `value` is a color of six hexadecimal digits or `auto` (`ST_HexColor`, ECMA-376
/// Part 1, 17.18.38).
pub(super) fn is_color(value: &str) -> bool {
    value == "auto" || f_office_paint::Rgb::from_hex(value).is_some()
}

impl Work<'_> {
    /// The markup of an empty element `w:{local}` among the children of `at` with the
    /// WordprocessingML attributes `attributes`, each a local name and its value.
    pub(super) fn w_element(
        &self,
        at: NodeKey,
        local: &str,
        attributes: &[(&str, &str)],
    ) -> Result<String, Refusal> {
        let name = w_name(&self.part, at, local)?;
        let prefix = w_prefix(&name)?;
        let mut markup = format!("<{name}");
        for (attribute, value) in attributes {
            let _ = write!(markup, " {prefix}{attribute}=\"{}\"", escaped(value));
        }
        markup.push_str("/>");
        Ok(markup)
    }

    /// The index among the children of `parent` where its child `w:{local}` goes in the order
    /// `order`: before its first child that comes later in the order. A child that the order
    /// does not name stays where it is.
    pub(super) fn ordered_index(&self, parent: NodeKey, order: &[&str], local: &str) -> usize {
        let rank = |name: &str| order.iter().position(|known| *known == name);
        let Some(own) = rank(local) else {
            return self.part.child_count(parent);
        };
        self.part
            .children(parent)
            .position(|child| {
                self.part
                    .name(child)
                    .filter(|name| name.namespace == Some(W))
                    .and_then(|name| rank(name.local))
                    .is_some_and(|other| other > own)
            })
            .unwrap_or_else(|| self.part.child_count(parent))
    }

    /// The child `w:{local}` of `parent`, added empty at its place in `order` when `parent`
    /// has none.
    pub(super) fn ensure_child(
        &mut self,
        parent: NodeKey,
        order: &[&str],
        local: &str,
    ) -> Result<NodeKey, Refusal> {
        if let Some(child) = w_child(&self.part, parent, local) {
            return Ok(child);
        }
        let markup = format!("<{}/>", w_name(&self.part, parent, local)?);
        let index = self.ordered_index(parent, order, local);
        let keys = self.part.replace_children(parent, index..index, &markup)?;
        first_key(&keys)
    }

    /// Puts a new empty element `w:{local}` with the attributes `attributes` in place of the
    /// child `w:{local}` of `parent`, or at its place in `order` when `parent` has none, and
    /// gives it.
    pub(super) fn set_child(
        &mut self,
        parent: NodeKey,
        order: &[&str],
        local: &str,
        attributes: &[(&str, &str)],
    ) -> Result<NodeKey, Refusal> {
        let markup = self.w_element(parent, local, attributes)?;
        let own =
            w_child(&self.part, parent, local).and_then(|child| index_in_parent(&self.part, child));
        let range = if let Some(index) = own {
            index..index + 1
        } else {
            let index = self.ordered_index(parent, order, local);
            index..index
        };
        let keys = self.part.replace_children(parent, range, &markup)?;
        first_key(&keys)
    }

    /// Sets the on and off property `w:{local}` of `parent` (`ST_OnOff`): on writes the element
    /// alone, off writes it with the value `0`, and `None` removes it.
    pub(super) fn set_toggle(
        &mut self,
        parent: NodeKey,
        order: &[&str],
        local: &str,
        value: Option<bool>,
    ) -> Result<(), Refusal> {
        match value {
            Some(true) => self.set_child(parent, order, local, &[]).map(drop),
            Some(false) => self
                .set_child(parent, order, local, &[("val", "0")])
                .map(drop),
            None => self.remove_children(parent, &[local]),
        }
    }

    /// Sets the property `w:{local}` of `parent` with the value `w:val`, or removes it for
    /// `None`.
    pub(super) fn set_value(
        &mut self,
        parent: NodeKey,
        order: &[&str],
        local: &str,
        value: Option<&str>,
    ) -> Result<(), Refusal> {
        match value {
            Some(value) => self
                .set_child(parent, order, local, &[("val", value)])
                .map(drop),
            None => self.remove_children(parent, &[local]),
        }
    }

    /// Removes `element` when no element stands among its children.
    pub(super) fn remove_if_empty(&mut self, element: NodeKey) -> Result<(), Refusal> {
        let empty = self
            .part
            .children(element)
            .all(|child| self.part.name(child).is_none());
        if empty && self.part.parent(element).is_some() {
            self.remove(element)?;
        }
        Ok(())
    }

    /// The properties of the paragraph `paragraph` (`w:pPr`), added empty as its first child
    /// when it has none.
    pub(super) fn paragraph_properties(&mut self, paragraph: NodeKey) -> Result<NodeKey, Refusal> {
        match w_child(&self.part, paragraph, "pPr") {
            Some(properties) => Ok(properties),
            None => self.new_properties(paragraph),
        }
    }

    /// The properties of the run `run` (`w:rPr`), added empty as its first child when it has
    /// none.
    pub(super) fn run_properties(&mut self, run: NodeKey) -> Result<NodeKey, Refusal> {
        if let Some(properties) = w_child(&self.part, run, "rPr") {
            return Ok(properties);
        }
        let markup = format!("<{}/>", w_name(&self.part, run, "rPr")?);
        let keys = self.part.replace_children(run, 0..0, &markup)?;
        first_key(&keys)
    }

    /// The properties of the mark of the paragraph `paragraph` (`w:pPr/w:rPr`), added empty
    /// at their place when it has none.
    pub(super) fn mark_properties(&mut self, paragraph: NodeKey) -> Result<NodeKey, Refusal> {
        let properties = self.paragraph_properties(paragraph)?;
        self.ensure_child(properties, PARAGRAPH, "rPr")
    }

    /// The paragraphs of the range `range`, in the order of the document, from the paragraph
    /// where it starts to the paragraph where it ends: within one story, in and out of tables
    /// and content controls.
    pub(super) fn range_paragraphs(&self, range: EditRange) -> Result<Vec<NodeKey>, Refusal> {
        let (first, last) = (range.start.paragraph, range.end.paragraph);
        self.text_map(first)?;
        self.text_map(last)?;
        let stop = segments(&self.part, last, self.markup_mode)
            .first()
            .copied()
            .unwrap_or(last);
        let mut found = vec![first];
        let mut at = first;
        while at != last {
            let next = self.next_paragraph(at).ok_or(Refusal::Backward)?;
            if next == stop && stop != last {
                found.push(last);
                break;
            }
            found.push(next);
            at = next;
        }
        if first == last && range.start.offset > range.end.offset {
            return Err(Refusal::Backward);
        }
        Ok(found)
    }

    /// The paragraphs that formatting, list, hyperlink-removal, and section edits over `range`
    /// apply to: [`Self::range_paragraphs`], excluding a trailing `range.end.paragraph` when
    /// `range` ends at its byte 0 without entering its text
    /// ([`EditRange::ends_at_paragraph_start`]).
    pub(super) fn formatted_paragraphs(&self, range: EditRange) -> Result<Vec<NodeKey>, Refusal> {
        let mut found = self.range_paragraphs(range)?;
        if range.ends_at_paragraph_start() && found.len() > 1 {
            found.pop();
        }
        Ok(found)
    }

    /// The next paragraph after `paragraph` in the order of its story.
    fn next_paragraph(&self, paragraph: NodeKey) -> Option<NodeKey> {
        let mut node = paragraph;
        loop {
            let parent = self.part.parent(node)?;
            let index = index_in_parent(&self.part, node)?;
            let found = self
                .part
                .children(parent)
                .skip(index + 1)
                .find_map(|sibling| self.first_paragraph_within(sibling));
            if found.is_some() {
                return found;
            }
            if STORY_ROOTS
                .iter()
                .any(|local| self.part.is(parent, W, local))
            {
                return None;
            }
            node = parent;
        }
    }

    /// The first paragraph within `node`, itself among them, outside the elements of other
    /// stories.
    pub(super) fn first_paragraph_within(&self, node: NodeKey) -> Option<NodeKey> {
        if self.part.is(node, W, "p") {
            return Some(node);
        }
        if self.part.name(node).is_none() || is_other_story(&self.part, node) {
            return None;
        }
        self.part
            .children(node)
            .find_map(|child| self.first_paragraph_within(child))
    }

    /// The bytes of the text of `paragraph` that `range` holds: from its start in the first
    /// paragraph, to its end in the last, and the whole text in the others.
    pub(super) fn local_range(
        &self,
        range: EditRange,
        paragraph: NodeKey,
    ) -> Result<Range<usize>, Refusal> {
        let length = self.text_map(paragraph)?.text().len();
        let start = if paragraph == range.start.paragraph {
            range.start.offset
        } else {
            0
        };
        let end = if paragraph == range.end.paragraph {
            range.end.offset
        } else {
            length
        };
        if start > length || end > length {
            return Err(Refusal::OffText);
        }
        Ok(start..end.max(start))
    }

    /// Splits the run that holds the place between the bytes `offset - 1` and `offset` of the
    /// text of `paragraph` there, so that no run holds text on both sides of it. The runs'
    /// containers, such as hyperlinks, stay whole.
    pub(super) fn split_run_at(
        &mut self,
        paragraph: NodeKey,
        offset: usize,
    ) -> Result<(), Refusal> {
        let map = self.text_map(paragraph)?;
        if offset == 0 || offset >= map.text().len() {
            return Ok(());
        }
        let place = map
            .position(offset, Affinity::Before)
            .ok_or(Refusal::OffText)?;
        match place {
            SourcePosition::Text { node, .. } => {
                let (index, piece) = piece_of(&map, node)?;
                let Some(run) = self.run_of(piece.node) else {
                    return Ok(());
                };
                let local = offset - piece.start;
                let inner = self.split_piece(&map, index, local)?;
                self.split_run(run, inner)
            }
            SourcePosition::Beside { element, after } => {
                let Some(run) = self.run_of(element) else {
                    return Ok(());
                };
                let index = index_in_parent(&self.part, element).ok_or(Refusal::NotEditable)?;
                self.split_run(run, index + usize::from(after))
            }
            SourcePosition::Empty { .. } => Ok(()),
        }
    }

    /// The run whose child `element` is.
    pub(super) fn run_of(&self, element: NodeKey) -> Option<NodeKey> {
        self.part
            .parent(element)
            .filter(|parent| self.part.is(*parent, W, "r"))
    }

    /// Splits the run `run` before its child `index` when content stands on both sides.
    fn split_run(&mut self, run: NodeKey, index: usize) -> Result<(), Refusal> {
        if index <= self.properties_count(run) || index >= self.part.child_count(run) {
            return Ok(());
        }
        self.split_element(run, index)
    }

    /// The runs of the bytes `range` of the text of `map`, in order: each run that holds text
    /// or an element of the text inside the range. The runs were split at its ends.
    pub(super) fn runs_in(&self, map: &TextSourceMap, range: &Range<usize>) -> Vec<NodeKey> {
        let walk = map.walk();
        let mut found: Vec<(usize, NodeKey)> = Vec::new();
        for piece in &walk.pieces {
            if piece.start < range.end && range.start < piece.end() {
                found.extend(self.run_of(piece.node).map(|run| (piece.start, run)));
            }
        }
        for stop in &walk.stops {
            let inside = if stop.width > 0 {
                range.start <= stop.at && stop.at + stop.width <= range.end
            } else {
                range.start <= stop.at && stop.at < range.end
            };
            if inside {
                found.extend(self.run_of(stop.node).map(|run| (stop.at, run)));
            }
        }
        found.sort_by_key(|(at, _)| *at);
        let mut runs: Vec<NodeKey> = Vec::new();
        for (_, run) in found {
            if !runs.contains(&run) {
                runs.push(run);
            }
        }
        runs
    }

    /// For each paragraph of `range`, its runs inside the range after the runs were split at
    /// its ends, and whether the range holds the paragraph's mark: the mark of each paragraph
    /// before the last, and of an empty paragraph that an empty range names.
    pub(super) fn range_runs(
        &mut self,
        range: EditRange,
    ) -> Result<Vec<(NodeKey, Vec<NodeKey>, bool)>, Refusal> {
        let trailing_zero = range.ends_at_paragraph_start();
        let paragraphs = self.formatted_paragraphs(range)?;
        let last = paragraphs.len().saturating_sub(1);
        let caret = !trailing_zero
            && range.start.paragraph == range.end.paragraph
            && range.start.offset == range.end.offset;
        let mut found = Vec::new();
        for (index, paragraph) in paragraphs.into_iter().enumerate() {
            let local = self.local_range(range, paragraph)?;
            self.split_run_at(paragraph, local.end)?;
            self.split_run_at(paragraph, local.start)?;
            let map = self.text_map(paragraph)?;
            let runs = self.runs_in(&map, &local);
            let empty_caret = caret && map.text().is_empty();
            found.push((
                paragraph,
                runs,
                index < last || trailing_zero || empty_caret,
            ));
        }
        Ok(found)
    }
}
