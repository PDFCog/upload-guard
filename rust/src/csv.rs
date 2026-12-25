use crate::xml::Decoder;
use crate::Report;

const MAX_CELL: usize = 4096;

/// Looks for cells that a spreadsheet app would run as a formula.
pub fn check(buf: &[u8], report: &mut Report) {
    let mut decoder = Decoder::default();
    // The current cell, kept only when it starts like a formula.
    let mut cell = Vec::new();
    let mut started = false;
    for &b in buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(buf) {
        let (out, n) = decoder.push(b);
        for &c in &out[..n] {
            match c {
                0 => return report.fatal("unsupported-type", "File is binary, not CSV text", ""),
                b',' | b';' | b'\t' | b'\n' | b'\r' => {
                    check_cell(&cell, report);
                    cell.clear();
                    started = false;
                }
                b' ' | b'"' | b'\'' if !started => {}
                _ => {
                    let formula = if started {
                        !cell.is_empty()
                    } else {
                        b"=+-@".contains(&c)
                    };
                    started = true;
                    if formula && cell.len() < MAX_CELL {
                        cell.push(c);
                    }
                }
            }
        }
    }
    check_cell(&cell, report);
}

fn check_cell(cell: &[u8], report: &mut Report) {
    let Some(&first) = cell.first() else { return };
    let text = String::from_utf8_lossy(cell).to_ascii_uppercase();
    if text
        .bytes()
        .all(|b| b.is_ascii_digit() || b"+-.,%()E \"".contains(&b))
        && first != b'='
    {
        return;
    }
    if text.contains('|')
        || ["HYPERLINK(", "WEBSERVICE(", "IMPORT", "IMAGE("]
            .iter()
            .any(|f| text.contains(f))
    {
        report.block(
            "csv-formula",
            "A cell holds a formula that can fetch data or run a program",
            "",
        );
    } else if first == b'=' || first == b'@' || text.contains('(') {
        report.warn(
            "csv-formula-like",
            "A cell would be read as a formula by a spreadsheet app",
            "",
        );
    }
}
