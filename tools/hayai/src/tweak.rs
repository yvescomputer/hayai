//! Changes inside `tweak!(...)` do not need the compiler: the running app is told the new values.

/// One `tweak!`: where it is and what is in it.
#[derive(Clone, PartialEq, Debug)]
pub struct Tweak {
    pub line: usize,
    pub col: usize,
    pub value: String,
}

/// Takes the values out. What is left says whether anything else changed.
pub fn split(code: &str) -> (String, Vec<Tweak>) {
    const MARK: &str = "tweak!(";
    let (mut rest, mut skeleton, mut found) = (code, String::new(), vec![]);
    while let Some(i) = rest.find(MARK) {
        let start = i + MARK.len();
        let mut depth = 1;
        let Some(len) = rest[start..].find(|c| {
            depth += (c == '(') as i32 - (c == ')') as i32;
            depth == 0
        }) else { break };
        let before = &code[..code.len() - rest.len() + i];
        let line_start = before.rfind('\n').map_or(0, |n| n + 1);
        // column!() names the start of the whole path, as in hayai::tweak!.
        let path = before[line_start..].trim_end_matches(|c: char| c.is_alphanumeric() || c == '_' || c == ':');
        found.push(Tweak { line: before.matches('\n').count() + 1, col: path.chars().count() + 1, value: rest[start..start + len].trim().into() });
        skeleton += &rest[..start];
        rest = &rest[start + len..];
    }
    (skeleton + rest, found)
}

/// The values that differ, if nothing but values differs.
pub fn changes(compiled: &str, now: &str) -> Option<Vec<Tweak>> {
    let ((a, old), (b, new)) = (split(compiled), split(now));
    if a != b || old.is_empty() {
        return None;
    }
    // Only literals can be read without the compiler.
    let plain = |v: &str| {
        let v: String = v.split_whitespace().collect();
        v.parse::<f64>().is_ok() || v.parse::<bool>().is_ok() || v.starts_with("rgb(0x") && v.chars().all(|c| c.is_ascii_alphanumeric() || "().".contains(c))
            || v.trim_end_matches(|c: char| c.is_ascii_alphanumeric()).is_empty() && v.starts_with(|c: char| c.is_ascii_digit())
    };
    let diff: Vec<Tweak> = old.iter().zip(&new).filter(|(o, n)| o.value != n.value).map(|(o, n)| Tweak { value: n.value.clone(), ..o.clone() }).collect();
    diff.iter().all(|t| plain(&t.value)).then_some(diff)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_values_and_only_values() {
        let a = "row()\n  .pad(tweak!(18.0), tweak!( 10.0 ))\n  .bg(hayai::tweak!(rgb(0xFF0000).a(0.5)))";
        let (_, t) = split(a);
        assert_eq!(t.iter().map(|t| (t.line, t.col, t.value.as_str())).collect::<Vec<_>>(), [(2, 8, "18.0"), (2, 22, "10.0"), (3, 7, "rgb(0xFF0000).a(0.5)")]);
        let b = a.replace("18.0", "181.5").replace("0xFF0000", "0x00FF00");
        let d = changes(a, &b).unwrap();
        assert_eq!(d.iter().map(|t| (t.line, t.col, t.value.as_str())).collect::<Vec<_>>(), [(2, 8, "181.5"), (3, 7, "rgb(0x00FF00).a(0.5)")]);
        assert_eq!(changes(a, &a.replace("row", "col")), None);
        assert_eq!(changes(a, &a.replace("18.0", "x + 1.0")), None);
        assert_eq!(changes(a, a), Some(vec![]));
    }
}
