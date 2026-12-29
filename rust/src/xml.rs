//! A small streaming XML reader. It takes bytes in any split and reports tags
//! and the text of chosen elements, holding at most one tag at a time.

use std::borrow::Cow;

const MAX_TAG: usize = 1024 * 1024;
const MAX_TEXT: usize = 64 * 1024;

pub trait Handler {
    fn open(&mut self, tag: &Tag);
    /// An end tag. Self-closing elements report `open` only.
    fn close(&mut self, _name: &str) {}
    /// All text inside an element that `wants_text` asked for. `whole` is false
    /// when the text was too long to keep and its end is missing.
    fn text(&mut self, element: &str, text: &str, whole: bool);
    fn wants_text(&self, element: &str) -> bool;
    /// The document declares a document type. `html` is true for a plain
    /// `<!DOCTYPE html ...>` that defines nothing of its own.
    fn doctype(&mut self, html: bool);
    /// Something that this reader may see differently from a real parser.
    fn unreadable(&mut self);
}

#[derive(PartialEq)]
enum State {
    Text,
    Tag,
    Quoted(u8),
    Comment,
    Cdata,
    Instruction,
}

pub struct Reader<H> {
    pub handler: H,
    decoder: Decoder,
    state: State,
    tag: Vec<u8>,
    capture: Option<(String, Vec<u8>)>,
    /// The last two bytes, to spot the end of a comment or CDATA block.
    tail: [u8; 2],
    stopped: bool,
}

impl<H: Handler> Reader<H> {
    pub fn new(handler: H) -> Self {
        Reader {
            handler,
            decoder: Decoder::default(),
            state: State::Text,
            tag: Vec::new(),
            capture: None,
            tail: [0; 2],
            stopped: false,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        if self.decoder.is_plain() {
            while !self.stopped && !rest.is_empty() {
                // Take the dull stretches in one step instead of byte by byte.
                let run = match self.state {
                    State::Text => rest.iter().position(|&b| b == b'<' || b == 0),
                    // Comments, CDATA and DOCTYPE are told apart by their first letters.
                    State::Tag if self.tag.first().is_some_and(|&b| b != b'!' && b != b'?') => rest
                        .iter()
                        .position(|&b| matches!(b, b'>' | b'"' | b'\'' | 0)),
                    State::Quoted(q) => rest.iter().position(|&b| b == q || b == 0),
                    _ => Some(0),
                }
                .unwrap_or(rest.len());
                if run > 0 {
                    match self.state {
                        State::Text => {
                            if let Some((_, text)) = &mut self.capture {
                                let room = MAX_TEXT.saturating_sub(text.len());
                                text.extend_from_slice(&rest[..run.min(room)]);
                            }
                        }
                        _ if self.tag.len() + run > MAX_TAG => return self.stop(),
                        _ => self.tag.extend_from_slice(&rest[..run]),
                    }
                    rest = &rest[run..];
                    continue;
                }
                self.byte(rest[0]);
                rest = &rest[1..];
            }
            return;
        }
        for &b in bytes {
            if self.stopped {
                return;
            }
            let (out, n) = self.decoder.push(b);
            for &c in &out[..n] {
                self.byte(c);
            }
        }
    }

    pub fn finish(mut self) -> H {
        if !self.stopped && self.state != State::Text {
            self.handler.unreadable();
        }
        self.handler
    }

    fn stop(&mut self) {
        self.stopped = true;
        self.handler.unreadable();
    }

    fn byte(&mut self, b: u8) {
        if b == 0 {
            return self.stop();
        }
        match self.state {
            State::Text => {
                if b == b'<' {
                    self.tag.clear();
                    self.state = State::Tag;
                } else {
                    self.keep(b);
                }
            }
            State::Tag => match b {
                b'>' | b'[' if self.is_doctype() => {
                    let html = b == b'>'
                        && self.tag[8..]
                            .trim_ascii_start()
                            .get(..4)
                            .is_some_and(|n| n.eq_ignore_ascii_case(b"html"));
                    self.handler.doctype(html);
                    self.stopped = true;
                }
                b'>' => {
                    self.state = State::Text;
                    self.end_tag();
                }
                b'"' | b'\'' if self.tag.first() != Some(&b'!') => {
                    self.tag.push(b);
                    self.state = State::Quoted(b);
                }
                _ => {
                    self.tag.push(b);
                    match self.tag.as_slice() {
                        b"!--" => self.enter(State::Comment),
                        b"![CDATA[" => self.enter(State::Cdata),
                        b"?" => self.enter(State::Instruction),
                        t if t.len() > MAX_TAG => self.stop(),
                        _ => {}
                    }
                }
            },
            State::Quoted(q) => {
                self.tag.push(b);
                if b == q {
                    self.state = State::Tag;
                } else if self.tag.len() > MAX_TAG {
                    self.stop();
                }
            }
            State::Comment | State::Cdata => {
                let end = if self.state == State::Cdata {
                    b']'
                } else {
                    b'-'
                };
                if self.state == State::Cdata {
                    self.keep(b);
                }
                if b == b'>' && self.tail == [end; 2] {
                    self.state = State::Text;
                } else {
                    self.tail = [self.tail[1], b];
                }
            }
            State::Instruction => {
                if b == b'>' && self.tail[1] == b'?' {
                    self.state = State::Text;
                    self.check_encoding();
                } else {
                    self.tail = [self.tail[1], b];
                    if self.tag.len() < 256 {
                        self.tag.push(b);
                    }
                }
            }
        }
    }

    fn is_doctype(&self) -> bool {
        self.tag
            .get(..8)
            .is_some_and(|t| t.eq_ignore_ascii_case(b"!DOCTYPE"))
    }

    fn enter(&mut self, state: State) {
        self.state = state;
        self.tail = [0; 2];
    }

    fn keep(&mut self, b: u8) {
        if let Some((_, text)) = &mut self.capture {
            if text.len() < MAX_TEXT {
                text.push(b);
            }
        }
    }

    /// An encoding that this reader does not decode could hide anything.
    fn check_encoding(&mut self) {
        if self.tag.starts_with(b"?xml") {
            let raw = std::mem::take(&mut self.tag);
            let known = Tag::parse(&raw).attr("encoding").is_none_or(|e| {
                let e = e.to_ascii_lowercase();
                ["utf-8", "utf8", "utf-16", "us-ascii", "ascii"].contains(&e.as_str())
                    || e.starts_with("iso-8859-")
                    || e.starts_with("windows-125")
            });
            if !known {
                self.stop();
            }
        }
    }

    fn end_tag(&mut self) {
        let raw = std::mem::take(&mut self.tag);
        if raw.first() == Some(&b'/') {
            let closing = local_name(raw[1..].trim_ascii());
            if self
                .capture
                .as_ref()
                .is_some_and(|(name, _)| name.as_bytes() == closing)
            {
                let (name, text) = self.capture.take().unwrap();
                let whole = text.len() < MAX_TEXT;
                self.handler
                    .text(&name, &decode(&String::from_utf8_lossy(&text)), whole);
            }
            self.handler
                .close(std::str::from_utf8(closing).unwrap_or(""));
        } else {
            let tag = Tag::parse(&raw);
            self.handler.open(&tag);
            if !raw.ends_with(b"/") && self.capture.is_none() && self.handler.wants_text(tag.name) {
                self.capture = Some((tag.name.to_string(), Vec::new()));
            }
        }
        self.tag = raw;
    }
}

pub struct Tag<'a> {
    /// Element name without its namespace prefix.
    pub name: &'a str,
    rest: &'a [u8],
}

impl<'a> Tag<'a> {
    fn parse(raw: &'a [u8]) -> Self {
        let end = raw
            .iter()
            .position(|b| b.is_ascii_whitespace() || *b == b'/')
            .unwrap_or(raw.len());
        Tag {
            name: std::str::from_utf8(local_name(&raw[..end])).unwrap_or(""),
            rest: &raw[end..],
        }
    }

    /// Attribute names without prefix, and values with entities decoded.
    pub fn attrs(&self) -> impl Iterator<Item = (&'a str, Cow<'a, str>)> {
        let mut rest = self.rest;
        std::iter::from_fn(move || {
            let eq = rest.iter().position(|&b| b == b'=')?;
            let name = rest[..eq].trim_ascii();
            let name = name
                .rsplit(|b| b.is_ascii_whitespace())
                .next()
                .unwrap_or(name);
            let after = rest[eq + 1..].trim_ascii_start();
            let quote = *after.first()?;
            if quote != b'"' && quote != b'\'' {
                return None;
            }
            let len = after[1..].iter().position(|&b| b == quote)?;
            rest = &after[len + 2..];
            let value = match String::from_utf8_lossy(&after[1..=len]) {
                Cow::Borrowed(plain) if !plain.contains('&') => Cow::Borrowed(plain),
                other => Cow::Owned(decode(&other)),
            };
            Some((std::str::from_utf8(local_name(name)).unwrap_or(""), value))
        })
    }

    pub fn attr(&self, name: &str) -> Option<String> {
        self.attrs()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.into_owned())
    }
}

fn local_name(name: &[u8]) -> &[u8] {
    name.iter()
        .rposition(|&b| b == b':')
        .map_or(name, |i| &name[i + 1..])
}

pub fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let found = rest
            .as_bytes()
            .iter()
            .take(12)
            .position(|&b| b == b';')
            .and_then(|end| {
                let c = match &rest[1..end] {
                    "lt" => '<',
                    "gt" => '>',
                    "amp" => '&',
                    "quot" => '"',
                    "apos" => '\'',
                    n => {
                        let n = n.strip_prefix('#')?;
                        let code = match n.strip_prefix(['x', 'X']) {
                            Some(hex) => u32::from_str_radix(hex, 16),
                            None => n.parse(),
                        };
                        char::from_u32(code.ok()?)?
                    }
                };
                Some((c, end + 1))
            });
        let (c, len) = found.unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[len..];
    }
    out.push_str(rest);
    out
}

/// Turns UTF-16 into single bytes. Letters outside ASCII become `?`, which is
/// enough because every check looks for ASCII names.
#[derive(Default)]
pub struct Decoder {
    head: Vec<u8>,
    mode: Mode,
    half: Option<u8>,
}

#[derive(Default, PartialEq)]
enum Mode {
    #[default]
    Start,
    Plain,
    Little,
    Big,
}

impl Decoder {
    fn is_plain(&self) -> bool {
        self.mode == Mode::Plain
    }

    pub fn push(&mut self, b: u8) -> ([u8; 2], usize) {
        match self.mode {
            Mode::Plain => ([b, 0], 1),
            Mode::Start => {
                self.head.push(b);
                match self.head.as_slice() {
                    [0xff] | [0xfe] | [b'<'] | [0] => ([0; 2], 0),
                    // UTF-16 without a byte order mark.
                    [b'<', 0] => {
                        self.mode = Mode::Little;
                        ([b'<', 0], 1)
                    }
                    [0, b'<'] => {
                        self.mode = Mode::Big;
                        ([b'<', 0], 1)
                    }
                    [0xff, 0xfe] => {
                        self.mode = Mode::Little;
                        ([0; 2], 0)
                    }
                    [0xfe, 0xff] => {
                        self.mode = Mode::Big;
                        ([0; 2], 0)
                    }
                    [a, b] => {
                        self.mode = Mode::Plain;
                        ([*a, *b], 2)
                    }
                    _ => {
                        self.mode = Mode::Plain;
                        ([b, 0], 1)
                    }
                }
            }
            Mode::Little | Mode::Big => {
                let Some(first) = self.half.take() else {
                    self.half = Some(b);
                    return ([0; 2], 0);
                };
                let (low, high) = if self.mode == Mode::Little {
                    (first, b)
                } else {
                    (b, first)
                };
                ([if high == 0 && low < 128 { low } else { b'?' }, 0], 1)
            }
        }
    }
}
