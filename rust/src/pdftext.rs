//! Looks through PDF drawing instructions for text a person cannot see and a
//! program reading the file still gets: invisible, too small, or white on an
//! empty page.

/// Content streams are far smaller than this. Only the start of a larger one is read.
const MAX_STREAM: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub struct Painted {
    buf: Vec<u8>,
    pub invisible: bool,
    pub tiny: bool,
    pub white: bool,
}

#[derive(Clone, Copy)]
struct State {
    white: bool,
    mode: i32,
    size: f32,
    scale: f32,
}

impl Painted {
    pub fn start(&mut self) {
        self.buf.clear();
    }

    pub fn push(&mut self, bytes: &[u8]) {
        let room = MAX_STREAM - self.buf.len();
        self.buf.extend_from_slice(&bytes[..bytes.len().min(room)]);
    }

    pub fn finish(&mut self) {
        // Only drawing instructions that select a font and start a text block.
        if crate::find(&self.buf, b"BT").is_some() && crate::find(&self.buf, b"Tf").is_some() {
            self.read();
        }
        self.buf.clear();
    }

    fn read(&mut self) {
        let mut state = State {
            white: false,
            mode: 0,
            size: 12.0,
            scale: 1.0,
        };
        let mut text_scale = 1.0f32;
        let mut saved: Vec<State> = Vec::new();
        let mut numbers: Vec<f32> = Vec::new();
        // Something other than white was painted, so white text may be seen on it.
        let mut backed = false;
        let text = &self.buf;
        let mut at = 0;
        while at < text.len() {
            let b = text[at];
            match b {
                b'(' => {
                    let mut open = 0;
                    while at < text.len() {
                        match text[at] {
                            b'\\' => at += 1,
                            b'(' => open += 1,
                            b')' => open -= 1,
                            _ => {}
                        }
                        at += 1;
                        if open == 0 {
                            break;
                        }
                    }
                    continue;
                }
                b'%' => {
                    while at < text.len() && !matches!(text[at], b'\n' | b'\r') {
                        at += 1;
                    }
                    continue;
                }
                b'<' if text.get(at + 1) != Some(&b'<') => {
                    while at < text.len() && text[at] != b'>' {
                        at += 1;
                    }
                    at += 1;
                    continue;
                }
                b'/' => {
                    at += 1;
                    while at < text.len() && !is_break(text[at]) {
                        at += 1;
                    }
                    continue;
                }
                _ if is_break(b) && !matches!(b, b'\'' | b'"') => {
                    at += 1;
                    continue;
                }
                _ => {}
            }
            let start = at;
            at += 1;
            while at < text.len() && !is_break(text[at]) {
                at += 1;
            }
            let word = &text[start..at];
            if let Some(n) = decimal(word) {
                if numbers.len() == 8 {
                    numbers.remove(0);
                }
                numbers.push(n);
                continue;
            }
            let last = |count: usize| numbers.len().checked_sub(count).map(|i| &numbers[i..]);
            match word {
                b"q" if saved.len() < 64 => saved.push(state),
                b"Q" => state = saved.pop().unwrap_or(state),
                b"cm" => {
                    if let Some(m) = last(6) {
                        state.scale *= length(m[0], m[1]);
                    }
                }
                b"BT" => text_scale = 1.0,
                b"Tm" => {
                    if let Some(m) = last(6) {
                        text_scale = length(m[0], m[1]);
                    }
                }
                b"Tf" => {
                    if let Some(n) = last(1) {
                        state.size = n[0].abs();
                    }
                }
                b"Tr" => {
                    if let Some(n) = last(1) {
                        state.mode = n[0] as i32;
                    }
                }
                b"g" => {
                    if let Some(c) = last(1) {
                        state.white = c[0] >= 0.95;
                    }
                }
                b"rg" => {
                    if let Some(c) = last(3) {
                        state.white = c.iter().all(|&v| v >= 0.95);
                    }
                }
                b"k" => {
                    if let Some(c) = last(4) {
                        state.white = c.iter().all(|&v| v <= 0.05);
                    }
                }
                b"cs" => state.white = false,
                // The colour space was set elsewhere: three numbers are taken as
                // RGB and four as CMYK. A single number is not judged.
                b"sc" | b"scn" => {
                    state.white = match numbers.len() {
                        3 => numbers.iter().all(|&v| v >= 0.95),
                        4 => numbers.iter().all(|&v| v <= 0.05),
                        _ => false,
                    }
                }
                b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" => backed |= !state.white,
                b"sh" | b"Do" | b"BI" => backed = true,
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    let height = state.size * state.scale * text_scale;
                    if state.mode == 3 {
                        self.invisible = true;
                    } else if height > 0.0
                        && height < 0.95
                        && state.size < 2.0
                        && state.scale * text_scale <= 1.01
                    {
                        // A tiny font size as written. One that is small only
                        // because of scaling is often scaled up again outside
                        // this stream.
                        self.tiny = true;
                    } else if state.white && state.mode == 0 && !backed {
                        self.white = true;
                    }
                }
                _ => {}
            }
            numbers.clear();
        }
    }
}

/// A PDF number: digits with a sign and a point, no exponent. Written by hand
/// because the standard parser doubles the size of this module.
fn decimal(word: &[u8]) -> Option<f32> {
    let digits = word
        .strip_prefix(b"-")
        .or(word.strip_prefix(b"+"))
        .unwrap_or(word);
    let (mut value, mut place, mut point, mut any) = (0.0f32, 1.0f32, false, false);
    for &b in digits {
        match b {
            b'0'..=b'9' => {
                any = true;
                value = value * 10.0 + (b - b'0') as f32;
                if point {
                    place *= 10.0;
                }
            }
            b'.' if !point => point = true,
            _ => return None,
        }
    }
    let sign = if word.starts_with(b"-") { -1.0 } else { 1.0 };
    any.then_some(sign * value / place)
}

fn length(a: f32, b: f32) -> f32 {
    (a * a + b * b).sqrt()
}

fn is_break(b: u8) -> bool {
    b <= b' ' || b"()<>[]{}/%".contains(&b)
}
