use super::*;

fn q(input: &str) -> SearchQuery {
    SearchQuery::parse(input, 0)
}

#[test]
fn operators_split_from_free_text() {
    let got = q("in:mono from:user rate limit");
    assert_eq!(got.project.as_deref(), Some("mono"));
    assert_eq!(got.role, Some(Role::User));
    assert_eq!(got.text, "rate limit");
    assert!(got.errors.is_empty());
}

#[test]
fn values_and_phrases_may_be_quoted() {
    let got = q(r#"in:"my proj" "exact phrase""#);
    assert_eq!(got.project.as_deref(), Some("my proj"));
    assert_eq!(got.text, "exact phrase");
}

#[test]
fn unknown_keys_stay_literal_text() {
    assert_eq!(q("foo:bar hello").text, "foo:bar hello");
    assert_eq!(q(r#"foo:"two words" x"#).text, r#"foo:"two words" x"#);
    assert_eq!(q("foo-bar:baz").text, "foo-bar:baz", "a key is word characters only");
}

#[test]
fn keys_match_case_insensitively() {
    let got = q("IN:mono From:Assistant PROVIDER:Agy");
    assert_eq!(got.project.as_deref(), Some("mono"));
    assert_eq!(got.role, Some(Role::Assistant));
    assert_eq!(got.provider, Some(Provider::Agy));
}

#[test]
fn tags_repeat_as_and_single_value_keys_keep_the_last() {
    let got = q("tag:wip tag:api in:a in:b tag:");
    assert_eq!(got.tags, ["wip", "api"]);
    assert_eq!(got.project.as_deref(), Some("b"));
    assert_eq!(q(r#"in:a in:"""#).project, None, "an empty last value clears the filter");
}

#[test]
fn keys_are_ascii_word_characters_and_words_split_on_unicode_spaces() {
    assert_eq!(super::tokens::tokens("a-in:x"), [super::tokens::Token::Free("a-in:x")]);
    let got = q("in:mono\u{a0}x\u{2003}y");
    assert_eq!((got.project.as_deref(), got.text.as_str()), (Some("mono"), "x y"));
}

#[test]
fn a_key_with_no_value_is_text() {
    let got = q("in: mono");
    assert_eq!((got.project, got.text.as_str()), (None, "in: mono"));
}

#[test]
fn an_unclosed_quote_is_part_of_a_bare_word() {
    let got = q(r#"in:"my proj x"#);
    assert_eq!(got.project.as_deref(), Some(r#""my"#));
    assert_eq!(got.text, "proj x");
    assert_eq!(q(r#""abc"def"#).text, "abc def", "a closed quote ends its token");
}

#[test]
fn dates_are_local_midnight_and_minutes() {
    assert_eq!(q("after:2026-07-01").after, Some(1_782_864_000));
    let got = q("after:2026-07-01T14:30 before:2028-02-29T23:59");
    assert_eq!((got.after, got.before), (Some(1_782_916_200), Some(1_835_481_540)));
    assert!(got.errors.is_empty());
    let ist = SearchQuery::parse("after:2026-07-01", 330);
    assert_eq!(ist.after, Some(1_782_864_000 - 330 * 60), "UTC+05:30 midnight is 18:30 UTC the day before");
    let west = SearchQuery::parse("before:1970-01-01", -60);
    assert_eq!(west.before, Some(3600));
}

#[test]
fn each_date_converts_with_the_offset_in_effect_on_it() {
    // A UTC+01:00 zone that observes +02:00 from April through September.
    let summer = |at: LocalDateTime| if (4..=9).contains(&at.month) { 120 } else { 60 };
    let got = SearchQuery::parse_with("after:2026-01-10 before:2026-07-10", summer);
    assert_eq!(got.after, LocalDateTime::new(2026, 1, 10, 0, 0).map(|at| at.to_epoch_secs(60)));
    assert_eq!(got.before, LocalDateTime::new(2026, 7, 10, 0, 0).map(|at| at.to_epoch_secs(120)));
    assert_eq!(got.before.zip(got.after).map(|(b, a)| b - a), Some(181 * 86_400 - 3600));
}

#[test]
fn out_of_range_dates_error_instead_of_rolling_over() {
    for v in ["2026-13-45", "2026-00-10", "2026-02-30", "2026-04-31", "2026-11-01T25:00", "2026-11-01T12:60", "2026-11-01T24:00"] {
        let got = q(&format!("before:{v}"));
        assert_eq!(got.before, None, "{v}");
        assert_eq!(got.errors, [format!("before: expects yyyy-mm-dd or yyyy-mm-ddThh:mm, got \"{v}\"")], "{v}");
    }
    assert!(q("after:2028-02-29T23:59").errors.is_empty(), "2028 is a leap year");
    assert_eq!(q("after:2100-02-29").errors.len(), 1, "2100 is not");
    assert!(q("after:2000-02-29").errors.is_empty(), "2000 is");
}

#[test]
fn only_the_two_exact_date_shapes_parse() {
    for v in [
        "2026-7-01",
        "2026-07-01T14",
        "2026-07-01t14:30",
        "2026-07-01T14:30:00",
        "+026-07-01",
        "2026/07/01",
        "2026_07-01",
        "2026-07_01",
        "2026-07-01T14_30",
        "２026-07-01",
    ] {
        assert_eq!(LocalDateTime::parse(v), None, "{v}");
    }
}

#[test]
fn malformed_values_are_errors_never_panics() {
    let got = q("before:july from:bot is:starred has:image provider:gemini");
    assert_eq!(
        got.errors,
        [
            r#"before: expects yyyy-mm-dd or yyyy-mm-ddThh:mm, got "july""#,
            r#"from: expects user|assistant, got "bot""#,
            r#"is: expects bookmarked|archived, got "starred""#,
            r#"has: expects link, got "image""#,
            r#"provider: expects claude|agy|codex|opencode, got "gemini""#,
        ]
    );
    assert_eq!(got.text, "", "a malformed operator is not text either");
}

#[test]
fn flags_and_providers() {
    let got = q("is:Bookmarked has:LINK provider:antigravity parser");
    assert!(got.bookmarked && got.has_link);
    assert_eq!(got.provider, Some(Provider::Agy));
    assert_eq!(got.text, "parser");
    assert_eq!(q("provider:claude").provider, Some(Provider::Claude));
    assert_eq!(q("provider:Codex").provider, Some(Provider::Codex));
    assert_eq!(q("provider:OpenCode").provider, Some(Provider::OpenCode));
}

#[test]
fn runnable_needs_text_or_an_operator() {
    assert!(!q("   ").is_runnable());
    assert!(!q(r#""""#).is_runnable());
    assert!(!q("before:nope").is_runnable());
    for input in [
        "x",
        "tool:Bash",
        "in:a",
        "from:user",
        "tag:t",
        "is:bookmarked",
        "is:archived",
        "has:link",
        "session:ab",
        "provider:agy",
        "before:2026-01-01",
    ] {
        assert!(q(input).is_runnable(), "{input}");
    }
    assert!(q("after:1970-01-01").is_runnable(), "epoch zero still narrows");
}

#[test]
fn every_key_is_an_operator() {
    for key in KEYS {
        assert_ne!(q(&format!("{key}:x")).text, format!("{key}:x"), "{key}");
    }
}

#[test]
fn after_is_inclusive_and_before_exclusive() {
    let got = q("after:1970-01-01T00:01 before:1970-01-01T00:03");
    assert!(!got.admits_time(59));
    assert!(got.admits_time(60) && got.admits_time(179));
    assert!(!got.admits_time(180));
    assert!(q("").admits_time(i64::MIN));
}

#[test]
fn epoch_seconds_convert_back_to_the_local_minute() {
    let at = LocalDateTime::new(1969, 12, 31, 23, 59);
    assert_eq!(at.map(|a| a.to_epoch_secs(0)), Some(-60));
    assert_eq!(LocalDateTime::from_epoch_secs(-1, 0), at, "seconds are dropped toward the earlier minute");
    assert_eq!(LocalDateTime::from_epoch_secs(i64::MAX, 60), None);
    assert_eq!(LocalDateTime::from_epoch_secs(i64::MIN, 0), None);
}
