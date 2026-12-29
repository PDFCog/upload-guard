//! The whole WebAssembly interface: get memory, run one check, read the answer.
//! Each check uses a fresh instance, so nothing here is ever freed.
#![cfg(target_arch = "wasm32")]
use crate::{check, Limits};

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    Box::leak(vec![0u8; len].into_boxed_slice()).as_mut_ptr()
}

/// Input is the file, then its name, a zero byte, allowed codes split by commas, and
/// optionally a zero byte and `1` to ask for the visible text.
/// Returns a pointer to a 4-byte length followed by JSON.
///
/// # Safety
/// `ptr` must come from `alloc` with at least `file_len + config_len` bytes.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn run(
    ptr: *const u8,
    file_len: usize,
    config_len: usize,
    max_file_bytes: f64,
    max_entry_bytes: f64,
    max_total_bytes: f64,
    max_entries: f64,
    max_ratio: f64,
    max_range_cells: f64,
) -> *const u8 {
    let input = std::slice::from_raw_parts(ptr, file_len + config_len);
    let (file, config) = input.split_at(file_len);
    let config = String::from_utf8_lossy(config);
    let mut fields = config.split('\0');
    let name = fields.next().unwrap_or("");
    let allow = fields.next().unwrap_or("");
    let want_text = fields.next() == Some("1");
    let allow: Vec<&str> = allow.split(',').collect();
    let limits = Limits {
        max_file_bytes: max_file_bytes as u64,
        max_entry_bytes: max_entry_bytes as u64,
        max_total_bytes: max_total_bytes as u64,
        max_entries: max_entries as u64,
        max_ratio: max_ratio as u64,
        max_range_cells: max_range_cells as u64,
    };
    let json = check(file, name, &allow, &limits, want_text).to_json();
    let mut out = (json.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(json.as_bytes());
    Box::leak(out.into_boxed_slice()).as_ptr()
}
