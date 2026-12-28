//! Where the elements are kept. The number of an element says which slot it is in and how often that slot was used
//! before. Handles outlive their element: in timers, in answers of background work, in the app's own state. What
//! such a handle asks for or changes is `gone`, an element nobody sees, and never the one that has the slot now.

use super::{NONE, Node, NodeId, rich::NodeText};
use std::{num::NonZeroU32, ops::{Index, IndexMut}};

const BITS: u32 = 24;
const MOST: usize = (1 << BITS) - 1;

pub(crate) struct Nodes {
    slots: Vec<Node>,
    free: Vec<u32>,
    texts: Vec<NodeText>,
    free_texts: Vec<u32>,
    /// Stands in for all that are gone. What is written to it is thrown away now and then.
    gone: Node,
}
impl Default for Nodes {
    fn default() -> Self {
        Nodes { slots: vec![], free: vec![], texts: vec![], free_texts: vec![], gone: Node { id: NONE, parent: NONE, ..Default::default() } }
    }
}

impl Nodes {
    #[inline]
    pub fn add(&mut self) -> &mut Node {
        if let Some(i) = self.free.pop() {
            let n = &mut self.slots[i as usize];
            // Free ones remember the number the next one there gets; keep small child buffers for reuse.
            let id = n.id | i;
            let children = std::mem::take(&mut n.children);
            *n = Node { id, live: true, parent: NONE, dirty: true, children, ..Default::default() };
            return n;
        }
        assert!(self.slots.len() < MOST, "too many elements");
        let i = self.slots.len() as u32;
        self.slots.push(Node { id: i, live: true, parent: NONE, dirty: true, ..Default::default() });
        &mut self.slots[i as usize]
    }
    /// Marks a live element gone in place without copying the whole node out.
    #[inline]
    pub fn free_slot(&mut self, id: NodeId) -> &mut Node {
        let slot = id & MOST as u32;
        self.free.push(slot);
        let n = &mut self.slots[slot as usize];
        debug_assert!(n.id == id);
        n.live = false;
        // Its number, but used once more. The slot comes back when it is given out.
        n.id = (id & !(MOST as u32)).wrapping_add(1 << BITS);
        n
    }
    /// Allocates a text slot in the slab, reusing freed ones.
    #[inline]
    pub fn add_text(&mut self) -> NonZeroU32 {
        let i = self.free_texts.pop().unwrap_or_else(|| {
            self.texts.push(NodeText::default());
            self.texts.len() as u32 - 1
        });
        NonZeroU32::new(i + 1).unwrap()
    }
    #[inline]
    pub fn free_text(&mut self, t: NonZeroU32) {
        let i = t.get() - 1;
        self.texts[i as usize] = NodeText::default();
        self.free_texts.push(i);
    }
    #[inline]
    pub fn text_of(&self, t: Option<NonZeroU32>) -> Option<&NodeText> {
        t.map(|t| &self.texts[t.get() as usize - 1])
    }
    #[inline]
    pub fn text_of_mut(&mut self, t: Option<NonZeroU32>) -> Option<&mut NodeText> {
        t.map(|t| &mut self.texts[t.get() as usize - 1])
    }
    #[inline]
    pub fn text(&self, id: NodeId) -> Option<&NodeText> {
        self.text_of(self[id as usize].text)
    }
    #[inline]
    pub fn text_mut(&mut self, id: NodeId) -> Option<&mut NodeText> {
        let t = self[id as usize].text;
        self.text_of_mut(t)
    }
    #[inline]
    pub fn at_text(&self, id: NodeId) -> Option<&NodeText> {
        self.text_of(self.at(id).text)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_slab_and_slots_reuse_freed_entries() {
        let mut nodes = Nodes::default();
        let t1 = nodes.add_text();
        let t2 = nodes.add_text();
        nodes.text_of_mut(Some(t1)).unwrap().0 = "hello".into();
        nodes.free_text(t1);
        let t3 = nodes.add_text();
        assert_eq!(t3, t1);
        assert!(nodes.text_of(Some(t3)).unwrap().0.is_empty());
        assert_ne!(t2, t3);

        let a = nodes.add().id;
        nodes[a as usize].children.push(7);
        let slot = nodes.free_slot(a);
        slot.children.clear();
        assert!(nodes.is_gone(a));
        let b = nodes.add().id;
        assert_eq!(a & MOST as u32, b & MOST as u32);
        assert_ne!(a, b);
        assert!(nodes[b as usize].live && nodes[b as usize].children.is_empty());
    }
}
