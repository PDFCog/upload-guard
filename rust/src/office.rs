use crate::inflate::{inflate, Stop};
use crate::visible::{Doc, Run};
use crate::xml::{Handler, Reader, Tag};
use crate::{zip, FileType, Limits, Report};

/// Small parts can compress very well without being an attack.
const RATIO_FLOOR: u64 = 10 * 1024 * 1024;
const LAST_ROW: u64 = 1_048_576;
/// Longer than any real field code.
const MAX_FIELD: usize = 4096;

/// An Office file inside an Office file is checked too, this many levels down.
const MAX_DEPTH: usize = 2;
/// An embedded file is unpacked whole before it is checked, so it has a size limit.
const MAX_NESTED: usize = 32 * 1024 * 1024;

pub fn check(buf: &[u8], limits: &Limits, report: &mut Report) -> FileType {
    let mut doc = Doc::new(report.want_text);
    let kind = archive(buf, limits, report, &mut doc, "", 0, &mut 0);
    doc.finish(kind, report);
    kind
}

/// `outer` names the embedded file being checked, and is empty for the upload
/// itself. `total` counts everything unpacked so far, at every level.
fn archive(
    buf: &[u8],
    limits: &Limits,
    report: &mut Report,
    doc: &mut Doc,
    outer: &str,
    depth: usize,
    total: &mut u64,
) -> FileType {
    let path = |name: &str| match outer {
        "" => name.to_string(),
        _ => format!("{outer} > {name}"),
    };
    let entries = match zip::read(buf, limits) {
        Ok(entries) => entries,
        Err(f) => {
            report.fatal(f.code, f.message, &path(&f.part));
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
        if depth == 0 {
            report.fatal(
                "unsupported-type",
                "ZIP file is not a Word, Excel or PowerPoint file",
                "",
            );
        }
        return kind;
    }

    for e in entries.iter().filter(|e| !e.key.ends_with('/')) {
        let name = &path(&e.name);
        check_name(&e.key, name, report);
        // Stop as soon as a part has grown more than any real one does.
        let ratio_cap = (e.data.len() as u64)
            .saturating_mul(limits.max_ratio)
            .max(RATIO_FLOOR);
        let max = limits
            .max_entry_bytes
            .min(limits.max_total_bytes.saturating_sub(*total))
            .min(ratio_cap);
        let named_xml = [".xml", ".rels", ".vml"].iter().any(|x| e.key.ends_with(x));
        let part = Part {
            kind,
            name,
            named_xml,
            limits,
            report,
            doc: &mut *doc,
            top: depth == 0,
            run: Run::default(),
            merged: 0,
            validated: 0,
            field: String::new(),
            hidden: false,
        };
        let mut scan = Scan::Start(part);
        let size = if e.deflated {
            let (_, size, result) = inflate(e.data, false, max, |b| scan.push(b, named_xml));
            match result {
                Err(Stop::TooBig) => {
                    report.fatal("zip-bomb", "Expands to more than the size limit", name);
                    return kind;
                }
                Err(Stop::Damaged) => {
                    report.fatal("corrupt", "Compressed data is damaged", name);
                    return kind;
                }
                Ok(()) => size,
            }
        } else {
            scan.push(e.data, named_xml);
            e.data.len() as u64
        };
        *total += size;

        // A part that is itself a ZIP is a file inside the file. An Office
        // file, such as the workbook behind a chart, is checked like the upload.
        let mut checked = false;
        if let Some(inner) = scan.finish() {
            if inner.len() > MAX_NESTED || depth == MAX_DEPTH {
                report.block(
                    "embedded-object",
                    "Contains an embedded file that is too large or too deeply nested to check",
                    name,
                );
                continue;
            }
            // What an embedded file holds is not part of the visible text.
            let mut nested = Doc::new(false);
            checked = archive(&inner, limits, report, &mut nested, name, depth + 1, total)
                != FileType::Unknown;
            nested.finish(kind, report);
            if !checked {
                report.block("embedded-object", "Contains an embedded file", name);
                continue;
            }
        }
        if e.key.contains("/embeddings/") && !checked {
            report.block("embedded-object", "Contains an embedded file", name);
        }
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
    if key == "xl/workbook.bin" {
        report.block(
            "legacy-office",
            "Binary .xlsb workbook, its contents cannot be checked",
            name,
        );
    }
}

/// Decides from the first bytes whether a part is XML, whatever it is called.
enum Scan<'a> {
    Start(Part<'a>),
    Xml(Box<Reader<Part<'a>>>),
    /// A ZIP file, kept whole so that it can be checked afterwards.
    Zip(Vec<u8>),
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
            } else if bytes.starts_with(b"PK\x03\x04") {
                *self = Scan::Zip(Vec::new());
            }
        }
        match self {
            Scan::Xml(reader) => reader.push(bytes),
            // One byte past the limit is enough to know it is too large.
            Scan::Zip(kept) if kept.len() <= MAX_NESTED => kept.extend_from_slice(bytes),
            _ => {}
        }
    }

    /// Returns the part's bytes if it turned out to be a ZIP file.
    fn finish(self) -> Option<Vec<u8>> {
        match self {
            Scan::Xml(reader) => {
                reader.finish();
                None
            }
            Scan::Zip(kept) => Some(kept),
            _ => None,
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
    doc: &'a mut Doc,
    /// Part of the upload itself, not of a file embedded in it.
    top: bool,
    /// What is known about the text being read now.
    run: Run,
    merged: u64,
    validated: u64,
    /// Code of the current Word field, which can be split over runs.
    field: String,
    /// Hidden content was already reported for this part.
    hidden: bool,
}

impl Part<'_> {
    /// Content a person does not see but a program, or a language model, reads.
    /// Reported once for each part, as a warning: hidden sheets and text are common in honest files.
    fn hidden(&mut self, message: &str) {
        if !self.hidden {
            self.hidden = true;
            self.report.warn("hidden-content", message, self.name);
        }
    }

    fn block(&mut self, code: &'static str, message: &str) {
        self.report.block(code, message, self.name);
    }

    /// Checks where a finished Word field points, then forgets it.
    fn end_field(&mut self) {
        let code = std::mem::take(&mut self.field);
        let word = field_word(&code).to_ascii_uppercase();
        let places: Vec<Place> = field_args(&code[word.len()..])
            .iter()
            .map(|arg| Place::of(arg))
            .collect();
        match word.as_str() {
            "INCLUDEPICTURE" | "INCLUDETEXT" | "IMPORT" | "LINK" => {
                // With nothing to read, the address comes from a nested field
                // and is only known when Word opens the file.
                if places.is_empty() || places.iter().any(|p| *p != Place::Disk) {
                    self.block(
                        "external-content",
                        "A field loads content from outside the file",
                    );
                } else {
                    self.report.warn(
                        "external-reference",
                        "A field refers to another file",
                        self.name,
                    );
                }
            }
            "HYPERLINK"
                if places.contains(&Place::Script) || places.contains(&Place::FileServer) =>
            {
                self.block(
                    "unsafe-link",
                    "Contains a link that can run code or reach a file server",
                );
            }
            _ => {}
        }
    }

    fn relationship(&mut self, tag: &Tag) {
        // A strict reader refuses a repeated attribute and a loose one takes
        // the last, so there is no single answer to what this tag says.
        let mut seen: Vec<&str> = Vec::new();
        for (name, _) in tag.attrs() {
            if seen.contains(&name) {
                return self.unreadable();
            }
            seen.push(name);
        }
        let get = |n| tag.attr(n).unwrap_or_default();
        if self.top && self.name == "xl/_rels/workbook.xml.rels" {
            self.doc.sheet_file(&get("Id"), &get("Target"));
        }
        let (kind, target, mode) = (
            get("Type").to_ascii_lowercase(),
            get("Target"),
            get("TargetMode"),
        );
        if kind.ends_with("/vbaproject") || kind.ends_with("macrosheet") {
            self.block("macro", "Contains macros");
        }
        if !mode.eq_ignore_ascii_case("external") {
            // An embedded Office file is judged by its contents, not here.
            let target = target.to_ascii_lowercase();
            let office = [".xlsx", ".docx", ".pptx"]
                .iter()
                .any(|x| target.ends_with(x));
            if (kind.ends_with("/oleobject") || kind.ends_with("/package")) && !office {
                self.block("embedded-object", "Contains an embedded file");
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
        self.run.open(self.kind, self.name, tag, self.doc);
        match self.kind {
            // Cells and values are most of a sheet and carry nothing to check.
            FileType::Xlsx if !matches!(tag.name, "c" | "v" | "t" | "si") => {
                match tag.name {
                    "ddeLink" => self.block(
                        "unsafe-formula",
                        "Contains a DDE link that can run a program",
                    ),
                    "webPr" => self.block(
                        "external-content",
                        "Contains a web query that fetches data from another server",
                    ),
                    "connection" => {
                        let on_open = tag.attr("refreshOnLoad").unwrap_or_default();
                        if on_open == "1" || on_open.eq_ignore_ascii_case("true") {
                            self.block(
                                "external-content",
                                "A data connection is refreshed when the file is opened",
                            );
                        } else {
                            self.report.warn(
                                "external-reference",
                                "Has a connection to outside data",
                                self.name,
                            );
                        }
                    }
                    "sheet" => {
                        let state = tag.attr("state").unwrap_or_default();
                        let hidden = state == "hidden" || state == "veryHidden";
                        if hidden {
                            self.hidden("Has a hidden sheet");
                        }
                        if self.top && self.name == "xl/workbook.xml" {
                            let id = tag.attr("id").unwrap_or_default();
                            self.doc.sheet(&id, hidden);
                        }
                    }
                    _ => {}
                }
                self.cells(tag);
            }
            FileType::Docx => match tag.name {
                // A field's code ends at "separate" or "end", or where a field
                // nested inside it begins.
                "fldChar" => self.end_field(),
                "fldSimple" => {
                    self.end_field();
                    self.text("instrText", &tag.attr("instr").unwrap_or_default(), true);
                    self.end_field();
                }
                // Styles only describe formatting that text may use, so they are
                // judged where text uses them.
                "vanish" | "webHidden" if !self.name.ends_with("styles.xml") && on(tag) => {
                    self.hidden("Has text marked as hidden");
                }
                // Font size is in half points: 1 point or less cannot be read.
                "sz" if !self.name.ends_with("styles.xml")
                    && tag
                        .attr("val")
                        .and_then(|v| v.parse::<u32>().ok())
                        .is_some_and(|v| v <= 2) =>
                {
                    self.hidden("Has text too small to read");
                }
                _ => {}
            },
            // In hundredths of a point.
            FileType::Pptx
                if matches!(tag.name, "rPr" | "defRPr")
                    && tag
                        .attr("sz")
                        .and_then(|v| v.parse::<u32>().ok())
                        .is_some_and(|v| v <= 100) =>
            {
                self.hidden("Has text too small to read");
            }
            FileType::Pptx
                if tag.name == "sld"
                    && tag.attr("show").is_some_and(|v| v == "0" || v == "false") =>
            {
                self.hidden("Has a hidden slide");
            }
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
            FileType::Xlsx => {
                matches!(element, "f" | "definedName")
                    || (self.top && self.doc.want && matches!(element, "v" | "t"))
            }
            FileType::Docx => matches!(element, "instrText" | "t"),
            FileType::Pptx => self.top && self.doc.want && element == "t",
            _ => false,
        }
    }

    fn close(&mut self, name: &str) {
        self.run.close(self.kind, name);
    }

    fn text(&mut self, element: &str, text: &str, whole: bool) {
        if matches!(element, "t" | "v") {
            if let Some(message) = self
                .run
                .text(self.kind, self.name, element, text, self.top, self.doc)
            {
                self.hidden(message);
            }
            return;
        }
        if self.kind == FileType::Docx {
            // Spaces before the field's name do not count, however many.
            let text = if self.field.is_empty() {
                text.trim_start()
            } else {
                text
            };
            let room = MAX_FIELD.saturating_sub(self.field.len());
            self.field.extend(text.chars().take(room));
            let word = field_word(&self.field);
            if word.eq_ignore_ascii_case("DDE") || word.eq_ignore_ascii_case("DDEAUTO") {
                self.block("dde-field", "Contains a field that can run a program");
            }
            return;
        }
        if !whole {
            // Excel stops at 8,192 characters, so nothing real is this long.
            self.block("unsafe-formula", "A formula is too long to be checked");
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

/// The name of a Word field: the first word of its code.
/// A Word on/off property is on unless its value says otherwise.
fn on(tag: &Tag) -> bool {
    !matches!(tag.attr("val").as_deref(), Some("0" | "false" | "off"))
}

fn field_word(code: &str) -> &str {
    code.split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or("")
}

/// The file names and addresses in a field's code. Switches such as `\d` are
/// left out, and `\\` is turned back into one backslash.
fn field_args(code: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut chars = code.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let quoted = c == '"';
        if quoted {
            chars.next();
        }
        let mut arg = String::new();
        let mut switch = false;
        while let Some(c) = chars.next() {
            match c {
                '"' if quoted => break,
                c if !quoted && c.is_whitespace() => break,
                '\\' => match chars.peek() {
                    Some('\\') | Some('"') => arg.extend(chars.next()),
                    _ if arg.is_empty() && !quoted => switch = true,
                    _ => arg.push(c),
                },
                c => arg.push(c),
            }
        }
        if !switch && !arg.is_empty() {
            args.push(arg);
        }
    }
    args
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
