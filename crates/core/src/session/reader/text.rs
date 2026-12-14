//! Sizes and one-line cuts of text, as every view prints them.

/// Estimated tokens for `chars` characters of text.
pub fn tok(chars: usize) -> usize {
    chars.div_ceil(4)
}

/// The characters `tokens` tokens allow; saturates so a huge budget is no limit instead of overflowing.
pub fn chars_for(tokens: usize) -> usize {
    tokens.saturating_mul(4)
}

/// The estimated tokens of `chars` characters of text: `~950 tok`, `~6.0K tok`.
pub fn fmt_tok(chars: usize) -> String {
    format!("~{}", tokens(tok(chars) as u64))
}

/// A count of tokens: `950 tok`, `6.0K tok`, `126K tok`, `1.2M tok`.
pub fn tokens(n: u64) -> String {
    match n {
        0..1000 => format!("{n} tok"),
        1000..100_000 => format!("{:.1}K tok", n as f64 / 1e3),
        100_000..1_000_000 => format!("{}K tok", n / 1000),
        _ => format!("{:.1}M tok", n as f64 / 1e6),
    }
}

/// One line of at most `max` characters: whitespace runs collapsed, `…` when cut.
pub fn one_line(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut n = 0usize;
    let mut words = s.split_whitespace().peekable();
    while let Some(w) = words.next() {
        for c in w.chars() {
            if n + 1 >= max {
                out.push('…');
                return out;
            }
            out.push(c);
            n += 1;
        }
        if words.peek().is_some() {
            out.push(' ');
            n += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_estimate_reads_as_a_count_does_with_a_tilde() {
        for n in [0u64, 999, 1000, 99_999, 100_000, 999_999, 1_000_000, 2_059_070] {
            assert_eq!(fmt_tok(n as usize * 4), format!("~{}", tokens(n)), "{n}");
        }
        assert_eq!([950, 6000, 126_000, 2_059_070].map(tokens), ["950 tok", "6.0K tok", "126K tok", "2.1M tok"]);
    }

    #[test]
    fn a_budget_in_characters_saturates_instead_of_overflowing() {
        assert_eq!([0, 1500, 1 << 62, usize::MAX].map(chars_for), [0, 6000, usize::MAX, usize::MAX]);
        assert_eq!(tok(chars_for(1500)), 1500);
    }
}
