//! A list of cached items that hold places in the body, its pages or a text map, such as the page
//! checkpoints and the paragraph slots of the editable layout, where an edit moves the places of
//! every item from one item on (**Shift list**). The list keeps such a move as owed by the items
//! from that item on, so that the move costs no step per item, and an item read from the list
//! carries the moves that it owes. The list keeps at most [`SHIFT_LIST_OWED_MOVES`] owed moves: when a move
//! from another item would pass them, the list pays the owed move whose items lie nearest to the
//! next one's, on the items between the two, so that a move costs at most the list's length over
//! that number of steps, and none when the edits stay in one place.

use std::fmt;
use std::ops::{Add, Neg, Range};

use crate::params::SHIFT_LIST_OWED_MOVES;
use crate::work::{self, Counter};

/// An item of a [`ShiftList`], whose places a move changes.
pub(crate) trait Shift {
    /// A move of an item's places: two moves add up to one, the default moves nothing and the
    /// negation undoes a move.
    type Delta: Copy
        + Default
        + PartialEq
        + fmt::Debug
        + Add<Output = Self::Delta>
        + Neg<Output = Self::Delta>;

    /// Moves the item's places by `delta`. The places wrap around, so that a move and its
    /// negation always give the item back, also for an item that the list keeps before moves
    /// that it owes.
    fn shift(&mut self, delta: Self::Delta);
}

impl<T: Shift> Shift for Option<T> {
    type Delta = T::Delta;

    fn shift(&mut self, delta: Self::Delta) {
        if let Some(item) = self {
            item.shift(delta);
        }
    }
}

/// A move that the items of a [`ShiftList`] from `from` on owe, with `total`, the sum of the moves
/// of the entries up to it, which the items from `from` to the next entry owe.
#[derive(Clone, Copy, Debug)]
struct Owed<D> {
    from: usize,
    by: D,
    total: D,
}

/// A list of items whose places the edits move from an item on, with the moves that its items owe
/// (**Shift list**). Each step that pays an owed move on an item counts on the list's `counter`.
#[derive(Clone, Debug)]
pub(crate) struct ShiftList<T: Shift> {
    /// The items, each before the moves that it owes.
    items: Vec<T>,
    /// The owed moves, in the order of their first items, at most one for an item.
    owed: Vec<Owed<T::Delta>>,
    counter: Counter,
}

/// An item of a [`ShiftList`] with the moves that it owes.
pub(crate) struct Moved<'a, T: Shift> {
    item: &'a T,
    by: T::Delta,
}

impl<T: Shift> Clone for Moved<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Shift> Copy for Moved<'_, T> {}

impl<'a, T: Shift> Moved<'a, T> {
    /// The item as the list keeps it, before the moves that it owes: only what no move changes
    /// may be read from it.
    pub(crate) const fn stored(self) -> &'a T {
        self.item
    }

    /// The moves that the item owes.
    pub(crate) const fn by(self) -> T::Delta {
        self.by
    }

    /// A copy of the item with the moves that it owes.
    pub(crate) fn cloned(self) -> T
    where
        T: Clone,
    {
        let mut item = self.item.clone();
        item.shift(self.by);
        item
    }
}

impl<'a, T: Shift> Moved<'a, Option<T>> {
    /// The item of a list of optional items, when it is there, with the moves that it owes.
    pub(crate) fn transpose(self) -> Option<Moved<'a, T>> {
        self.item.as_ref().map(|item| Moved { item, by: self.by })
    }
}

impl<T: Shift> ShiftList<T> {
    /// A list of `items`, which owe no move, whose payments of owed moves count on `counter`.
    pub(crate) const fn new(items: Vec<T>, counter: Counter) -> Self {
        Self {
            items,
            owed: Vec::new(),
            counter,
        }
    }

    /// The number of items.
    pub(crate) const fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the list holds no item.
    pub(crate) const fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The moves that the item at `index` owes.
    fn owed_at(&self, index: usize) -> T::Delta {
        let after = self.owed.partition_point(|owed| owed.from <= index);
        after
            .checked_sub(1)
            .and_then(|entry| self.owed.get(entry))
            .map_or_else(T::Delta::default, |owed| owed.total)
    }

    /// The item at `index`, with the moves that it owes.
    pub(crate) fn get(&self, index: usize) -> Option<Moved<'_, T>> {
        Some(Moved {
            item: self.items.get(index)?,
            by: self.owed_at(index),
        })
    }

    /// The items from `start` on, in their order, each with its index and the moves that it
    /// owes.
    pub(crate) fn iter_from(&self, start: usize) -> impl Iterator<Item = (usize, Moved<'_, T>)> {
        let mut next = self.owed.partition_point(|owed| owed.from <= start);
        let mut by = self.owed_at(start);
        let items = self.items.get(start..).unwrap_or_default();
        items.iter().enumerate().map(move |(offset, item)| {
            let index = start + offset;
            while let Some(owed) = self.owed.get(next)
                && owed.from <= index
            {
                by = owed.total;
                next += 1;
            }
            (index, Moved { item, by })
        })
    }

    /// The index of the first item of `range` for which `pred` does not hold, as
    /// `slice::partition_point` gives it: `pred` holds for the items of `range` before it and
    /// for none after it, which the caller knows of the items.
    pub(crate) fn partition_point_in(
        &self,
        range: Range<usize>,
        mut pred: impl FnMut(Moved<'_, T>) -> bool,
    ) -> usize {
        let mut high = range.end.min(self.len());
        let mut low = range.start.min(high);
        while low < high {
            let middle = low + (high - low) / 2;
            let Some(item) = self.get(middle) else {
                break;
            };
            if pred(item) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// [`Self::partition_point_in`] over all items.
    pub(crate) fn partition_point(&self, pred: impl FnMut(Moved<'_, T>) -> bool) -> usize {
        self.partition_point_in(0..self.len(), pred)
    }

    /// Changes the item at `index` by `change`, which sees the item with the moves that it owes,
    /// and gives what `change` gives; `None` when no item is there.
    pub(crate) fn update<R>(
        &mut self,
        index: usize,
        change: impl FnOnce(&mut T) -> R,
    ) -> Option<R> {
        let by = self.owed_at(index);
        let item = self.items.get_mut(index)?;
        item.shift(by);
        let result = change(item);
        item.shift(-by);
        Some(result)
    }

    /// Moves the places of the items from `from` on by `delta`.
    pub(crate) fn shift_from(&mut self, from: usize, delta: T::Delta) {
        if delta == T::Delta::default() || from >= self.items.len() {
            return;
        }
        let at = self.owed.partition_point(|owed| owed.from < from);
        match self.owed.get_mut(at) {
            Some(owed) if owed.from == from => owed.by = owed.by + delta,
            _ => self.owed.insert(
                at,
                Owed {
                    from,
                    by: delta,
                    total: delta,
                },
            ),
        }
        self.add_up_from(at);
        if self.owed.len() > SHIFT_LIST_OWED_MOVES {
            self.pay_nearest();
        }
    }

    /// Puts `new`, given with their places, in place of the items of `range`. The owed moves of
    /// the items after the range go on with them; those of the items in the range go to the
    /// items after the range.
    pub(crate) fn splice(&mut self, range: Range<usize>, new: Vec<T>) {
        let end = range.end.min(self.items.len());
        let start = range.start.min(end);
        let after = start + new.len();
        for owed in &mut self.owed {
            if owed.from > start {
                owed.from = owed.from.max(end) - end + after;
            }
        }
        self.owed.dedup_by(|later, earlier| {
            let same = later.from == earlier.from;
            if same {
                earlier.by = earlier.by + later.by;
            }
            same
        });
        self.add_up_from(0);
        let by = self.owed_at(start);
        self.items.splice(
            start..end,
            new.into_iter().map(|mut item| {
                item.shift(-by);
                item
            }),
        );
        let len = self.items.len();
        self.owed.retain(|owed| owed.from < len);
    }

    /// The items with the moves that they owe.
    #[cfg(test)]
    pub(crate) fn to_vec(&self) -> Vec<T>
    where
        T: Clone,
    {
        self.iter_from(0).map(|(_, item)| item.cloned()).collect()
    }

    /// Removes the items from `len` on.
    pub(crate) fn truncate(&mut self, len: usize) {
        self.splice(len..self.items.len(), Vec::new());
    }

    /// Adds `items`, given with their places, after the last item.
    pub(crate) fn extend(&mut self, items: Vec<T>) {
        let len = self.items.len();
        self.splice(len..len, items);
    }

    /// Sums the moves of the owed entries from entry `at` on.
    fn add_up_from(&mut self, at: usize) {
        let mut total = at
            .checked_sub(1)
            .and_then(|entry| self.owed.get(entry))
            .map_or_else(T::Delta::default, |owed| owed.total);
        for owed in self.owed.iter_mut().skip(at) {
            total = total + owed.by;
            owed.total = total;
        }
    }

    /// Pays the owed move whose items lie nearest to those of the next one on the items between
    /// the two, and hands that move to the next entry, whose items still owe it.
    fn pay_nearest(&mut self) {
        let nearest = (0..self.owed.len().saturating_sub(1)).min_by_key(|&entry| {
            let from = |entry| self.owed.get(entry).map_or(0, |owed: &Owed<_>| owed.from);
            from(entry + 1).saturating_sub(from(entry))
        });
        let Some(entry) = nearest else {
            return;
        };
        let (Some(paid), Some(next)) = (
            self.owed.get(entry).copied(),
            self.owed.get(entry + 1).copied(),
        ) else {
            return;
        };
        let items = self.items.get_mut(paid.from..next.from).unwrap_or_default();
        work::count(self.counter, items.len());
        for item in items {
            item.shift(paid.by);
        }
        if let Some(owed) = self.owed.get_mut(entry + 1) {
            owed.by = paid.by + next.by;
        }
        self.owed.remove(entry);
    }
}

#[cfg(test)]
mod tests {
    use super::{Moved, SHIFT_LIST_OWED_MOVES, Shift, ShiftList};
    use crate::work::Counter;

    /// An item whose one place a move changes, beside a mark that no move changes.
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Place {
        at: usize,
        mark: u32,
    }

    impl Shift for Place {
        type Delta = isize;

        fn shift(&mut self, delta: isize) {
            self.at = self.at.wrapping_add_signed(delta);
        }
    }

    /// The items of `list` with the moves that they owe.
    fn moved(list: &ShiftList<Place>) -> Vec<Place> {
        list.iter_from(0).map(|(_, item)| item.cloned()).collect()
    }

    /// The same steps on a list and on a plain vector, whose places move one by one.
    struct Pair {
        list: ShiftList<Place>,
        plain: Vec<Place>,
    }

    impl Pair {
        fn new(len: usize) -> Self {
            let plain: Vec<Place> = (0..len)
                .map(|index| Place {
                    at: index * 10,
                    mark: 0,
                })
                .collect();
            Self {
                list: ShiftList::new(plain.clone(), Counter::BlocksVisited),
                plain,
            }
        }

        fn shift_from(&mut self, from: usize, delta: isize) {
            self.list.shift_from(from, delta);
            for item in self.plain.iter_mut().skip(from) {
                item.shift(delta);
            }
        }

        fn splice(&mut self, range: std::ops::Range<usize>, new: &[Place]) {
            self.list.splice(range.clone(), new.to_vec());
            let end = range.end.min(self.plain.len());
            let start = range.start.min(end);
            self.plain.splice(start..end, new.iter().cloned());
        }

        fn update(&mut self, index: usize, mark: u32) {
            self.list.update(index, |item| item.mark = mark);
            if let Some(item) = self.plain.get_mut(index) {
                item.mark = mark;
            }
        }

        fn check(&self) {
            assert_eq!(moved(&self.list), self.plain);
            for (index, item) in self.plain.iter().enumerate() {
                assert_eq!(self.list.get(index).map(Moved::cloned).as_ref(), Some(item));
            }
            assert!(self.list.owed.len() <= SHIFT_LIST_OWED_MOVES);
        }
    }

    /// A small generator of numbers, so that the steps repeat from run to run.
    struct Steps(u64);

    impl Steps {
        fn below(&mut self, limit: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(self.0 >> 33).unwrap_or(0) % limit.max(1)
        }
    }

    #[test]
    fn gives_the_items_with_their_moves_as_a_plain_list_does() {
        let mut steps = Steps(7);
        let mut pair = Pair::new(300);
        for round in 0..2_000 {
            let len = pair.plain.len();
            match steps.below(5) {
                0 | 1 => {
                    let delta = isize::try_from(steps.below(9)).unwrap_or(0) - 4;
                    pair.shift_from(steps.below(len + 1), delta);
                }
                2 => {
                    let start = steps.below(len + 1);
                    let end = (start + steps.below(4)).min(len);
                    let new: Vec<Place> = (0..steps.below(4))
                        .map(|offset| Place {
                            at: 5_000 + round + offset,
                            mark: 1,
                        })
                        .collect();
                    pair.splice(start..end, &new);
                }
                3 => {
                    let mark = u32::try_from(round).unwrap_or(0);
                    pair.update(steps.below(len), mark);
                }
                _ => {
                    let start = steps.below(len + 1);
                    let from: Vec<Place> = (pair.list.iter_from(start))
                        .map(|(_, item)| item.cloned())
                        .collect();
                    assert_eq!(from, pair.plain.get(start..).unwrap_or_default());
                }
            }
            pair.check();
        }
    }

    #[test]
    fn halves_the_items_by_their_moved_places() {
        let mut steps = Steps(11);
        let mut pair = Pair::new(1_000);
        for _ in 0..200 {
            let delta = isize::try_from(steps.below(5)).unwrap_or(0);
            pair.shift_from(steps.below(1_000), delta);
            let place = steps.below(12_000);
            let found = pair.list.partition_point(|item| item.cloned().at < place);
            assert_eq!(found, pair.plain.partition_point(|item| item.at < place));
        }
    }

    #[test]
    fn a_move_from_the_same_item_again_costs_no_step() {
        let mut pair = Pair::new(10_000);
        let before = crate::work::layout_work();
        for _ in 0..100 {
            pair.list.shift_from(5_000, 1);
        }
        assert_eq!(crate::work::layout_work(), before);
        assert_eq!(pair.list.owed.len(), 1);
        for item in pair.plain.iter_mut().skip(5_000) {
            item.shift(100);
        }
        pair.check();
    }

    #[test]
    fn moves_from_many_items_pay_the_nearest_on_few_items() {
        let mut pair = Pair::new(10_000);
        let before = crate::work::layout_work().blocks_visited;
        for index in 0..1_000 {
            pair.shift_from(index * 10, 1);
        }
        let steps = crate::work::layout_work().blocks_visited - before;
        assert!(steps <= 10 * 1_000, "{steps} steps");
        pair.check();
    }
}
