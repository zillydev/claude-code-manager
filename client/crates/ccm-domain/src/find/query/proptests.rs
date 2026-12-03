use proptest::prelude::*;
use regex::Regex;

use super::date::days_in_month;
use super::tokens::{Token, tokens};
use super::*;

/// Query-shaped text: keys (known, unknown, mixed case), colons, quotes, Unicode and assorted whitespace.
fn query_text() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just("in:".to_string()),
        Just("After:".to_string()),
        Just("before:2026-02-29".to_string()),
        Just("tag:".to_string()),
        Just("\"".to_string()),
        Just(":".to_string()),
        Just(" ".to_string()),
        Just("\t\u{a0}\u{2003}\n".to_string()),
        Just("\u{a0}".to_string()),
        Just("\u{2003}".to_string()),
        Just("-".to_string()),
        "[a-zA-Z0-9_]{1,4}",
        "\\PC{1,3}",
    ];
    prop::collection::vec(piece, 0..12).prop_map(|parts| parts.concat())
}

fn valid_minute() -> impl Strategy<Value = (LocalDateTime, bool)> {
    (0..=9999i32, 1..=12u8, 0..=23u8, 0..=59u8, any::<bool>()).prop_flat_map(|(year, month, hour, minute, timed)| {
        (1..=days_in_month(year, month)).prop_map(move |day| {
            let (hour, minute) = if timed { (hour, minute) } else { (0, 0) };
            let at = LocalDateTime::new(year, month, day, hour, minute).unwrap_or_else(|| panic!("generated a valid minute"));
            (at, timed)
        })
    })
}

fn format(at: LocalDateTime, timed: bool) -> String {
    let date = format!("{:04}-{:02}-{:02}", at.year, at.month, at.day);
    if timed { format!("{date}T{:02}:{:02}", at.hour, at.minute) } else { date }
}

/// The grammar as one regex, the shape searchQuery.ts used: the hand tokenizer must agree with it token for token.
fn reference_tokens(input: &str) -> Vec<Token<'_>> {
    let re = Regex::new(r#"([A-Za-z0-9_]+):(?:"([^"]*)"|(\S+))|"([^"]*)"|(\S+)"#).unwrap_or_else(|e| panic!("{e}"));
    re.captures_iter(input)
        .map(|c| {
            let text = |i: usize| c.get(i).map(|m| m.as_str());
            match text(1) {
                Some(key) => Token::Keyed { raw: text(0).unwrap_or(""), key, value: text(2).or(text(3)).unwrap_or("") },
                None => Token::Free(text(4).or(text(5)).unwrap_or("")),
            }
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(160))]

    #[test]
    fn no_input_panics_and_every_error_names_a_key(input in prop_oneof![query_text(), any::<String>()], tz in -900..=900i32) {
        let q = SearchQuery::parse(&input, tz);
        prop_assert_eq!(q.text.trim(), q.text.as_str());
        for e in &q.errors {
            prop_assert!(KEYS.iter().any(|k| e.starts_with(&format!("{k}: expects "))), "{}", e);
        }
    }

    #[test]
    fn the_tokenizer_matches_the_reference_grammar(input in prop_oneof![query_text(), any::<String>()]) {
        prop_assert_eq!(tokens(&input), reference_tokens(&input));
    }

    #[test]
    fn a_valid_minute_round_trips_to_its_calendar_fields((at, timed) in valid_minute(), tz in -840..=840i32) {
        let raw = format(at, timed);
        prop_assert_eq!(LocalDateTime::parse(&raw), Some(at));
        let q = SearchQuery::parse(&format!("after:{raw} BEFORE:\"{raw}\""), tz);
        prop_assert!(q.errors.is_empty(), "{:?}", q.errors);
        let secs = q.after.unwrap_or_else(|| panic!("after:{raw} parsed"));
        prop_assert_eq!(q.before, Some(secs));
        prop_assert_eq!(secs.rem_euclid(60), 0);
        prop_assert_eq!(LocalDateTime::from_epoch_secs(secs, tz), Some(at));
        prop_assert_eq!(LocalDateTime::from_epoch_secs(secs + 59, tz), Some(at));
    }

    #[test]
    fn an_out_of_range_field_is_an_error_never_a_date(
        (at, _) in valid_minute(),
        field in 0..4usize,
        pick in any::<prop::sample::Index>(),
    ) {
        let (y, mut mo, mut d, mut h, mut mi) = (at.year, at.month, at.day, at.hour, at.minute);
        let bad: Vec<u8> = match field {
            0 => [0].into_iter().chain(13..=99).collect(),
            1 => [0].into_iter().chain(days_in_month(y, mo) + 1..=99).collect(),
            2 => (24..=99).collect(),
            _ => (60..=99).collect(),
        };
        let v = *pick.get(&bad);
        match field { 0 => mo = v, 1 => d = v, 2 => h = v, _ => mi = v }
        let raw = format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}");
        prop_assert_eq!(LocalDateTime::new(y, mo, d, h, mi), None);
        let q = SearchQuery::parse(&format!("before:{raw}"), 0);
        prop_assert_eq!(q.before, None);
        prop_assert_eq!(q.errors.len(), 1);
    }

    #[test]
    fn unknown_keys_are_kept_as_text(
        tokens in prop::collection::vec(prop_oneof!["[a-zA-Z_][a-zA-Z0-9_]{0,7}:[a-z0-9.-]{1,6}", "[a-z0-9]{1,6}"], 1..6),
    ) {
        let tokens: Vec<String> = tokens
            .into_iter()
            .filter(|t| t.split_once(':').is_none_or(|(k, _)| !KEYS.contains(&k.to_ascii_lowercase().as_str())))
            .collect();
        let q = SearchQuery::parse(&tokens.join("  "), 0);
        prop_assert_eq!(&q.text, &tokens.join(" "));
        prop_assert!(q.errors.is_empty());
        prop_assert_eq!(q.is_runnable(), !tokens.is_empty());
    }
}
