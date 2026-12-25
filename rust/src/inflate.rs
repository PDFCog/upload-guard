use miniz_oxide::inflate::core::{decompress, inflate_flags, DecompressorOxide};
use miniz_oxide::inflate::TINFLStatus;

const WINDOW: usize = 32 * 1024;

pub enum Stop {
    /// More output than allowed.
    TooBig,
    Damaged,
}

/// Unpack `data`, handing each piece to `sink`. Only 32 KB is held at a time.
/// Returns how much input was used and how much output came out.
pub fn inflate(
    data: &[u8],
    zlib: bool,
    max: u64,
    mut sink: impl FnMut(&[u8]),
) -> (usize, u64, Result<(), Stop>) {
    let mut state = Box::<DecompressorOxide>::default();
    let mut window = vec![0u8; WINDOW];
    let flags = if zlib {
        inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
    } else {
        0
    };
    let (mut used, mut at, mut total) = (0, 0, 0u64);
    loop {
        let (status, read, wrote) = decompress(&mut state, &data[used..], &mut window, at, flags);
        used += read;
        total += wrote as u64;
        if total > max {
            return (used, total, Err(Stop::TooBig));
        }
        sink(&window[at..at + wrote]);
        at = (at + wrote) % WINDOW;
        match status {
            TINFLStatus::Done => return (used, total, Ok(())),
            TINFLStatus::HasMoreOutput => {}
            _ => return (used, total, Err(Stop::Damaged)),
        }
    }
}
