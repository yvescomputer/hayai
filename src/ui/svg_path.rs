//! Reads the path data of SVG: `M4 12h16a2 2 0 012-2z`, in all the short forms icon sets use.

use super::Path;
use std::f32::consts::TAU;

struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn skip(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') {
            self.i += 1;
        }
    }
    fn number(&mut self) -> Option<f32> {
        self.skip();
        let from = self.i;
        let digits = |r: &mut Self| {
            let a = r.i;
            while r.s.get(r.i).is_some_and(u8::is_ascii_digit) {
                r.i += 1;
            }
            r.i > a
        };
        self.i += matches!(self.s.get(self.i), Some(b'+' | b'-')) as usize;
        let mut any = digits(self);
        if self.s.get(self.i) == Some(&b'.') {
            self.i += 1;
            any |= digits(self);
        }
        if any && matches!(self.s.get(self.i), Some(b'e' | b'E')) {
            let back = self.i;
            self.i += 1;
            self.i += matches!(self.s.get(self.i), Some(b'+' | b'-')) as usize;
            if !digits(self) {
                self.i = back;
            }
        }
        let v = std::str::from_utf8(&self.s[from..self.i]).ok()?.parse().ok().filter(|v: &f32| any && v.is_finite());
        if v.is_none() {
            self.i = from;
        }
        v
    }
    /// A single 0 or 1, often written without a space behind it.
    fn flag(&mut self) -> Option<f32> {
        self.skip();
        let v = self.s.get(self.i).filter(|c| matches!(c, b'0' | b'1'))?;
        self.i += 1;
        Some((v - b'0') as f32)
    }
}

pub(super) fn read(d: &str) -> Result<Path, String> {
    let mut r = Reader { s: d.as_bytes(), i: 0 };
    let mut p = Path::new();
    // Where the pen is, where the current part began, the last control point and what it belonged to.
    let (mut x, mut y, mut sx, mut sy) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let (mut cx, mut cy, mut last) = (0.0, 0.0, b' ');
    let mut closed = false;
    loop {
        r.skip();
        let Some(&c) = r.s.get(r.i) else { return Ok(p) };
        let wrong = |i: usize| Err(format!("the path data makes no sense at character {}: {:?}", i + 1, String::from_utf8_lossy(&d.as_bytes()[i..d.len().min(i + 12)])));
        if !c.is_ascii_alphabetic() || last == b' ' && !matches!(c, b'm' | b'M') {
            return wrong(r.i);
        }
        r.i += 1;
        let mut cmd = c;
        let mut first = true;
        loop {
            let kind = cmd.to_ascii_uppercase();
            if kind == b'Z' {
                p = p.close();
                (x, y, closed) = (sx, sy, true);
                last = kind;
                break;
            }
            let n = match kind {
                b'M' | b'L' | b'T' => 2,
                b'H' | b'V' => 1,
                b'C' => 6,
                b'S' | b'Q' => 4,
                b'A' => 7,
                _ => return wrong(r.i - 1),
            };
            let mut v = [0.0f32; 7];
            for k in 0..n {
                let at = r.i;
                match if kind == b'A' && (k == 3 || k == 4) { r.flag() } else { r.number() } {
                    Some(n) => v[k] = n,
                    // More numbers mean the same again; none, that the next letter follows.
                    None if k == 0 && !first => break,
                    None => return wrong(at.min(d.len())),
                }
                if k == n - 1 {
                    first = true;
                }
            }
            if !std::mem::take(&mut first) {
                break;
            }
            let (ox, oy) = if cmd.is_ascii_lowercase() { (x, y) } else { (0.0, 0.0) };
            let at = |i: usize| (v[i] + ox, v[i + 1] + oy);
            // After closing, drawing goes on from where that part began.
            if std::mem::take(&mut closed) && kind != b'M' {
                p = p.move_to(x, y);
            }
            let mirror = |of: [u8; 2]| if of.contains(&last) { (2.0 * x - cx, 2.0 * y - cy) } else { (x, y) };
            let to = match kind {
                b'M' => {
                    let t = at(0);
                    (sx, sy) = t;
                    p = p.move_to(t.0, t.1);
                    cmd = if cmd == b'm' { b'l' } else { b'L' };
                    t
                }
                b'L' => at(0),
                b'H' => (v[0] + ox, y),
                b'V' => (x, v[0] + oy),
                b'C' | b'S' => {
                    let (a, b, t) = if kind == b'C' { (at(0), at(2), at(4)) } else { (mirror([b'C', b'S']), at(0), at(2)) };
                    (cx, cy) = b;
                    p = p.cubic_to(a.0, a.1, b.0, b.1, t.0, t.1);
                    t
                }
                b'Q' | b'T' => {
                    let (a, t) = if kind == b'Q' { (at(0), at(2)) } else { (mirror([b'Q', b'T']), at(0)) };
                    (cx, cy) = a;
                    p = p.quad_to(a.0, a.1, t.0, t.1);
                    t
                }
                _ => {
                    let t = at(5);
                    p = arc(p, (x, y), (v[0].abs(), v[1].abs()), v[2], v[3] > 0.0, v[4] > 0.0, t);
                    t
                }
            };
            if matches!(kind, b'L' | b'H' | b'V') {
                p = p.line_to(to.0, to.1);
            }
            ((x, y), last) = (to, kind);
        }
    }
}

/// Part of an ellipse between two points, as curves of at most a quarter.
fn arc(mut p: Path, a: (f32, f32), (mut rx, mut ry): (f32, f32), turn: f32, large: bool, sweep: bool, b: (f32, f32)) -> Path {
    if a == b {
        return p;
    }
    if rx == 0.0 || ry == 0.0 {
        return p.line_to(b.0, b.1);
    }
    let (s, c) = turn.to_radians().sin_cos();
    let (dx, dy) = ((a.0 - b.0) / 2.0, (a.1 - b.1) / 2.0);
    let (ux, uy) = (c * dx + s * dy, c * dy - s * dx);
    // Too small to reach: just large enough then.
    let k = (ux / rx).powi(2) + (uy / ry).powi(2);
    if k > 1.0 {
        (rx, ry) = (rx * k.sqrt(), ry * k.sqrt());
    }
    let d = (rx * uy).powi(2) + (ry * ux).powi(2);
    let q = (((rx * ry).powi(2) - d) / d).max(0.0).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (mx, my) = (q * rx * uy / ry, -q * ry * ux / rx);
    let (ox, oy) = (c * mx - s * my + (a.0 + b.0) / 2.0, s * mx + c * my + (a.1 + b.1) / 2.0);
    let from = ((uy - my) / ry).atan2((ux - mx) / rx);
    let mut angle = ((-uy - my) / ry).atan2((-ux - mx) / rx) - from;
    if sweep && angle < 0.0 {
        angle += TAU;
    } else if !sweep && angle > 0.0 {
        angle -= TAU;
    }
    let n = (angle.abs() / (TAU / 4.0) - 1e-3).ceil().max(1.0);
    let step = angle / n;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let on = |x: f32, y: f32| (ox + c * rx * x - s * ry * y, oy + s * rx * x + c * ry * y);
    for i in 0..n as i32 {
        let (s0, c0) = (from + step * i as f32).sin_cos();
        let (s1, c1) = (from + step * (i + 1) as f32).sin_cos();
        let (p1, p2) = (on(c0 - k * s0, s0 + k * c0), on(c1 + k * s1, s1 - k * c1));
        // The end is hit exactly, so parts that should meet do.
        let e = if i + 1 == n as i32 { b } else { on(c1, s1) };
        p = p.cubic_to(p1.0, p1.1, p2.0, p2.1, e.0, e.1);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: &str, b: &str) {
        let (a, b) = (read(a).unwrap(), read(b).unwrap());
        assert_eq!(a.cmds.len(), b.cmds.len());
        let (p, q) = (a.bounds(), b.bounds());
        assert!([p.x - q.x, p.y - q.y, p.w - q.w, p.h - q.h].iter().all(|d| d.abs() < 1e-3), "{p:?} {q:?}");
    }

    #[test]
    fn short_forms_mean_the_same() {
        near("M1 2 3 4 5 6", "M1 2L3 4L5 6");
        near("m1,2l2-3.5.5.5h4v-1z", "M1 2L3 -1.5L3.5 -1H7.5V-2Z");
        near("M0 0c1 1 2 1 3 0s2-1 3 0", "M0 0C1 1 2 1 3 0C4 -1 5 -1 6 0");
        near("M0 0s1 2 3 0", "M0 0C0 0 1 2 3 0");
        near("M0 0q1 2 2 0t2 0", "M0 0Q1 2 2 0Q3 -2 4 0");
        near("M10 10a2 2 0 012 2 2 2 0 01-2 2", "M10 10A2 2 0 0 1 12 12A2 2 0 0 1 10 14");
        near("M1 1h2v2zm5 5h1", "M1 1H3V3ZM6 6H7");
        near("M1 1h2v2zh-3", "M1 1H3V3ZM1 1H-2");
        near("M1e1-2E-1L3 4", "M10 -0.2L3 4");
    }

    #[test]
    fn arcs_reach_as_far_as_circles() {
        let b = read("M0 5A5 5 0 1 1 10 5A5 5 0 1 1 0 5").unwrap().bounds();
        assert!(b.x.abs() < 0.01 && b.y.abs() < 0.01 && (b.w - 10.0).abs() < 0.02 && (b.h - 10.0).abs() < 0.02, "{b:?}");
        // The radius is too small and grows.
        let b = read("M0 0A1 1 0 0 1 10 0").unwrap().bounds();
        assert!((b.y + 5.0).abs() < 0.01 && b.h - 5.0 < 0.01, "{b:?}");
        assert!(read("M0 0A0 1 0 0 1 10 0").unwrap().cmds.len() == 2);
    }

    #[test]
    fn nonsense_is_an_error() {
        for (s, at) in [("4 5", "1"), ("L1 1", "1"), ("M1", "3"), ("M1 1 2", "7"), ("M1 1 X", "6"), ("M0 0a1 1 0 2 0 1 1", "11"), ("M1 1 h", "7"), ("M--1 1", "2"), ("M\u{e4}", "2")] {
            let e = read(s).unwrap_err();
            assert!(e.contains(&format!("character {at}:")), "{s}: {e}");
        }
        assert!(read("").unwrap().cmds.is_empty());
    }
}
