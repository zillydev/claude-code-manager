//! How many columns text takes on a terminal, for tables whose cells hold names people chose.

use std::sync::LazyLock;

use regex::Regex;

/// A flag, an emoji with its modifiers and what is joined to it, or one East Asian wide character: two columns each.
const WIDE: &str = r"(?x)
    \p{Regional_Indicator}{2}
  | (?: [\p{Emoji_Presentation}--\p{Regional_Indicator}] | \p{Emoji}\u{FE0F} | \p{Emoji_Modifier_Base}\p{Emoji_Modifier} )
    [\u{FE0F}\u{20E3}\p{Emoji_Modifier}]*
    (?: \u{200D} \p{Extended_Pictographic} [\u{FE0F}\p{Emoji_Modifier}]* )*
  | [\u{1100}-\u{115F} \u{2329}\u{232A} \u{2E80}-\u{303E} \u{3041}-\u{3247} \u{3250}-\u{A4C6} \u{A960}-\u{A97C}
     \u{AC00}-\u{D7A3} \u{F900}-\u{FAFF} \u{FE10}-\u{FE19} \u{FE30}-\u{FE6B} \u{FF01}-\u{FF60} \u{FFE0}-\u{FFE6}
     \u{16FE0}-\u{18D08} \u{1AFF0}-\u{1B2FB} \u{1F200}-\u{1F265} \u{20000}-\u{3FFFD} --\p{Mn}]";

/// What draws over the character before it, or not at all: marks, joiners, controls and a Hangul syllable's later letters.
const ZERO: &str = r"[\p{Mn}\p{Me}\p{Cc}\p{Default_Ignorable_Code_Point}\u{1160}-\u{11FF}\u{D7B0}-\u{D7FF}--\u{AD}]";

static PATTERNS: LazyLock<Option<(Regex, Regex)>> = LazyLock::new(|| Some((Regex::new(WIDE).ok()?, Regex::new(ZERO).ok()?)));

/// The columns `s` takes on a terminal.
pub fn width(s: &str) -> usize {
    match &*PATTERNS {
        Some((wide, zero)) if !s.is_ascii() => zero.replace_all(&wide.replace_all(s, "  "), "").chars().count(),
        _ => s.chars().count(),
    }
}

/// The columns the widest of `cells` takes.
pub fn widest<'a>(cells: impl IntoIterator<Item = &'a str>) -> usize {
    cells.into_iter().map(width).max().unwrap_or(0)
}

/// `s` with spaces after it up to `columns`.
pub fn pad(s: &str, columns: usize) -> String {
    format!("{s}{}", " ".repeat(columns.saturating_sub(width(s))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_takes_the_columns_a_terminal_draws_it_in() {
        assert!(PATTERNS.is_some(), "both patterns compile");
        for (text, columns) in [
            ("", 0),
            ("claude-manager", 14),
            ("zoë", 3),
            ("zoe\u{308}", 3),
            ("a…b·c→", 6),
            ("日本語", 6),
            ("ｱｲｳ", 3),
            ("ＡＢ", 4),
            ("か\u{3099}", 2),
            ("한글", 4),
            ("\u{1112}\u{1161}\u{11ab}", 2),
            ("🚀 lab", 6),
            ("👍🏽", 2),
            ("☝🏽", 2),
            ("❤", 1),
            ("❤\u{fe0f}", 2),
            ("1\u{fe0f}\u{20e3}", 2),
            ("👩\u{200d}🚀", 2),
            ("👩\u{200d}⚕\u{fe0f}", 2),
            ("👨\u{200d}👩\u{200d}👧\u{200d}👦", 2),
            ("🇫🇷🇯🇵", 4),
            ("🚀🚀", 4),
            ("क्\u{200d}ष", 2),
            ("a\u{200b}b", 2),
        ] {
            assert_eq!(width(text), columns, "{text:?}");
        }
    }

    #[test]
    fn a_cell_is_padded_to_its_column_and_never_cut() {
        assert_eq!(pad("日本", 6), "日本  ");
        assert_eq!(pad("日本", 2), "日本");
        assert_eq!(widest(["abc", "日本"]), 4);
        assert_eq!(widest([]), 0);
    }
}
