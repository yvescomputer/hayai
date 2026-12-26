//! The Unicode bidirectional algorithm (UAX 9): which way every character runs in mixed text.

use super::{
    ucd::{BRACKETS, Bidi},
    unicode::props,
};
use Bidi::*;

/// Whether the text has anything that runs right to left. Quick for text without.
pub fn needed(s: &str) -> bool {
    // Everything before U+0590 is left to right, and starts with a smaller byte.
    s.bytes().any(|b| b >= 0xD6) && s.chars().any(|c| matches!(props(c).bidi, R | AL | AN | RLE | RLO | RLI))
}

/// 0 or 1: the direction of the first letter that has one, outside of isolates.
fn first_strong(c: &[Bidi], stop_at_pdi: bool) -> Option<u8> {
    let mut depth = 0;
    for b in c {
        match b {
            LRI | RLI | FSI => depth += 1,
            PDI if depth > 0 => depth -= 1,
            PDI if stop_at_pdi => return None,
            L if depth == 0 => return Some(0),
            R | AL if depth == 0 => return Some(1),
            _ => {}
        }
    }
    None
}

/// Levels of one paragraph, one per character: odd runs right to left. `base` forces the paragraph's direction.
pub fn levels(text: &[char], base: Option<u8>) -> (u8, Vec<u8>) {
    let classes: Vec<Bidi> = text.iter().map(|c| props(*c).bidi).collect();
    resolve(&classes, base, |i| text[i])
}

fn resolve(orig: &[Bidi], base: Option<u8>, ch: impl Fn(usize) -> char) -> (u8, Vec<u8>) {
    let n = orig.len();
    let base = base.unwrap_or_else(|| first_strong(orig, false).unwrap_or(0));
    let mut cls = orig.to_vec();
    let mut lev = vec![base; n];
    let removed = |b: Bidi| matches!(b, RLE | LRE | RLO | LRO | PDF | BN);

    // Isolates and their ends.
    let mut pair = vec![usize::MAX; n];
    let mut open = vec![];
    for i in 0..n {
        match orig[i] {
            LRI | RLI | FSI => open.push(i),
            PDI => if let Some(o) = open.pop() {
                (pair[o], pair[i]) = (i, o);
            },
            _ => {}
        }
    }

    // X1 to X8: explicit levels.
    const MAX: u8 = 125;
    let mut stack: Vec<(u8, Option<Bidi>, bool)> = vec![(base, None, false)];
    let (mut over_iso, mut over_emb, mut valid_iso) = (0, 0, 0);
    for i in 0..n {
        let (level, force, _) = *stack.last().unwrap();
        let up = |odd: bool| if odd { (level + 1) | 1 } else { (level + 2) & !1 };
        match orig[i] {
            b @ (RLE | LRE | RLO | LRO) => {
                lev[i] = level;
                let new = up(matches!(b, RLE | RLO));
                if new <= MAX && over_iso == 0 && over_emb == 0 {
                    stack.push((new, match b { RLO => Some(R), LRO => Some(L), _ => None }, false));
                } else if over_iso == 0 {
                    over_emb += 1;
                }
            }
            b @ (RLI | LRI | FSI) => {
                lev[i] = level;
                if let Some(f) = force {
                    cls[i] = f;
                }
                let rtl = b == RLI || b == FSI && first_strong(&orig[i + 1..], true) == Some(1);
                let new = up(rtl);
                if new <= MAX && over_iso == 0 && over_emb == 0 {
                    valid_iso += 1;
                    stack.push((new, None, true));
                } else {
                    over_iso += 1;
                }
            }
            PDI => {
                if over_iso > 0 {
                    over_iso -= 1;
                } else if valid_iso > 0 {
                    over_emb = 0;
                    while !stack.last().unwrap().2 {
                        stack.pop();
                    }
                    stack.pop();
                    valid_iso -= 1;
                }
                let (level, force, _) = *stack.last().unwrap();
                lev[i] = level;
                if let Some(f) = force {
                    cls[i] = f;
                }
            }
            PDF => {
                if over_iso > 0 {
                } else if over_emb > 0 {
                    over_emb -= 1;
                } else if !stack.last().unwrap().2 && stack.len() > 1 {
                    stack.pop();
                }
                lev[i] = stack.last().unwrap().0;
            }
            B => lev[i] = base,
            b => {
                lev[i] = level;
                if let Some(f) = force.filter(|_| b != BN) {
                    cls[i] = f;
                }
            }
        }
    }

    // X10: isolating run sequences, without the characters X9 takes out.
    let mut runs: Vec<Vec<usize>> = vec![];
    let mut run_of = vec![usize::MAX; n];
    let mut last: Option<usize> = None;
    for i in (0..n).filter(|i| !removed(orig[*i])) {
        let joins = last.filter(|l| lev[*l] == lev[i]).map(|l| run_of[l]);
        let closes = orig[i] == PDI && pair[i] != usize::MAX;
        let r = match joins {
            Some(r) if !matches!(orig[last.unwrap()], LRI | RLI | FSI) && !closes => r,
            // An end of an isolate goes on with the run its start was in.
            _ if closes => run_of[pair[i]],
            _ => {
                runs.push(vec![]);
                runs.len() - 1
            }
        };
        run_of[i] = r;
        runs[r].push(i);
        last = Some(i);
    }

    let dir = |l: u8| if l % 2 == 1 { R } else { L };
    let explicit = lev.clone();
    let level_at = |i: Option<usize>| i.map_or(base, |i| explicit[i]);
    for seq in &runs {
        let (first, end) = (seq[0], *seq.last().unwrap());
        let level = explicit[first];
        let sos = dir(level.max(level_at((0..first).rev().find(|i| !removed(orig[*i])))));
        let open_end = matches!(orig[end], LRI | RLI | FSI) && pair[end] == usize::MAX;
        let eos = dir(level.max(if open_end { base } else { level_at((end + 1..n).find(|i| !removed(orig[*i]))) }));

        // W1 to W7: numbers and marks.
        let (mut prev, mut strong) = (sos, sos);
        for (k, &i) in seq.iter().enumerate() {
            if cls[i] == NSM {
                cls[i] = if matches!(prev, LRI | RLI | FSI | PDI) { ON } else { prev };
            }
            match cls[i] {
                EN if strong == AL => cls[i] = AN,
                R | L | AL => strong = cls[i],
                _ => {}
            }
            // W4 looks at the next class as W1 and W2 leave it.
            if matches!(cls[i], ES | CS) && k > 0 && k + 1 < seq.len() {
                let next = match cls[seq[k + 1]] { EN if strong == AL => AN, c => c };
                let before = cls[seq[k - 1]];
                if before == EN && next == EN {
                    cls[i] = EN;
                } else if cls[i] == CS && before == AN && next == AN {
                    cls[i] = AN;
                }
            }
            prev = cls[i];
        }
        for &i in seq {
            if cls[i] == AL {
                cls[i] = R;
            }
        }
        let mut k = 0;
        while k < seq.len() {
            if cls[seq[k]] == ET {
                let from = k;
                while k < seq.len() && cls[seq[k]] == ET {
                    k += 1;
                }
                let number = from > 0 && cls[seq[from - 1]] == EN || k < seq.len() && cls[seq[k]] == EN;
                for &i in &seq[from..k] {
                    cls[i] = if number { EN } else { ON };
                }
            } else {
                k += 1;
            }
        }
        let mut strong = sos;
        for &i in seq {
            match cls[i] {
                ES | CS => cls[i] = ON,
                EN if strong == L => cls[i] = L,
                L | R => strong = cls[i],
                _ => {}
            }
        }

        // N0: brackets go with what they enclose.
        let e = dir(level);
        let as_strong = |c: Bidi| match c { L => Some(L), R | EN | AN => Some(R), _ => None };
        let mut open: Vec<(u16, usize)> = vec![];
        let mut pairs = vec![];
        for (k, &i) in seq.iter().enumerate() {
            if cls[i] != ON {
                continue;
            }
            let c = match ch(i) as u32 { 0x2329 => 0x3008, 0x232A => 0x3009, c if c < 0x10000 => c as u16, _ => continue };
            if let Some(p) = BRACKETS.iter().find(|p| p.0 == c) {
                if open.len() == 63 {
                    break;
                }
                open.push((p.1, k));
            } else if let Some(at) = open.iter().rposition(|o| o.0 == c) {
                pairs.push((open[at].1, k));
                open.truncate(at);
            }
        }
        pairs.sort_unstable();
        for (a, b) in pairs {
            let mut found = None;
            for &i in &seq[a + 1..b] {
                match as_strong(cls[i]) {
                    Some(d) if d == e => {
                        found = Some(e);
                        break;
                    }
                    Some(d) => found = Some(d),
                    None => {}
                }
            }
            let Some(inner) = found else { continue };
            let to = if inner == e {
                e
            } else {
                let before = seq[..a].iter().rev().find_map(|i| as_strong(cls[*i])).unwrap_or(sos);
                if before == inner { inner } else { e }
            };
            for k in [a, b] {
                cls[seq[k]] = to;
                for &i in seq[k + 1..].iter().take_while(|i| orig[**i] == NSM) {
                    cls[i] = to;
                }
            }
        }

        // N1 and N2: everything else goes with its surroundings.
        let neutral = |c: Bidi| matches!(c, B | S | WS | ON | LRI | RLI | FSI | PDI);
        let mut k = 0;
        while k < seq.len() {
            if !neutral(cls[seq[k]]) {
                k += 1;
                continue;
            }
            let from = k;
            while k < seq.len() && neutral(cls[seq[k]]) {
                k += 1;
            }
            let before = if from == 0 { sos } else { as_strong(cls[seq[from - 1]]).unwrap() };
            let after = if k == seq.len() { eos } else { as_strong(cls[seq[k]]).unwrap() };
            for &i in &seq[from..k] {
                cls[i] = if before == after { before } else { e };
            }
        }
        // I1 and I2.
        for &i in seq {
            lev[i] += match (lev[i] % 2, cls[i]) {
                (0, R) => 1,
                (0, AN | EN) => 2,
                (1, L | EN | AN) => 1,
                _ => 0,
            };
        }
    }
    // Characters the rules skip get the level before them, so they never split a run.
    let mut prev = base;
    for i in 0..n {
        if removed(orig[i]) {
            lev[i] = prev;
        }
        prev = lev[i];
    }
    (base, lev)
}

/// L1: spaces at the end of a line, and separators, run in the paragraph's direction.
#[cfg(test)]
pub fn reset_ends(classes: impl DoubleEndedIterator<Item = (usize, Bidi)>, base: u8, mut set: impl FnMut(usize, u8)) {
    let mut trailing = true;
    for (i, b) in classes.rev() {
        match b {
            S | B => {
                set(i, base);
                trailing = true;
            }
            WS | LRI | RLI | FSI | PDI | RLE | LRE | RLO | LRO | PDF | BN => if trailing {
                set(i, base);
            },
            _ => trailing = false,
        }
    }
}

/// L2: the order in which pieces with these levels are seen, left to right.
pub fn visual_order(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let max = levels.iter().copied().max().unwrap_or(0);
    let Some(min_odd) = levels.iter().copied().filter(|l| l % 2 == 1).min() else { return order };
    for level in (min_odd..=max).rev() {
        let mut i = 0;
        while i < order.len() {
            let from = i;
            while i < order.len() && levels[order[i]] >= level {
                i += 1;
            }
            order[from..i].reverse();
            i += (i == from) as usize;
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(file: &str) -> Option<String> {
        std::env::var_os("HAYAI_UCD").map(|d| std::fs::read_to_string(std::path::Path::new(&d).join(file)).unwrap())
    }
    fn finish(classes: &[Bidi], base: u8, lev: &mut [u8]) -> (Vec<Option<u8>>, Vec<usize>) {
        reset_ends(classes.iter().copied().enumerate().collect::<Vec<_>>().into_iter(), base, |i, l| lev[i] = l);
        let gone = |b| matches!(b, RLE | LRE | RLO | LRO | PDF | BN);
        let shown: Vec<Option<u8>> = classes.iter().zip(lev.iter()).map(|(c, l)| (!gone(*c)).then_some(*l)).collect();
        let kept: Vec<usize> = (0..lev.len()).filter(|i| shown[*i].is_some()).collect();
        let order = visual_order(&kept.iter().map(|i| lev[*i]).collect::<Vec<_>>());
        (shown, order.into_iter().map(|i| kept[i]).collect())
    }
    fn parse_levels(s: &str) -> Vec<Option<u8>> {
        s.split_whitespace().map(|l| l.parse().ok()).collect()
    }

    #[test]
    fn characters_follow_the_standard() {
        let Some(all) = lines("BidiCharacterTest.txt") else { return };
        let (mut n, mut bad) = (0, 0);
        for l in all.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
            let f: Vec<&str> = l.split(';').collect();
            let text: Vec<char> = f[0].split(' ').map(|c| char::from_u32(u32::from_str_radix(c, 16).unwrap()).unwrap()).collect();
            let (base, mut lev) = levels(&text, match f[1] { "0" => Some(0), "1" => Some(1), _ => None });
            let classes: Vec<Bidi> = text.iter().map(|c| props(*c).bidi).collect();
            let (shown, order) = finish(&classes, base, &mut lev);
            let want: Vec<usize> = f[4].split_whitespace().map(|o| o.parse().unwrap()).collect();
            n += 1;
            if base.to_string() != f[2] || shown != parse_levels(f[3]) || order != want {
                bad += 1;
                if bad < 6 {
                    println!("{l}\n  got {base} {shown:?} {order:?}");
                }
            }
        }
        println!("BidiCharacterTest: {n} cases, {bad} wrong");
        assert!(n > 90000 && bad == 0, "{bad} of {n}");
    }

    #[test]
    fn classes_follow_the_standard() {
        let Some(all) = lines("BidiTest.txt") else { return };
        let (mut n, mut bad) = (0, 0);
        let (mut want, mut want_order) = (vec![], vec![]);
        for l in all.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
            if let Some(v) = l.strip_prefix("@Levels:") {
                want = parse_levels(v);
            } else if let Some(v) = l.strip_prefix("@Reorder:") {
                want_order = v.split_whitespace().map(|o| o.parse::<usize>().unwrap()).collect();
            } else if let Some((c, bits)) = l.split_once(';') {
                let by_name = |s: &str| [L, R, AL, EN, ES, ET, AN, CS, NSM, BN, B, S, WS, ON, LRE, LRO, RLE, RLO, PDF, LRI, RLI, FSI, PDI]
                    .into_iter().find(|b| format!("{b:?}") == s).unwrap();
                let classes: Vec<Bidi> = c.split_whitespace().map(by_name).collect();
                let bits: u8 = bits.trim().parse().unwrap();
                for (bit, base) in [(1, None), (2, Some(0)), (4, Some(1))] {
                    if bits & bit != 0 {
                        let (b, mut lev) = resolve(&classes, base, |_| 'a');
                        n += 1;
                        if finish(&classes, b, &mut lev) != (want.clone(), want_order.clone()) {
                            bad += 1;
                            if bad < 6 {
                                println!("{l} {base:?} want {want:?} got {lev:?}");
                            }
                        }
                    }
                }
            }
        }
        println!("BidiTest: {n} cases, {bad} wrong");
        assert!(n > 700_000 && bad == 0, "{bad} of {n}");
    }

    #[test]
    fn a_latin_name_in_hebrew_keeps_its_order() {
        let t: Vec<char> = "שלום ABC, 12".chars().collect();
        let (base, lev) = levels(&t, None);
        assert_eq!(base, 1);
        assert_eq!(lev, [1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2]);
        assert!(needed("a א") && !needed("Zażółć 漢字 😀"));
    }
}
