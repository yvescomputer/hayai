//! State that survives a live reload. The old and the new version of an app may disagree about what a
//! type looks like, so values never cross over as they are: they are saved as plain data and loaded
//! again, and what no longer fits starts from its initial value.

use crate::reactive::Signal;

/// A value as plain data, independent of any type of the app.
#[derive(Clone, PartialEq, Debug)]
pub enum Saved {
    /// For `None` and `()`.
    Nothing,
    /// Yes or no.
    Bool(bool),
    /// A whole number.
    Int(i128),
    /// Any other number.
    Float(f64),
    /// Text, a character, or the name of an enum's variant.
    Text(String),
    /// Several values.
    List(Vec<Saved>),
    /// The fields of a struct by name.
    Fields(Vec<(String, Saved)>),
}

/// Can be saved as plain data. For your own types: `keep!(struct Todo { text, done })` and
/// `keep!(enum Page { Home, Settings })`.
pub trait Keep: Sized + 'static {
    /// This value as plain data.
    fn save(&self) -> Saved;
    /// None when the data does not fit this type (any more).
    fn load(s: &Saved) -> Option<Self>;
}

/// A signal that keeps its value when the app is reloaded while it runs (`hayai dev`).
/// `key` names it; when a key is used more than once, the order counts.
/// In other builds this is just `signal(initial())`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn persist<T: Keep>(key: &str, initial: impl FnOnce() -> T) -> Signal<T> {
    #[cfg(feature = "dev")]
    return crate::dev::reload::persisted(key, initial);
    #[cfg(not(feature = "dev"))]
    {
        _ = key;
        crate::reactive::signal(initial())
    }
}
/// Implements `Keep` for a struct (list all its fields) or an enum without data (list all variants).
#[macro_export]
macro_rules! keep {
    (struct $t:ident { $($f:ident),* $(,)? }) => {
        impl $crate::Keep for $t {
            fn save(&self) -> $crate::Saved {
                $crate::Saved::Fields(vec![$((stringify!($f).into(), $crate::Keep::save(&self.$f))),*])
            }
            fn load(s: &$crate::Saved) -> Option<Self> {
                Some($t { $($f: $crate::Keep::load(s.field(stringify!($f))?)?),* })
            }
        }
    };
    (enum $t:ident { $($v:ident),* $(,)? }) => {
        impl $crate::Keep for $t {
            fn save(&self) -> $crate::Saved {
                $crate::Saved::Text(match self { $($t::$v => stringify!($v)),* }.into())
            }
            fn load(s: &$crate::Saved) -> Option<Self> {
                match s {
                    $($crate::Saved::Text(t) if t == stringify!($v) => Some($t::$v),)*
                    _ => None,
                }
            }
        }
    };
}

impl Saved {
    /// One of the fields of a struct.
    pub fn field(&self, name: &str) -> Option<&Saved> {
        match self {
            Saved::Fields(f) => f.iter().find(|f| f.0 == name).map(|f| &f.1),
            _ => None,
        }
    }
}

macro_rules! ints {
    ($($t:ty)*) => { $(impl Keep for $t {
        fn save(&self) -> Saved { Saved::Int(*self as i128) }
        fn load(s: &Saved) -> Option<Self> { if let Saved::Int(i) = s { (*i).try_into().ok() } else { None } }
    })* };
}
ints!(i8 i16 i32 i64 isize u8 u16 u32 u64 usize);

macro_rules! simple {
    ($($t:ty, $k:ident, $save:expr, $load:expr;)*) => { $(impl Keep for $t {
        fn save(&self) -> Saved { Saved::$k($save(self)) }
        fn load(s: &Saved) -> Option<Self> { if let Saved::$k(v) = s { $load(v) } else { None } }
    })* };
}
simple! {
    bool, Bool, |v: &bool| *v, |v: &bool| Some(*v);
    f32, Float, |v: &f32| *v as f64, |v: &f64| Some(*v as f32);
    f64, Float, |v: &f64| *v, |v: &f64| Some(*v);
    String, Text, |v: &String| v.clone(), |v: &String| Some(v.clone());
    char, Text, |v: &char| v.to_string(), |v: &String| v.chars().next();
    crate::Color, Int, |v: &crate::Color| v.0 as i128, |v: &i128| Some(crate::Color(u32::try_from(*v).ok()?));
}

impl<T: Keep> Keep for Vec<T> {
    fn save(&self) -> Saved {
        Saved::List(self.iter().map(T::save).collect())
    }
    fn load(s: &Saved) -> Option<Self> {
        if let Saved::List(l) = s { l.iter().map(T::load).collect() } else { None }
    }
}
impl<T: Keep> Keep for Option<T> {
    fn save(&self) -> Saved {
        self.as_ref().map_or(Saved::Nothing, |v| Saved::List(vec![v.save()]))
    }
    fn load(s: &Saved) -> Option<Self> {
        match s {
            Saved::Nothing => Some(None),
            Saved::List(l) if l.len() == 1 => T::load(&l[0]).map(Some),
            _ => None,
        }
    }
}
macro_rules! tuples {
    ($(($($t:ident $i:tt)*))*) => { $(impl<$($t: Keep),*> Keep for ($($t,)*) {
        fn save(&self) -> Saved { Saved::List(vec![$(self.$i.save()),*]) }
        fn load(s: &Saved) -> Option<Self> {
            let Saved::List(l) = s else { return None };
            (l.len() == [$($i),*].len()).then_some(())?;
            Some(($($t::load(&l[$i])?,)*))
        }
    })* };
}
tuples!((A 0 B 1) (A 0 B 1 C 2) (A 0 B 1 C 2 D 3));

/// As JSON. Numbers with a point stay such.
impl std::fmt::Display for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        fn quoted(f: &mut std::fmt::Formatter, s: &str) -> std::fmt::Result {
            f.write_str("\"")?;
            for c in s.chars() {
                match c {
                    '"' | '\\' => write!(f, "\\{c}")?,
                    '\n' => f.write_str("\\n")?,
                    c if c < ' ' => write!(f, "\\u{:04x}", c as u32)?,
                    c => write!(f, "{c}")?,
                }
            }
            f.write_str("\"")
        }
        match self {
            Saved::Bool(b) => write!(f, "{b}"),
            Saved::Int(i) => write!(f, "{i}"),
            Saved::Float(v) if v.is_finite() => write!(f, "{v:?}"),
            Saved::Nothing | Saved::Float(_) => f.write_str("null"),
            Saved::Text(s) => quoted(f, s),
            Saved::List(l) => {
                for (i, v) in l.iter().enumerate() {
                    write!(f, "{}{v}", if i == 0 { "[" } else { ", " })?;
                }
                f.write_str(if l.is_empty() { "[]" } else { "]" })
            }
            Saved::Fields(l) => {
                for (i, (k, v)) in l.iter().enumerate() {
                    f.write_str(if i == 0 { "{\n" } else { ",\n" })?;
                    quoted(f, k)?;
                    write!(f, ": {v}")?;
                }
                f.write_str(if l.is_empty() { "{}" } else { "\n}" })
            }
        }
    }
}
impl Saved {
    /// Reads what `to_string` wrote. None if that is not what it is.
    pub fn parse(s: &str) -> Option<Saved> {
        let mut rest = s;
        let v = value(&mut rest, 0)?;
        rest.trim().is_empty().then_some(v)
    }
}
fn take(s: &mut &str, c: char) -> Option<()> {
    *s = s.trim_start().strip_prefix(c)?;
    Some(())
}
fn string(s: &mut &str) -> Option<String> {
    take(s, '"')?;
    let mut out = String::new();
    loop {
        let c = s.chars().next()?;
        *s = &s[c.len_utf8()..];
        match c {
            '"' => return Some(out),
            '\\' => {
                let e = s.chars().next()?;
                *s = &s[e.len_utf8()..];
                out.push(match e {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    'u' => {
                        let n = u32::from_str_radix(s.get(..4)?, 16).ok()?;
                        *s = &s[4..];
                        char::from_u32(n)?
                    }
                    e => e,
                });
            }
            c => out.push(c),
        }
    }
}
fn value(s: &mut &str, depth: u32) -> Option<Saved> {
    // Nobody nests like that; it would only use up the stack.
    (depth < 100).then_some(())?;
    *s = s.trim_start();
    match s.chars().next()? {
        '"' => string(s).map(Saved::Text),
        '[' => {
            take(s, '[')?;
            let mut l = vec![];
            while take(s, ']').is_none() {
                if !l.is_empty() {
                    take(s, ',')?;
                }
                l.push(value(s, depth + 1)?);
            }
            Some(Saved::List(l))
        }
        '{' => {
            take(s, '{')?;
            let mut l = vec![];
            while take(s, '}').is_none() {
                if !l.is_empty() {
                    take(s, ',')?;
                }
                let k = string(s)?;
                take(s, ':')?;
                l.push((k, value(s, depth + 1)?));
            }
            Some(Saved::Fields(l))
        }
        _ => {
            let end = s.find(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c))).unwrap_or(s.len());
            let (w, rest) = s.split_at(end);
            *s = rest;
            match w {
                "true" => Some(Saved::Bool(true)),
                "false" => Some(Saved::Bool(false)),
                "null" => Some(Saved::Nothing),
                _ => w.parse().map(Saved::Int).ok().or_else(|| w.parse().ok().filter(|v: &f64| v.is_finite()).map(Saved::Float)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(PartialEq, Debug)]
    struct Todo { text: String, done: bool, at: (f32, u8) }
    keep!(struct Todo { text, done, at });
    #[derive(PartialEq, Debug)]
    enum Page { Home, Settings }
    keep!(enum Page { Home, Settings });

    #[test]
    fn values_come_back_and_misfits_do_not() {
        let t = vec![Todo { text: "a".into(), done: true, at: (1.5, 7) }];
        assert_eq!(Vec::<Todo>::load(&t.save()), Some(t));
        assert_eq!(Page::load(&Page::Settings.save()), Some(Page::Settings));
        assert_eq!(Page::load(&Saved::Text("Gone".into())), None);
        assert_eq!(Page::Home.save(), Saved::Text("Home".into()));
        assert_eq!(u8::load(&300i32.save()), None);
        assert_eq!(String::load(&1i32.save()), None);
        assert_eq!(Option::<i32>::load(&Some(3i32).save()), Some(Some(3)));
        // A field that did not exist before: the whole value starts over.
        assert_eq!(Todo::load(&Saved::Fields(vec![("text".into(), Saved::Text("a".into()))])), None);
    }
}
