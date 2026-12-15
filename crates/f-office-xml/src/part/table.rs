//! A map from a whole number to a value that the versions of a part share: a trie with 32 slots
//! in each node, whose change copies only the nodes on the path to its key, so that a copy of
//! the map costs one reference and a change costs a few nodes, however many entries it holds.

use std::sync::Arc;

/// The bits of a key that one level of the trie reads.
const BITS: u32 = 5;

/// The slots of one node of the trie.
const SLOTS: usize = 1 << BITS;

/// The bits of one level's slot.
const MASK: u64 = (1 << BITS) - 1;

/// A map from a key to a value whose copies share every node that neither changes.
#[derive(Clone, Debug)]
pub(super) struct Table<V> {
    /// The top of the trie; `None` while the map is empty.
    top: Option<Arc<Trie<V>>>,
    /// The levels of branches above the leaves: a key reads `BITS` bits at each level.
    branches: u32,
}

/// One node of the trie.
#[derive(Clone, Debug)]
enum Trie<V> {
    /// The nodes below, by the bits of the key at this level.
    Branch(Box<[Option<Arc<Trie<V>>>; SLOTS]>),
    /// The values, by the lowest bits of the key.
    Leaf(Box<[Option<V>; SLOTS]>),
}

impl<V: Clone> Table<V> {
    /// An empty map.
    pub(super) const fn new() -> Self {
        Self {
            top: None,
            branches: 0,
        }
    }

    /// Whether the map has no entry.
    pub(super) const fn is_empty(&self) -> bool {
        self.top.is_none()
    }

    /// The value of `key`, if the map has one.
    pub(super) fn get(&self, key: u64) -> Option<&V> {
        if !self.holds(key) {
            return None;
        }
        let mut node = self.top.as_deref()?;
        let mut level = self.branches;
        loop {
            let slot = slot(key, level);
            match node {
                Trie::Branch(nodes) => {
                    node = nodes.get(slot)?.as_deref()?;
                    level = level.checked_sub(1)?;
                }
                Trie::Leaf(values) => return values.get(slot)?.as_ref(),
            }
        }
    }

    /// Sets the value of `key`, copying the nodes on its path that another copy of the map
    /// shares.
    pub(super) fn insert(&mut self, key: u64, value: V) {
        while !self.holds(key) {
            let below = self.top.take();
            let mut nodes = Box::new(std::array::from_fn(|_| None));
            if let Some(first) = nodes.first_mut() {
                *first = below;
            }
            self.top = Some(Arc::new(Trie::Branch(nodes)));
            self.branches += 1;
        }
        let top = self.top.get_or_insert_with(|| Arc::new(empty(0)));
        put(top, key, self.branches, value);
    }

    /// Whether this map and `other` share their top node.
    #[cfg(test)]
    pub(super) fn shares_top_with(&self, other: &Self) -> bool {
        match (&self.top, &other.top) {
            (Some(one), Some(two)) => Arc::ptr_eq(one, two),
            _ => false,
        }
    }

    /// Whether `key` fits the levels that the trie has.
    fn holds(&self, key: u64) -> bool {
        key.checked_shr(BITS * (self.branches + 1))
            .is_none_or(|rest| rest == 0)
    }
}

/// Sets the value of `key` in the trie `node` at `level`, copying `node` when another map
/// shares it.
fn put<V: Clone>(node: &mut Arc<Trie<V>>, key: u64, level: u32, value: V) {
    let slot = slot(key, level);
    match Arc::make_mut(node) {
        Trie::Branch(nodes) => {
            if let Some(below) = nodes.get_mut(slot) {
                let below = below.get_or_insert_with(|| Arc::new(empty(level - 1)));
                put(below, key, level - 1, value);
            }
        }
        Trie::Leaf(values) => {
            if let Some(place) = values.get_mut(slot) {
                *place = Some(value);
            }
        }
    }
}

/// An empty node of the trie at `level`: a leaf at level 0, else a branch.
fn empty<V>(level: u32) -> Trie<V> {
    if level == 0 {
        Trie::Leaf(Box::new(std::array::from_fn(|_| None)))
    } else {
        Trie::Branch(Box::new(std::array::from_fn(|_| None)))
    }
}

/// The slot of `key` at `level`.
fn slot(key: u64, level: u32) -> usize {
    usize::try_from(key.checked_shr(BITS * level).unwrap_or(0) & MASK).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::Table;

    const KEYS: [u64; 8] = [0, 1, 31, 32, 1_000, 40_000, 1 << 40, u64::MAX];

    #[test]
    fn keeps_each_value_and_shares_the_untouched_ones() {
        let mut first = Table::new();
        for key in KEYS {
            first.insert(key, key.wrapping_mul(3));
        }
        let mut second = first.clone();
        second.insert(1_000, 7);
        second.insert(5, 9);
        let read = |table: &Table<u64>| KEYS.map(|key| table.get(key).copied());
        let mut expected = KEYS.map(|key| Some(key.wrapping_mul(3)));
        assert_eq!(read(&first), expected);
        expected[4] = Some(7);
        assert_eq!(read(&second), expected);
        assert_eq!((first.get(5), second.get(5)), (None, Some(&9)));
        assert_eq!(first.get(2), None);
        assert_eq!(Table::<u8>::new().get(0), None);
    }
}
