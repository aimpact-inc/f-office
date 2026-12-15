//! The history of the transactions of a document's source: for each, the version before and
//! after it, the selections and what it changed, for undo and redo. A version shares every node
//! that its transaction did not change, so an entry costs what its transaction changed; the
//! history keeps at most a number of entries and an estimate of their cost, and drops the
//! oldest beyond them.

use std::collections::VecDeque;
use std::sync::Arc;

use f_office_xml::XmlRoot;

use super::{ChangeSet, EditRange, HistoryMode, PositionMap, SourceParts, VersionId};
use crate::params::{HISTORY_BYTES, HISTORY_ELEMENT_COST, HISTORY_ENTRIES, HISTORY_ENTRY_COST};

/// A version that the history keeps: its ID, the version of the main part's edits and the
/// other parts in that version.
pub(super) type Kept = (VersionId, XmlRoot, SourceParts);

/// The limits of the history of a document's source (**History limits**).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct HistoryLimits {
    /// The most entries that the history keeps.
    pub entries: usize,
    /// The most bytes that the history's entries may cost, by the estimate of what each
    /// transaction changed: the bytes of the text that it replaced and inserted, and a fixed
    /// cost for each element that it changed, added or removed.
    pub bytes: usize,
}

impl Default for HistoryLimits {
    /// 256 entries and 64 MiB.
    fn default() -> Self {
        Self {
            entries: HISTORY_ENTRIES,
            bytes: HISTORY_BYTES,
        }
    }
}

impl HistoryLimits {
    /// The limits of `entries` entries and `bytes` bytes.
    #[must_use]
    pub const fn new(entries: usize, bytes: usize) -> Self {
        Self { entries, bytes }
    }
}

/// One transaction of the history.
#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub(super) before: Kept,
    pub(super) after: Kept,
    pub(super) before_selection: Option<EditRange>,
    pub(super) after_selection: Option<EditRange>,
    pub(super) changes: Arc<ChangeSet>,
    pub(super) positions: PositionMap,
}

impl Entry {
    /// The estimated cost of the entry in bytes, with the bytes of the parts that its
    /// transaction added, such as pictures.
    fn cost(&self) -> usize {
        let text: usize = self
            .changes
            .text
            .iter()
            .map(|change| change.range.len() + change.inserted)
            .sum();
        let added = self.after.2.added_bytes(&self.before.2);
        HISTORY_ENTRY_COST
            + text
            + added
            + HISTORY_ELEMENT_COST * (self.changes.blocks.len() + self.changes.parts.len())
    }

    /// The entry of this transaction followed by `later`.
    fn joined(self, later: Self) -> Self {
        let mut changes = (*self.changes).clone();
        changes.then(&later.changes);
        let mut positions = self.positions;
        positions.then(&later.positions);
        Self {
            before: self.before,
            after: later.after,
            before_selection: self.before_selection,
            after_selection: later.after_selection,
            changes: Arc::new(changes),
            positions,
        }
    }
}

/// What one step changed in the history, which [`History::take_back`] takes back exactly.
#[derive(Debug)]
pub(super) enum HistoryStep {
    /// A new entry, with the undone entries that it ended, the last entry that it joined and
    /// the oldest entries that the limits then dropped, oldest first.
    Pushed {
        undone: Vec<(Entry, usize)>,
        joined: Option<Box<(Entry, usize)>>,
        dropped: Vec<(Entry, usize)>,
    },
    /// An undo of the last done entry.
    Undone,
    /// A redo of the last undone entry.
    Redone,
}

/// The history of the transactions of a document's source.
#[derive(Debug)]
pub(super) struct History {
    done: VecDeque<(Entry, usize)>,
    undone: Vec<(Entry, usize)>,
    /// The estimated cost of the entries, done and undone.
    bytes: usize,
    limits: HistoryLimits,
}

impl History {
    pub(super) const fn new(limits: HistoryLimits) -> Self {
        Self {
            done: VecDeque::new(),
            undone: Vec::new(),
            bytes: 0,
            limits,
        }
    }

    pub(super) fn set_limits(&mut self, limits: HistoryLimits) {
        self.limits = limits;
        let _ = self.keep_limits();
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// The entries that the history keeps, done and undone.
    pub(super) fn entries(&self) -> usize {
        self.done.len() + self.undone.len()
    }

    /// The estimated cost of the entries that the history keeps, in bytes.
    pub(super) const fn bytes(&self) -> usize {
        self.bytes
    }

    /// Adds the entry of a new transaction, which joins the last entry under
    /// [`HistoryMode::Join`] when that entry made the version before it. A new transaction
    /// ends the redo of every undone one.
    pub(super) fn push(&mut self, entry: Entry, mode: HistoryMode) -> HistoryStep {
        let undone = std::mem::take(&mut self.undone);
        self.bytes -= undone.iter().map(|(_, cost)| cost).sum::<usize>();
        let joins = mode == HistoryMode::Join
            && self
                .done
                .back()
                .is_some_and(|(last, _)| last.after.0 == entry.before.0);
        let joined = if joins {
            self.done.pop_back().map(Box::new)
        } else {
            None
        };
        let entry = match &joined {
            Some(last) => {
                self.bytes -= last.1;
                last.0.clone().joined(entry)
            }
            None => entry,
        };
        let cost = entry.cost();
        self.bytes += cost;
        self.done.push_back((entry, cost));
        let dropped = self.keep_limits();
        HistoryStep::Pushed {
            undone,
            joined,
            dropped,
        }
    }

    /// Takes back `step`, the last step of the history, so that the history is as it was
    /// before it.
    pub(super) fn take_back(&mut self, step: HistoryStep) {
        match step {
            HistoryStep::Pushed {
                undone,
                joined,
                dropped,
            } => {
                if let Some((_, cost)) = self.done.pop_back() {
                    self.bytes -= cost;
                }
                for (entry, cost) in dropped.into_iter().rev() {
                    self.bytes += cost;
                    self.done.push_front((entry, cost));
                }
                if let Some(last) = joined {
                    self.bytes += last.1;
                    self.done.push_back(*last);
                }
                self.bytes += undone.iter().map(|(_, cost)| cost).sum::<usize>();
                self.undone = undone;
            }
            HistoryStep::Undone => {
                self.redo();
            }
            HistoryStep::Redone => {
                self.undo();
            }
        }
    }

    /// The last done entry, which is undone now.
    pub(super) fn undo(&mut self) -> Option<&Entry> {
        let done = self.done.pop_back()?;
        self.undone.push(done);
        self.undone.last().map(|(entry, _)| entry)
    }

    /// Drops the undone entries, so that no redo makes them current again.
    pub(super) fn drop_undone(&mut self) {
        for (_, cost) in self.undone.drain(..) {
            self.bytes -= cost;
        }
    }

    /// The last undone entry, which is done again now.
    pub(super) fn redo(&mut self) -> Option<&Entry> {
        let undone = self.undone.pop()?;
        self.done.push_back(undone);
        self.done.back().map(|(entry, _)| entry)
    }

    /// Drops the oldest done entries while the history is beyond its limits, then the undone
    /// entries furthest from the current version, and gives the done entries that it dropped,
    /// oldest first.
    fn keep_limits(&mut self) -> Vec<(Entry, usize)> {
        let mut dropped_done = Vec::new();
        while self.over_limits() {
            if let Some(entry) = self.done.pop_front() {
                self.bytes -= entry.1;
                dropped_done.push(entry);
            } else if self.undone.is_empty() {
                break;
            } else {
                let (_, cost) = self.undone.remove(0);
                self.bytes -= cost;
            }
        }
        dropped_done
    }

    fn over_limits(&self) -> bool {
        self.done.len() + self.undone.len() > self.limits.entries || self.bytes > self.limits.bytes
    }
}
