use super::{Ink, Run, Style, has_escapes, last_drawn_line, parse, strip};

fn runs(raw: &str) -> Vec<(String, Style)> {
    let s = parse(raw);
    s.runs.iter().map(|Run { start, end, style }| (s.text[*start..*end].to_owned(), *style)).collect()
}

#[test]
fn escapes_go_and_a_redrawn_line_keeps_its_last_drawing() {
    assert_eq!(strip("\u{1b}[31mred\u{1b}[0m and \u{1b}[1;32mgreen\u{1b}[m"), "red and green");
    assert_eq!(strip("\u{1b}]0;title\u{7}after"), "after");
    assert_eq!(strip("\u{1b}]8;;https://x\u{1b}\\link\u{1b}]8;;\u{1b}\\"), "link");
    assert_eq!(strip("10%\r50%\r100%\ndone\r\n"), "100%\ndone\n");
    assert_eq!(strip("\u{1b}[?25lhidden cursor\u{1b}[2K\u{1b}(Bx\u{1b}7y"), "hidden cursorxy");
    assert_eq!(strip("cut \u{1b}["), "cut ");
    assert_eq!(strip("plain"), "plain");
    assert!(has_escapes("\u{1b}[0m") && !has_escapes("plain"));
}

#[test]
fn sgr_styles_runs_and_resets_end_them() {
    let red = Style { fg: Some(Ink::Slot(1)), ..Style::default() };
    let bold_green = Style { fg: Some(Ink::Slot(2)), bold: true, ..Style::default() };
    assert_eq!(runs("\u{1b}[31mred\u{1b}[0m and \u{1b}[1;32mgreen\u{1b}[m"), [("red".into(), red), ("green".into(), bold_green)]);
    let bright = Style { fg: Some(Ink::Slot(9)), bg: Some(Ink::Slot(12)), ..Style::default() };
    assert_eq!(runs("\u{1b}[91;104mx"), [("x".into(), bright)]);
    let rest = Style { italic: true, underline: true, inverse: true, strike: true, ..Style::default() };
    assert_eq!(runs("\u{1b}[1;2;3;4;7;9;22mx"), [("x".into(), rest)], "22 ends bold and dim alike");
    assert_eq!(runs("\u{1b}[31ma\u{1b}[39mb"), [("a".into(), red)]);
    assert_eq!(runs("\u{1b}[31ma\u{1b}[31mb"), [("ab".into(), red)], "one style, one run");
    assert_eq!(runs("\u{1b}[?31mplain"), [], "a private mode set is no style");
}

#[test]
fn extended_colours_read_as_the_cube_the_greys_or_exact_rgb() {
    let fg = |raw: &str| runs(raw).first().and_then(|(_, s)| s.fg);
    assert_eq!(fg("\u{1b}[38;5;3mx"), Some(Ink::Slot(3)));
    assert_eq!(fg("\u{1b}[38;5;196mx"), Some(Ink::Rgb([255, 0, 0])));
    assert_eq!(fg("\u{1b}[38;5;244mx"), Some(Ink::Rgb([128, 128, 128])));
    assert_eq!(fg("\u{1b}[38;2;1;2;3mx"), Some(Ink::Rgb([1, 2, 3])));
    assert_eq!(fg("\u{1b}[38;2;1;2;300;1mx"), None, "an out-of-range channel sets nothing, and the 1 after it is skipped");
    let bg = runs("\u{1b}[48;5;16;1mx");
    assert_eq!(bg, [("x".into(), Style { bg: Some(Ink::Rgb([0, 0, 0])), bold: true, ..Style::default() })]);
}

#[test]
fn a_redraw_drops_the_styled_runs_it_erases() {
    let red = Style { fg: Some(Ink::Slot(1)), ..Style::default() };
    let s = parse("\u{1b}[31m10%\u{1b}[0m\r\u{1b}[32m100%\u{1b}[0m\ndone");
    assert_eq!(s.text, "100%\ndone");
    assert_eq!(s.runs, [Run { start: 0, end: 4, style: Style { fg: Some(Ink::Slot(2)), ..Style::default() } }]);
    assert_eq!(runs("\u{1b}[31mok\r\n"), [("ok\n".into(), red)], "a \\r before the newline erases nothing");
}

#[test]
fn the_last_drawn_line_skips_lines_of_escapes_alone() {
    assert_eq!(last_drawn_line(&["bad config", "\u{1b}[0m"]).as_deref(), Some("bad config"));
    assert_eq!(last_drawn_line(&["bad config", "\u{1b}[31m  \u{1b}[0m", ""]).as_deref(), Some("bad config"));
    assert_eq!(last_drawn_line(&["\u{1b}[31mbad config\u{1b}[0m"]).as_deref(), Some("bad config"), "drawn, not raw");
    assert_eq!(last_drawn_line(&["\u{1b}[31m\u{1b}[0m"]), None);
    assert_eq!(last_drawn_line::<&str>(&[]), None);
    assert_eq!(last_drawn_line(&["  padded  ", "first\nlast\n  "]).as_deref(), Some("last"), "a multi-line entry ends on its last");
    assert_eq!(last_drawn_line(&["10%\r100%"]).as_deref(), Some("100%"), "a redrawn line keeps its last drawing");
}

#[test]
fn control_strings_drop_through_their_st() {
    assert_eq!(strip("before \u{1b}P$qm\u{1b}\\after"), "before after", "DCS");
    assert_eq!(strip("before \u{1b}Xsos\u{1b}\\after"), "before after", "SOS");
    assert_eq!(strip("before \u{1b}^pm\u{1b}\\after"), "before after", "PM");
    assert_eq!(strip("before \u{1b}_apc\u{1b}\\after"), "before after", "APC");
    assert_eq!(strip("a\u{1b}Pfoo\u{1b}bar\u{1b}\\b"), "ab", "a lone ESC stays payload");
    assert_eq!(strip("a\u{1b}Ptmux;\u{1b}\u{1b}]0;t\u{7}\u{1b}\\b"), "ab", "tmux passthrough's doubled ESC and inner BEL stay payload");
    assert_eq!(strip("a\u{1b}_x\u{7}y\u{1b}\\b"), "ab", "BEL ends an OSC, not an APC");
    assert_eq!(strip("cut \u{1b}P$qm"), "cut ", "an unterminated DCS runs to the end");
    assert_eq!(strip("cut \u{1b}_apc\u{1b}"), "cut ", "an unterminated APC runs to the end");
    let red = Style { fg: Some(Ink::Slot(1)), ..Style::default() };
    assert_eq!(runs("\u{1b}[31ma\u{1b}P1;2|x\u{1b}\\b"), [("ab".into(), red)], "a DCS leaves the style it crossed");
    assert_eq!(last_drawn_line(&["bad config", "\u{1b}P$qm\u{1b}\\"]).as_deref(), Some("bad config"));
}

#[test]
fn any_escape_without_a_csi_still_reads_as_terminal_output() {
    let cases = [
        ("\u{1b}]0;title\u{7}after", "after", "OSC ended by BEL"),
        ("\u{1b}]8;;https://x\u{1b}\\link\u{1b}]8;;\u{1b}\\", "link", "OSC 8 hyperlink"),
        ("before \u{1b}P$qm\u{1b}\\after", "before after", "DCS"),
        ("before \u{1b}_apc\u{1b}\\after", "before after", "APC"),
        ("a\u{1b}(Bb\u{1b}7c\u{1b}=d", "abcd", "two-byte escapes"),
        ("trailing\u{1b}", "trailing", "a lone ESC at the end"),
    ];
    for (raw, drawn, what) in cases {
        assert!(has_escapes(raw), "{what} has no CSI but must not render as Markdown");
        assert_eq!(strip(raw), drawn, "{what}");
    }
    assert!(!has_escapes("[31m no ESC, so plain"));
}
