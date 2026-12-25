use crate::xml::Decoder;
use crate::Report;

/// Functions that fetch data or start a program when a spreadsheet app
/// recalculates the cell.
const UNSAFE: [&[u8]; 9] = [
    b"HYPERLINK",
    b"WEBSERVICE",
    b"IMAGE",
    b"DDE",
    b"RTD",
    b"CALL",
    b"REGISTER",
    b"REGISTER.ID",
    b"EXEC",
];

/// Looks for cells that a spreadsheet app would run as a formula.
pub fn check(buf: &[u8], report: &mut Report) {
    let mut decoder = Decoder::default();
    // Set while inside a cell that starts like a formula.
    let mut cell: Option<Cell> = None;
    let mut started = false;
    for &b in buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(buf) {
        let (out, n) = decoder.push(b);
        for &c in &out[..n] {
            match c {
                0 => return report.fatal("unsupported-type", "File is binary, not CSV text", ""),
                b',' | b';' | b'\t' | b'\n' | b'\r' => {
                    if let Some(cell) = cell.take() {
                        cell.finish(report);
                    }
                    started = false;
                }
                b' ' | b'"' | b'\'' if !started => {}
                _ => {
                    if !started && b"=+-@".contains(&c) {
                        cell = Some(Cell::new(c));
                    }
                    started = true;
                    if let Some(cell) = &mut cell {
                        cell.push(c);
                    }
                }
            }
        }
    }
    if let Some(cell) = cell {
        cell.finish(report);
    }
}

/// One cell, read a byte at a time so that its length does not matter.
struct Cell {
    first: u8,
    /// Still looks like a plain number such as `-12.50` or `+91 98765`.
    number: bool,
    /// The name being read, in upper case. Too long to be a function once full.
    word: Vec<u8>,
    paren: bool,
    pipe: bool,
    danger: bool,
}

impl Cell {
    fn new(first: u8) -> Self {
        Cell {
            first,
            number: true,
            word: Vec::new(),
            paren: false,
            pipe: false,
            danger: false,
        }
    }

    fn push(&mut self, c: u8) {
        self.number &= c.is_ascii_digit() || b"+-.,%()eE \"".contains(&c);
        match c {
            // `app|topic!item` is a DDE link, which can start a program.
            b'|' => self.pipe = true,
            b'!' if self.pipe => self.danger = true,
            b'(' => {
                self.paren = true;
                let name = self.word.strip_prefix(b"_XLFN.").unwrap_or(&self.word);
                self.danger |= UNSAFE.contains(&name) || name.starts_with(b"IMPORT");
            }
            _ => {}
        }
        if c.is_ascii_alphanumeric() || c == b'_' || c == b'.' {
            if self.word.len() < 32 {
                self.word.push(c.to_ascii_uppercase());
            }
        } else if c != b' ' {
            self.word.clear();
        }
    }

    fn finish(self, report: &mut Report) {
        if self.number && self.first != b'=' {
            return;
        }
        if self.danger {
            report.block(
                "csv-formula",
                "A cell holds a formula that can fetch data or run a program",
                "",
            );
        } else if self.first == b'=' || self.first == b'@' || self.paren {
            report.warn(
                "csv-formula-like",
                "A cell would be read as a formula by a spreadsheet app",
                "",
            );
        }
    }
}
