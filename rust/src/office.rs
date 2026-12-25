use crate::inflate::{inflate, Stop};
use crate::xml::{Handler, Reader, Tag};
use crate::{zip, FileType, Limits, Report};

/// Small parts can compress very well without being an attack.
const RATIO_FLOOR: u64 = 10 * 1024 * 1024;
const LAST_ROW: u64 = 1_048_576;

pub fn check(buf: &[u8], limits: &Limits, report: &mut Report) -> FileType {
    let entries = match zip::read(buf, limits) {
        Ok(entries) => entries,
        Err(f) => {
            report.fatal(f.code, f.message, &f.part);
            return FileType::Unknown;
        }
    };

    // The declared main part decides the type, so read that list first.
    let mut types = Vec::new();
    if let Some(e) = entries.iter().find(|e| e.key == "[content_types].xml") {
        let mut keep = |b: &[u8]| {
            if types.len() < 1024 * 1024 {
                types.extend(b.iter().filter(|&&c| c != 0).map(u8::to_ascii_lowercase));
            }
        };
        if e.deflated {
            // A damaged list simply leaves the type unknown.
            let _ = inflate(e.data, false, limits.max_entry_bytes, keep);
        } else {
            keep(e.data);
        }
    }
    let kind = [
        (FileType::Xlsx, "xl/", ["spreadsheetml", "ms-excel"]),
        (FileType::Docx, "word/", ["wordprocessingml", "ms-word"]),
        (FileType::Pptx, "ppt/", ["presentationml", "ms-powerpoint"]),
    ]
    .into_iter()
    .find(|(_, dir, names)| {
        names
            .iter()
            .any(|n| crate::find(&types, n.as_bytes()).is_some())
            && entries.iter().any(|e| e.key.starts_with(dir))
    })
    .map_or(FileType::Unknown, |k| k.0);
    if kind == FileType::Unknown {
        report.fatal(
            "unsupported-type",
            "ZIP file is not a Word, Excel or PowerPoint file",
            "",
        );
        return kind;
    }

    let mut total = 0u64;
    for e in entries.iter().filter(|e| !e.key.ends_with('/')) {
        check_name(&e.key, &e.name, report);
        // Stop as soon as a part has grown more than any real one does.
        let ratio_cap = (e.data.len() as u64)
            .saturating_mul(limits.max_ratio)
            .max(RATIO_FLOOR);
        let max = limits
            .max_entry_bytes
            .min(limits.max_total_bytes - total)
            .min(ratio_cap);
        let named_xml = [".xml", ".rels", ".vml"].iter().any(|x| e.key.ends_with(x));
        let part = Part {
            kind,
            name: &e.name,
            named_xml,
            limits,
            report,
            merged: 0,
            validated: 0,
            field: String::new(),
        };
        let mut scan = Scan::Start(part);
        let size = if e.deflated {
            let (_, size, result) = inflate(e.data, false, max, |b| scan.push(b, named_xml));
            if result.is_ok() {
                scan.finish();
            }
            match result {
                Err(Stop::TooBig) => {
                    report.fatal("zip-bomb", "Expands to more than the size limit", &e.name);
                    return kind;
                }
                Err(Stop::Damaged) => {
                    report.fatal("corrupt", "Compressed data is damaged", &e.name);
                    return kind;
                }
                Ok(()) => size,
            }
        } else {
            scan.push(e.data, named_xml);
            scan.finish();
            e.data.len() as u64
        };
        total += size;
    }
    kind
}

fn check_name(key: &str, name: &str, report: &mut Report) {
    if key.ends_with("vbaproject.bin") || key.contains("/macrosheets/") {
        report.block("macro", "Contains macros", name);
    }
    if key.contains("/activex/") && key.ends_with(".bin") {
        report.block("activex", "Contains an ActiveX control", name);
    }
    if key.contains("/embeddings/") {
        embedded(key, name, report);
    }
    if key == "xl/workbook.bin" {
        report.block(
            "legacy-office",
            "Binary .xlsb workbook, its contents cannot be checked",
            name,
        );
    }
}

/// Charts keep their data in a small embedded workbook, which is harmless.
fn embedded(key: &str, name: &str, report: &mut Report) {
    if [".xlsx", ".docx", ".pptx"].iter().any(|x| key.ends_with(x)) {
        report.warn(
            "embedded-object",
            "Contains an embedded Office file, which was not checked",
            name,
        );
    } else {
        report.block("embedded-object", "Contains an embedded file", name);
    }
}

/// Decides from the first bytes whether a part is XML, whatever it is called.
enum Scan<'a> {
    Start(Part<'a>),
    Xml(Box<Reader<Part<'a>>>),
    Skip,
}

impl Scan<'_> {
    fn push(&mut self, bytes: &[u8], named_xml: bool) {
        if bytes.is_empty() {
            return;
        }
        if let Scan::Start(_) = self {
            let head = bytes
                .strip_prefix(b"\xef\xbb\xbf")
                .unwrap_or(bytes)
                .trim_ascii_start();
            let is_xml = named_xml
                || head.starts_with(b"<")
                || bytes.starts_with(b"\xff\xfe<")
                || bytes.starts_with(b"\xfe\xff\0<");
            let Scan::Start(part) = std::mem::replace(self, Scan::Skip) else {
                return;
            };
            if is_xml {
                *self = Scan::Xml(Box::new(Reader::new(part)));
            }
        }
        if let Scan::Xml(reader) = self {
            reader.push(bytes);
        }
    }

    fn finish(self) {
        if let Scan::Xml(reader) = self {
            reader.finish();
        }
    }
}

struct Part<'a> {
    kind: FileType,
    name: &'a str,
    /// False for a part that only looks like XML from its first bytes.
    named_xml: bool,
    limits: &'a Limits,
    report: &'a mut Report,
    merged: u64,
    validated: u64,
    /// First letters of the current Word field, which can be split over runs.
    field: String,
}

impl Part<'_> {
    fn block(&mut self, code: &'static str, message: &str) {
        self.report.block(code, message, self.name);
    }

    fn relationship(&mut self, tag: &Tag) {
        let get = |n| tag.attr(n).unwrap_or_default();
        let (kind, target, mode) = (
            get("Type").to_ascii_lowercase(),
            get("Target"),
            get("TargetMode"),
        );
        if kind.ends_with("/vbaproject") || kind.ends_with("macrosheet") {
            self.block("macro", "Contains macros");
        }
        if !mode.eq_ignore_ascii_case("external") {
            if kind.ends_with("/oleobject") || kind.ends_with("/package") {
                embedded(&target.to_ascii_lowercase(), self.name, self.report);
            }
            return;
        }
        let place = Place::of(&target);
        if kind.ends_with("/hyperlink") {
            if place == Place::Script || place == Place::FileServer {
                self.block(
                    "unsafe-link",
                    "Contains a link that can run code or reach a file server",
                );
            }
        } else if place == Place::Disk || kind.ends_with("/externallinkpath") {
            // Paths to the author's own disk are common and do nothing elsewhere.
            self.report.warn(
                "external-reference",
                "Refers to another file or workbook",
                self.name,
            );
        } else {
            self.block(
                "external-content",
                "Loads content from outside the file when opened",
            );
        }
    }

    fn cells(&mut self, tag: &Tag) {
        for (name, value) in tag.attrs() {
            let named = matches!(name, "id" | "name" | "displayName" | "uid");
            if named
                && ["__proto__", "constructor", "prototype"]
                    .iter()
                    .any(|k| value.eq_ignore_ascii_case(k))
            {
                self.block("unsafe-name", "A name can corrupt JavaScript objects");
            }
            match (tag.name, name) {
                ("mergeCell", "ref") | ("f", "ref") => {
                    self.merged = self.merged.saturating_add(range_cells(&value))
                }
                ("dataValidation", "sqref") => {
                    for r in value.split_ascii_whitespace() {
                        self.validated = self.validated.saturating_add(range_cells(r));
                    }
                }
                ("row", "r") if value.parse::<u64>().is_ok_and(|n| n > LAST_ROW) => {
                    self.block("huge-range", "A row number is larger than Excel allows");
                }
                _ => {}
            }
        }
        // Whole-column validation rules are normal, so they get more room.
        if self.merged > self.limits.max_range_cells
            || self.validated / 4 > self.limits.max_range_cells
        {
            self.block("huge-range", "Cell ranges cover more cells than the limit");
        }
    }
}

impl Handler for Part<'_> {
    fn open(&mut self, tag: &Tag) {
        if tag.name == "Relationship" {
            return self.relationship(tag);
        }
        match self.kind {
            // Cells and values are most of a sheet and carry nothing to check.
            FileType::Xlsx if !matches!(tag.name, "c" | "v" | "t" | "si") => {
                if tag.name == "ddeLink" {
                    self.block(
                        "unsafe-formula",
                        "Contains a DDE link that can run a program",
                    );
                }
                self.cells(tag);
            }
            FileType::Docx => match tag.name {
                "fldChar" if tag.attr("fldCharType").as_deref() == Some("begin") => {
                    self.field.clear()
                }
                "fldSimple" => {
                    self.field.clear();
                    self.text("instrText", &tag.attr("instr").unwrap_or_default());
                    self.field.clear();
                }
                _ => {}
            },
            FileType::Pptx if tag.name.starts_with("hlink") => {
                let action = tag.attr("action").unwrap_or_default().to_ascii_lowercase();
                if action.starts_with("ppaction://program")
                    || action.starts_with("ppaction://macro")
                {
                    self.block("unsafe-link", "Contains a link that can run a program");
                }
            }
            _ => {}
        }
    }

    fn wants_text(&self, element: &str) -> bool {
        match self.kind {
            FileType::Xlsx => matches!(element, "f" | "definedName"),
            FileType::Docx => element == "instrText",
            _ => false,
        }
    }

    fn text(&mut self, element: &str, text: &str) {
        if self.kind == FileType::Docx {
            if self.field.len() < 64 {
                self.field.extend(text.chars().take(64));
            }
            let word = self
                .field
                .trim_start()
                .split(|c: char| !c.is_ascii_alphabetic())
                .next()
                .unwrap_or("");
            if word.eq_ignore_ascii_case("DDE") || word.eq_ignore_ascii_case("DDEAUTO") {
                self.block("dde-field", "Contains a field that can run a program");
            }
            return;
        }
        if unsafe_formula(text) {
            self.block(
                "unsafe-formula",
                "A formula can fetch data or run a program",
            );
        }
        if element == "definedName" {
            let range = text.rsplit('!').next().unwrap_or("");
            if range_cells(range) / 4 > self.limits.max_range_cells {
                self.block(
                    "huge-range",
                    "A named range covers more cells than the limit",
                );
            }
        }
    }

    fn doctype(&mut self, html: bool) {
        // Word files can carry a chunk of HTML, which no XML parser reads.
        if html && !self.named_xml {
            return;
        }
        self.block("xml-entity", "XML declares a document type or entities");
    }

    fn unreadable(&mut self) {
        self.report.fatal(
            "corrupt",
            "XML is damaged or uses an unexpected encoding",
            self.name,
        );
    }
}

#[derive(PartialEq)]
enum Place {
    Web,
    Disk,
    FileServer,
    Script,
}

impl Place {
    fn of(target: &str) -> Self {
        let t = target.trim().to_ascii_lowercase();
        if ["javascript:", "vbscript:", "data:", "ms-", "search-ms:"]
            .iter()
            .any(|s| t.starts_with(s))
        {
            return Place::Script;
        }
        if t.starts_with("\\\\") {
            return Place::FileServer;
        }
        if let Some(path) = t.strip_prefix("file:") {
            // file:///C:/x and file://localhost/x are local, file://host/x is another computer.
            let path = path.replace('\\', "/");
            let host = path
                .strip_prefix("//")
                .map(|p| p.split('/').next().unwrap_or(""));
            return if matches!(host, None | Some("" | "localhost")) && !path.starts_with("////") {
                Place::Disk
            } else {
                Place::FileServer
            };
        }
        if t.starts_with("//") || t.contains("://") || t.starts_with("mhtml:") {
            Place::Web
        } else {
            Place::Disk
        }
    }
}

/// In a formula, `|` outside quotes only ever means DDE.
fn unsafe_formula(text: &str) -> bool {
    let mut quote = None;
    let mut word = String::new();
    for c in text.chars() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '|' => return true,
            '(' => {
                let name = word.rsplit("_xlfn.").next().unwrap_or("");
                if [
                    "WEBSERVICE",
                    "IMAGE",
                    "RTD",
                    "CALL",
                    "REGISTER",
                    "REGISTER.ID",
                    "EXEC",
                ]
                .iter()
                .any(|f| name.eq_ignore_ascii_case(f))
                {
                    return true;
                }
            }
            _ => {}
        }
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
            word.push(c);
        } else if !c.is_whitespace() {
            word.clear();
        }
    }
    false
}

fn range_cells(range: &str) -> u64 {
    let point = |s: &str| {
        let s = s.replace('$', "");
        let split = s.find(|c: char| c.is_ascii_digit()).unwrap_or(s.len());
        let (letters, digits) = s.split_at(split);
        if letters.is_empty()
            || letters.len() > 7
            || !letters.bytes().all(|b| b.is_ascii_alphabetic())
        {
            return None;
        }
        let col = letters.bytes().fold(0u64, |n, b| {
            n * 26 + (b.to_ascii_uppercase() - b'A') as u64 + 1
        });
        Some((col, digits.parse::<u64>().ok()?))
    };
    let Some((a, b)) = range.split_once(':') else {
        return 1;
    };
    let (Some(a), Some(b)) = (point(a), point(b)) else {
        return 1;
    };
    (a.0.abs_diff(b.0) + 1).saturating_mul(a.1.abs_diff(b.1).saturating_add(1))
}
