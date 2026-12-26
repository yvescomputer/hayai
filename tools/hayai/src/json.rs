//! As much JSON as cargo and rustc speak.

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(s: &str) -> Option<Json> {
        value(&mut s.as_bytes().iter().copied().peekable())
    }
    /// The value under a key, or Null.
    pub fn get(&self, key: &str) -> &Json {
        match self {
            Json::Map(m) => m.iter().find(|e| e.0 == key).map_or(&Json::Null, |e| &e.1),
            _ => &Json::Null,
        }
    }
    pub fn str(&self) -> &str {
        if let Json::Str(s) = self { s } else { "" }
    }
    pub fn num(&self) -> usize {
        if let Json::Num(n) = self { *n as usize } else { 0 }
    }
    pub fn list(&self) -> &[Json] {
        if let Json::List(l) = self { l } else { &[] }
    }
    pub fn is(&self, b: bool) -> bool {
        *self == Json::Bool(b)
    }
}

type In<'a> = std::iter::Peekable<std::iter::Copied<std::slice::Iter<'a, u8>>>;

fn space(i: &mut In) {
    while i.next_if(|c| c.is_ascii_whitespace()).is_some() {}
}

fn value(i: &mut In) -> Option<Json> {
    space(i);
    let v = match i.next()? {
        b'n' => skip(i, 3, Json::Null),
        b't' => skip(i, 3, Json::Bool(true)),
        b'f' => skip(i, 4, Json::Bool(false)),
        b'"' => Json::Str(string(i)?),
        b'[' => {
            let mut l = vec![];
            loop {
                space(i);
                match i.peek()? {
                    b']' => { i.next(); break Json::List(l) }
                    b',' => _ = i.next(),
                    _ => l.push(value(i)?),
                }
            }
        }
        b'{' => {
            let mut m = vec![];
            loop {
                space(i);
                match i.next()? {
                    b'}' => break Json::Map(m),
                    b',' => {}
                    b'"' => {
                        let k = string(i)?;
                        space(i);
                        i.next_if_eq(&b':')?;
                        m.push((k, value(i)?));
                    }
                    _ => return None,
                }
            }
        }
        c => {
            let mut n = vec![c];
            while let Some(c) = i.next_if(|c| matches!(c, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')) {
                n.push(c);
            }
            Json::Num(std::str::from_utf8(&n).ok()?.parse().ok()?)
        }
    };
    Some(v)
}

fn skip(i: &mut In, n: usize, v: Json) -> Json {
    (0..n).for_each(|_| _ = i.next());
    v
}

fn string(i: &mut In) -> Option<String> {
    let mut out = vec![];
    let push = |out: &mut Vec<u8>, c: char| out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
    loop {
        match i.next()? {
            b'"' => return String::from_utf8(out).ok(),
            b'\\' => match i.next()? {
                b'n' => out.push(b'\n'),
                b't' => out.push(b'\t'),
                b'r' => out.push(b'\r'),
                b'b' => out.push(8),
                b'f' => out.push(12),
                b'u' => {
                    let mut c = hex(i)?;
                    if (0xD800..0xDC00).contains(&c) {
                        (i.next()? == b'\\' && i.next()? == b'u').then_some(())?;
                        c = 0x10000 + ((c - 0xD800) << 10) + hex(i)?.checked_sub(0xDC00)?;
                    }
                    push(&mut out, char::from_u32(c)?);
                }
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
}

fn hex(i: &mut In) -> Option<u32> {
    (0..4).try_fold(0, |n, _| Some(n * 16 + (i.next()? as char).to_digit(16)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_what_cargo_writes() {
        let j = Json::parse(r#" {"a": [1, -2.5, true, null], "b": {"c": "x\n\"\u00e9\ud83d\ude00é"}, "d": []} "#).unwrap();
        assert_eq!(j.get("a").list(), [Json::Num(1.0), Json::Num(-2.5), Json::Bool(true), Json::Null]);
        assert_eq!(j.get("b").get("c").str(), "x\n\"é😀é");
        assert_eq!(j.get("no").get("way"), &Json::Null);
        assert_eq!(Json::parse("{\"a\": "), None);
    }
}
