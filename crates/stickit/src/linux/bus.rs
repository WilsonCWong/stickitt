//! A small D-Bus client: just the wire format and a socket, so the tray, shortcuts and theme
//! cost one sleeping thread instead of GTK and an async runtime. Only what those need is here:
//! the session bus over a Unix socket, native byte order, no file descriptors.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// The largest message we accept (the specification allows 128 MiB; nothing here needs it).
const MAX_MESSAGE: usize = 4 << 20;
const MAX_DEPTH: usize = 32;
const LITTLE: bool = cfg!(target_endian = "little");

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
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
    /// A byte array (`ay`), kept flat: icons are large.
    Bytes(Vec<u8>),
    /// The elements' signature (needed when there are none) and the elements.
    Array(String, Vec<Value>),
    Struct(Vec<Value>),
    Entry(Box<(Value, Value)>),
    Variant(Box<Value>),
}

impl Value {
    pub fn str(s: impl Into<String>) -> Value {
        Value::Str(s.into())
    }

    pub fn variant(v: Value) -> Value {
        Value::Variant(Box::new(v))
    }

    /// `a{sv}`.
    pub fn dict<'a>(entries: impl IntoIterator<Item = (&'a str, Value)>) -> Value {
        let entry = |(k, v)| Value::Entry(Box::new((Value::str(k), Value::variant(v))));
        Value::Array("{sv}".into(), entries.into_iter().map(entry).collect())
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) | Value::Path(s) | Value::Sig(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Value::I32(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Value::U32(n) => Some(*n),
            _ => None,
        }
    }

    pub fn items(&self) -> &[Value] {
        match self {
            Value::Array(_, v) | Value::Struct(v) => v,
            _ => &[],
        }
    }

    /// The value inside any variants around it.
    pub fn inner(&self) -> &Value {
        match self {
            Value::Variant(v) => v.inner(),
            v => v,
        }
    }

    /// Looks `key` up in an `a{sv}`.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.items().iter().find_map(|e| match e {
            Value::Entry(e) if e.0.as_str() == Some(key) => Some(e.1.inner()),
            _ => None,
        })
    }

    fn signature(&self, out: &mut String) {
        match self {
            Value::Byte(_) => out.push('y'),
            Value::Bool(_) => out.push('b'),
            Value::I16(_) => out.push('n'),
            Value::U16(_) => out.push('q'),
            Value::I32(_) => out.push('i'),
            Value::U32(_) => out.push('u'),
            Value::I64(_) => out.push('x'),
            Value::U64(_) => out.push('t'),
            Value::F64(_) => out.push('d'),
            Value::Str(_) => out.push('s'),
            Value::Path(_) => out.push('o'),
            Value::Sig(_) => out.push('g'),
            Value::Bytes(_) => out.push_str("ay"),
            Value::Array(of, _) => {
                out.push('a');
                out.push_str(of);
            }
            Value::Struct(fields) => {
                out.push('(');
                fields.iter().for_each(|f| f.signature(out));
                out.push(')');
            }
            Value::Entry(e) => {
                out.push('{');
                e.0.signature(out);
                e.1.signature(out);
                out.push('}');
            }
            Value::Variant(_) => out.push('v'),
        }
    }
}

fn signature(values: &[Value]) -> String {
    let mut s = String::new();
    values.iter().for_each(|v| v.signature(&mut s));
    s
}

fn alignment(code: u8) -> usize {
    match code {
        b'y' | b'g' | b'v' => 1,
        b'n' | b'q' => 2,
        b'x' | b't' | b'd' | b'(' | b'{' => 8,
        _ => 4,
    }
}

fn pad(out: &mut Vec<u8>, to: usize) {
    out.resize(out.len().next_multiple_of(to), 0);
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    pad(out, 4);
    out.extend((s.len() as u32).to_ne_bytes());
    out.extend(s.as_bytes());
    out.push(0);
}

fn put_sig(out: &mut Vec<u8>, s: &str) {
    out.push(s.len() as u8);
    out.extend(s.as_bytes());
    out.push(0);
}

/// Appends `v`; `out` must start at an 8-byte boundary of the message.
fn put(out: &mut Vec<u8>, v: &Value) {
    macro_rules! number {
        ($n:expr, $size:expr) => {{
            pad(out, $size);
            out.extend($n.to_ne_bytes());
        }};
    }
    match v {
        Value::Byte(n) => out.push(*n),
        Value::Bool(b) => number!(u32::from(*b), 4),
        Value::I16(n) => number!(n, 2),
        Value::U16(n) => number!(n, 2),
        Value::I32(n) => number!(n, 4),
        Value::U32(n) => number!(n, 4),
        Value::I64(n) => number!(n, 8),
        Value::U64(n) => number!(n, 8),
        Value::F64(n) => number!(n, 8),
        Value::Str(s) | Value::Path(s) => put_str(out, s),
        Value::Sig(s) => put_sig(out, s),
        Value::Bytes(b) => {
            number!((b.len() as u32), 4);
            out.extend(b);
        }
        Value::Array(of, items) => {
            number!(0u32, 4);
            let length_at = out.len() - 4;
            pad(out, alignment(of.as_bytes()[0]));
            let start = out.len();
            items.iter().for_each(|i| put(out, i));
            let length = (out.len() - start) as u32;
            out[length_at..length_at + 4].copy_from_slice(&length.to_ne_bytes());
        }
        Value::Struct(fields) => {
            pad(out, 8);
            fields.iter().for_each(|f| put(out, f));
        }
        Value::Entry(e) => {
            pad(out, 8);
            put(out, &e.0);
            put(out, &e.1);
        }
        Value::Variant(v) => {
            put_sig(out, &signature(std::slice::from_ref(v)));
            put(out, v);
        }
    }
}

/// Reads values back; every method returns None on malformed data.
struct Parser<'a> {
    data: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let bytes = self.data.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(bytes)
    }

    fn align(&mut self, to: usize) -> Option<()> {
        self.at = self.at.next_multiple_of(to);
        (self.at <= self.data.len()).then_some(())
    }

    fn number<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.align(N)?;
        self.take(N)?.try_into().ok()
    }

    fn u32(&mut self) -> Option<u32> {
        self.number().map(u32::from_ne_bytes)
    }

    fn text(&mut self, len: usize) -> Option<String> {
        let s = std::str::from_utf8(self.take(len)?).ok()?.to_owned();
        (self.take(1)? == [0]).then_some(s)
    }

    fn sig(&mut self) -> Option<String> {
        let len = self.take(1)?[0];
        self.text(len as usize)
    }

    /// Every value of `sig`.
    fn all(&mut self, sig: &str, depth: usize) -> Option<Vec<Value>> {
        let mut sig = sig.as_bytes();
        let mut values = Vec::new();
        while !sig.is_empty() {
            let (one, rest) = sig.split_at(complete_type(sig, 0)?);
            values.push(self.value(one, depth)?);
            sig = rest;
        }
        Some(values)
    }

    fn value(&mut self, sig: &[u8], depth: usize) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        Some(match sig[0] {
            b'y' => Value::Byte(self.take(1)?[0]),
            b'b' => Value::Bool(self.u32()? != 0),
            b'n' => Value::I16(i16::from_ne_bytes(self.number()?)),
            b'q' => Value::U16(u16::from_ne_bytes(self.number()?)),
            b'i' => Value::I32(i32::from_ne_bytes(self.number()?)),
            b'u' => Value::U32(self.u32()?),
            b'x' => Value::I64(i64::from_ne_bytes(self.number()?)),
            b't' => Value::U64(u64::from_ne_bytes(self.number()?)),
            b'd' => Value::F64(f64::from_ne_bytes(self.number()?)),
            b's' | b'o' => {
                let len = self.u32()? as usize;
                let s = self.text(len)?;
                if sig[0] == b's' {
                    Value::Str(s)
                } else {
                    Value::Path(s)
                }
            }
            b'g' => Value::Sig(self.sig()?),
            b'v' => {
                let sig = self.sig()?;
                (complete_type(sig.as_bytes(), 0)? == sig.len()).then_some(())?;
                Value::variant(self.value(sig.as_bytes(), depth + 1)?)
            }
            b'a' => {
                let of = &sig[1..];
                let len = self.u32()? as usize;
                self.align(alignment(of[0]))?;
                if of == b"y" {
                    return Some(Value::Bytes(self.take(len)?.to_vec()));
                }
                let end = self.at.checked_add(len).filter(|&e| e <= self.data.len())?;
                let mut items = Vec::new();
                while self.at < end {
                    items.push(self.value(of, depth + 1)?);
                }
                (self.at == end).then_some(())?;
                Value::Array(String::from_utf8(of.to_vec()).ok()?, items)
            }
            b'(' | b'{' => {
                self.align(8)?;
                let fields = self.all(std::str::from_utf8(&sig[1..sig.len() - 1]).ok()?, depth + 1)?;
                if sig[0] == b'(' {
                    Value::Struct(fields)
                } else {
                    let [k, v]: [Value; 2] = fields.try_into().ok()?;
                    Value::Entry(Box::new((k, v)))
                }
            }
            _ => return None,
        })
    }
}

/// The length of the first complete type in `sig`.
fn complete_type(sig: &[u8], depth: usize) -> Option<usize> {
    if depth > MAX_DEPTH {
        return None;
    }
    match sig.first()? {
        b'a' => Some(1 + complete_type(&sig[1..], depth + 1)?),
        open @ (b'(' | b'{') => {
            let close = if *open == b'(' { b')' } else { b'}' };
            let mut at = 1;
            while *sig.get(at)? != close {
                at += complete_type(&sig[at..], depth + 1)?;
            }
            // An empty struct isn't a type.
            (at > 1).then_some(at + 1)
        }
        c if b"ybnqiuxtdsogv".contains(c) => Some(1),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Call = 1,
    Return = 2,
    Error = 3,
    Signal = 4,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub kind: Kind,
    /// The sender doesn't want an answer.
    pub no_reply: bool,
    pub serial: u32,
    pub reply_to: u32,
    pub path: String,
    pub interface: String,
    pub member: String,
    pub error: String,
    pub destination: String,
    pub sender: String,
    pub body: Vec<Value>,
}

impl Message {
    fn encode(&self) -> Vec<u8> {
        let mut body = Vec::new();
        self.body.iter().for_each(|v| put(&mut body, v));
        let mut out = vec![if LITTLE { b'l' } else { b'B' }, self.kind as u8, u8::from(self.no_reply), 1];
        out.extend((body.len() as u32).to_ne_bytes());
        out.extend(self.serial.to_ne_bytes());
        let mut fields = Vec::new();
        let mut field = |code: u8, v: Value| fields.push(Value::Struct(vec![Value::Byte(code), Value::variant(v)]));
        for (code, s) in [(2, &self.interface), (3, &self.member), (4, &self.error), (6, &self.destination)] {
            if !s.is_empty() {
                field(code, Value::str(s));
            }
        }
        if !self.path.is_empty() {
            field(1, Value::Path(self.path.clone()));
        }
        if self.reply_to != 0 {
            field(5, Value::U32(self.reply_to));
        }
        if !self.body.is_empty() {
            field(8, Value::Sig(signature(&self.body)));
        }
        put(&mut out, &Value::Array("(yv)".into(), fields));
        pad(&mut out, 8);
        out.extend(body);
        out
    }

    /// How long the whole message is, from its first 16 bytes.
    fn length(head: &[u8; 16]) -> Option<usize> {
        let word = |i: usize| u32::from_ne_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]) as usize;
        if head[0] != if LITTLE { b'l' } else { b'B' } {
            return None;
        }
        let total = 16usize.checked_add(word(12))?.checked_next_multiple_of(8)?.checked_add(word(4))?;
        (total <= MAX_MESSAGE).then_some(total)
    }

    fn decode(data: &[u8]) -> Option<Message> {
        let mut p = Parser { data, at: 4 };
        let body_len = p.u32()? as usize;
        let mut m = Message {
            kind: match data[1] {
                1 => Kind::Call,
                2 => Kind::Return,
                3 => Kind::Error,
                4 => Kind::Signal,
                _ => return None,
            },
            no_reply: data[2] & 1 != 0,
            serial: p.u32()?,
            ..Default::default()
        };
        let mut sig = String::new();
        for field in p.value(b"a(yv)", 0)?.items() {
            let [Value::Byte(code), v] = field.items() else { return None };
            let v = v.inner();
            let text = || v.as_str().unwrap_or_default().to_owned();
            match code {
                1 => m.path = text(),
                2 => m.interface = text(),
                3 => m.member = text(),
                4 => m.error = text(),
                5 => m.reply_to = v.as_u32()?,
                6 => m.destination = text(),
                7 => m.sender = text(),
                8 => sig = text(),
                _ => {}
            }
        }
        p.align(8)?;
        // Values align from the start of the body, which is itself 8-aligned.
        let body = data.get(p.at..p.at.checked_add(body_len)?)?;
        m.body = Parser { data: body, at: 0 }.all(&sig, 0)?;
        Some(m)
    }
}

/// The sending half, shared between threads.
pub struct Bus {
    socket: Mutex<UnixStream>,
    serial: AtomicU32,
    /// Our unique name (`:1.42`).
    pub name: String,
}

/// The receiving half, for the one thread that blocks on it.
pub struct Inbox(BufReader<UnixStream>);

impl Inbox {
    /// Waits for the next message. Ones we can't read are skipped.
    pub fn next(&mut self) -> io::Result<Message> {
        loop {
            let mut head = [0; 16];
            self.0.read_exact(&mut head)?;
            let total = Message::length(&head).ok_or(io::ErrorKind::InvalidData)?;
            let mut data = head.to_vec();
            data.resize(total, 0);
            self.0.read_exact(&mut data[16..])?;
            if let Some(m) = Message::decode(&data) {
                return Ok(m);
            }
        }
    }
}

fn open_socket() -> io::Result<UnixStream> {
    let addresses = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok().or_else(|| {
        let dir = std::env::var("XDG_RUNTIME_DIR").ok()?;
        Some(format!("unix:path={dir}/bus"))
    });
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for address in addresses.iter().flat_map(|a| a.split(';')) {
        let Some(options) = address.strip_prefix("unix:") else { continue };
        for (key, value) in options.split(',').filter_map(|o| o.split_once('=')) {
            let value = unescape(value);
            let socket = match key {
                "path" => UnixStream::connect(&value),
                "abstract" => {
                    use std::os::linux::net::SocketAddrExt;
                    std::os::unix::net::SocketAddr::from_abstract_name(&value)
                        .and_then(|a| UnixStream::connect_addr(&a))
                }
                _ => continue,
            };
            match socket {
                Ok(s) => return Ok(s),
                Err(e) => last = e,
            }
        }
    }
    Err(last)
}

/// Undoes the `%20` escapes of a bus address.
fn unescape(s: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        let hex = |b: Option<u8>| b.and_then(|b| (b as char).to_digit(16)).map(|d| d as u8);
        match b {
            b'%' => out.push(hex(bytes.next()).unwrap_or(0) << 4 | hex(bytes.next()).unwrap_or(0)),
            b => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Bus {
    /// Connects to the session bus and says hello.
    pub fn connect() -> io::Result<(Bus, Inbox)> {
        let mut socket = open_socket()?;
        // A bus that doesn't answer must not hold up the app.
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        socket.set_write_timeout(Some(Duration::from_secs(2)))?;
        let uid: String = rustix::process::getuid().as_raw().to_string().bytes().map(|b| format!("{b:02x}")).collect();
        socket.write_all(format!("\0AUTH EXTERNAL {uid}\r\n").as_bytes())?;
        let mut inbox = Inbox(BufReader::new(socket.try_clone()?));
        let mut line = String::new();
        inbox.0.read_line(&mut line)?;
        if !line.starts_with("OK ") {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the session bus refused us"));
        }
        socket.write_all(b"BEGIN\r\n")?;
        let mut bus = Bus { socket: Mutex::new(socket), serial: AtomicU32::new(1), name: String::new() };
        let hello = bus.next_serial();
        bus.call(hello, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "Hello", vec![]);
        let reply = loop {
            let m = inbox.next()?;
            if m.reply_to == hello {
                break m;
            }
        };
        bus.name = reply.body.first().and_then(Value::as_str).ok_or(io::ErrorKind::InvalidData)?.to_owned();
        inbox.0.get_ref().set_read_timeout(None)?;
        Ok((bus, inbox))
    }

    /// A number for the next call, so its answer can be expected before it is sent.
    pub fn next_serial(&self) -> u32 {
        self.serial.fetch_add(1, Ordering::Relaxed)
    }

    fn send(&self, mut m: Message) {
        if m.serial == 0 {
            m.serial = self.next_serial();
        }
        let data = m.encode();
        if let Ok(mut socket) = self.socket.lock() {
            if socket.write_all(&data).is_err() {
                // Part of a message may be out: nothing sent after it would make sense.
                let _ = socket.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    /// Calls a method; the answer arrives in the inbox with `reply_to == serial`.
    pub fn call(&self, serial: u32, to: &str, path: &str, interface: &str, member: &str, body: Vec<Value>) {
        self.send(Message {
            serial,
            destination: to.into(),
            path: path.into(),
            interface: interface.into(),
            member: member.into(),
            body,
            ..Default::default()
        });
    }

    /// Calls a method without asking for an answer.
    pub fn tell(&self, to: &str, path: &str, interface: &str, member: &str, body: Vec<Value>) {
        self.send(Message {
            no_reply: true,
            destination: to.into(),
            path: path.into(),
            interface: interface.into(),
            member: member.into(),
            body,
            ..Default::default()
        });
    }

    /// Calls the bus itself.
    pub fn tell_bus(&self, member: &str, body: Vec<Value>) {
        self.tell("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", member, body);
    }

    pub fn signal(&self, path: &str, interface: &str, member: &str, body: Vec<Value>) {
        self.send(Message {
            kind: Kind::Signal,
            no_reply: true,
            path: path.into(),
            interface: interface.into(),
            member: member.into(),
            body,
            ..Default::default()
        });
    }

    /// Answers `call` with values, or with an "unknown method" error for None.
    pub fn reply(&self, call: &Message, body: Option<Vec<Value>>) {
        if call.no_reply {
            return;
        }
        let m =
            Message { no_reply: true, reply_to: call.serial, destination: call.sender.clone(), ..Default::default() };
        self.send(match body {
            Some(body) => Message { kind: Kind::Return, body, ..m },
            None => Message {
                kind: Kind::Error,
                error: "org.freedesktop.DBus.Error.UnknownMethod".into(),
                body: vec![Value::str(format!("no {} here", call.member))],
                ..m
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Message {
        Message {
            kind: Kind::Signal,
            serial: 7,
            path: "/a/b".into(),
            interface: "x.Y".into(),
            member: "Z".into(),
            destination: ":1.2".into(),
            body: vec![
                Value::Byte(1),
                Value::U64(1 << 40),
                Value::Bool(true),
                Value::dict([("label", Value::str("Näme")), ("enabled", Value::Bool(false))]),
                Value::Array(
                    "(iiay)".into(),
                    vec![Value::Struct(vec![Value::I32(-1), Value::I32(2), Value::Bytes(vec![1, 2, 3])])],
                ),
                Value::Array("s".into(), vec![]),
                Value::Array("{sv}".into(), vec![]),
                Value::I16(-5),
                Value::F64(0.5),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn messages_survive_the_wire() {
        let m = sample();
        let data = m.encode();
        assert_eq!(Message::length(data[..16].try_into().unwrap()), Some(data.len()));
        assert_eq!(Message::decode(&data), Some(m));
    }

    #[test]
    fn damaged_messages_are_refused_without_panicking() {
        let data = sample().encode();
        for cut in 16..data.len() {
            assert_eq!(Message::decode(&data[..cut]), None, "cut at {cut}");
        }
        for i in 0..data.len() {
            for bit in 0..8 {
                let mut bad = data.clone();
                bad[i] ^= 1 << bit;
                if bad[..16].try_into().ok().and_then(Message::length).is_some() {
                    let _ = Message::decode(&bad);
                }
            }
        }
    }

    #[test]
    fn signatures_split_into_types() {
        for (sig, first) in [("a{sv}i", 5), ("(ia{sv}av)s", 10), ("aai", 3), ("s", 1)] {
            assert_eq!(complete_type(sig.as_bytes(), 0), Some(first), "{sig}");
        }
        for bad in ["", "a", "(i", "()", "z", "{s"] {
            assert_eq!(complete_type(bad.as_bytes(), 0), None, "{bad}");
        }
        assert_eq!(complete_type("a".repeat(200).as_bytes(), 0), None);
    }

    #[test]
    fn addresses_unescape() {
        assert_eq!(unescape("/run/user%201/b%c3%a4s"), "/run/user 1/bäs");
    }
}
