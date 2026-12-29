//! Checks an untrusted Office, PDF or CSV file before a parser opens it.
//! Compressed data is scanned as it is unpacked and never stored whole.
mod csv;
mod inflate;
mod office;
mod pdf;
mod pdftext;
mod report;
mod visible;
mod wasm;
mod xml;
mod zip;

pub use report::{Issue, Report, Severity};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_file_bytes: u64,
    pub max_entry_bytes: u64,
    pub max_total_bytes: u64,
    pub max_entries: u64,
    pub max_ratio: u64,
    pub max_range_cells: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileType {
    Xlsx,
    Docx,
    Pptx,
    Pdf,
    Csv,
    Ole,
    Unknown,
}

impl FileType {
    pub fn as_str(self) -> &'static str {
        match self {
            FileType::Xlsx => "xlsx",
            FileType::Docx => "docx",
            FileType::Pptx => "pptx",
            FileType::Pdf => "pdf",
            FileType::Csv => "csv",
            FileType::Ole => "ole",
            FileType::Unknown => "unknown",
        }
    }

    fn from_extension(ext: &str) -> Option<Self> {
        Some(match ext {
            "xlsx" | "xlsm" | "xltx" | "xltm" => FileType::Xlsx,
            "docx" | "docm" | "dotx" | "dotm" => FileType::Docx,
            "pptx" | "pptm" | "ppsx" | "ppsm" | "potx" | "potm" => FileType::Pptx,
            "pdf" => FileType::Pdf,
            "csv" => FileType::Csv,
            "xls" | "doc" | "ppt" => FileType::Ole,
            _ => return None,
        })
    }
}

pub fn check(
    buf: &[u8],
    filename: &str,
    allow: &[&str],
    limits: &Limits,
    want_text: bool,
) -> Report {
    let mut report = Report::new(allow);
    report.want_text = want_text;
    if buf.len() as u64 > limits.max_file_bytes {
        report.fatal("file-too-large", "File is larger than the size limit", "");
        return report;
    }
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let expected = FileType::from_extension(&ext);

    if buf.starts_with(b"PK\x03\x04") {
        report.file_type = office::check(buf, limits, &mut report);
    } else if find(&buf[..buf.len().min(1024)], b"%PDF-").is_some() {
        report.file_type = FileType::Pdf;
        pdf::check(buf, limits, &mut report);
    } else if buf.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        report.file_type = FileType::Ole;
        let marker: Vec<u8> = "EncryptedPackage".bytes().flat_map(|b| [b, 0]).collect();
        if find(buf, &marker).is_some() {
            report.block(
                "encrypted",
                "Password-protected Office file, its contents cannot be checked",
                "",
            );
        } else {
            report.block(
                "legacy-office",
                "Old .doc/.xls/.ppt format, its contents cannot be checked",
                "",
            );
        }
    } else if expected == Some(FileType::Csv) {
        report.file_type = FileType::Csv;
        csv::check(buf, &mut report);
        // Everything in a CSV file is shown.
        if want_text {
            visible::plain(buf, &mut report);
        }
    } else {
        report.fatal("unsupported-type", "File is not a supported type", "");
    }

    if let Some(want) = expected {
        let got = report.file_type;
        // A password-protected .xlsx is an OLE file, and is already reported.
        let locked = got == FileType::Ole
            && matches!(want, FileType::Xlsx | FileType::Docx | FileType::Pptx);
        if got != FileType::Unknown && got != want && !locked {
            report.block(
                "type-mismatch",
                &format!("File is named .{ext} but its contents are {}", got.as_str()),
                "",
            );
        }
    }
    report
}

pub(crate) fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let first = *needle.first()?;
    let mut from = 0;
    while from + needle.len() <= hay.len() {
        let at = from
            + hay[from..=hay.len() - needle.len()]
                .iter()
                .position(|&b| b == first)?;
        if hay[at..].starts_with(needle) {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

pub(crate) fn u16_at(b: &[u8], i: usize) -> usize {
    u16::from_le_bytes([b[i], b[i + 1]]) as usize
}

pub(crate) fn u32_at(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize
}
