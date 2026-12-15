//! The children of an element in a version of a part, once an edit changed them: a sequence
//! that the versions share, as a tree whose leaves are runs of a source's children and short
//! lists of keys. Inserting or removing a child copies only the nodes on the path to its place,
//! so that a new paragraph in a body of ten thousand copies a few dozen references, never the
//! body's list.

use std::sync::Arc;

use super::{NodeKey, Source};
use crate::NodeId;

/// The most keys in a leaf of keys.
const LEAF: usize = 32;

/// The most nodes below a branch.
const BRANCH: usize = 32;

/// The children of an element, in order.
#[derive(Clone, Debug)]
pub(super) struct Children {
    top: Arc<Seq>,
}

/// One node of the tree of a sequence.
#[derive(Clone, Debug)]
enum Seq {
    /// The nodes below, with the number of keys of each.
    Branch {
        nodes: Vec<Arc<Seq>>,
        lens: Vec<usize>,
    },
    /// Children of an element as a source wrote them, which the sequence reads in place.
    Run(Run),
    /// Keys of children that the run of no source holds in this order.
    Keys(Vec<NodeKey>),
}

/// The children of the element `parent` of a source from `start`, `len` of them.
#[derive(Clone, Debug)]
struct Run {
    source: Arc<Source>,
    parent: NodeId,
    start: usize,
    len: usize,
}

impl Run {
    fn key(&self, index: usize) -> Option<NodeKey> {
        let at = self.start.checked_add(index)?;
        (index < self.len)
            .then(|| self.source.document.children(self.parent).get(at))
            .flatten()
            .map(|id| self.source.key(*id))
    }

    fn part(&self, from: usize, to: usize) -> Option<Arc<Seq>> {
        (from < to).then(|| {
            Arc::new(Seq::Run(Self {
                source: Arc::clone(&self.source),
                parent: self.parent,
                start: self.start + from,
                len: to - from,
            }))
        })
    }
}

/// What an edit does at its place.
#[derive(Clone, Copy)]
enum Change<'k> {
    /// Puts these keys before the place.
    Insert(&'k [NodeKey]),
    /// Removes the key at the place.
    Remove,
}

impl Seq {
    fn len(&self) -> usize {
        match self {
            Self::Branch { lens, .. } => lens.iter().sum(),
            Self::Run(run) => run.len,
            Self::Keys(keys) => keys.len(),
        }
    }

    fn get(&self, index: usize) -> Option<NodeKey> {
        match self {
            Self::Branch { nodes, lens } => {
                let (at, offset) = locate(lens, index, false)?;
                nodes.get(at)?.get(offset)
            }
            Self::Run(run) => run.key(index),
            Self::Keys(keys) => keys.get(index).copied(),
        }
    }

    /// The nodes that take this node's place after `change` at `index`.
    fn edit(&self, index: usize, change: Change<'_>) -> Vec<Arc<Self>> {
        match self {
            Self::Branch { nodes, lens } => {
                let insert = matches!(change, Change::Insert(_));
                let Some((at, offset)) = locate(lens, index, insert) else {
                    return vec![Arc::new(self.clone())];
                };
                let mut out: Vec<Arc<Self>> = nodes.get(..at).unwrap_or_default().to_vec();
                if let Some(node) = nodes.get(at) {
                    out.extend(node.edit(offset, change));
                }
                out.extend(nodes.get(at + 1..).unwrap_or_default().iter().cloned());
                branches(&out)
            }
            Self::Run(run) => {
                let after = match change {
                    Change::Insert(_) => index,
                    Change::Remove => index + 1,
                };
                let mut out: Vec<Arc<Self>> = run.part(0, index).into_iter().collect();
                if let Change::Insert(keys) = change {
                    out.extend(leaves(keys));
                }
                out.extend(run.part(after, run.len));
                out
            }
            Self::Keys(keys) => {
                let mut keys = keys.clone();
                match change {
                    Change::Insert(new) => {
                        let at = index.min(keys.len());
                        keys.splice(at..at, new.iter().copied());
                    }
                    Change::Remove => {
                        if index < keys.len() {
                            keys.remove(index);
                        }
                    }
                }
                leaves(&keys)
            }
        }
    }
}

/// The child of a branch that holds `index`, and `index` within it. An insertion at the end of
/// one child goes into that child.
fn locate(lens: &[usize], index: usize, insert: bool) -> Option<(usize, usize)> {
    let mut offset = index;
    for (at, len) in lens.iter().enumerate() {
        if offset < *len || (insert && offset == *len) {
            return Some((at, offset));
        }
        offset -= len;
    }
    None
}

/// Leaves of `keys`, none for no key.
fn leaves(keys: &[NodeKey]) -> Vec<Arc<Seq>> {
    keys.chunks(LEAF)
        .map(|chunk| Arc::new(Seq::Keys(chunk.to_vec())))
        .collect()
}

/// Branches over `nodes`: none for no node, else as few as hold them.
fn branches(nodes: &[Arc<Seq>]) -> Vec<Arc<Seq>> {
    if nodes.is_empty() {
        return Vec::new();
    }
    let count = nodes.len().div_ceil(BRANCH);
    let size = nodes.len().div_ceil(count);
    nodes
        .chunks(size)
        .map(|chunk| {
            Arc::new(Seq::Branch {
                lens: chunk.iter().map(|node| node.len()).collect(),
                nodes: chunk.to_vec(),
            })
        })
        .collect()
}

impl Children {
    /// The children of the element `parent` of `source`, as it wrote them.
    pub(super) fn of_source(source: &Arc<Source>, parent: NodeId) -> Self {
        Self {
            top: Arc::new(Seq::Run(Run {
                source: Arc::clone(source),
                parent,
                start: 0,
                len: source.document.children(parent).len(),
            })),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.top.len()
    }

    pub(super) fn get(&self, index: usize) -> Option<NodeKey> {
        self.top.get(index)
    }

    /// The place of `key` among the children.
    pub(super) fn position(&self, key: NodeKey) -> Option<usize> {
        self.iter().position(|child| child == key)
    }

    /// Puts `keys` before the child at `index`, or last for an index at or past the number of
    /// children.
    pub(super) fn insert(&mut self, index: usize, keys: &[NodeKey]) {
        if !keys.is_empty() {
            self.apply(index.min(self.len()), Change::Insert(keys));
        }
    }

    /// Removes the child at `index`; nothing for an index past the children.
    pub(super) fn remove(&mut self, index: usize) {
        if index < self.len() {
            self.apply(index, Change::Remove);
        }
    }

    fn apply(&mut self, index: usize, change: Change<'_>) {
        let mut nodes = self.top.edit(index, change);
        self.top = loop {
            match nodes.len() {
                0 => break Arc::new(Seq::Keys(Vec::new())),
                1 => {
                    if let Some(node) = nodes.pop() {
                        break node;
                    }
                }
                _ => nodes = branches(&nodes),
            }
        };
    }

    pub(super) fn iter(&self) -> Iter<'_> {
        Iter {
            stack: vec![(&*self.top, 0)],
        }
    }
}

/// The keys of [`Children`] in order.
#[derive(Clone, Debug)]
pub(super) struct Iter<'c> {
    stack: Vec<(&'c Seq, usize)>,
}

impl Iterator for Iter<'_> {
    type Item = NodeKey;

    fn next(&mut self) -> Option<NodeKey> {
        loop {
            let (node, at) = *self.stack.last()?;
            if let Some(top) = self.stack.last_mut() {
                top.1 += 1;
            }
            let found = match node {
                Seq::Branch { nodes, .. } => {
                    if let Some(below) = nodes.get(at) {
                        self.stack.push((below, 0));
                        continue;
                    }
                    None
                }
                Seq::Run(run) => run.key(at),
                Seq::Keys(keys) => keys.get(at).copied(),
            };
            match found {
                Some(key) => return Some(key),
                None => {
                    self.stack.pop();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Children, Seq};
    use crate::part::{NodeKey, Source};
    use crate::{Document, Limits};

    fn body(count: usize) -> (Arc<Source>, crate::NodeId) {
        let xml = format!("<body>{}</body>", "<p/>".repeat(count));
        let document = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let root = document.root().unwrap();
        let source = Source::new(Arc::from(xml.as_bytes()), Arc::new(document), 0);
        (Arc::new(source), root)
    }

    fn depth(seq: &Seq) -> usize {
        match seq {
            Seq::Branch { nodes, .. } => 1 + nodes.iter().map(|node| depth(node)).max().unwrap(),
            Seq::Run(_) | Seq::Keys(_) => 1,
        }
    }

    /// Makes the same random edits to `children` and to `model`, a plain list.
    fn edit_both(children: &mut Children, model: &mut Vec<NodeKey>) {
        let mut seed = 7_u64;
        for step in 0..3_000_u64 {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let at = usize::try_from(seed >> 33).unwrap() % (model.len() + 1);
            if step % 3 == 2 && at < model.len() {
                children.remove(at);
                model.remove(at);
            } else {
                let new = [NodeKey(1_000_000 + step), NodeKey(2_000_000 + step)];
                children.insert(at, &new);
                model.splice(at..at, new);
            }
        }
    }

    #[test]
    fn inserts_and_removes_like_a_list_and_shares_the_rest() {
        let (source, root) = body(10_000);
        let mut children = Children::of_source(&source, root);
        let mut model: Vec<NodeKey> = children.iter().collect();
        let before = children.clone();
        edit_both(&mut children, &mut model);
        assert_eq!(children.len(), model.len());
        assert_eq!(children.iter().collect::<Vec<_>>(), model);
        let found: Vec<_> = (0..model.len())
            .step_by(97)
            .map(|index| children.get(index))
            .collect();
        let expected: Vec<_> = model.iter().step_by(97).map(|key| Some(*key)).collect();
        assert_eq!(found, expected);
        assert_eq!(children.position(model[4_321]), Some(4_321));
        assert!(depth(&children.top) <= 5, "{}", depth(&children.top));
        assert_eq!(before.len(), 10_000);
        let last = source.document.children(root).last().copied();
        assert_eq!(before.get(9_999), last.map(|id| source.key(id)));
    }

    #[test]
    fn empties_and_fills_again() {
        let (source, root) = body(3);
        let mut children = Children::of_source(&source, root);
        for _ in 0..3 {
            children.remove(0);
        }
        assert_eq!(children.len(), 0);
        assert_eq!(children.iter().next(), None);
        children.insert(0, &[NodeKey(5)]);
        children.insert(1, &[NodeKey(6)]);
        assert_eq!(
            children.iter().collect::<Vec<_>>(),
            [NodeKey(5), NodeKey(6)]
        );
        children.remove(9);
        assert_eq!(children.len(), 2);
    }
}
