use crate::{find, u16_at, u32_at, Limits};

pub struct Entry<'a> {
    pub name: String,
    /// Lower-case name with forward slashes, for matching.
    pub key: String,
    pub data: &'a [u8],
    pub deflated: bool,
}

pub struct Failure {
    pub code: &'static str,
    pub message: &'static str,
    pub part: String,
}

fn fail<T>(code: &'static str, message: &'static str, part: &str) -> Result<T, Failure> {
    Err(Failure {
        code,
        message,
        part: part.into(),
    })
}

/// List the files in a zip, refusing any archive that two readers could
/// understand differently.
pub fn read<'a>(buf: &'a [u8], limits: &Limits) -> Result<Vec<Entry<'a>>, Failure> {
    let (count, directory) = match find_directory(buf) {
        Ok(Some(found)) => found,
        Ok(None) => return fail("corrupt", "ZIP directory not found", ""),
        Err(()) => return fail("corrupt", "ZIP has more than one directory", ""),
    };
    if count == 0xffff || directory == 0xffff_ffff {
        return fail("corrupt", "ZIP64 archives are not accepted", "");
    }
    if count as u64 > limits.max_entries {
        return fail("too-many-entries", "Contains more files than the limit", "");
    }

    let mut entries: Vec<Entry> = Vec::with_capacity(count);
    let mut spans = Vec::with_capacity(count);
    let mut pos = directory;
    let mut declared = 0u64;
    for _ in 0..count {
        if pos + 46 > buf.len() || u32_at(buf, pos) != 0x0201_4b50 {
            return fail("corrupt", "ZIP directory is damaged", "");
        }
        let (flags, method) = (u16_at(buf, pos + 8), u16_at(buf, pos + 10));
        let (packed, size, local) = (
            u32_at(buf, pos + 20),
            u32_at(buf, pos + 24),
            u32_at(buf, pos + 42),
        );
        let name_end = pos + 46 + u16_at(buf, pos + 28);
        if name_end > buf.len() {
            return fail("corrupt", "ZIP directory is damaged", "");
        }
        let raw_name = &buf[pos + 46..name_end];
        let name = String::from_utf8_lossy(raw_name).into_owned();
        pos = name_end + u16_at(buf, pos + 30) + u16_at(buf, pos + 32);

        declared += size as u64;
        if size as u64 > limits.max_entry_bytes || declared > limits.max_total_bytes {
            return fail("zip-bomb", "Expands to more than the size limit", &name);
        }
        if flags & 1 != 0 {
            return fail("encrypted", "Contains an encrypted file", &name);
        }
        if method != 0 && method != 8 {
            return fail("corrupt", "Uses an unsupported compression method", &name);
        }
        let key = name.replace('\\', "/").to_ascii_lowercase();
        if key.starts_with('/')
            || key.contains('\0')
            || key.as_bytes().get(1) == Some(&b':')
            || key.split('/').any(|p| p == "..")
        {
            return fail(
                "path-traversal",
                "Contains a file name that points outside the archive",
                &name,
            );
        }

        // Some readers trust this second header instead, so both must agree.
        if local + 30 > buf.len() || u32_at(buf, local) != 0x0403_4b50 {
            return fail("corrupt", "ZIP entry is damaged", &name);
        }
        let local_name_end = local + 30 + u16_at(buf, local + 26);
        let start = local_name_end + u16_at(buf, local + 28);
        let Some(data) = start
            .checked_add(packed)
            .and_then(|end| buf.get(start..end))
        else {
            return fail("corrupt", "ZIP entry is cut short", &name);
        };
        let sizes_later = u16_at(buf, local + 6) & 8 != 0;
        if &buf[local + 30..local_name_end] != raw_name
            || u16_at(buf, local + 8) != method
            || (!sizes_later && u32_at(buf, local + 18) != packed)
        {
            return fail(
                "corrupt",
                "ZIP entry is described in two different ways",
                &name,
            );
        }
        spans.push((local, start + packed, entries.len()));
        entries.push(Entry {
            name,
            key,
            data,
            deflated: method == 8,
        });
    }

    spans.sort_unstable();
    let mut prev_end = 0;
    for (i, &(start, end, entry)) in spans.iter().enumerate() {
        if start < prev_end {
            return fail(
                "zip-bomb",
                "Files inside overlap each other",
                &entries[entry].name,
            );
        }
        let next = spans.get(i + 1).map_or(directory, |s| s.0);
        if (i == 0 && start != 0) || (end < next && find(&buf[end..next], b"PK\x03\x04").is_some())
        {
            return fail(
                "corrupt",
                "Contains data missing from the ZIP directory",
                &entries[entry].name,
            );
        }
        prev_end = end;
    }

    let mut keys: Vec<(&str, usize)> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.key.as_str(), i))
        .collect();
    keys.sort_unstable();
    if let Some(pair) = keys.windows(2).find(|w| w[0].0 == w[1].0) {
        return fail(
            "duplicate-entry",
            "Contains two files with the same name",
            &entries[pair[1].1].name,
        );
    }
    Ok(entries)
}

/// Finds the record at the end of the archive that says where the directory is.
/// Downloads often gain a stray byte or two at the end, so bytes after the
/// record are accepted. Some readers take the last record, others the last one
/// whose comment runs exactly to the end of the file: the answer is `Err` when
/// those two would read different directories.
fn find_directory(buf: &[u8]) -> Result<Option<(usize, usize)>, ()> {
    let Some(last) = buf.len().checked_sub(22) else {
        return Ok(None);
    };
    let mut records = (last.saturating_sub(65535 + 22)..=last)
        .rev()
        .filter(|&i| u32_at(buf, i) == 0x0605_4b50)
        .map(|i| (i + 22 + u16_at(buf, i + 20), i));
    let Some((end, at)) = records.find(|&(end, _)| end <= buf.len()) else {
        return Ok(None);
    };
    let read = |i: usize| (u16_at(buf, i + 10), u32_at(buf, i + 16));
    if end != buf.len() {
        if let Some((_, exact)) = records.find(|&(end, _)| end == buf.len()) {
            if read(exact) != read(at) {
                return Err(());
            }
        }
    }
    Ok(Some(read(at)))
}
