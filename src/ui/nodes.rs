//! Where the elements are kept. The number of an element says which slot it is in and how often that slot was used
//! before. Handles outlive their element: in timers, in answers of background work, in the app's own state. What
//! such a handle asks for or changes is `gone`, an element nobody sees, and never the one that has the slot now.

use super::{NONE, Node, NodeId};
use std::ops::{Index, IndexMut};

const BITS: u32 = 24;
const MOST: usize = (1 << BITS) - 1;

pub(crate) struct Nodes {
    slots: Vec<Node>,
    free: Vec<u32>,
    /// Stands in for all that are gone. What is written to it is thrown away now and then.
    gone: Node,
}
impl Default for Nodes {
    fn default() -> Self {
        Nodes { slots: vec![], free: vec![], gone: Node { id: NONE, parent: NONE, ..Default::default() } }
    }
}

impl Nodes {
    #[inline]
    pub fn add(&mut self) -> &mut Node {
        let i = self.free.pop().unwrap_or_else(|| {
            assert!(self.slots.len() < MOST, "too many elements");
            self.slots.push(Default::default());
            self.slots.len() as u32 - 1
        });
        // Free ones remember the number the next one there gets.
        let n = &mut self.slots[i as usize];
        (n.live, n.parent, n.id) = (true, NONE, n.id | i);
        n
    }
    /// Takes out an element that is still there.
    pub fn take(&mut self, id: NodeId) -> Node {
        self.free.push(id & MOST as u32);
        // Its number, but used once more. The slot comes back when it is given out.
        std::mem::replace(self.at_mut(id), Node { id: (id & !(MOST as u32)).wrapping_add(1 << BITS), ..Default::default() })
    }
    /// What was done to elements that are gone.
    pub fn sweep(&mut self) -> Option<Node> {
        let g = &self.gone;
        let touched = g.ext.is_some() || g.layer.is_some() || g.text.is_some() || !g.children.is_empty() || g.parent != NONE;
        touched.then(|| std::mem::replace(&mut self.gone, Node { id: NONE, parent: NONE, ..Default::default() }))
    }
    /// It was there once.
    pub fn is_gone(&self, id: NodeId) -> bool {
        id != NONE && self.get(id as usize).is_none()
    }
    #[inline]
    pub fn get(&self, id: usize) -> Option<&Node> {
        self.slots.get(id & MOST).filter(|n| n.id as usize == id)
    }
    /// For numbers that come straight from the tree, where only what is there is found.
    #[inline]
    pub fn at(&self, id: NodeId) -> &Node {
        let n = &self.slots[id as usize & MOST];
        debug_assert!(n.id == id);
        n
    }
    #[inline]
    pub fn at_mut(&mut self, id: NodeId) -> &mut Node {
        let n = &mut self.slots[id as usize & MOST];
        debug_assert!(n.id == id);
        n
    }
    /// Those that are there, with their numbers.
    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &Node)> {
        self.slots.iter().filter(|n| n.live).map(|n| (n.id, n))
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Node> {
        self.slots.iter_mut().filter(|n| n.live)
    }
}

impl Index<usize> for Nodes {
    type Output = Node;
    #[inline]
    fn index(&self, id: usize) -> &Node {
        self.get(id).unwrap_or(&self.gone)
    }
}
impl IndexMut<usize> for Nodes {
    #[inline]
    fn index_mut(&mut self, id: usize) -> &mut Node {
        match self.slots.get_mut(id & MOST) {
            Some(n) if n.id as usize == id => n,
            _ => &mut self.gone,
        }
    }
}
