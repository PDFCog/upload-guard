use crate::inflate::{inflate, Stop};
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

    while at < buf.len() {
        let rest = &buf[at..];
        let step = rest
            .iter()
            .position(|&b| b == b's' || b == b'/')
            .unwrap_or(rest.len());
        at += step;
        let rest = &buf[at..];
        if rest.first() == Some(&b'/') {
            at += names.read(rest, at >= stream_end);
            continue;
        }
        let Some(body) = rest.strip_prefix(b"stream").and_then(|r| {
            r.strip_prefix(b"\n")
                .or(r.strip_prefix(b"\r\n"))
                .or(r.strip_prefix(b"\r"))
        }) else {
            at += 1;
            continue;
        };
        if buf[..at].ends_with(b"end") {
            at += 6;
            continue;
        }

        // The dictionary sits between the last stream keyword and this one.
        let before = &buf[at.saturating_sub(4096).max(last_stream)..at];
        last_stream = at;
        let dict = &before[rfind(before, b"obj").unwrap_or(0)..];
        let info = Dict::read(dict);
        at += 6;
        if at >= stream_end {
            stream_end = find(body, b"endstream").map_or(buf.len(), |e| buf.len() - body.len() + e);
        }
        // The dictionary can be padded or disguised, so the data itself decides.
        let zlib = body.len() > 2
            && body[0] & 0x0f == 8
            && (body[0] as u32 * 256 + body[1] as u32).is_multiple_of(31);
        if info.flate == 0 && !zlib {
            if info.objects {
                // Not compressed: its names are plain text, unless it uses another filter.
                unreadable |= info.filters > 0;
                names.scan(
                    &body[..find(body, b"endstream").unwrap_or(body.len())],
                    true,
                );
            }
            continue;
        }
        let max = limits.max_entry_bytes.min(budget);
        let mut inner = Tail::default();
        let (used, size, result) =
            inflate(body, true, max, |b| inner.push(b, info.objects, &mut names));
        inner.finish(info.objects, &mut names);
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
        damaged |= info.objects && matches!(result, Err(Stop::Damaged));
        unreadable |= info.objects && (info.filters > 1 || info.predictor);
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

#[derive(Default)]
struct Dict {
    objects: bool,
    flate: usize,
    filters: usize,
    predictor: bool,
}

impl Dict {
    fn read(text: &[u8]) -> Self {
        let mut d = Dict::default();
        let mut at = 0;
        while let Some(step) = text[at..].iter().position(|&b| b == b'/') {
            at += step;
            let (name, len, used) = read_name(&text[at..]);
            at += used;
            match &name[..len] {
                b"ObjStm" => d.objects = true,
                b"FlateDecode" | b"Fl" => {
                    d.flate += 1;
                    d.filters += 1;
                }
                b"Predictor" => d.predictor = true,
                n if n.ends_with(b"Decode") => d.filters += 1,
                _ => {}
            }
        }
        d
    }
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}
