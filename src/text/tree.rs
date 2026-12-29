//! A balanced tree over a sequence, with sums. Nodes are shared and never changed: a copy costs nothing, an edit
//! makes a dozen new nodes, and an old version stays what it was. `rope` keeps text in it, `doc` heights.

use std::{ops::{Add, Range}, sync::Arc};

/// A piece of the sequence.
pub(super) trait Leaf: Clone {
    type Sum: Copy + Default + Add<Output = Self::Sum>;
    /// How long it is, in what positions are counted in.
    fn len(&self) -> usize;
    fn sum(&self) -> Self::Sum;
    fn split(&self, at: usize) -> (Self, Self);
    /// Both in one, if that is not too much.
    fn join(&self, next: &Self) -> Option<Self>;
}

/// Children of a node, at most.
const MOST: usize = 16;

#[derive(Clone)]
struct Kids<L: Leaf> {
    items: [Option<Link<L>>; MOST],
    len: u8,
}
impl<L: Leaf> Kids<L> {
    fn new() -> Self {
        Kids { items: [const { None }; MOST], len: 0 }
    }
    fn len(&self) -> usize {
        self.len as usize
    }
    fn push(&mut self, link: Link<L>) {
        self.items[self.len as usize] = Some(link);
        self.len += 1;
    }
    fn as_slice(&self) -> &[Option<Link<L>>] {
        &self.items[..self.len as usize]
    }
    fn get(&self, i: usize) -> &Link<L> {
        self.items[i].as_ref().unwrap()
    }
    fn iter(&self) -> impl Iterator<Item = &Link<L>> {
        self.as_slice().iter().map(|o| o.as_ref().unwrap())
    }
}

struct Node<L: Leaf> {
    len: usize,
    sum: L::Sum,
    depth: u8,
    body: Body<L>,
}
enum Body<L: Leaf> {
    Leaf(L),
    Kids(Kids<L>),
}
type Link<L> = Arc<Node<L>>;

/// None is an empty sequence.
pub(super) struct Tree<L: Leaf>(Option<Link<L>>);
impl<L: Leaf> Clone for Tree<L> {
    fn clone(&self) -> Self {
        Tree(self.0.clone())
    }
}

impl<L: Leaf> Node<L> {
    fn leaf(l: L) -> Link<L> {
        Arc::new(Node { len: l.len(), sum: l.sum(), depth: 0, body: Body::Leaf(l) })
    }
    fn from_kids(kids: Kids<L>) -> Link<L> {
        let (len, sum) = kids.iter().fold((0, L::Sum::default()), |(n, s), k| (n + k.len, s + k.sum));
        let depth = kids.get(0).depth + 1;
        Arc::new(Node { len, sum, depth, body: Body::Kids(kids) })
    }
    fn from_buf(buf: &mut [Option<Link<L>>]) -> Link<L> {
        let mut kids = Kids::new();
        for item in buf {
            kids.push(item.take().unwrap());
        }
        Node::from_kids(kids)
    }
    fn kids(&self) -> &[Option<Link<L>>] {
        match &self.body {
            Body::Kids(k) => k.as_slice(),
            Body::Leaf(_) => &[],
        }
    }
    fn recompute(&mut self) {
        if let Body::Kids(k) = &self.body {
            let (len, sum) = k.iter().fold((0, L::Sum::default()), |(n, s), c| (n + c.len, s + c.sum));
            (self.len, self.sum) = (len, sum);
        }
    }
}

/// One node over some of the same depth.
fn over_buf<L: Leaf>(buf: &mut [Option<Link<L>>]) -> Option<Link<L>> {
    let n = buf.len();
    if n == 0 {
        return None;
    }
    if n == 1 {
        return buf[0].take();
    }
    if n > MOST {
        let half = n / 2;
        let mut pair = Kids::new();
        pair.push(over_buf(&mut buf[..half])?);
        pair.push(over_buf(&mut buf[half..])?);
        return Some(Node::from_kids(pair));
    }
    Some(Node::from_buf(buf))
}

fn over_slice<L: Leaf>(slice: &[Option<Link<L>>]) -> Option<Link<L>> {
    match slice.len() {
        0 => None,
        1 => slice[0].clone(),
        _ => {
            let mut kids = Kids::new();
            for item in slice {
                kids.push(item.as_ref().unwrap().clone());
            }
            Some(Node::from_kids(kids))
        }
    }
}

fn over_parts<L: Leaf>(a: &[Option<Link<L>>], m: &[Option<Link<L>>], b: &[Option<Link<L>>]) -> Link<L> {
    let mut buf = [const { None }; 2 * MOST];
    let mut n = 0;
    for part in [a, m, b] {
        for item in part {
            buf[n] = Some(item.as_ref().unwrap().clone());
            n += 1;
        }
    }
    over_buf(&mut buf[..n]).unwrap()
}

fn concat<L: Leaf>(a: &Link<L>, b: &Link<L>) -> Link<L> {
    if a.depth == b.depth {
        return match (&a.body, &b.body) {
            (Body::Leaf(x), Body::Leaf(y)) => x.join(y).map_or_else(|| {
                let mut kids = Kids::new();
                kids.push(a.clone());
                kids.push(b.clone());
                Node::from_kids(kids)
            }, Node::leaf),
            _ => over_parts(a.kids(), &[], b.kids()),
        };
    }
    // The lower one goes to the edge of the higher one, which may grow by a level there.
    let (first, last) = (a.depth < b.depth, a.depth > b.depth);
    let (tall, edge) = if first {
        (b, concat(a, b.kids()[0].as_ref().unwrap()))
    } else {
        (a, concat(a.kids().last().unwrap().as_ref().unwrap(), b))
    };
    let rest = &tall.kids()[first as usize..tall.kids().len() - last as usize];
    let one = [Some(edge.clone())];
    let edge_slice = if edge.depth == tall.depth { edge.kids() } else { &one };
    if first { over_parts(edge_slice, rest, &[]) } else { over_parts(rest, edge_slice, &[]) }
}
fn join<L: Leaf>(a: Option<Link<L>>, b: Option<Link<L>>) -> Option<Link<L>> {
    match (a, b) {
        (Some(a), Some(b)) => Some(concat(&a, &b)),
        (a, b) => a.or(b),
    }
}

fn cut<L: Leaf>(n: &Link<L>, at: usize) -> (Option<Link<L>>, Option<Link<L>>) {
    if at == 0 {
        return (None, Some(n.clone()));
    }
    if at >= n.len {
        return (Some(n.clone()), None);
    }
    match &n.body {
        Body::Leaf(l) => {
            let (a, b) = l.split(at);
            (Some(Node::leaf(a)), Some(Node::leaf(b)))
        }
        Body::Kids(kids) => {
            let (mut i, mut left) = (0, at);
            while left > kids.get(i).len {
                left -= kids.get(i).len;
                i += 1;
            }
            let (a, b) = cut(kids.get(i), left);
            (join(over_slice(&kids.as_slice()[..i]), a), join(b, over_slice(&kids.as_slice()[i + 1..])))
        }
    }
}

fn set_leaf<L: Leaf>(node: &mut Link<L>, leaf: L) {
    if let Some(n) = Arc::get_mut(node) {
        (n.len, n.sum, n.body) = (leaf.len(), leaf.sum(), Body::Leaf(leaf));
    } else {
        *node = Node::leaf(leaf);
    }
}

fn try_join_pair<L: Leaf>(buf: &mut [Option<Link<L>>], n: &mut usize, i: usize) -> bool {
    let joined = match (&buf[i].as_ref().unwrap().body, &buf[i + 1].as_ref().unwrap().body) {
        (Body::Leaf(a), Body::Leaf(b)) => a.join(b),
        _ => None,
    };
    let Some(joined) = joined else { return false };
    set_leaf(buf[i].as_mut().unwrap(), joined);
    for j in i + 1..*n - 1 {
        buf[j] = buf[j + 1].take();
    }
    buf[*n - 1] = None;
    *n -= 1;
    true
}

/// Replaces `r` with an optional single leaf along one path, mutating unshared nodes in place.
/// Returns `Err(())` without modifying `node` or consuming `with` if the range spans leaves or empties a leaf.
fn replace_path<L: Leaf>(node: &mut Link<L>, r: Range<usize>, with: &mut Option<L>, is_root: bool) -> Result<[Option<Link<L>>; 2], ()> {
    if node.depth == 0 {
        let leaf_len = node.len;
        if r.start == 0 && r.end == leaf_len && with.is_none() {
            return Err(());
        }
        let mut parts: [Option<L>; 3] = [None, None, None];
        let mut k = 0usize;
        let mut push = |l: L| {
            if l.len() == 0 {
                return;
            }
            if k > 0 && let Some(joined) = parts[k - 1].as_ref().unwrap().join(&l) {
                parts[k - 1] = Some(joined);
            } else {
                parts[k] = Some(l);
                k += 1;
            }
        };
        {
            let Body::Leaf(leaf) = &node.body else { unreachable!() };
            if r.start == r.end {
                if r.start == 0 {
                    if let Some(w) = with.take() { push(w); }
                    push(leaf.clone());
                } else if r.start == leaf_len {
                    push(leaf.clone());
                    if let Some(w) = with.take() { push(w); }
                } else {
                    let (a, b) = leaf.split(r.start);
                    push(a);
                    if let Some(w) = with.take() { push(w); }
                    push(b);
                }
            } else {
                if r.start > 0 {
                    push(leaf.split(r.start).0);
                }
                if let Some(w) = with.take() {
                    push(w);
                }
                if r.end < leaf_len {
                    push(leaf.split(r.end).1);
                }
            }
        }
        debug_assert!(k > 0);
        set_leaf(node, parts[0].take().unwrap());
        return Ok([parts[1].take().map(Node::leaf), parts[2].take().map(Node::leaf)]);
    }
    let (i, local, leaves_below) = {
        let Body::Kids(kids) = &node.body else { unreachable!() };
        let len = kids.len();
        let (mut i, mut off) = (0, 0);
        if r.start == r.end {
            while i + 1 < len && off + kids.get(i).len < r.start {
                off += kids.get(i).len;
                i += 1;
            }
        } else {
            while i + 1 < len && off + kids.get(i).len <= r.start {
                off += kids.get(i).len;
                i += 1;
            }
        }
        let child_len = kids.get(i).len;
        if r.end > off + child_len {
            return Err(());
        }
        (i, r.start - off..r.end - off, node.depth == 1)
    };
    if let Some(n) = Arc::get_mut(node) {
        let extra = {
            let Body::Kids(k) = &mut n.body else { unreachable!() };
            replace_path(k.items[i].as_mut().unwrap(), local, with, false)?
        };
        if extra[0].is_none() && !leaves_below {
            n.recompute();
            return Ok([None, None]);
        }
        return finish_kids_mut(node, i, extra, leaves_below, is_root);
    }
    let mut child = {
        let Body::Kids(kids) = &node.body else { unreachable!() };
        kids.get(i).clone()
    };
    let extra = replace_path(&mut child, local, with, false)?;
    if extra[0].is_none() && !leaves_below {
        let Body::Kids(kids) = &node.body else { unreachable!() };
        let mut new_kids = kids.clone();
        new_kids.items[i] = Some(child);
        *node = Node::from_kids(new_kids);
        return Ok([None, None]);
    }
    finish_kids_cloned(node, i, child, extra, leaves_below, is_root)
}

fn merge_and_pack<L: Leaf>(
    buf: &mut [Option<Link<L>>; MOST + 2],
    mut n: usize,
    mut i: usize,
    inserted: usize,
    leaves_below: bool,
    is_root: bool,
) -> (usize, Option<Link<L>>) {
    if leaves_below {
        let mut end = i + inserted;
        if end < n && (n > 2 || is_root) {
            try_join_pair(buf, &mut n, end - 1);
        }
        if i > 0 && (n > 2 || is_root) && try_join_pair(buf, &mut n, i - 1) {
            i -= 1;
            end -= 1;
            // After joining left, check right edge again if inserted == 1.
            if inserted == 1 && end < n && (n > 2 || is_root) {
                try_join_pair(buf, &mut n, i);
            }
        }
    }
    if n > MOST {
        let mid = n / 2;
        let right = Node::from_buf(&mut buf[mid..n]);
        (mid, Some(right))
    } else {
        (n, None)
    }
}

fn finish_kids_cloned<L: Leaf>(
    node: &mut Link<L>,
    i: usize,
    child: Link<L>,
    mut extra: [Option<Link<L>>; 2],
    leaves_below: bool,
    is_root: bool,
) -> Result<[Option<Link<L>>; 2], ()> {
    let mut buf = [const { None }; MOST + 2];
    let mut n = 0;
    let inserted;
    {
        let Body::Kids(kids) = &node.body else { unreachable!() };
        for j in 0..i {
            buf[n] = Some(kids.get(j).clone());
            n += 1;
        }
        buf[n] = Some(child);
        n += 1;
        let mut ins = 1;
        for e in &mut extra {
            if let Some(e) = e.take() {
                buf[n] = Some(e);
                n += 1;
                ins += 1;
            }
        }
        inserted = ins;
        for j in i + 1..kids.len() {
            buf[n] = Some(kids.get(j).clone());
            n += 1;
        }
    }
    let (left_n, right) = merge_and_pack(&mut buf, n, i, inserted, leaves_below, is_root);
    *node = if left_n == 1 { buf[0].take().unwrap() } else { Node::from_buf(&mut buf[..left_n]) };
    Ok([right, None])
}

fn finish_kids_mut<L: Leaf>(
    node: &mut Link<L>,
    i: usize,
    mut extra: [Option<Link<L>>; 2],
    leaves_below: bool,
    is_root: bool,
) -> Result<[Option<Link<L>>; 2], ()> {
    let mut buf = [const { None }; MOST + 2];
    let mut n = 0;
    let inserted;
    {
        let Body::Kids(k) = &mut Arc::get_mut(node).unwrap().body else { unreachable!() };
        let len = k.len();
        for j in 0..=i {
            buf[n] = k.items[j].take();
            n += 1;
        }
        let mut ins = 1;
        for e in &mut extra {
            if let Some(e) = e.take() {
                buf[n] = Some(e);
                n += 1;
                ins += 1;
            }
        }
        inserted = ins;
        for j in i + 1..len {
            buf[n] = k.items[j].take();
            n += 1;
        }
        k.len = 0;
    }
    let (left_n, right) = merge_and_pack(&mut buf, n, i, inserted, leaves_below, is_root);
    if left_n == 1 {
        *node = buf[0].take().unwrap();
    } else {
        let m = Arc::get_mut(node).unwrap();
        let Body::Kids(k) = &mut m.body else { unreachable!() };
        for item in &mut buf[..left_n] {
            k.push(item.take().unwrap());
        }
        m.recompute();
    }
    Ok([right, None])
}

impl<L: Leaf> Tree<L> {
    pub fn leaf(l: L) -> Self {
        Tree(if l.len() == 0 { None } else { Some(Node::leaf(l)) })
    }
    pub fn new(leaves: impl IntoIterator<Item = L>) -> Self {
        let mut level: Vec<Link<L>> = leaves.into_iter().map(Node::leaf).collect();
        while level.len() > MOST {
            let mut next: Vec<Link<L>> = Vec::with_capacity(level.len().div_ceil(MOST));
            let mut it = level.into_iter();
            while it.len() > 0 {
                let mut kids = Kids::new();
                for _ in 0..MOST {
                    match it.next() {
                        Some(k) => kids.push(k),
                        None => break,
                    }
                }
                // All children of a node have the same depth, so none may be left over alone.
                if kids.len() == 1 {
                    let mut last = next.pop().unwrap();
                    let lone = kids.items[0].take().unwrap();
                    let mut all = [const { None }; MOST + 1];
                    let n = match Arc::get_mut(&mut last) {
                        Some(m) => {
                            let Body::Kids(k) = &mut m.body else { unreachable!() };
                            let len = k.len();
                            for (i, item) in k.items[..len].iter_mut().enumerate() {
                                all[i] = item.take();
                            }
                            all[len] = Some(lone);
                            len + 1
                        }
                        None => {
                            let k = last.kids();
                            for (i, item) in k.iter().enumerate() {
                                all[i] = item.clone();
                            }
                            all[k.len()] = Some(lone);
                            k.len() + 1
                        }
                    };
                    let mid = n / 2;
                    next.push(Node::from_buf(&mut all[..mid]));
                    next.push(Node::from_buf(&mut all[mid..n]));
                } else {
                    next.push(Node::from_kids(kids));
                }
            }
            level = next;
        }
        match level.len() {
            0 => Tree(None),
            1 => Tree(level.pop()),
            _ => {
                let mut kids = Kids::new();
                for k in level {
                    kids.push(k);
                }
                Tree(Some(Node::from_kids(kids)))
            }
        }
    }
    pub fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |n| n.len)
    }
    pub fn sum(&self) -> L::Sum {
        self.0.as_ref().map_or_else(L::Sum::default, |n| n.sum)
    }
    pub fn same(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
    pub fn slice(&self, r: Range<usize>) -> Self {
        let Some(n) = &self.0 else { return Tree(None) };
        let (left, _) = cut(n, r.end);
        Tree(left.and_then(|l| cut(&l, r.start).1).filter(|n| n.len > 0 && r.start < r.end))
    }
    pub fn replace_one(&mut self, r: Range<usize>, with: L) {
        let mut with = (with.len() > 0).then_some(with);
        if let Some(root) = &mut self.0 {
            if let Ok(extra) = replace_path(root, r.clone(), &mut with, true) {
                if extra[0].is_some() {
                    let mut kids = Kids::new();
                    kids.push(self.0.take().unwrap());
                    for e in extra.into_iter().flatten() {
                        kids.push(e);
                    }
                    self.0 = Some(Node::from_kids(kids));
                }
                return;
            }
        } else {
            self.0 = with.map(Node::leaf);
            return;
        }
        let with = Tree(with.map(Node::leaf));
        self.replace_slow(r, with);
    }
    pub fn replace(&mut self, r: Range<usize>, with: Self) {
        let single = match &with.0 {
            None => Some(None),
            Some(w) if w.depth == 0 => {
                let Body::Leaf(l) = &w.body else { unreachable!() };
                Some(Some(l.clone()))
            }
            _ => None,
        };
        if let Some(mut leaf) = single && let Some(root) = &mut self.0 {
            if let Ok(extra) = replace_path(root, r.clone(), &mut leaf, true) {
                if extra[0].is_some() {
                    let mut kids = Kids::new();
                    kids.push(self.0.take().unwrap());
                    for e in extra.into_iter().flatten() {
                        kids.push(e);
                    }
                    self.0 = Some(Node::from_kids(kids));
                }
                return;
            }
        }
        self.replace_slow(r, with);
    }
    fn replace_slow(&mut self, r: Range<usize>, with: Self) {
        let (a, b) = match &self.0 {
            Some(n) => (cut(n, r.start).0, cut(n, r.end).1),
            None => (None, None),
        };
        self.0 = join(join(a, with.0), b);
    }

    /// The first leaf for which `past` holds, given the length and sum up to its end, with what comes before it.
    /// `past` must hold for everything after that too. None if it never does.
    pub fn find(&self, past: impl Fn(usize, L::Sum) -> bool) -> Option<(usize, L::Sum, &L)> {
        let mut n = self.0.as_ref()?;
        let (mut at, mut sum) = (0, L::Sum::default());
        if !past(n.len, n.sum) {
            return None;
        }
        loop {
            match &n.body {
                Body::Leaf(l) => return Some((at, sum, l)),
                Body::Kids(kids) => {
                    let last = kids.len() - 1;
                    for (i, k) in kids.iter().enumerate() {
                        if i == last || past(at + k.len, sum + k.sum) {
                            n = k;
                            break;
                        }
                        (at, sum) = (at + k.len, sum + k.sum);
                    }
                }
            }
        }
    }
    /// The leaf that has position `at`, or the last one.
    pub fn at(&self, at: usize) -> Option<(usize, L::Sum, &L)> {
        self.find(|n, _| n > at).or_else(|| self.find(|n, _| n >= self.len()))
    }
    /// The leaves from the one at a position on, with where they start.
    pub fn from(&self, at: usize) -> Leaves<'_, L> {
        let mut l = Leaves { inline: [const { None }; 8], depth: 0, extra: vec![], at: 0 };
        let Some(mut n) = self.0.as_ref().filter(|n| at < n.len) else { return l };
        loop {
            match &n.body {
                Body::Leaf(_) => {
                    l.push(std::slice::from_ref(&self.0).iter());
                    return l;
                }
                Body::Kids(kids) => {
                    let mut it = kids.as_slice().iter();
                    n = loop {
                        let k = it.next().unwrap().as_ref().unwrap();
                        if at < l.at + k.len {
                            break k;
                        }
                        l.at += k.len;
                    };
                    if let Body::Leaf(_) = &n.body {
                        // Start the iterator at `n` itself by rewinding one step via slice indexing.
                        let idx = kids.len() - it.len() - 1;
                        l.push(kids.as_slice()[idx..].iter());
                        return l;
                    }
                    l.push(it);
                }
            }
        }
    }
}

pub(super) struct Leaves<'a, L: Leaf> {
    inline: [Option<std::slice::Iter<'a, Option<Link<L>>>>; 8],
    depth: usize,
    extra: Vec<std::slice::Iter<'a, Option<Link<L>>>>,
    at: usize,
}
impl<'a, L: Leaf> Leaves<'a, L> {
    fn push(&mut self, it: std::slice::Iter<'a, Option<Link<L>>>) {
        if self.depth < self.inline.len() {
            self.inline[self.depth] = Some(it);
            self.depth += 1;
        } else {
            self.extra.push(it);
        }
    }
    fn top_mut(&mut self) -> Option<&mut std::slice::Iter<'a, Option<Link<L>>>> {
        if !self.extra.is_empty() {
            self.extra.last_mut()
        } else if self.depth > 0 {
            self.inline[self.depth - 1].as_mut()
        } else {
            None
        }
    }
    fn pop(&mut self) {
        if !self.extra.is_empty() {
            self.extra.pop();
        } else if self.depth > 0 {
            self.depth -= 1;
            self.inline[self.depth] = None;
        }
    }
}
impl<'a, L: Leaf> Iterator for Leaves<'a, L> {
    type Item = (usize, &'a L);
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let Some(n) = self.top_mut()?.next() else {
                self.pop();
                continue;
            };
            let n = n.as_ref().unwrap();
            match &n.body {
                Body::Leaf(l) => {
                    let at = self.at;
                    self.at += n.len;
                    return Some((at, l));
                }
                Body::Kids(k) => self.push(k.as_slice().iter()),
            }
        }
    }
}

#[cfg(test)]
impl<L: Leaf> Tree<L> {
    /// Every node counts right and has children of one depth.
    pub fn check(&self) -> usize {
        fn go<L: Leaf>(n: &Node<L>) {
            if let Body::Kids(k) = &n.body {
                assert!((2..=MOST).contains(&k.len()) && k.iter().all(|k| k.depth + 1 == n.depth));
                assert_eq!(k.iter().map(|k| k.len).sum::<usize>(), n.len);
                k.iter().for_each(|k| go(k));
            }
        }
        self.0.as_ref().map_or(0, |n| {
            go(n);
            n.depth as usize
        })
    }
}
