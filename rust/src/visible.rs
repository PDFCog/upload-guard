//! Works out which text in an Office file a person would see: warns about the
//! rest, and on request collects the visible text.

use crate::xml::{Decoder, Tag};
use crate::{FileType, Report};
use std::collections::{HashMap, HashSet};

/// The most text that is returned.
const MAX_TEXT: usize = 2 * 1024 * 1024;
const MAX_CELLS: usize = 300_000;
/// Excel keeps each distinct string once, apart from the cells that show it.
const MAX_STRINGS: usize = 500_000;
const MAX_STRING_BYTES: usize = 4 * MAX_TEXT;
const MAX_STYLES: usize = 10_000;

/// What has been learnt from the parts read so far. Parts come in any order, so
/// anything that depends on another part is settled at the end.
#[derive(Default)]
pub struct Doc {
    pub want: bool,
    size: usize,
    truncated: bool,
    /// Word and PowerPoint: text of each part, in pieces with the Word styles used.
    pieces: Vec<(String, Vec<Piece>)>,
    /// Word styles that hide text, and what each style is based on.
    hidden_styles: HashSet<String>,
    based_on: HashMap<String, String>,
    /// Excel.
    shared: Vec<String>,
    shared_size: usize,
    sheets: Vec<(String, bool)>,
    files: HashMap<String, String>,
    cells: Vec<Cell>,
    white_fonts: Vec<bool>,
    filled: Vec<bool>,
    silent_formats: HashSet<u32>,
    formats: Vec<(usize, usize, u32)>,
}

struct Piece {
    text: String,
    styles: [String; 2],
}

struct Cell {
    part: String,
    row: u64,
    style: usize,
    shared: bool,
    value: String,
}

/// Where the reader is inside one part.
#[derive(Default)]
pub struct Run {
    hidden: bool,
    white: bool,
    run_shaded: bool,
    paragraph_shaded: bool,
    cell_shaded: bool,
    dark_page: bool,
    /// Tables we are inside, and how many of them have a table style, which may
    /// shade cells in ways that are not read here.
    tables: Vec<bool>,
    styles: [String; 2],
    /// styles.xml: the style being defined, and which list is being read.
    defining: String,
    list: &'static str,
    /// A sheet: the current cell, row and hidden columns.
    row: u64,
    row_hidden: bool,
    column: u64,
    hidden_columns: Vec<(u64, u64)>,
    style: usize,
    shared: bool,
    slide_hidden: bool,
}

fn white(value: &str) -> bool {
    let v = value.as_bytes();
    // RRGGBB, or AARRGGBB as Excel writes it.
    v.len() >= 6
        && v[v.len() - 6..]
            .chunks(2)
            .all(|c| c[0].eq_ignore_ascii_case(&b'F'))
}

fn number<T: std::str::FromStr>(tag: &Tag, name: &str) -> Option<T> {
    tag.attr(name).and_then(|v| v.parse().ok())
}

fn yes(tag: &Tag, name: &str) -> bool {
    matches!(tag.attr(name).as_deref(), Some("1" | "true" | "on"))
}

impl Run {
    pub fn open(&mut self, kind: FileType, part: &str, tag: &Tag, doc: &mut Doc) {
        match kind {
            FileType::Docx if part.ends_with("styles.xml") => self.word_style(tag, doc),
            FileType::Docx => self.word(part, tag, doc),
            FileType::Xlsx if part.ends_with("styles.xml") => self.excel_style(tag, doc),
            FileType::Xlsx => self.sheet(tag),
            FileType::Pptx => match tag.name {
                "sld" => {
                    self.slide_hidden = matches!(tag.attr("show").as_deref(), Some("0" | "false"))
                }
                "r" => self.hidden = false,
                "rPr" => self.hidden = number::<u32>(tag, "sz").is_some_and(|v| v <= 100),
                "p" => doc.piece(part, "\n", &self.styles),
                _ => {}
            },
            _ => {}
        }
    }

    fn word(&mut self, part: &str, tag: &Tag, doc: &mut Doc) {
        let val = || tag.attr("val").unwrap_or_default();
        let on = || !matches!(tag.attr("val").as_deref(), Some("0" | "false" | "off"));
        let shaded = || {
            tag.attr("fill").is_some_and(|f| f != "auto" && !white(&f))
                || tag.attr("themeFill").is_some()
        };
        match tag.name {
            "background" => {
                self.dark_page = tag.attr("color").is_some_and(|c| c != "auto" && !white(&c))
            }
            "tbl" => self.tables.push(false),
            "tblStyle" => {
                if let Some(styled) = self.tables.last_mut() {
                    *styled = val() != "TableGrid";
                }
            }
            "tc" => self.cell_shaded = false,
            "p" => {
                self.paragraph_shaded = false;
                self.styles = Default::default();
                doc.piece(part, "\n", &self.styles);
            }
            "pStyle" => self.styles[0] = val(),
            "r" => {
                self.hidden = false;
                self.white = false;
                self.run_shaded = false;
                self.styles[1].clear();
            }
            "rStyle" => self.styles[1] = val(),
            "vanish" | "webHidden" => self.hidden |= on(),
            "sz" => self.hidden |= val().parse::<u32>().is_ok_and(|v| v <= 2),
            "color" => self.white = white(&val()),
            "highlight" => self.run_shaded |= val() != "none" && val() != "white",
            // Schema order puts cell and paragraph shading before any run.
            "shd" => {
                if shaded() {
                    self.run_shaded = true;
                    self.paragraph_shaded = true;
                    self.cell_shaded = true;
                }
            }
            "tab" if tag.attr("val").is_none() => doc.piece(part, "\t", &self.styles),
            "br" => doc.piece(part, "\n", &self.styles),
            _ => {}
        }
    }

    fn word_style(&mut self, tag: &Tag, doc: &mut Doc) {
        match tag.name {
            "style" => self.defining = tag.attr("styleId").unwrap_or_default(),
            "basedOn" if doc.based_on.len() < MAX_STYLES => {
                doc.based_on
                    .insert(self.defining.clone(), tag.attr("val").unwrap_or_default());
            }
            "vanish"
                if !self.defining.is_empty()
                    && doc.hidden_styles.len() < MAX_STYLES
                    && !matches!(tag.attr("val").as_deref(), Some("0" | "false" | "off")) =>
            {
                doc.hidden_styles.insert(self.defining.clone());
            }
            _ => {}
        }
    }

    fn excel_style(&mut self, tag: &Tag, doc: &mut Doc) {
        match tag.name {
            "fonts" => self.list = "fonts",
            "fills" => self.list = "fills",
            "cellXfs" => self.list = "xfs",
            "cellStyleXfs" | "dxfs" | "borders" => self.list = "",
            "font" if self.list == "fonts" && doc.white_fonts.len() < MAX_STYLES => {
                doc.white_fonts.push(false)
            }
            "color" if self.list == "fonts" => {
                let is_white = tag.attr("rgb").is_some_and(|c| white(&c))
                    || tag.attr("indexed").as_deref() == Some("9")
                    || (tag.attr("theme").as_deref() == Some("0") && tag.attr("tint").is_none());
                if let Some(font) = doc.white_fonts.last_mut() {
                    *font = is_white;
                }
            }
            "fill" if self.list == "fills" && doc.filled.len() < MAX_STYLES => {
                doc.filled.push(false)
            }
            "patternFill" if self.list == "fills" => {
                let pattern = tag.attr("patternType").unwrap_or_default();
                if let Some(fill) = doc.filled.last_mut() {
                    *fill = !matches!(pattern.as_str(), "" | "none" | "gray125");
                }
            }
            "gradientFill" if self.list == "fills" => {
                if let Some(fill) = doc.filled.last_mut() {
                    *fill = true;
                }
            }
            "numFmt" => {
                // ";;;" shows nothing, whatever the cell holds.
                if tag.attr("formatCode").as_deref() == Some(";;;")
                    && doc.silent_formats.len() < MAX_STYLES
                {
                    doc.silent_formats.extend(number::<u32>(tag, "numFmtId"));
                }
            }
            "xf" if self.list == "xfs" && doc.formats.len() < MAX_STYLES => doc.formats.push((
                number(tag, "fontId").unwrap_or(0),
                number(tag, "fillId").unwrap_or(0),
                number(tag, "numFmtId").unwrap_or(0),
            )),
            _ => {}
        }
    }

    fn sheet(&mut self, tag: &Tag) {
        match tag.name {
            "col" if yes(tag, "hidden") && self.hidden_columns.len() < 1000 => {
                if let (Some(a), Some(b)) = (number(tag, "min"), number(tag, "max")) {
                    self.hidden_columns.push((a, b));
                }
            }
            "row" => {
                self.row = number(tag, "r").unwrap_or(self.row + 1);
                self.row_hidden = yes(tag, "hidden");
                self.column = 0;
            }
            "c" => {
                let letters = tag.attr("r").map(|r| {
                    r.bytes()
                        .take_while(u8::is_ascii_alphabetic)
                        .take(4)
                        .fold(0u64, |n, b| {
                            n * 26 + (b.to_ascii_uppercase() - b'A') as u64 + 1
                        })
                });
                self.column = letters.filter(|&n| n > 0).unwrap_or(self.column + 1);
                self.style = number(tag, "s").unwrap_or(0);
                self.shared = tag.attr("t").as_deref() == Some("s");
            }
            "si" => self.shared = false,
            _ => {}
        }
    }

    pub fn close(&mut self, kind: FileType, name: &str) {
        if kind == FileType::Docx && name == "tbl" {
            self.tables.pop();
            self.cell_shaded = false;
        }
    }

    /// Takes the text of a `t` or `v` element. Returns why a person would not
    /// see it, when that is worth a warning.
    pub fn text(
        &mut self,
        kind: FileType,
        part: &str,
        element: &str,
        text: &str,
        top: bool,
        doc: &mut Doc,
    ) -> Option<&'static str> {
        let blank = text.trim().is_empty();
        match kind {
            FileType::Docx => {
                let shaded = self.run_shaded
                    || self.paragraph_shaded
                    || self.cell_shaded
                    || self.dark_page
                    || self.tables.contains(&true);
                if self.white && !shaded && !blank {
                    return Some("Has white text on a white page");
                }
                if !self.hidden && top {
                    doc.piece(part, text, &self.styles);
                }
            }
            FileType::Pptx => {
                if !self.hidden && !self.slide_hidden && top {
                    doc.piece(part, text, &self.styles);
                }
            }
            FileType::Xlsx
                if part.ends_with("sharedstrings.xml") || part.ends_with("sharedStrings.xml") =>
            {
                if element == "t" && top {
                    // One string can be split into several runs. Every string gets
                    // its place, kept or not, so that cells still find theirs.
                    if !self.shared && doc.shared.len() < MAX_STRINGS {
                        doc.shared.push(String::new());
                        self.shared = true;
                    }
                    let fits = doc.shared_size + text.len() <= MAX_STRING_BYTES;
                    match doc.shared.last_mut() {
                        Some(last) if self.shared && fits => {
                            last.push_str(text);
                            doc.shared_size += text.len();
                        }
                        _ => doc.truncated = true,
                    }
                }
            }
            FileType::Xlsx => {
                let hidden = self.row_hidden
                    || self
                        .hidden_columns
                        .iter()
                        .any(|&(a, b)| (a..=b).contains(&self.column));
                let shared = self.shared && element == "v";
                if top && !hidden && !blank {
                    // A shared cell holds only a number that points at its string.
                    if doc.cells.len() < MAX_CELLS && (shared || doc.room(text.len())) {
                        doc.cells.push(Cell {
                            part: part.to_string(),
                            row: self.row,
                            style: self.style,
                            shared,
                            value: text.to_string(),
                        });
                    } else {
                        doc.truncated = true;
                    }
                }
            }
            _ => {}
        }
        None
    }
}

impl Doc {
    pub fn new(want: bool) -> Self {
        Doc {
            want,
            ..Doc::default()
        }
    }

    fn room(&mut self, more: usize) -> bool {
        let fits = self.size + more <= MAX_TEXT;
        if fits {
            self.size += more;
        } else {
            self.truncated = true;
        }
        fits
    }

    fn piece(&mut self, part: &str, text: &str, styles: &[String; 2]) {
        // Comments are not part of the page, and headers repeat on every page.
        let shown = part.ends_with("document.xml")
            || part.ends_with("footnotes.xml")
            || part.ends_with("endnotes.xml")
            || part.starts_with("ppt/slides/slide");
        if !self.want || !shown || !self.room(text.len() + 16) {
            return;
        }
        if self.pieces.last().is_none_or(|(p, _)| p != part) {
            self.pieces.push((part.to_string(), Vec::new()));
        }
        if let Some((_, list)) = self.pieces.last_mut() {
            list.push(Piece {
                text: text.to_string(),
                styles: styles.clone(),
            });
        }
    }

    pub fn sheet(&mut self, id: &str, hidden: bool) {
        if self.sheets.len() < 1000 {
            self.sheets.push((id.to_string(), hidden));
        }
    }

    pub fn sheet_file(&mut self, id: &str, target: &str) {
        if self.files.len() < 2000 {
            let target = target.trim_start_matches('/').trim_start_matches("xl/");
            self.files.insert(id.to_string(), format!("xl/{target}"));
        }
    }

    fn style_hides(&self, name: &str) -> bool {
        let mut name = name;
        // Styles build on each other; a loop in the chain ends here.
        for _ in 0..10 {
            if self.hidden_styles.contains(name) {
                return true;
            }
            match self.based_on.get(name) {
                Some(next) => name = next,
                None => break,
            }
        }
        false
    }

    /// True when cells with this format show nothing: white on no fill, or `;;;`.
    fn unseen(&self, style: usize) -> Option<&'static str> {
        let &(font, fill, format) = self.formats.get(style)?;
        if self.silent_formats.contains(&format) {
            Some("Has cells formatted to show nothing")
        } else if self.white_fonts.get(font) == Some(&true) && self.filled.get(fill) != Some(&true)
        {
            Some("Has white text on a white cell")
        } else {
            None
        }
    }

    /// Settles what depended on other parts, and hands over the text.
    pub fn finish(mut self, kind: FileType, report: &mut Report) {
        let mut out = String::new();
        let mut styled = false;
        let mut pieces = std::mem::take(&mut self.pieces);
        // slide2 comes before slide10.
        pieces.sort_by_key(|(part, _)| (part.len(), part.clone()));
        for (_, list) in &pieces {
            for piece in list {
                if piece
                    .styles
                    .iter()
                    .any(|s| !s.is_empty() && self.style_hides(s))
                {
                    styled |= !piece.text.trim().is_empty();
                } else {
                    out.push_str(&piece.text);
                }
            }
            out.push('\n');
        }
        if styled {
            report.warn(
                "hidden-content",
                "Has text hidden by its style",
                "word/styles.xml",
            );
        }

        if kind == FileType::Xlsx {
            let mut unseen = None;
            let mut order: Vec<(String, bool)> = self
                .sheets
                .iter()
                .filter_map(|(id, hidden)| {
                    Some((self.files.get(id)?.to_ascii_lowercase(), *hidden))
                })
                .collect();
            // Without a sheet list, every sheet is taken.
            if order.is_empty() {
                order = self
                    .cells
                    .iter()
                    .map(|c| (c.part.to_ascii_lowercase(), false))
                    .collect();
                order.dedup();
            }
            for (file, hidden) in order {
                let mut row = None;
                for cell in self
                    .cells
                    .iter()
                    .filter(|c| c.part.eq_ignore_ascii_case(&file))
                {
                    if let Some(why) = self.unseen(cell.style) {
                        unseen = Some(why);
                        continue;
                    }
                    let value = if cell.shared {
                        cell.value
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| self.shared.get(i))
                    } else {
                        Some(&cell.value)
                    };
                    let Some(value) = value else { continue };
                    if hidden || !self.want || out.len() + value.len() > MAX_TEXT {
                        self.truncated |= !hidden && self.want;
                        continue;
                    }
                    out.push_str(match row {
                        Some(r) if r == cell.row => "\t",
                        Some(_) => "\n",
                        None => "",
                    });
                    out.push_str(value);
                    row = Some(cell.row);
                }
                if row.is_some() {
                    out.push('\n');
                }
            }
            if let Some(why) = unseen {
                report.warn("hidden-content", why, "xl/styles.xml");
            }
        }

        if self.want {
            report.text = Some(out.trim().to_string());
            report.truncated = self.truncated;
        }
    }
}

/// The text of a CSV file, whatever its encoding.
pub fn plain(buf: &[u8], report: &mut Report) {
    let mut decoder = Decoder::default();
    let mut bytes = Vec::new();
    for &b in buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(buf) {
        let (out, n) = decoder.push(b);
        bytes.extend_from_slice(&out[..n]);
        if bytes.len() >= MAX_TEXT {
            report.truncated = true;
            break;
        }
    }
    report.text = Some(String::from_utf8_lossy(&bytes).into_owned());
}
