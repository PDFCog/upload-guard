use crate::inflate::{inflate, Stop};
use crate::pdftext::Painted;
use crate::{find, Limits, Report};

pub fn check(buf: &[u8], limits: &Limits, report: &mut Report) {
    // Names are looked for everywhere, in the raw file and in everything that
    // unpacks, so nothing depends on finding where objects start and end.
    let mut names = Names::default();
    let mut stream_end = 0;
    let mut last_stream = 0;
    let mut at = 0;
    let mut budget = limits.max_total_bytes;
    let mut work = buf.len() as u64 * 4 + 1024 * 1024;
    let mut damaged = false;
    let mut unreadable = false;
    // Inside an object stream that is not compressed, up to its `endstream`.
    let mut plain_objects = false;
    let mut painted = Painted::default();

    while at < buf.len() {
        let rest = &buf[at..];
        let step = rest
            .iter()
            .position(|&b| b == b's' || b == b'/')
            .unwrap_or(rest.len());
        at += step;
        let rest = &buf[at..];
        if rest.first() == Some(&b'/') {
            at += names.read(rest, at >= stream_end || plain_objects);
            continue;
        }
        if rest.starts_with(b"stream") && buf[..at].ends_with(b"end") {
            plain_objects = false;
            at += 6;
            continue;
        }
        let Some(body) = rest.strip_prefix(b"stream").and_then(stream_body) else {
            at += 1;
            continue;
        };

        // The dictionary is whatever lies between the last stream and this one.
        let gap = if stream_end <= at {
            stream_end
        } else {
            last_stream
        };
        let info = Dict::read(&buf[gap..at], &buf[last_stream..at]);
        at += 6;
        last_stream = at;
        // Not something that only looks like a stream inside another one.
        let outer = at >= stream_end;
        if outer {
            stream_end = find(body, b"endstream").map_or(buf.len(), |e| buf.len() - body.len() + e);
        }

        // The dictionary can be padded or disguised, so the data itself decides.
        let zlib = body.len() > 2
            && body[0] & 0x0f == 8
            && (body[0] as u32 * 256 + body[1] as u32).is_multiple_of(31);
        let mut inflated = false;
        if zlib {
            let max = limits.max_entry_bytes.min(budget);
            let mut inner = Tail::default();
            painted.start();
            let (used, size, result) = inflate(body, true, max, |b| {
                inner.push(b, info.objects, &mut names);
                if !info.objects {
                    painted.push(b);
                }
            });
            inner.finish(info.objects, &mut names);
            painted.finish();
            budget -= size.min(budget);
            work = work.saturating_sub(used as u64);
            if matches!(result, Err(Stop::TooBig)) || work == 0 {
                report.fatal(
                    "zip-bomb",
                    "Compressed data expands to more than the size limit",
                    "",
                );
                break;
            }
            inflated = result.is_ok();
        }
        if !info.objects {
            if outer && !info.filter {
                let end = stream_end
                    .saturating_sub(buf.len() - body.len())
                    .min(body.len());
                painted.start();
                painted.push(&body[..end]);
                painted.finish();
            }
            continue;
        }
        // An object stream holds objects that are seen nowhere else, so it must
        // be read here exactly as a PDF reader would read it.
        if info.filter && info.flate_only {
            damaged |= !inflated;
        } else if info.filter {
            unreadable = true;
        } else {
            plain_objects = true;
        }
    }

    if names.encrypt {
        report.block(
            "encrypted",
            "Encrypted PDF, its contents cannot be fully checked",
            "",
        );
    } else if damaged {
        report.block("corrupt", "Compressed objects are damaged", "");
    } else if unreadable {
        report.block(
            "corrupt",
            "Objects use a compression that cannot be checked",
            "",
        );
    }
    // A scanned page with a text layer draws that text invisibly, over the picture.
    let hidden = if painted.white {
        Some("Has white text with nothing painted behind it")
    } else if painted.tiny {
        Some("Has text too small to read")
    } else if painted.invisible && !names.image {
        Some("Has invisible text")
    } else {
        None
    };
    if let Some(message) = hidden {
        report.warn("hidden-content", message, "");
    }
    if names.script {
        report.block("pdf-javascript", "Contains JavaScript", "");
    }
    if names.launch {
        report.block("pdf-launch", "Can start a program", "");
    }
    if names.attachment {
        report.block("embedded-object", "Contains an attached file", "");
    }
    if names.active {
        report.block(
            "pdf-active-content",
            "Contains rich media or dynamic form content",
            "",
        );
    }
}

#[derive(Default)]
struct Names {
    script: bool,
    launch: bool,
    attachment: bool,
    active: bool,
    encrypt: bool,
    image: bool,
}

impl Names {
    /// `text` starts at a slash. Returns how many bytes the name takes.
    fn read(&mut self, text: &[u8], in_objects: bool) -> usize {
        let (name, len, used) = read_name(text);
        match &name[..len] {
            b"JavaScript" => self.script = true,
            b"Launch" => self.launch = true,
            b"EmbeddedFile" | b"EmbeddedFiles" => self.attachment = true,
            b"RichMedia" => self.active = true,
            b"Encrypt" => self.encrypt = true,
            b"Image" => self.image = true,
            b"XFA" => self.active = true,
            // Too short to look for inside binary data, where it turns up by
            // chance. A script action also needs /JavaScript, which is long.
            b"JS" if in_objects => self.script = true,
            _ => {}
        }
        used
    }

    fn scan(&mut self, text: &[u8], in_objects: bool) {
        let mut at = 0;
        while let Some(step) = text[at..].iter().position(|&b| b == b'/') {
            at += step;
            at += self.read(&text[at..], in_objects);
        }
    }
}

/// Reads a name, turning `#4A` back into `J`. Names of interest are short.
fn read_name(text: &[u8]) -> ([u8; 16], usize, usize) {
    let mut name = [0; 16];
    let (mut len, mut i) = (0, 1);
    while let Some(&b) = text.get(i) {
        if b <= b' ' || b"()<>[]{}/%".contains(&b) {
            break;
        }
        let hex = |j: usize| text.get(j).and_then(|&c| (c as char).to_digit(16));
        let (c, step) = match (b, hex(i + 1), hex(i + 2)) {
            (b'#', Some(h), Some(l)) => ((h * 16 + l) as u8, 3),
            _ => (b, 1),
        };
        if len == name.len() {
            return (name, 0, i);
        }
        name[len] = c;
        len += 1;
        i += step;
    }
    (name, len, i)
}

/// Joins pieces of unpacked text so that a name split between two is still seen.
#[derive(Default)]
struct Tail(Vec<u8>);

impl Tail {
    fn push(&mut self, bytes: &[u8], in_objects: bool, names: &mut Names) {
        self.0.extend_from_slice(bytes);
        // Keep an unfinished last name for the next piece.
        let keep = self
            .0
            .iter()
            .rev()
            .take(64)
            .position(|&b| b == b'/')
            .map_or(0, |p| p + 1);
        let cut = self.0.len() - keep;
        names.scan(&self.0[..cut], in_objects);
        self.0.drain(..cut);
    }

    fn finish(&mut self, in_objects: bool, names: &mut Names) {
        names.scan(&self.0, in_objects);
    }
}

/// What a stream's dictionary says about how to read the stream.
#[derive(Default)]
struct Dict {
    /// An object stream. Readers find these by number, not by `/Type`, so the
    /// two keys every reader needs are enough to count as one.
    objects: bool,
    /// Has a `/Filter` entry.
    filter: bool,
    /// The only filter is Flate, with no predictor to undo afterwards.
    flate_only: bool,
}

impl Dict {
    /// `gap` starts where the stream before this one ended. `wide` also takes
    /// in that stream, and is used when `gap` does not end in a dictionary
    /// that can be read with confidence.
    fn read(gap: &[u8], wide: &[u8]) -> Self {
        let names = dict_names(gap).unwrap_or_else(|| {
            let mut all = DictNames::default();
            let mut at = 0;
            while let Some(step) = wide[at..].iter().position(|&b| b == b'/') {
                at += step;
                let (name, len, used) = read_name(&wide[at..]);
                all.add(&name[..len]);
                at += used;
            }
            all
        });
        Dict {
            objects: names.objstm || (names.n && names.first),
            filter: names.filter,
            flate_only: names.flate == 1 && names.filters == 1 && !names.params,
        }
    }
}

#[derive(Default)]
struct DictNames {
    objstm: bool,
    n: bool,
    first: bool,
    filter: bool,
    params: bool,
    flate: usize,
    filters: usize,
}

impl DictNames {
    fn add(&mut self, name: &[u8]) {
        match name {
            b"ObjStm" => self.objstm = true,
            b"N" => self.n = true,
            b"First" => self.first = true,
            b"Filter" => self.filter = true,
            b"DecodeParms" | b"DP" | b"Predictor" => self.params = true,
            b"FlateDecode" | b"Fl" => {
                self.flate += 1;
                self.filters += 1;
            }
            b"AHx" | b"A85" | b"LZW" | b"RL" | b"CCF" | b"DCT" | b"Crypt" => self.filters += 1,
            n if n.len() > 6 && n.ends_with(b"Decode") => self.filters += 1,
            _ => {}
        }
    }
}

/// Reads PDF syntax up to a `stream` keyword and returns the names inside the
/// dictionary that ends there. Strings and comments are skipped properly, so
/// text inside them cannot pass for part of the dictionary. Returns `None`
/// when the text does not end in one complete dictionary.
fn dict_names(text: &[u8]) -> Option<DictNames> {
    let mut names = DictNames::default();
    let mut depth = 0usize;
    let mut closed = false;
    let mut at = 0;
    while at < text.len() {
        let b = text[at];
        at += 1;
        if b <= b' ' {
            continue;
        }
        let was_closed = std::mem::take(&mut closed);
        match b {
            b'%' => {
                at += text[at..]
                    .iter()
                    .position(|&c| c == b'\n' || c == b'\r')
                    .unwrap_or(text.len() - at);
                closed = was_closed;
            }
            b'(' => {
                let mut open = 1;
                while open > 0 {
                    match *text.get(at)? {
                        b'\\' => at += 1,
                        b'(' => open += 1,
                        b')' => open -= 1,
                        _ => {}
                    }
                    at += 1;
                }
            }
            b'<' if text.get(at) == Some(&b'<') => {
                at += 1;
                if depth == 0 {
                    names = DictNames::default();
                }
                depth += 1;
            }
            b'<' => at += text[at..].iter().position(|&c| c == b'>')? + 1,
            b'>' if text.get(at) == Some(&b'>') => {
                at += 1;
                depth = depth.checked_sub(1)?;
                closed = depth == 0;
            }
            b'/' if depth > 0 => {
                let (name, len, used) = read_name(&text[at - 1..]);
                names.add(&name[..len]);
                at += used - 1;
            }
            _ => {}
        }
    }
    closed.then_some(names)
}

/// The data after a `stream` keyword. Readers skip to the next line whatever
/// is left on this one, so spaces before the line end are accepted too.
fn stream_body(rest: &[u8]) -> Option<&[u8]> {
    let pad = rest
        .iter()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .count();
    let rest = &rest[pad..];
    rest.strip_prefix(b"\r\n")
        .or(rest.strip_prefix(b"\n"))
        .or(rest.strip_prefix(b"\r"))
}
