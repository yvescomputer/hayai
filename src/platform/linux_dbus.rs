//! A small D-Bus client: calls, signals and the values they carry. Nothing connects until somebody asks for
//! `session()`, and calls block, so use it only on helper threads. Everything arrives on one thread, "dbus".

use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader, Read, Write},
    os::{linux::net::SocketAddrExt, unix::net::{SocketAddr, UnixStream}},
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU32, Ordering::Relaxed}, mpsc::{SyncSender, sync_channel}},
    time::Duration,
};

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum V {
    Byte(u8),
    Bool(bool),
    I16(i16),
    U16(u16),
    I32(i32),
    U32(u32),
    I64(i64),
    U64(u64),
    F64(f64),
    Str(String),
    Path(String),
    Sig(String),
    /// Type of the elements, and the elements.
    Array(String, Vec<V>),
    Struct(Vec<V>),
    /// Key and value in an array that is a dictionary.
    Entry(Box<(V, V)>),
    Var(Box<V>),
}

impl From<&str> for V {
    fn from(s: &str) -> V {
        V::Str(s.into())
    }
}
impl From<bool> for V {
    fn from(b: bool) -> V {
        V::Bool(b)
    }
}

impl V {
    /// The `a{sv}` that most interfaces take their options in.
    pub fn options<const N: usize>(o: [(&str, V); N]) -> V {
        V::Array("{sv}".into(), o.into_iter().map(|(k, v)| V::Entry(Box::new((k.into(), V::Var(Box::new(v)))))).collect())
    }
    pub fn strings<'a>(s: impl IntoIterator<Item = &'a str>) -> V {
        V::Array("s".into(), s.into_iter().map(V::from).collect())
    }
    fn signature(&self) -> String {
        match self {
            V::Byte(_) => "y".into(),
            V::Bool(_) => "b".into(),
            V::I16(_) => "n".into(),
            V::U16(_) => "q".into(),
            V::I32(_) => "i".into(),
            V::U32(_) => "u".into(),
            V::I64(_) => "x".into(),
            V::U64(_) => "t".into(),
            V::F64(_) => "d".into(),
            V::Str(_) => "s".into(),
            V::Path(_) => "o".into(),
            V::Sig(_) => "g".into(),
            V::Array(of, _) => format!("a{of}"),
            V::Struct(f) => format!("({})", f.iter().map(V::signature).collect::<String>()),
            V::Entry(e) => format!("{{{}{}}}", e.0.signature(), e.1.signature()),
            V::Var(_) => "v".into(),
        }
    }
    /// What is inside a variant, however deep.
    pub fn inner(&self) -> &V {
        match self {
            V::Var(v) => v.inner(),
            v => v,
        }
    }
    pub fn str(&self) -> Option<&str> {
        match self.inner() {
            V::Str(s) | V::Path(s) | V::Sig(s) => Some(s),
            _ => None,
        }
    }
    pub fn num(&self) -> Option<f64> {
        Some(match self.inner() {
            V::Byte(v) => *v as f64,
            V::I16(v) => *v as f64,
            V::U16(v) => *v as f64,
            V::I32(v) => *v as f64,
            V::U32(v) => *v as f64,
            V::I64(v) => *v as f64,
            V::U64(v) => *v as f64,
            V::F64(v) => *v,
            V::Bool(v) => *v as u8 as f64,
            _ => return None,
        })
    }
    /// Elements of an array or fields of a struct.
    pub fn items(&self) -> &[V] {
        match self.inner() {
            V::Array(_, v) | V::Struct(v) => v,
            _ => &[],
        }
    }
    /// Looks up a key in a dictionary.
    pub fn get(&self, key: &str) -> Option<&V> {
        self.items().iter().find_map(|e| match e {
            V::Entry(e) if e.0.str() == Some(key) => Some(e.1.inner()),
            _ => None,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        fn string(out: &mut Vec<u8>, s: &str) {
            // The bus throws out whoever sends it a zero.
            if s.contains('\0') {
                return string(out, &s.replace('\0', "\u{FFFD}"));
            }
            pad(out, 4);
            out.extend((s.len() as u32).to_le_bytes());
            out.extend(s.as_bytes());
            out.push(0);
        }
        macro_rules! number {
            ($v:expr, $n:expr) => {{
                pad(out, $n);
                out.extend($v.to_le_bytes());
            }};
        }
        match self {
            V::Byte(v) => out.push(*v),
            V::Bool(v) => number!((*v as u32), 4),
            V::I16(v) => number!(v, 2),
            V::U16(v) => number!(v, 2),
            V::I32(v) => number!(v, 4),
            V::U32(v) => number!(v, 4),
            V::I64(v) => number!(v, 8),
            V::U64(v) => number!(v, 8),
            V::F64(v) => number!(v, 8),
            V::Str(s) | V::Path(s) => string(out, s),
            V::Sig(s) => signature(out, s),
            V::Array(of, items) => {
                pad(out, 4);
                let len_at = out.len();
                out.extend([0; 4]);
                pad(out, align(of.as_bytes()[0]));
                let start = out.len();
                items.iter().for_each(|i| i.write(out));
                let len = (out.len() - start) as u32;
                out[len_at..len_at + 4].copy_from_slice(&len.to_le_bytes());
            }
            V::Struct(f) => {
                pad(out, 8);
                f.iter().for_each(|f| f.write(out));
            }
            V::Entry(e) => {
                pad(out, 8);
                e.0.write(out);
                e.1.write(out);
            }
            V::Var(v) => {
                signature(out, &v.signature());
                v.write(out);
            }
        }
    }
}

fn signature(out: &mut Vec<u8>, s: &str) {
    out.push(s.len() as u8);
    out.extend(s.as_bytes());
    out.push(0);
}
fn pad(out: &mut Vec<u8>, to: usize) {
    out.resize(out.len().next_multiple_of(to), 0);
}
fn align(kind: u8) -> usize {
    match kind {
        b'y' | b'g' | b'v' => 1,
        b'n' | b'q' => 2,
        b'x' | b't' | b'd' | b'(' | b'{' => 8,
        _ => 4,
    }
}
/// Length of the first complete type in a signature.
fn first(sig: &[u8]) -> Option<usize> {
    match sig.first()? {
        b'a' => Some(1 + first(&sig[1..])?),
        open @ (b'(' | b'{') => {
            let close = if *open == b'(' { b')' } else { b'}' };
            let mut i = 1;
            while *sig.get(i)? != close {
                i += first(&sig[i..])?;
            }
            Some(i + 1)
        }
        _ => Some(1),
    }
}

/// Reads values. Never trusts lengths: None when something does not add up.
struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    big: bool,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn num<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.at = self.at.next_multiple_of(N);
        let mut b: [u8; N] = self.take(N)?.try_into().ok()?;
        if self.big {
            b.reverse();
        }
        Some(b)
    }
    fn u32(&mut self) -> Option<u32> {
        self.num().map(u32::from_le_bytes)
    }
    fn string(&mut self, len: usize) -> Option<String> {
        let s = String::from_utf8_lossy(self.take(len)?).into_owned();
        self.take(1)?;
        Some(s)
    }
    fn sig(&mut self) -> Option<String> {
        let n = self.take(1)?[0] as usize;
        self.string(n)
    }
    fn value(&mut self, sig: &[u8], depth: u8) -> Option<V> {
        if depth > 32 {
            return None;
        }
        Some(match sig.first()? {
            b'y' => V::Byte(self.take(1)?[0]),
            b'b' => V::Bool(self.u32()? != 0),
            b'n' => V::I16(i16::from_le_bytes(self.num()?)),
            b'q' => V::U16(u16::from_le_bytes(self.num()?)),
            b'i' => V::I32(i32::from_le_bytes(self.num()?)),
            b'u' | b'h' => V::U32(self.u32()?),
            b'x' => V::I64(i64::from_le_bytes(self.num()?)),
            b't' => V::U64(u64::from_le_bytes(self.num()?)),
            b'd' => V::F64(f64::from_le_bytes(self.num()?)),
            b's' => {
                let n = self.u32()? as usize;
                V::Str(self.string(n)?)
            }
            b'o' => {
                let n = self.u32()? as usize;
                V::Path(self.string(n)?)
            }
            b'g' => V::Sig(self.sig()?),
            b'v' => {
                let s = self.sig()?;
                V::Var(Box::new(self.value(s.as_bytes(), depth + 1)?))
            }
            b'a' => {
                let of = &sig[1..1 + first(&sig[1..])?];
                let len = self.u32()? as usize;
                self.at = self.at.next_multiple_of(align(of[0]));
                let end = self.at.checked_add(len).filter(|e| *e <= self.b.len())?;
                let mut items = vec![];
                while self.at < end {
                    let before = self.at;
                    items.push(self.value(of, depth + 1)?);
                    if self.at == before {
                        return None;
                    }
                }
                V::Array(String::from_utf8_lossy(of).into_owned(), items)
            }
            open @ (b'(' | b'{') => {
                self.at = self.at.next_multiple_of(8);
                let mut fields = vec![];
                let mut rest = &sig[1..first(sig)? - 1];
                while let Some(n) = first(rest) {
                    fields.push(self.value(rest, depth + 1)?);
                    rest = &rest[n..];
                }
                if *open == b'(' {
                    V::Struct(fields)
                } else {
                    let mut f = fields.into_iter();
                    V::Entry(Box::new((f.next()?, f.next()?)))
                }
            }
            _ => return None,
        })
    }
}

/// Kinds of messages.
pub(crate) const CALL: u8 = 1;
const REPLY: u8 = 2;
const ERROR: u8 = 3;
pub(crate) const SIGNAL: u8 = 4;

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Msg {
    pub kind: u8,
    /// 1: the sender wants no answer.
    pub flags: u8,
    pub serial: u32,
    pub path: String,
    pub interface: String,
    pub member: String,
    pub error: String,
    pub reply_to: u32,
    pub to: String,
    pub from: String,
    pub body: Vec<V>,
}

impl Msg {
    fn encode(&self) -> Vec<u8> {
        let mut body = vec![];
        self.body.iter().for_each(|v| v.write(&mut body));
        let mut out = vec![b'l', self.kind, self.flags, 1];
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(self.serial.to_le_bytes());
        let mut fields = vec![];
        let mut field = |code: u8, v: V| fields.push(V::Struct(vec![V::Byte(code), V::Var(Box::new(v))]));
        if !self.path.is_empty() {
            field(1, V::Path(self.path.clone()));
        }
        for (code, s) in [(2, &self.interface), (3, &self.member), (4, &self.error), (6, &self.to)] {
            if !s.is_empty() {
                field(code, V::Str(s.clone()));
            }
        }
        if self.reply_to != 0 {
            field(5, V::U32(self.reply_to));
        }
        if !self.body.is_empty() {
            field(8, V::Sig(self.body.iter().map(V::signature).collect()));
        }
        V::Array("(yv)".into(), fields).write(&mut out);
        pad(&mut out, 8);
        out.extend(body);
        out
    }

    /// How the other end sees it.
    #[cfg(test)]
    pub fn sent(&self) -> Option<Msg> {
        read(&mut self.encode().as_slice()).unwrap()
    }
    /// None when the message makes no sense.
    fn decode(head: &[u8; 16], rest: &[u8]) -> Option<Msg> {
        let mut all = head.to_vec();
        all.extend(rest);
        let mut r = Reader { b: &all, at: 4, big: head[0] == b'B' };
        let _body_len = r.u32()?;
        let mut m = Msg { kind: head[1], flags: head[2], serial: r.u32()?, ..Default::default() };
        let mut sig = String::new();
        for f in r.value(b"a(yv)", 0)?.items() {
            let [V::Byte(code), v] = f.items() else { continue };
            let s = || v.str().unwrap_or_default().to_string();
            match code {
                1 => m.path = s(),
                2 => m.interface = s(),
                3 => m.member = s(),
                4 => m.error = s(),
                5 => m.reply_to = v.num()? as u32,
                6 => m.to = s(),
                7 => m.from = s(),
                8 => sig = s(),
                _ => {}
            }
        }
        r.at = r.at.next_multiple_of(8);
        // Alignment inside the body counts from its own start, which is a multiple of 8 as well.
        let mut sig = sig.as_bytes();
        while let Some(n) = first(sig) {
            m.body.push(r.value(sig, 0)?);
            sig = &sig[n..];
        }
        Some(m)
    }
}

/// Returns whether it wants to hear more.
type Handler = Box<dyn FnMut(&Msg) -> bool + Send>;
/// Answers a call with values or with what went wrong.
type Server = Box<dyn FnMut(&Msg) -> Result<Vec<V>, String> + Send>;

pub(crate) struct Bus {
    out: Mutex<UnixStream>,
    serial: AtomicU32,
    /// Our own address on the bus.
    pub name: String,
    waiting: Mutex<HashMap<u32, SyncSender<Msg>>>,
    handlers: Mutex<Vec<Handler>>,
    server: Mutex<Option<Server>>,
    dead: AtomicBool,
}

/// The user's session bus. One connection for the whole app, made when first needed.
pub(crate) fn session() -> Result<Arc<Bus>, String> {
    static BUS: Mutex<Option<Arc<Bus>>> = Mutex::new(None);
    let mut b = BUS.lock().unwrap();
    if let Some(b) = b.as_ref().filter(|b| !b.dead.load(Relaxed)) {
        return Ok(b.clone());
    }
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS")
        .unwrap_or_else(|_| format!("unix:path={}/bus", std::env::var("XDG_RUNTIME_DIR").unwrap_or_default()));
    Ok(b.insert(Bus::connect(&address)?).clone())
}

impl Bus {
    pub fn connect(address: &str) -> Result<Arc<Bus>, String> {
        let s = address.split(';').find_map(|a| open(a).ok()).ok_or("no D-Bus session")?;
        Self::start(s).map_err(|e| format!("D-Bus: {e}"))
    }

    fn start(mut s: UnixStream) -> io::Result<Arc<Bus>> {
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        // Everything that can be said without an answer goes out at once.
        let uid: String = unsafe { libc::getuid() }.to_string().bytes().map(|b| format!("{b:02x}")).collect();
        let hello = Msg {
            kind: CALL, serial: 1, path: "/org/freedesktop/DBus".into(), interface: "org.freedesktop.DBus".into(), member: "Hello".into(),
            to: "org.freedesktop.DBus".into(), ..Default::default()
        };
        let mut first = format!("\0AUTH EXTERNAL {uid}\r\nBEGIN\r\n").into_bytes();
        first.extend(hello.encode());
        s.write_all(&first)?;
        let mut input = BufReader::new(s.try_clone()?);
        let mut line = String::new();
        input.read_line(&mut line)?;
        if !line.starts_with("OK") {
            return Err(io::Error::other("not allowed on the bus"));
        }
        let name = loop {
            if let Some(m) = read(&mut input)?.filter(|m| m.reply_to == 1) {
                break m.body.first().and_then(V::str).ok_or(io::Error::other("no name on the bus"))?.to_string();
            }
        };
        s.set_read_timeout(None)?;
        let bus = Arc::new(Bus {
            out: Mutex::new(s), serial: AtomicU32::new(2), name, waiting: Default::default(), handlers: Default::default(), server: Default::default(), dead: AtomicBool::new(false),
        });
        let b = bus.clone();
        std::thread::Builder::new().name("dbus".into()).spawn(move || {
            while let Ok(m) = read(&mut input) {
                if let Some(m) = m {
                    b.receive(m);
                }
            }
            // Whoever still waits for an answer or a signal gets none.
            let mut waiting = b.waiting.lock().unwrap();
            b.dead.store(true, Relaxed);
            waiting.clear();
            drop(waiting);
            b.handlers.lock().unwrap().clear();
        })?;
        Ok(bus)
    }

    fn receive(&self, m: Msg) {
        match m.kind {
            REPLY | ERROR => {
                if let Some(w) = self.waiting.lock().unwrap().remove(&m.reply_to) {
                    _ = w.try_send(m);
                }
            }
            SIGNAL => self.handlers.lock().unwrap().retain_mut(|h| h(&m)),
            CALL => {
                let answer = self.server.lock().unwrap().as_mut().map_or(Err("nothing here".into()), |s| s(&m));
                if m.flags & 1 == 0 {
                    let (kind, error, body) = match answer {
                        Ok(b) => (REPLY, String::new(), b),
                        Err(e) => (ERROR, "org.freedesktop.DBus.Error.UnknownMethod".into(), vec![e.as_str().into()]),
                    };
                    _ = self.send(Msg { kind, reply_to: m.serial, to: m.from, error, body, ..Default::default() });
                }
            }
            _ => {}
        }
    }

    /// Answers calls from others with `f`, on the D-Bus thread. `f` must not use `call`.
    #[cfg_attr(not(feature = "a11y"), allow(dead_code))]
    pub fn serve(&self, f: impl FnMut(&Msg) -> Result<Vec<V>, String> + Send + 'static) {
        *self.server.lock().unwrap() = Some(Box::new(f));
    }
    #[cfg_attr(not(feature = "a11y"), allow(dead_code))]
    pub fn close(&self) {
        _ = self.out.lock().unwrap().shutdown(std::net::Shutdown::Both);
    }

    /// Sends without waiting. Returns the message's number.
    pub fn send(&self, mut m: Msg) -> io::Result<u32> {
        m.serial = self.serial.fetch_add(1, Relaxed);
        self.put(&m)?;
        Ok(m.serial)
    }
    fn put(&self, m: &Msg) -> io::Result<()> {
        let b = m.encode();
        if b.len() > LONGEST {
            return Err(io::Error::other("message too long"));
        }
        self.out.lock().unwrap().write_all(&b)
    }

    /// Calls a method and waits for its answer.
    pub fn call(&self, to: &str, path: &str, interface: &str, member: &str, body: Vec<V>) -> Result<Vec<V>, String> {
        let serial = self.serial.fetch_add(1, Relaxed);
        let (tx, rx) = sync_channel(1);
        {
            let mut w = self.waiting.lock().unwrap();
            if self.dead.load(Relaxed) {
                return Err(format!("{member}: the bus is gone"));
            }
            w.insert(serial, tx);
        }
        let m = Msg {
            kind: CALL, serial, path: path.into(), interface: interface.into(), member: member.into(), to: to.into(), body, ..Default::default()
        };
        let sent = self.put(&m).map_err(|e| e.to_string());
        let m = sent.and_then(|_| rx.recv_timeout(Duration::from_secs(25)).map_err(|_| format!("{member}: no answer")));
        self.waiting.lock().unwrap().remove(&serial);
        let m = m?;
        if m.kind == ERROR {
            return Err(format!("{member}: {} {}", m.error, m.body.first().and_then(V::str).unwrap_or_default()));
        }
        Ok(m.body)
    }

    /// Calls `f` with every signal that fits the rule (and those other listeners asked for) on the D-Bus thread
    /// until it returns false. `f` must not use `call`. It is dropped when the bus is gone.
    pub fn listen(&self, rule: &str, f: impl FnMut(&Msg) -> bool + Send + 'static) -> Result<(), String> {
        self.handlers.lock().unwrap().push(Box::new(f));
        let bus = "org.freedesktop.DBus";
        self.call(bus, "/org/freedesktop/DBus", bus, "AddMatch", vec![format!("type='signal',{rule}").as_str().into()]).map(|_| ())
    }
    /// The bus need no longer send what fits this rule.
    pub fn unlisten(&self, rule: &str) {
        let bus = "org.freedesktop.DBus";
        _ = self.send(Msg {
            kind: CALL, flags: 1, path: "/org/freedesktop/DBus".into(), interface: bus.into(), member: "RemoveMatch".into(), to: bus.into(),
            body: vec![format!("type='signal',{rule}").as_str().into()], ..Default::default()
        });
    }
}

fn open(address: &str) -> io::Result<UnixStream> {
    let bad = || io::Error::other("cannot use this address");
    let rest = address.strip_prefix("unix:").ok_or_else(bad)?;
    let find = |key: &str| rest.split(',').find_map(|p| p.strip_prefix(key));
    if let Some(p) = find("path=") {
        UnixStream::connect(p)
    } else {
        UnixStream::connect_addr(&SocketAddr::from_abstract_name(find("abstract=").ok_or_else(bad)?)?)
    }
}

/// What the spec allows.
const LONGEST: usize = 1 << 27;

/// Reads one message. None if it was well formed on the outside but not on the inside.
fn read(s: &mut impl Read) -> io::Result<Option<Msg>> {
    let mut head = [0u8; 16];
    s.read_exact(&mut head)?;
    let n = |i: usize| {
        let b: [u8; 4] = head[i..i + 4].try_into().unwrap();
        if head[0] == b'B' { u32::from_be_bytes(b) as usize } else { u32::from_le_bytes(b) as usize }
    };
    // More means the stream is broken.
    let len = n(12).next_multiple_of(8) + n(4);
    if len > LONGEST {
        return Err(io::Error::other("message too long"));
    }
    let mut rest = vec![0; len];
    s.read_exact(&mut rest)?;
    Ok(Msg::decode(&head, &rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive_the_wire() {
        let m = Msg {
            kind: CALL, flags: 1, serial: 7, path: "/a/b".into(), interface: "x.y".into(), member: "Do".into(), to: "z.w".into(),
            body: vec![
                V::Byte(3), V::F64(0.5), "text".into(), V::Bool(true), V::I16(-2), V::U64(1 << 40),
                V::options([("a", V::U32(9)), ("list", V::strings(["p", "q"])), ("empty", V::Array("(uay)".into(), vec![]))]),
                V::Struct(vec![V::Byte(1), V::Array("x".into(), vec![V::I64(-5)]), V::Sig("a{sv}".into())]),
            ],
            ..Default::default()
        };
        assert_eq!(m.sent(), Some(m));
    }

    #[test]
    fn broken_messages_do_not_panic() {
        let m = Msg { kind: SIGNAL, serial: 1, path: "/".into(), body: vec![V::options([("k", "v".into())]), V::strings(["one"])], ..Default::default() };
        let good = m.encode();
        for i in 16..good.len() {
            for v in [0, 1, 0x7F, 0xFF, b'a', b'('] {
                let mut bad = good.clone();
                bad[i] = v;
                let head: [u8; 16] = bad[..16].try_into().unwrap();
                _ = Msg::decode(&head, &bad[16..]);
                _ = Msg::decode(&head, &bad[16..i]);
            }
        }
    }

    #[test]
    fn any_value_survives_the_wire() {
        fn some(d: &mut impl FnMut(usize) -> usize, kind: &str) -> V {
            let text = |n: usize| ["", "a", "ü/ö", "longer than eight"][n].to_string();
            match kind.as_bytes()[0] {
                b'y' => V::Byte(d(256) as u8),
                b'b' => V::Bool(d(2) == 1),
                b'n' => V::I16(d(65536) as i16),
                b'q' => V::U16(d(65536) as u16),
                b'i' => V::I32(d(1 << 40) as i32),
                b'u' => V::U32(d(1 << 40) as u32),
                b'x' => V::I64(d(usize::MAX) as i64),
                b't' => V::U64(d(usize::MAX) as u64),
                b'd' => V::F64(d(1000) as f64 / 8.0),
                b's' => V::Str(text(d(4))),
                b'g' => V::Sig(["", "a{sv}"][d(2)].into()),
                b'v' => {
                    let of = KINDS[d(KINDS.len())];
                    V::Var(Box::new(some(d, of)))
                }
                b'a' => V::Array(kind[1..].into(), (0..d(4)).map(|_| some(d, &kind[1..])).collect()),
                b'{' => V::Entry(Box::new((some(d, &kind[1..2]), some(d, &kind[2..kind.len() - 1])))),
                _ => V::Struct(vec![some(d, &kind[1..2]), some(d, &kind[2..kind.len() - 1])]),
            }
        }
        const KINDS: [&str; 20] = ["y", "b", "n", "q", "i", "u", "x", "t", "d", "s", "g", "v", "as", "a{sv}", "(yv)", "a(us)", "ay", "at", "(ya(yx))", "aas"];
        let mut d = crate::testing::dice();
        for _ in 0..crate::testing::rounds(300) {
            let body = (0..d(6)).map(|_| {
                let of = KINDS[d(KINDS.len())];
                some(&mut d, of)
            }).collect();
            let m = Msg { kind: SIGNAL, serial: 1, path: "/".into(), body, ..Default::default() };
            assert_eq!(m.sent().as_ref(), Some(&m));
        }
    }

    #[test]
    fn dictionaries_and_variants_read_easily() {
        let v = V::options([("scale", V::F64(1.25)), ("dark", V::U32(1))]);
        assert_eq!(v.get("scale").and_then(V::num), Some(1.25));
        assert_eq!(v.get("dark").and_then(V::num), Some(1.0));
        assert!(v.get("none").is_none());
    }
}
