use std::collections::HashMap;
use std::hash::Hash;

/// The editor coordinates that participate in connectivity, with a dense ID
/// for each point. Digital keys also include the subcircuit instance.
pub struct NetPoints<P> {
    ids: HashMap<P, usize>,
    next_id: usize,
}

impl<P: Eq + Hash> NetPoints<P> {
    pub fn new(reserved: usize) -> Self {
        Self {
            ids: HashMap::new(),
            next_id: reserved,
        }
    }

    pub fn intern(&mut self, point: P) -> usize {
        *self.ids.entry(point).or_insert_with(|| {
            let id = self.next_id;
            self.next_id += 1;
            id
        })
    }

    pub fn finish(self) -> (HashMap<P, usize>, NetGroups) {
        (self.ids, NetGroups::new(self.next_id))
    }
}

pub struct NetGroups(Vec<usize>);

impl NetGroups {
    #[inline]
    pub fn new(size: usize) -> Self {
        Self((0..size).collect())
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[inline]
    pub fn root(&mut self, mut id: usize) -> usize {
        while self.0[id] != id {
            self.0[id] = self.0[self.0[id]];
            id = self.0[id];
        }
        id
    }

    /// Preserve the destination representative used by the digital compiler.
    #[inline]
    pub fn join_into(&mut self, from: usize, to: usize) {
        let (from, to) = (self.root(from), self.root(to));
        self.0[from] = to;
    }

    /// Keep analog ground (ID zero) and floating-island anchors stable.
    #[inline]
    pub fn join_lowest(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.0[a.max(b)] = a.min(b);
    }
}
