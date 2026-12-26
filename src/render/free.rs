//! Splits up a big piece of memory. First fit.

#[derive(Default)]
pub struct Free {
    pub size: u64,
    /// Offset and size of what is free. Sorted, and no two touch.
    parts: Vec<(u64, u64)>,
}

impl Free {
    pub fn new(size: u64) -> Free {
        Free { size, parts: vec![(0, size)] }
    }
    pub fn take(&mut self, size: u64, align: u64) -> Option<u64> {
        let fits = |f: &(u64, u64)| f.0.next_multiple_of(align) + size <= f.0 + f.1;
        let i = self.parts.iter().position(fits)?;
        let (from, have) = self.parts[i];
        let start = from.next_multiple_of(align);
        let (before, after) = (start - from, from + have - start - size);
        match (before > 0, after > 0) {
            (false, false) => _ = self.parts.remove(i),
            (false, true) => self.parts[i] = (start + size, after),
            (true, _) => {
                self.parts[i] = (from, before);
                if after > 0 {
                    self.parts.insert(i + 1, (start + size, after));
                }
            }
        }
        Some(start)
    }
    pub fn give(&mut self, offset: u64, size: u64) {
        let i = self.parts.partition_point(|f| f.0 < offset);
        self.parts.insert(i, (offset, size));
        if i + 1 < self.parts.len() && offset + size == self.parts[i + 1].0 {
            self.parts[i].1 += self.parts.remove(i + 1).1;
        }
        if i > 0 && self.parts[i - 1].0 + self.parts[i - 1].1 == offset {
            self.parts[i - 1].1 += self.parts.remove(i).1;
        }
    }
    /// Whether nothing of it is in use.
    pub fn is_whole(&self) -> bool {
        self.size > 0 && self.parts == [(0, self.size)]
    }
    pub fn used(&self) -> u64 {
        self.size - self.parts.iter().map(|f| f.1).sum::<u64>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_never_overlap_and_come_together_again() {
        let mut dice = crate::testing::dice();
        for _ in 0..crate::testing::rounds(50) {
            let (mut free, mut held) = (Free::new(1 << 14), vec![]);
            for _ in 0..300 {
                if dice(5) < 3 {
                    let (size, align) = (1 + dice(2000) as u64, 1 << dice(9));
                    let gaps = |held: &[(u64, u64)]| {
                        let mut at = 0;
                        let mut all: Vec<_> = held.iter().copied().chain([(1 << 14, 0)]).collect();
                        all.sort();
                        all.iter().map(|h| (std::mem::replace(&mut at, h.0 + h.1), h.0)).collect::<Vec<_>>()
                    };
                    match free.take(size, align) {
                        Some(at) => {
                            assert!(at % align == 0 && at + size <= 1 << 14 && held.iter().all(|h: &(u64, u64)| at + size <= h.0 || h.0 + h.1 <= at));
                            held.push((at, size));
                        }
                        None => assert!(gaps(&held).iter().all(|g| g.0.next_multiple_of(align) + size > g.1), "there was room"),
                    }
                } else if !held.is_empty() {
                    let (at, size) = held.swap_remove(dice(held.len()));
                    free.give(at, size);
                }
                assert_eq!(free.used(), held.iter().map(|h| h.1).sum::<u64>());
            }
            held.iter().for_each(|h| free.give(h.0, h.1));
            assert!(free.is_whole());
        }
    }
}
