//! Terminal output as styled runs: SGR styling kept, every other escape
//! (CSI, OSC, DCS/SOS/PM/APC strings, the two-byte ones) dropped, and a line a carriage return redrew keeps only its last drawing. One
//! derivation for the views that colour it and for find, so the drawn text and its offsets agree.

#[cfg(test)]
mod tests;

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
/// The 256-colour cube's channel levels.
const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// A colour a run names: one of the theme's 16 slots (which a theme switch recolours), or an exact one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Slot(u8),
    Rgb([u8; 3]),
}

/// What SGR has set for a run; the default is the surrounding text's look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Option<Ink>,
    pub bg: Option<Ink>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
    pub strike: bool,
}

/// Bytes `start..end` of the drawn text, in `style`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub start: usize,
    pub end: usize,
    pub style: Style,
}

/// The text as drawn and its styled runs (unstyled text has none), adjacent runs of one style merged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Styled {
    pub text: String,
    pub runs: Vec<Run>,
}

/// `raw` as drawn: its text without escapes and the runs SGR styled.
pub fn parse(raw: &str) -> Styled {
    if !raw.contains('\u{1b}') && !raw.contains('\r') {
        return Styled { text: raw.to_owned(), runs: Vec::new() };
    }
    let mut out = Out::default();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        let Some(e) = bytes[i..].iter().position(|&b| b == ESC).map(|at| i + at) else {
            out.plain(&raw[i..]);
            break;
        };
        out.plain(&raw[i..e]);
        let (end, sgr) = scan(bytes, e);
        if let Some(params) = sgr.and_then(|r| raw.get(r)) {
            out.style = apply_sgr(out.style, params);
        }
        i = end;
    }
    Styled { text: out.text, runs: out.runs }
}

/// `raw`'s drawn text alone.
pub fn strip(raw: &str) -> String {
    parse(raw).text
}

/// The last of `lines` that draws visible text, stripped and trimmed; a line of escapes alone draws nothing.
pub fn last_drawn_line<S: AsRef<str>>(lines: &[S]) -> Option<String> {
    lines.iter().rev().find_map(|raw| {
        let drawn = strip(raw.as_ref());
        drawn.lines().map(str::trim).rfind(|l| !l.is_empty()).map(str::to_owned)
    })
}

/// Whether `s` holds a terminal escape, so it draws as terminal output rather than Markdown.
pub fn has_escapes(s: &str) -> bool {
    s.contains("\u{1b}[")
}

#[derive(Default)]
struct Out {
    text: String,
    runs: Vec<Run>,
    style: Style,
    line_start: usize,
    /// A `\r` was seen: the line's next character erases it.
    pending_cr: bool,
}

impl Out {
    fn emit(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(s);
        if self.style == Style::default() {
            return;
        }
        match self.runs.last_mut() {
            Some(last) if last.end == start && last.style == self.style => last.end = self.text.len(),
            _ => self.runs.push(Run { start, end: self.text.len(), style: self.style }),
        }
    }

    fn truncate(&mut self, len: usize) {
        self.text.truncate(len);
        self.runs.retain(|r| r.start < len);
        if let Some(last) = self.runs.last_mut() {
            last.end = last.end.min(len);
        }
    }

    /// Text between escapes: a `\r` erases its line once more text follows on it, and then the whole line.
    fn plain(&mut self, chunk: &str) {
        let mut start = 0;
        for (k, ch) in chunk.char_indices() {
            if ch != '\r' && ch != '\n' {
                if self.pending_cr {
                    self.truncate(self.line_start);
                    self.pending_cr = false;
                }
                continue;
            }
            self.emit(&chunk[start..k]);
            start = k + 1;
            if ch == '\r' {
                self.pending_cr = true;
            } else {
                self.pending_cr = false;
                self.emit("\n");
                self.line_start = self.text.len();
            }
        }
        self.emit(&chunk[start..]);
    }
}

/// The index just past the escape at `raw[i]`, and its parameters' byte range when it is an SGR.
fn scan(raw: &[u8], i: usize) -> (usize, Option<std::ops::Range<usize>>) {
    let n = raw.len();
    let Some(&next) = raw.get(i + 1) else { return (n, None) };
    match next {
        b'[' => {
            let mut j = i + 2;
            while j < n && (0x20..=0x3f).contains(&raw[j]) {
                j += 1;
            }
            let Some(&last) = raw.get(j) else { return (n, None) };
            if !(0x40..=0x7e).contains(&last) {
                return (j, None);
            }
            // A private-parameter prefix (`<=>?`) makes it a mode set, not a style.
            let private = raw.get(i + 2).is_some_and(|b| b"<=>?".contains(b));
            (j + 1, (last == b'm' && !private).then_some(i + 2..j))
        }
        b']' => (string_end(raw, i + 2, true), None),
        // DCS, SOS, PM and APC end only at ST, so a BEL or a lone ESC inside stays payload.
        b'P' | b'X' | b'^' | b'_' => (string_end(raw, i + 2, false), None),
        0x20..=0x2f => {
            let mut j = i + 1;
            while j < n && (0x20..=0x2f).contains(&raw[j]) {
                j += 1;
            }
            (if j < n && raw[j] < 0x80 { j + 1 } else { j }, None)
        }
        0x30..=0x7e => (i + 2, None),
        _ => (i + 1, None),
    }
}

/// The index just past the string from `raw[j]` to its ST (`ESC \`), or to a BEL when `bel`; an unterminated one runs to the end.
fn string_end(raw: &[u8], mut j: usize, bel: bool) -> usize {
    while j < raw.len() {
        if bel && raw[j] == BEL {
            return j + 1;
        }
        if raw[j] == ESC && raw.get(j + 1) == Some(&b'\\') {
            return j + 2;
        }
        j += 1;
    }
    raw.len()
}

/// A 256-colour index: the 16 theme slots stay slots so a theme switch recolours them.
fn color256(n: Option<u32>) -> Option<Ink> {
    let n = u8::try_from(n?).ok()?;
    Some(match n {
        0..=15 => Ink::Slot(n),
        232.. => {
            let g = 8 + 10 * (n - 232);
            Ink::Rgb([g, g, g])
        }
        _ => {
            let i = usize::from(n - 16);
            Ink::Rgb([CUBE[i / 36], CUBE[(i / 6) % 6], CUBE[i % 6]])
        }
    })
}

fn apply_sgr(mut s: Style, params: &str) -> Style {
    // An empty parameter reads 0; one that is not a number matches nothing, as JavaScript's NaN does.
    let ps: Vec<Option<u32>> = if params.is_empty() {
        vec![Some(0)]
    } else {
        params.split(';').map(|p| if p.is_empty() { Some(0) } else { p.parse().ok() }).collect()
    };
    let at = |k: usize| ps.get(k).copied().flatten();
    let slot = |p: u32, base: u32| u8::try_from(p - base).ok().map(Ink::Slot);
    let mut i = 0;
    while i < ps.len() {
        match ps[i] {
            Some(0) => s = Style::default(),
            Some(1) => s.bold = true,
            Some(2) => s.dim = true,
            Some(3) => s.italic = true,
            Some(4) => s.underline = true,
            Some(7) => s.inverse = true,
            Some(9) => s.strike = true,
            Some(22) => (s.bold, s.dim) = (false, false),
            Some(23) => s.italic = false,
            Some(24) => s.underline = false,
            Some(27) => s.inverse = false,
            Some(29) => s.strike = false,
            Some(p @ 30..=37) => s.fg = slot(p, 30),
            Some(p @ 90..=97) => s.fg = slot(p, 82),
            Some(39) => s.fg = None,
            Some(p @ 40..=47) => s.bg = slot(p, 40),
            Some(p @ 100..=107) => s.bg = slot(p, 92),
            Some(49) => s.bg = None,
            Some(p @ (38 | 48)) => {
                let mut ink = None;
                if at(i + 1) == Some(5) {
                    ink = color256(at(i + 2));
                    i += 2;
                } else if at(i + 1) == Some(2) {
                    let rgb = [at(i + 2), at(i + 3), at(i + 4)].map(|v| v.and_then(|v| u8::try_from(v).ok()));
                    if let [Some(r), Some(g), Some(b)] = rgb {
                        ink = Some(Ink::Rgb([r, g, b]));
                    }
                    i += 4;
                }
                if let Some(ink) = ink {
                    if p == 38 { s.fg = Some(ink) } else { s.bg = Some(ink) }
                }
            }
            _ => {}
        }
        i += 1;
    }
    s
}
