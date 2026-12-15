//! The children of an element in a version of a part, once an edit changed them: a sequence
//! that the versions share, as a tree whose leaves are runs of a source's children and short
//! lists of keys. Inserting or removing a child copies only the nodes on the path to its place,
//! so that a new paragraph in a body of ten thousand copies a few dozen references, never the
//! body's list.

use std::sync::Arc;

use super::{ChildChanges, NodeKey, Source};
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

/// The end of a sequence that a walk starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Start,
    Finish,
}

/// A walk over the keys of a sequence from one end, which passes a node whole or goes into it.
struct Walk<'s> {
    end: End,
    /// The nodes still to visit of each branch above the walk's node, the nearest last.
    path: Vec<std::slice::Iter<'s, Arc<Seq>>>,
    /// The node at the walk's place, with the number of its keys that the walk passed.
    node: Option<(&'s Arc<Seq>, usize)>,
}

impl<'s> Walk<'s> {
    fn new(top: &'s Arc<Seq>, end: End) -> Self {
        Self {
            end,
            path: Vec::new(),
            node: Some((top, 0)),
        }
    }

    /// Passes `count` keys of the node at the walk's place, and goes on to the next node once
    /// it passed them all.
    fn pass(&mut self, count: usize) {
        let Some((node, passed)) = self.node else {
            return;
        };
        let passed = passed + count;
        self.node = if passed < node.len() {
            Some((node, passed))
        } else {
            self.next()
        };
    }

    /// The node after the walk's node, from the walk's end.
    fn next(&mut self) -> Option<(&'s Arc<Seq>, usize)> {
        while let Some(rest) = self.path.last_mut() {
            let next = match self.end {
                End::Start => rest.next(),
                End::Finish => rest.next_back(),
            };
            if let Some(node) = next {
                return Some((node, 0));
            }
            self.path.pop();
        }
        None
    }

    /// Goes into the branch at the walk's place, to its first node from the walk's end, and
    /// says whether the walk stood at a branch.
    fn enter(&mut self) -> bool {
        if let Some((node, 0)) = self.node
            && let Seq::Branch { nodes, .. } = &**node
        {
            self.path.push(nodes.iter());
            self.node = self.next();
            return true;
        }
        false
    }

    /// The key `step` keys after the walk's place, within its node.
    fn key(&self, step: usize) -> Option<NodeKey> {
        let (node, passed) = self.node?;
        let index = match self.end {
            End::Start => passed + step,
            End::Finish => node.len().checked_sub(passed + step + 1)?,
        };
        node.get(index)
    }
}

/// The number of keys, up to `most`, from the places of the walks `older` and `newer` at leaves,
/// before the first key that differs or the end of a leaf. Two runs of the children of one
/// element of one source that start, or end, at the same child are the same keys.
fn equal_keys(older: &Walk<'_>, newer: &Walk<'_>, most: usize) -> usize {
    let (Some((a, a_passed)), Some((b, b_passed))) = (older.node, newer.node) else {
        return 0;
    };
    let most = most.min(a.len() - a_passed).min(b.len() - b_passed);
    if let (Seq::Run(x), Seq::Run(y)) = (&**a, &**b)
        && Arc::ptr_eq(&x.source, &y.source)
        && x.parent == y.parent
    {
        let aligned = match older.end {
            End::Start => x.start + a_passed == y.start + b_passed,
            End::Finish => x.start + x.len - a_passed == y.start + y.len - b_passed,
        };
        if aligned {
            return most;
        }
    }
    let equal = (0..most)
        .take_while(|step| older.key(*step) == newer.key(*step))
        .count();
    #[cfg(test)]
    STEPS.with(|steps| steps.set(steps.get() + equal));
    equal
}

/// What one step of two walks side by side found.
enum Step {
    /// The walks passed this many equal keys, and the keys after them may be equal too.
    Passed(usize),
    /// The walks passed this many equal keys and stand where the keys differ or end.
    Stopped(usize),
}

/// One step of the walks `a` and `b` side by side, with at most `room` keys left to pass: a node
/// that both share passes whole, a branch is entered, and two leaves pass their equal keys.
fn step(a: &mut Walk<'_>, b: &mut Walk<'_>, room: usize) -> Step {
    let (Some((x, x_passed)), Some((y, y_passed))) = (a.node, b.node) else {
        return Step::Stopped(0);
    };
    if x_passed == 0 && y_passed == 0 && Arc::ptr_eq(x, y) && x.len() <= room {
        let len = x.len();
        a.pass(len);
        b.pass(len);
        return Step::Passed(len);
    }
    let a_entered = a.enter();
    let b_entered = b.enter();
    if a_entered || b_entered {
        return Step::Passed(0);
    }
    let leaf_room = (x.len() - x_passed).min(y.len() - y_passed).min(room);
    let equal = equal_keys(a, b, room);
    a.pass(equal);
    b.pass(equal);
    if equal < leaf_room {
        Step::Stopped(equal)
    } else {
        Step::Passed(equal)
    }
}

/// The number of keys, up to `most`, that `older` and `newer` share from their end `end`. A
/// node that both share passes whole, so the walk costs the nodes on the paths to where they
/// differ, not their keys.
fn common(older: &Arc<Seq>, newer: &Arc<Seq>, end: End, most: usize) -> usize {
    let (mut a, mut b) = (Walk::new(older, end), Walk::new(newer, end));
    let mut count = 0;
    while count < most {
        #[cfg(test)]
        STEPS.with(|steps| steps.set(steps.get() + 1));
        match step(&mut a, &mut b, most - count) {
            Step::Passed(len) => count += len,
            Step::Stopped(len) => return count + len,
        }
    }
    count
}

impl Children {
    /// Where `self` differs from `older`, a list of the same element's children in another
    /// version, found from both ends.
    pub(super) fn changes_since(&self, older: &Self) -> ChildChanges {
        let (old_len, new_len) = (older.len(), self.len());
        let shorter = old_len.min(new_len);
        let start = common(&older.top, &self.top, End::Start, shorter);
        let end = common(&older.top, &self.top, End::Finish, shorter - start);
        ChildChanges {
            start,
            removed: old_len - start - end,
            inserted: new_len - start - end,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// The steps of the walks of [`common`] and the keys that they compare one by one on this
    /// thread, for the tests to count.
    static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{ChildChanges, Children, STEPS, Seq};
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

    /// The changes of `newer` since `older`, two plain lists: the keys that they share from
    /// their start and from their end.
    fn model_changes(older: &[NodeKey], newer: &[NodeKey]) -> ChildChanges {
        let start = older.iter().zip(newer).take_while(|(a, b)| a == b).count();
        let shorter = older.len().min(newer.len());
        let end = older
            .iter()
            .rev()
            .zip(newer.iter().rev())
            .take(shorter - start)
            .take_while(|(a, b)| a == b)
            .count();
        ChildChanges {
            start,
            removed: older.len() - start - end,
            inserted: newer.len() - start - end,
        }
    }

    /// Makes the random edit `step` of `seed` to `children` and to `model`, a plain list: one
    /// child added or removed, or two children added far apart in one version.
    fn edit_one_step(children: &mut Children, model: &mut Vec<NodeKey>, (step, seed): (u64, u64)) {
        let at = usize::try_from(seed >> 33).unwrap() % (model.len() + 1);
        match step % 4 {
            0 | 1 => {
                let new = [NodeKey(1_000_000 + step)];
                children.insert(at, &new);
                model.splice(at..at, new);
            }
            2 if at < model.len() => {
                children.remove(at);
                model.remove(at);
            }
            _ => {
                // Two places in one version: the changes run from the first to the last.
                let other = (at + 1_500) % (model.len() + 1);
                children.insert(at, &[NodeKey(2_000_000 + step)]);
                model.insert(at, NodeKey(2_000_000 + step));
                children.insert(other, &[NodeKey(3_000_000 + step)]);
                model.insert(other, NodeKey(3_000_000 + step));
            }
        }
    }

    #[test]
    fn tells_the_changes_since_an_earlier_version_as_a_plain_list_does() {
        let (source, root) = body(3_000);
        let mut children = Children::of_source(&source, root);
        let mut model: Vec<NodeKey> = children.iter().collect();
        let mut kept = vec![(children.clone(), model.clone())];
        let mut seed = 23_u64;
        for step in 0..600_u64 {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            edit_one_step(&mut children, &mut model, (step, seed));
            for (older, older_model) in kept.iter().rev().take(3) {
                assert_eq!(
                    children.changes_since(older),
                    model_changes(older_model, &model),
                    "step {step}"
                );
                assert_eq!(
                    older.changes_since(&children),
                    model_changes(&model, older_model),
                    "step {step}, back"
                );
            }
            if step % 7 == 0 {
                kept.push((children.clone(), model.clone()));
            }
        }
        assert_eq!(
            children.changes_since(&children.clone()),
            ChildChanges {
                start: model.len(),
                removed: 0,
                inserted: 0
            }
        );
    }

    #[test]
    fn tells_the_changes_of_one_child_among_many_in_a_few_steps() {
        let (source, root) = body(100_000);
        let mut children = Children::of_source(&source, root);
        let mut seed = 5_u64;
        for step in 0..200_u64 {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let at = usize::try_from(seed >> 33).unwrap() % children.len();
            children.insert(at, &[NodeKey(1_000_000 + step)]);
        }
        let older = children.clone();
        children.insert(50_000, &[NodeKey(5_000_000)]);
        STEPS.with(|steps| steps.set(0));
        let changes = children.changes_since(&older);
        assert_eq!(
            changes,
            ChildChanges {
                start: 50_000,
                removed: 0,
                inserted: 1
            }
        );
        let steps = STEPS.with(std::cell::Cell::get);
        assert!(steps < 1_000, "{steps} steps");
    }
}
