//! The element children of a body in order, each with a number that grows along them (**body
//! index**): the change projection keeps it from one edit to the next, finds the place of a
//! child from its number in a few steps, and numbers only the children that an edit puts in,
//! so that an edit finds its window without a walk of the body's children.

use std::collections::HashMap;
use std::ops::Range;

use f_office_xml::NodeKey;

use crate::params::BODY_INDEX_GAP;

/// The element children of a body in order, each with a number that grows along them.
#[derive(Clone, Debug, Default)]
pub(super) struct BodyIndex {
    keys: Vec<NodeKey>,
    numbers: Vec<u64>,
    number_of: HashMap<NodeKey, u64>,
}

impl BodyIndex {
    /// The index of the children `keys`, in order.
    pub(super) fn new(keys: Vec<NodeKey>) -> Self {
        let mut index = Self {
            keys,
            numbers: Vec::new(),
            number_of: HashMap::new(),
        };
        index.number_all();
        index
    }

    /// Gives every child a new number, [`BODY_INDEX_GAP`] apart.
    fn number_all(&mut self) {
        self.numbers = (1..=self.keys.len() as u64)
            .map(|at| at * BODY_INDEX_GAP)
            .collect();
        self.number_of = self
            .keys
            .iter()
            .copied()
            .zip(self.numbers.iter().copied())
            .collect();
    }

    /// The number of children.
    pub(super) fn len(&self) -> usize {
        self.keys.len()
    }

    /// The children at the places `places`.
    pub(super) fn keys(&self, places: Range<usize>) -> &[NodeKey] {
        self.keys.get(places).unwrap_or_default()
    }

    /// The child at the place `place`.
    pub(super) fn key(&self, place: usize) -> Option<NodeKey> {
        self.keys.get(place).copied()
    }

    /// The place of the child `key`; `None` for a key that is no child.
    pub(super) fn place(&self, key: NodeKey) -> Option<usize> {
        let number = *self.number_of.get(&key)?;
        self.numbers.binary_search(&number).ok()
    }

    /// The number of the child `key`, which grows with its place; `None` for a key that is no
    /// child.
    pub(super) fn number(&self, key: NodeKey) -> Option<u64> {
        self.number_of.get(&key).copied()
    }

    /// Puts the children `keys` in place of those at the places `places`.
    pub(super) fn splice(&mut self, places: Range<usize>, keys: &[NodeKey]) {
        let start = places.start;
        for key in self.keys.splice(places.clone(), keys.iter().copied()) {
            self.number_of.remove(&key);
        }
        let before = start
            .checked_sub(1)
            .and_then(|at| self.numbers.get(at))
            .copied()
            .unwrap_or(0);
        let after = self.numbers.get(places.end).copied();
        let count = keys.len() as u64;
        let step = after.map_or(BODY_INDEX_GAP, |after| (after - before) / (count + 1));
        if step == 0 {
            self.number_all();
            return;
        }
        let numbers: Vec<u64> = (1..=count).map(|at| before + at * step).collect();
        self.number_of
            .extend(keys.iter().copied().zip(numbers.iter().copied()));
        self.numbers.splice(places, numbers);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use f_office_xml::{Limits, NodeKey, XmlPart};

    use super::BodyIndex;

    /// The keys of `count` children of an element of a part.
    fn keys(count: usize) -> Vec<NodeKey> {
        let xml = format!("<body>{}</body>", "<p/>".repeat(count));
        let part = XmlPart::parse(Arc::from(xml.into_bytes()), &Limits::default(), &[]).unwrap();
        part.children(part.root_element().unwrap()).collect()
    }

    /// Makes the same random splices to `index` and to `model`, a plain list, with new
    /// children from `fresh`, and gives back the children of `fresh` that it did not use.
    fn splice_both<'k>(
        index: &mut BodyIndex,
        model: &mut Vec<NodeKey>,
        mut fresh: &'k [NodeKey],
    ) -> &'k [NodeKey] {
        let mut seed = 11_u64;
        for step in 0..2_000_u64 {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            // Many steps put children at one place, so that no number lies between them.
            let at = if step % 3 == 0 {
                model.len() / 2
            } else {
                usize::try_from(seed >> 33).unwrap() % (model.len() + 1)
            };
            let removed = usize::from(step % 5 == 0 && at < model.len());
            let (new, rest) = fresh.split_at(usize::try_from(step % 3).unwrap());
            fresh = rest;
            index.splice(at..at + removed, new);
            model.splice(at..at + removed, new.iter().copied());
        }
        fresh
    }

    #[test]
    fn keeps_places_and_growing_numbers_through_splices() {
        let keys = keys(5_000);
        let (first, fresh) = keys.split_at(100);
        let mut index = BodyIndex::new(first.to_vec());
        let mut model = first.to_vec();
        let unused = splice_both(&mut index, &mut model, fresh);
        assert_eq!(index.keys(0..index.len()), model.as_slice());
        for (place, key) in model.iter().enumerate() {
            assert_eq!(index.place(*key), Some(place));
            assert_eq!(index.key(place), Some(*key));
        }
        let numbers: Vec<u64> = model
            .iter()
            .map(|key| index.number(*key).unwrap())
            .collect();
        assert!(numbers.is_sorted_by(|a, b| a < b));
        assert_eq!(index.place(unused[0]), None);
    }
}
