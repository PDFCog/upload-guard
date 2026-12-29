use crate::FileType;
use std::fmt::Write;

const MAX_ISSUES: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    Block,
    Warn,
}

#[derive(Debug)]
pub struct Issue {
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    pub part: String,
}

pub struct Report {
    pub file_type: FileType,
    pub issues: Vec<Issue>,
    blocked: bool,
    allow: Vec<String>,
    /// The caller asked for the visible text too.
    pub(crate) want_text: bool,
    /// The text a person would see. Only ever given for a safe file.
    pub text: Option<String>,
    pub truncated: bool,
}

impl Report {
    pub(crate) fn new(allow: &[&str]) -> Self {
        let allow = allow.iter().map(|s| s.to_string()).collect();
        Report {
            file_type: FileType::Unknown,
            issues: Vec::new(),
            blocked: false,
            allow,
            want_text: false,
            text: None,
            truncated: false,
        }
    }

    pub fn safe(&self) -> bool {
        !self.blocked
    }

    pub(crate) fn block(&mut self, code: &'static str, message: &str, part: &str) {
        if !self.allow.iter().any(|a| a == code) {
            self.push(code, Severity::Block, message, part);
        }
    }

    pub(crate) fn warn(&mut self, code: &'static str, message: &str, part: &str) {
        if !self.allow.iter().any(|a| a == code) {
            self.push(code, Severity::Warn, message, part);
        }
    }

    /// The rest of the file was not checked, so `allow` cannot accept this.
    pub(crate) fn fatal(&mut self, code: &'static str, message: &str, part: &str) {
        self.push(code, Severity::Block, message, part);
    }

    fn push(&mut self, code: &'static str, severity: Severity, message: &str, part: &str) {
        self.blocked |= severity == Severity::Block;
        if self.issues.len() < MAX_ISSUES
            && !self.issues.iter().any(|i| i.code == code && i.part == part)
        {
            self.issues.push(Issue {
                code,
                severity,
                message: message.into(),
                part: part.chars().take(300).collect(),
            });
        }
    }

    pub fn to_json(&self) -> String {
        let mut out = format!(
            "{{\"safe\":{},\"type\":\"{}\",\"issues\":[",
            self.safe(),
            self.file_type.as_str()
        );
        for (i, issue) in self.issues.iter().enumerate() {
            let severity = if issue.severity == Severity::Block {
                "block"
            } else {
                "warn"
            };
            let _ = write!(
                out,
                "{}{{\"code\":\"{}\",\"severity\":\"{severity}\",\"message\":",
                if i > 0 { "," } else { "" },
                issue.code
            );
            quote(&issue.message, &mut out);
            if !issue.part.is_empty() {
                out.push_str(",\"part\":");
                quote(&issue.part, &mut out);
            }
            out.push('}');
        }
        out.push(']');
        if let Some(text) = self.text.as_ref().filter(|_| self.safe()) {
            out.push_str(",\"text\":");
            quote(text, &mut out);
            let _ = write!(out, ",\"truncated\":{}", self.truncated);
        }
        out.push('}');
        out
    }
}

fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if (c as u32) < 32 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
