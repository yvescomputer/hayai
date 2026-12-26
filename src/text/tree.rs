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

struct Node<L: Leaf> {
    len: usize,
    sum: L::Sum,
    depth: u8,
    body: Body<L>,
}
enum Body<L: Leaf> {
    Leaf(L),
    Kids(Vec<Arc<Node<L>>>),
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
    fn kids(&self) -> &[Link<L>] {
        match &self.body {
            Body::Kids(k) => k,
            Body::Leaf(_) => &[],
        }
    }
}

/// One node over some of the same depth.
fn over<L: Leaf>(mut kids: Vec<Link<L>>) -> Option<Link<L>> {
    if kids.len() > MOST {
        let half = kids.split_off(kids.len() / 2);
        kids = vec![over(kids)?, over(half)?];
    }
    if kids.len() < 2 {
        return kids.pop();
    }
    let (len, sum) = kids.iter().fold((0, L::Sum::default()), |(n, s), k| (n + k.len, s + k.sum));
    Some(Arc::new(Node { len, sum, depth: kids[0].depth + 1, body: Body::Kids(kids) }))
}

fn concat<L: Leaf>(a: &Link<L>, b: &Link<L>) -> Link<L> {
    let both = |a: &[Link<L>], m: &[Link<L>], b: &[Link<L>]| over([a, m, b].concat()).unwrap();
    if a.depth == b.depth {
        return match (&a.body, &b.body) {
            (Body::Leaf(x), Body::Leaf(y)) => x.join(y).map_or_else(|| both(std::slice::from_ref(a), &[], std::slice::from_ref(b)), Node::leaf),
            _ => both(a.kids(), &[], b.kids()),
        };
    }
    // The lower one goes to the edge of the higher one, which may grow by a level there.
    let (first, last) = (a.depth < b.depth, a.depth > b.depth);
    let (tall, edge) = if first { (b, concat(a, &b.kids()[0])) } else { (a, concat(a.kids().last().unwrap(), b)) };
    let rest = &tall.kids()[first as usize..tall.kids().len() - last as usize];
    let edge = if edge.depth == tall.depth { edge.kids().to_vec() } else { vec![edge] };
    if first { both(&edge, rest, &[]) } else { both(rest, &edge, &[]) }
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
            while left > kids[i].len {
                left -= kids[i].len;
                i += 1;
            }
            let (a, b) = cut(&kids[i], left);
            (join(over(kids[..i].to_vec()), a), join(b, over(kids[i + 1..].to_vec())))
        }
    }
}

impl<L: Leaf> Tree<L> {
    pub fn new(leaves: impl IntoIterator<Item = L>) -> Self {
        let mut level: Vec<Link<L>> = leaves.into_iter().map(Node::leaf).collect();
        while level.len() > MOST {
            level = level.chunks(MOST).map(|c| over(c.to_vec()).unwrap()).collect();
            // All children of a node have the same depth, so none may be left over alone.
            if let [.., a, b] = &level[..] && a.depth > b.depth {
                let (a, b) = (a.kids().to_vec(), b.clone());
                let mut kids = a;
                level.truncate(level.len() - 2);
                kids.push(b);
                let half = kids.split_off(kids.len() / 2);
                level.extend([over(kids).unwrap(), over(half).unwrap()]);
            }
        }
        Tree(over(level))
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
    pub fn replace(&mut self, r: Range<usize>, with: Self) {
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
                Body::Kids(kids) => for (i, k) in kids.iter().enumerate() {
                    if i + 1 == kids.len() || past(at + k.len, sum + k.sum) {
                        n = k;
                        break;
                    }
                    (at, sum) = (at + k.len, sum + k.sum);
                },
            }
        }
    }
    /// The leaf that has position `at`, or the last one.
    pub fn at(&self, at: usize) -> Option<(usize, L::Sum, &L)> {
        self.find(|n, _| n > at).or_else(|| self.find(|n, _| n >= self.len()))
    }
    /// The leaves from the one at a position on, with where they start.
    pub fn from(&self, at: usize) -> Leaves<'_, L> {
        let mut l = Leaves { stack: vec![], at: 0 };
        let Some(mut n) = self.0.as_ref().filter(|n| at < n.len) else { return l };
        loop {
            match &n.body {
                Body::Leaf(_) => {
                    l.stack.push(std::slice::from_ref(n).iter());
                    return l;
                }
                Body::Kids(kids) => {
                    let mut it = kids.iter();
                    n = loop {
                        let k = it.next().unwrap();
                        if at < l.at + k.len {
                            break k;
                        }
                        l.at += k.len;
                    };
                    l.stack.push(it);
                }
            }
        }
    }
}

pub(super) struct Leaves<'a, L: Leaf> {
    stack: Vec<std::slice::Iter<'a, Link<L>>>,
    at: usize,
}
impl<'a, L: Leaf> Iterator for Leaves<'a, L> {
    type Item = (usize, &'a L);
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let Some(n) = self.stack.last_mut()?.next() else {
                self.stack.pop();
                continue;
            };
            match &n.body {
                Body::Leaf(l) => {
                    let at = self.at;
                    self.at += n.len;
                    return Some((at, l));
                }
                Body::Kids(k) => self.stack.push(k.iter()),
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
