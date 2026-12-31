//! Where the elements are kept. The number of an element says which slot it is in and how often that slot was used
//! before. Handles outlive their element: in timers, in answers of background work, in the app's own state. What
//! such a handle asks for or changes is `gone`, an element nobody sees, and never the one that has the slot now.

use super::{NONE, Node, NodeId, rich::NodeText};
use std::{num::NonZeroU32, ops::{Deref, DerefMut, Index, IndexMut}};

const BITS: u32 = 24;
const MOST: usize = (1 << BITS) - 1;

/// Up to four children stored inline in the node; spills to the heap only for larger containers.
#[derive(Clone)]
pub(crate) enum Kids {
    Inline { len: u8, items: [NodeId; 4] },
    // Boxed so `Kids` stays 24 bytes, the same size as `Vec<NodeId>`.
    #[allow(clippy::box_collection)]
    Heap(Box<Vec<NodeId>>),
}
const _: () = assert!(size_of::<Kids>() <= 24);

impl Default for Kids {
    #[inline]
    fn default() -> Self {
        Kids::Inline { len: 0, items: [0; 4] }
    }
}
impl Deref for Kids {
    type Target = [NodeId];
    #[inline]
    fn deref(&self) -> &[NodeId] {
        match self {
            Kids::Inline { len, items } => &items[..*len as usize],
            Kids::Heap(v) => v,
        }
    }
}
impl DerefMut for Kids {
    #[inline]
    fn deref_mut(&mut self) -> &mut [NodeId] {
        match self {
            Kids::Inline { len, items } => &mut items[..*len as usize],
            Kids::Heap(v) => v,
        }
    }
}
impl Kids {
    #[inline]
    pub fn len(&self) -> usize {
        match self {
            Kids::Inline { len, .. } => *len as usize,
            Kids::Heap(v) => v.len(),
        }
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    #[inline]
    pub fn push(&mut self, id: NodeId) {
        match self {
            Kids::Inline { len, items } if (*len as usize) < 4 => {
                items[*len as usize] = id;
                *len += 1;
            }
            Kids::Heap(v) => v.push(id),
            Kids::Inline { len, items } => {
                let mut v = Vec::with_capacity(8);
                v.extend_from_slice(&items[..*len as usize]);
                v.push(id);
                *self = Kids::Heap(Box::new(v));
            }
        }
    }
    #[inline]
    pub fn reserve(&mut self, additional: usize) {
        match self {
            Kids::Inline { len, items } if *len as usize + additional > 4 => {
                let mut v = Vec::with_capacity(*len as usize + additional);
                v.extend_from_slice(&items[..*len as usize]);
                *self = Kids::Heap(Box::new(v));
            }
            Kids::Heap(v) => v.reserve(additional),
            Kids::Inline { .. } => {}
        }
    }
    pub fn insert(&mut self, index: usize, id: NodeId) {
        match self {
            Kids::Inline { len, items } if (*len as usize) < 4 => {
                let n = *len as usize;
                items.copy_within(index..n, index + 1);
                items[index] = id;
                *len += 1;
            }
            Kids::Heap(v) => v.insert(index, id),
            Kids::Inline { len, items } => {
                let mut v = Vec::with_capacity(8);
                v.extend_from_slice(&items[..*len as usize]);
                v.insert(index, id);
                *self = Kids::Heap(Box::new(v));
            }
        }
    }
    pub fn retain(&mut self, mut f: impl FnMut(&NodeId) -> bool) {
        match self {
            Kids::Inline { len, items } => {
                let mut w = 0;
                for r in 0..*len as usize {
                    if f(&items[r]) {
                        items[w] = items[r];
                        w += 1;
                    }
                }
                *len = w as u8;
            }
            Kids::Heap(v) => v.retain(f),
        }
    }
    #[inline]
    pub fn clear(&mut self) {
        match self {
            Kids::Inline { len, .. } => *len = 0,
            Kids::Heap(v) => v.clear(),
        }
    }
    pub fn splice(&mut self, range: std::ops::Range<usize>, replace: impl IntoIterator<Item = NodeId>) {
        match self {
            Kids::Heap(v) => {
                v.splice(range, replace);
            }
            Kids::Inline { len, items } => {
                let mut v = Vec::with_capacity(*len as usize);
                v.extend_from_slice(&items[..*len as usize]);
                v.splice(range, replace);
                *self = Kids::from(v);
            }
        }
    }
    #[inline]
    pub fn drain_into(&mut self, out: &mut Vec<NodeId>) {
        match self {
            Kids::Inline { len, items } => {
                out.extend_from_slice(&items[..*len as usize]);
                *len = 0;
            }
            Kids::Heap(v) => {
                out.append(v);
                if v.capacity() > 8 {
                    *self = Self::default();
                }
            }
        }
    }
}
impl From<Vec<NodeId>> for Kids {
    fn from(v: Vec<NodeId>) -> Self {
        if v.len() <= 4 {
            let mut items = [0; 4];
            items[..v.len()].copy_from_slice(&v);
            Kids::Inline { len: v.len() as u8, items }
        } else {
            Kids::Heap(Box::new(v))
        }
    }
}
impl From<&[NodeId]> for Kids {
    fn from(s: &[NodeId]) -> Self {
        if s.len() <= 4 {
            let mut items = [0; 4];
            items[..s.len()].copy_from_slice(s);
            Kids::Inline { len: s.len() as u8, items }
        } else {
            Kids::Heap(Box::new(s.to_vec()))
        }
    }
}
impl<'a> IntoIterator for &'a Kids {
    type Item = &'a NodeId;
    type IntoIter = std::slice::Iter<'a, NodeId>;
    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
pub(crate) enum KidsIntoIter {
    Inline { pos: u8, len: u8, items: [NodeId; 4] },
    Heap(std::vec::IntoIter<NodeId>),
}
impl Iterator for KidsIntoIter {
    type Item = NodeId;
    #[inline]
    fn next(&mut self) -> Option<NodeId> {
        match self {
            KidsIntoIter::Inline { pos, len, items } => (*pos < *len).then(|| {
                let v = items[*pos as usize];
                *pos += 1;
                v
            }),
            KidsIntoIter::Heap(it) => it.next(),
        }
    }
}
impl IntoIterator for Kids {
    type Item = NodeId;
    type IntoIter = KidsIntoIter;
    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        match self {
            Kids::Inline { len, items } => KidsIntoIter::Inline { pos: 0, len, items },
            Kids::Heap(v) => KidsIntoIter::Heap((*v).into_iter()),
        }
    }
}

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
        let touched = g.extra.is_some() || g.ext.is_some() || g.layer.is_some() || g.text.is_some() || !g.children.is_empty() || g.parent != NONE;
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
    fn kids_inline_and_heap_behave_like_vec() {
        let mut k = Kids::default();
        assert!(k.is_empty());
        for i in 1..=4 {
            k.push(i);
            assert!(matches!(k, Kids::Inline { .. }));
        }
        assert_eq!(&*k, &[1, 2, 3, 4]);
        k.retain(|&x| x != 2);
        assert_eq!(&*k, &[1, 3, 4]);
        k.insert(1, 20);
        assert_eq!(&*k, &[1, 20, 3, 4]);
        k.insert(0, 99);
        assert!(matches!(k, Kids::Heap(_)));
        assert_eq!(&*k, &[99, 1, 20, 3, 4]);
        k.splice(1..3, [7, 8]);
        assert_eq!(&*k, &[99, 7, 8, 3, 4]);
        let mut out = vec![];
        k.drain_into(&mut out);
        assert_eq!(out, [99, 7, 8, 3, 4]);
        assert!(k.is_empty());

        let mut large = Kids::from(vec![1; 100]);
        large.drain_into(&mut out);
        assert!(matches!(large, Kids::Inline { len: 0, .. }));

        let mut small = Kids::from([10, 20].as_slice());
        small.splice(1..1, [15]);
        assert!(matches!(small, Kids::Inline { .. }));
        assert_eq!(small.into_iter().collect::<Vec<_>>(), [10, 15, 20]);
    }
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
