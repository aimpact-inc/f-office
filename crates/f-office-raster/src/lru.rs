//! A map that keeps its most recently used entries within a budget of bytes.

use std::collections::HashMap;
use std::hash::Hash;

/// Entries, each with the bytes that it holds, of which [`ByteLru::trim`] drops the least
/// recently used until the rest fit the budget. A count of entries bounds no memory, so the
/// budget is in bytes only.
pub(crate) struct ByteLru<K, V> {
    budget: usize,
    used: usize,
    clock: u64,
    entries: HashMap<K, Kept<V>>,
}

struct Kept<V> {
    value: V,
    bytes: usize,
    used_at: u64,
}

impl<K: Clone + Eq + Hash, V> ByteLru<K, V> {
    /// An empty map whose entries [`ByteLru::trim`] keeps within `budget` bytes.
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            budget,
            used: 0,
            clock: 0,
            entries: HashMap::new(),
        }
    }

    /// The value of `key`, which now counts as used last.
    pub(crate) fn get(&mut self, key: &K) -> Option<&V> {
        self.clock = self.clock.wrapping_add(1);
        let kept = self.entries.get_mut(key)?;
        kept.used_at = self.clock;
        Some(&kept.value)
    }

    /// Whether the map holds `key`.
    pub(crate) fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Puts `value`, which holds `bytes` bytes, under `key`, used last, in place of a value
    /// that the key had.
    pub(crate) fn insert(&mut self, key: K, value: V, bytes: usize) {
        self.clock = self.clock.wrapping_add(1);
        let kept = Kept {
            value,
            bytes,
            used_at: self.clock,
        };
        if let Some(earlier) = self.entries.insert(key, kept) {
            self.used = self.used.saturating_sub(earlier.bytes);
        }
        self.used = self.used.saturating_add(bytes);
    }

    /// Each value, in no order.
    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.entries.values_mut().map(|kept| &mut kept.value)
    }

    /// Drops the least recently used entries until the rest hold at most the budget, and
    /// returns them in the order dropped.
    pub(crate) fn trim(&mut self) -> Vec<(K, V)> {
        let mut dropped = Vec::new();
        while self.used > self.budget {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, kept)| kept.used_at)
                .map(|(key, _)| key.clone());
            let Some((key, kept)) = oldest.and_then(|key| self.entries.remove_entry(&key)) else {
                break;
            };
            self.used = self.used.saturating_sub(kept.bytes);
            dropped.push((key, kept.value));
        }
        dropped
    }

    /// The bytes that the entries hold.
    #[cfg(test)]
    pub(crate) const fn used(&self) -> usize {
        self.used
    }

    /// The number of entries.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::ByteLru;

    #[test]
    fn drops_the_least_recently_used_entries_until_the_rest_fit() {
        let mut map = ByteLru::new(10);
        map.insert('a', 1, 4);
        map.insert('b', 2, 4);
        assert_eq!(map.get(&'a'), Some(&1));
        map.insert('c', 3, 4);
        // 12 bytes against a budget of 10: b was used least recently.
        assert_eq!(map.trim(), [('b', 2)]);
        assert_eq!((map.used(), map.len()), (8, 2));
        // A value larger than the budget goes too, after every other one.
        map.insert('d', 4, 11);
        assert_eq!(map.trim(), [('a', 1), ('c', 3), ('d', 4)]);
        assert_eq!((map.used(), map.len()), (0, 0));
    }

    #[test]
    fn a_new_value_of_a_key_replaces_its_bytes() {
        let mut map = ByteLru::new(10);
        map.insert('a', 1, 8);
        map.insert('a', 2, 3);
        assert_eq!(map.used(), 3);
        assert_eq!(map.trim(), Vec::<(char, i32)>::new());
        assert!(map.contains(&'a'));
    }
}
