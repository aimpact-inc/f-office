//! The tracked forms of the edits of text, which a document that tracks its changes takes
//! (**tracking policy**): the text of a range of a paragraph marked deleted, or gone where an
//! insertion of the revision author held it, and the new text marked inserted. The shared
//! writer of tracked text writes the runs that the range touches, as it does for the edits of
//! `foffice`, so that both write the same markup for one change.

use std::ops::Range;

use f_office_xml::{Error as XmlError, NodeKey};

use super::revisions::text::{new_text, tracked_text};
use super::revisions::{RevisionStamp, TrackFault, prefix, track_attrs};
use super::{MARK_ONLY, Work, check_range, first_key, piece, piece_of};
use crate::ns::W;
use crate::text_source::{Affinity, PlacedCut, SourcePosition, TextSourceMap};
use crate::transaction::markup::{
    check_no_paragraph_break, check_unlocked, index_in_parent, w_child,
};
use crate::transaction::{EditPosition, EditRange, Refusal};

/// The elements around a place that new tracked text does not go into, and that an insertion
/// beside an element splits at the place: the run and the tracked changes that hold it.
const LIFTED: [&str; 5] = ["r", "ins", "moveTo", "del", "moveFrom"];

/// The order of a cut of the shared writer that adds text at a place, before the text there.
const ADDS: u8 = 1;

/// The order of a cut of the shared writer that changes a range of text.
const CHANGES: u8 = 2;

/// Why a tracked edit of text failed: the markup of its tracked change, or a refusal.
enum Fault {
    Track(TrackFault),
    Refused(Refusal),
}

impl From<TrackFault> for Fault {
    fn from(fault: TrackFault) -> Self {
        Self::Track(fault)
    }
}

/// The refusal of the fault `fault`.
fn refusal(fault: Fault) -> Refusal {
    match fault {
        Fault::Refused(refusal) => refusal,
        Fault::Track(TrackFault::Depth { .. }) => Refusal::Xml(XmlError::TooDeep),
        Fault::Track(TrackFault::NoPrefix) => {
            Refusal::Xml(XmlError::UnboundNamespace(W.to_owned()))
        }
        Fault::Track(TrackFault::NotInRun) => Refusal::NotEditable,
    }
}

/// Whether an element at the byte `at` of a paragraph's text that takes `width` bytes of it
/// lies in `bytes`: an element without text only when it stands inside the range.
const fn holds_element(bytes: &Range<usize>, at: usize, width: usize) -> bool {
    if width == 0 {
        bytes.start < at && at < bytes.end
    } else {
        bytes.start <= at && at < bytes.end
    }
}

impl<'d> Work<'d> {
    /// The revision author whose name the tracked changes of the transaction record.
    pub(super) fn revision_author(&self) -> Result<&'d str, Refusal> {
        self.author
            .filter(|author| !author.trim().is_empty())
            .ok_or(Refusal::MissingRevisionAuthor)
    }

    /// Puts `text` in place of the text of `range` as tracked changes, as Word types over a
    /// selection while it tracks changes: the text of the range marked deleted, or gone where
    /// an insertion of the revision author holds it, and the new text marked inserted after
    /// it, with the properties of the run where the range starts. The range lies in one
    /// paragraph and holds text only; the caret goes after the new text.
    pub(super) fn replace_tracked(
        &mut self,
        range: EditRange,
        text: &str,
    ) -> Result<EditPosition, Refusal> {
        check_no_paragraph_break(text)?;
        let EditRange { start, end } = range;
        if start.paragraph != end.paragraph {
            return Err(Refusal::UntrackedEdit);
        }
        let paragraph = start.paragraph;
        let map = self.text_map(paragraph)?;
        let bytes = start.offset..end.offset;
        check_range(&map, &bytes)?;
        let stamp = RevisionStamp {
            author: self.revision_author()?,
            date: None,
        };
        if bytes.is_empty() {
            if text.is_empty() {
                return Ok(start);
            }
            self.insert_tracked(&map, start, text, stamp)?;
        } else {
            let cut = self.tracked_cut(&map, &bytes, text)?;
            self.write_cuts(&map, paragraph, &[cut], stamp)?;
        }
        let suffix = map.text().len() - bytes.end;
        let caret = self
            .text_map(paragraph)?
            .text()
            .len()
            .saturating_sub(suffix);
        self.text_changed(paragraph, bytes.clone(), caret.saturating_sub(bytes.start));
        Ok(EditPosition::new(paragraph, caret, Affinity::Before))
    }

    /// The cut of the shared writer that puts `text` in place of the text of `bytes` of `map`,
    /// from the first piece of text that the range touches to the last. A range that holds an
    /// element, such as a tab, a picture or the mark of a field, has no tracked form, and one
    /// that holds text that the document does not show as it stands, such as deleted text, is
    /// no text that an edit writes.
    fn tracked_cut<'t>(
        &self,
        map: &TextSourceMap,
        bytes: &Range<usize>,
        text: &'t str,
    ) -> Result<PlacedCut<'t>, Refusal> {
        let walk = map.walk();
        if walk.stops.iter().any(|stop| {
            !self.part.is(stop.node, W, "t") && holds_element(bytes, stop.at, stop.width)
        }) {
            return Err(Refusal::UntrackedEdit);
        }
        let touched: Vec<usize> = (0..walk.pieces.len())
            .filter(|index| {
                piece(map, *index)
                    .is_ok_and(|piece| piece.start < bytes.end && bytes.start < piece.end())
            })
            .collect();
        for index in &touched {
            let node = piece(map, *index)?.node;
            if !self.is_live(node) {
                return Err(Refusal::NotEditable);
            }
            check_unlocked(&self.part, node)?;
        }
        let (Some(&first), Some(&last)) = (touched.first(), touched.last()) else {
            return Err(Refusal::NotEditable);
        };
        Ok(PlacedCut {
            range: bytes.clone(),
            piece: first,
            last_piece: last,
            order: CHANGES,
            edit: 0,
            with: text,
        })
    }

    /// Writes the cuts `cuts` of the text of `paragraph`, whose text `map` gives, as tracked
    /// changes under `stamp`: each run or insertion that they touch is written again.
    fn write_cuts(
        &mut self,
        map: &TextSourceMap,
        paragraph: NodeKey,
        cuts: &[PlacedCut<'_>],
        stamp: RevisionStamp<'_>,
    ) -> Result<(), Refusal> {
        let w = prefix(&self.part, paragraph).map_err(|fault| refusal(fault.into()))?;
        let numbers = &mut self.numbers;
        let mut next_id = || {
            numbers
                .take_annotation()
                .ok_or(Fault::Refused(Refusal::NoFreeNumber))
        };
        let mut check = |_: NodeKey, _: &str| Ok(());
        let units = tracked_text(
            &self.part,
            &w,
            (map.walk(), cuts),
            stamp,
            &mut next_id,
            &mut check,
        )
        .map_err(|fault| refusal(fault.fault))?;
        for unit in units {
            let parent = self.part.parent(unit.node).ok_or(Refusal::NotEditable)?;
            let index = index_in_parent(&self.part, unit.node).ok_or(Refusal::NotEditable)?;
            self.part
                .replace_children(parent, index..index + 1, &unit.xml)?;
        }
        Ok(())
    }

    /// Inserts `text` at `at` as a tracked insertion: in the text of a `w:t` element by the
    /// shared writer, and beside an element, in an empty paragraph or beside text that the
    /// document does not show as it stands in an insertion of its own, with the properties of
    /// the run there or of the paragraph's mark.
    fn insert_tracked(
        &mut self,
        map: &TextSourceMap,
        at: EditPosition,
        text: &str,
        stamp: RevisionStamp<'_>,
    ) -> Result<(), Refusal> {
        let place = match self.insertion_place(map, at) {
            Err(Refusal::NotEditable) => return self.insert_by_hidden(map, at, text, stamp),
            place => place?,
        };
        match place {
            SourcePosition::Text { node, .. } => {
                let (index, _) = piece_of(map, node)?;
                let cut = PlacedCut {
                    range: at.offset..at.offset,
                    piece: index,
                    last_piece: index,
                    order: ADDS,
                    edit: 0,
                    with: text,
                };
                self.write_cuts(map, at.paragraph, &[cut], stamp)
            }
            SourcePosition::Beside { element, after } => {
                let container = self.part.parent(element).ok_or(Refusal::NotEditable)?;
                let index = index_in_parent(&self.part, element).ok_or(Refusal::NotEditable)?;
                self.insert_beside((container, index + usize::from(after)), text, stamp)
            }
            SourcePosition::Empty { paragraph } => {
                let mark = w_child(&self.part, paragraph, "pPr")
                    .and_then(|properties| w_child(&self.part, properties, "rPr"));
                let count = self.part.child_count(paragraph);
                self.insert_tracked_run((paragraph, count), mark, text, stamp)
            }
        }
    }

    /// Inserts `text` at `at`, a place in text that the document does not show as it stands,
    /// such as deleted text, as a tracked insertion of its own beside that text: the text's
    /// element, its run and the tracked change that holds it are split at the place.
    fn insert_by_hidden(
        &mut self,
        map: &TextSourceMap,
        at: EditPosition,
        text: &str,
        stamp: RevisionStamp<'_>,
    ) -> Result<(), Refusal> {
        let Some(SourcePosition::Text { node, .. }) = map.position(at.offset, at.affinity) else {
            return Err(Refusal::NotEditable);
        };
        let (index, piece) = piece_of(map, node)?;
        let element = piece.node;
        let local = at.offset - piece.start;
        check_unlocked(&self.part, element)?;
        let container = self.part.parent(element).ok_or(Refusal::NotEditable)?;
        let inner = self.split_piece(map, index, local)?;
        self.insert_beside((container, inner), text, stamp)
    }

    /// Inserts `text` among the children of `container` at `index` as a tracked insertion of
    /// its own, with the properties of `container` when it is a run: the run and the tracked
    /// changes that hold the place are split at it.
    fn insert_beside(
        &mut self,
        (container, index): (NodeKey, usize),
        text: &str,
        stamp: RevisionStamp<'_>,
    ) -> Result<(), Refusal> {
        let properties = Some(container)
            .filter(|run| self.part.is(*run, W, "r"))
            .and_then(|run| w_child(&self.part, run, "rPr"));
        let host = self.lifted_host(container)?;
        let place = if host == container {
            index
        } else {
            self.split_up(container, index, host)?
        };
        self.insert_tracked_run((host, place), properties, text, stamp)
    }

    /// The first element from `node` up that is no run and no tracked change, which a tracked
    /// insertion at a place in `node` goes into.
    fn lifted_host(&self, node: NodeKey) -> Result<NodeKey, Refusal> {
        let mut at = node;
        while LIFTED.iter().any(|local| self.part.is(at, W, local)) {
            at = self.part.parent(at).ok_or(Refusal::NotEditable)?;
        }
        Ok(at)
    }

    /// Inserts `text` among the children of `host` at `index` in a tracked insertion under
    /// `stamp`, in a run with a copy of the run properties `properties` without what only a
    /// paragraph's mark holds.
    fn insert_tracked_run(
        &mut self,
        (host, index): (NodeKey, usize),
        properties: Option<NodeKey>,
        text: &str,
        stamp: RevisionStamp<'_>,
    ) -> Result<(), Refusal> {
        let w = prefix(&self.part, host).map_err(|fault| refusal(fault.into()))?;
        let id = self
            .numbers
            .take_annotation()
            .ok_or(Refusal::NoFreeNumber)?;
        let markup = format!(
            "<{w}:ins {}><{w}:r>{}</{w}:r></{w}:ins>",
            track_attrs(&w, id, stamp),
            new_text(&w, text)
        );
        let keys = self.part.replace_children(host, index..index, &markup)?;
        let run = w_child(&self.part, first_key(&keys)?, "r").ok_or(Refusal::NotEditable)?;
        if let Some(properties) = properties {
            let copy = self.part.copy_node(properties, true, run, 0)?;
            self.remove_children(copy, &MARK_ONLY)?;
        }
        Ok(())
    }
}
