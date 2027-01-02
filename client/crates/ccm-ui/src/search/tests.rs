//! The autocomplete's tokens, suggestions and inserts, and the calendar's grid, months and days.

use ccm_domain::find::query::LocalDateTime;

use super::calendar::{CELLS, Day, Month, stamp, time, typed_time};
use super::complete::{OPERATORS, Popup, Sources, Span, accept, append_operator, popup, token_at};
use super::pills::pills;

fn sources() -> Sources {
    Sources {
        tags: vec!["bug".into(), "feature".into()],
        projects: vec!["web-app".into(), "docs site".into()],
        sessions: vec![("0b7c3c2e-6f1a-4d4e".into(), "Fix the flaky login test".into()), ("5f0d9a64-2c1b".into(), "Dark mode".into())],
        tools: vec!["Bash".into(), "Read".into(), "WebFetch".into()],
        machines: Vec::new(),
    }
}

/// The inserts the popup at the end of `text` offers, or the calendar's operator.
fn offered(text: &str) -> Vec<String> {
    match popup(text, text.len(), &sources()) {
        Some((Popup::List(list), _)) => list.into_iter().map(|s| s.insert).collect(),
        Some((Popup::Calendar { key, value }, _)) => vec![format!("calendar {key} {value:?}")],
        None => Vec::new(),
    }
}

#[test]
fn the_token_at_the_caret_spans_its_word_and_a_quoted_value() {
    let text = "flaky tag:bu in:\"docs si";
    assert_eq!(token_at(text, 2), Span { start: 0, end: 5 });
    assert_eq!(token_at(text, 5), Span { start: 0, end: 5 }, "the caret just after a word is in it");
    assert_eq!(token_at(text, 12), Span { start: 6, end: 12 });
    assert_eq!(token_at(text, text.len()), Span { start: 13, end: text.len() }, "an open quote keeps its spaces");
    assert_eq!(token_at("a  b", 2), Span { start: 2, end: 2 }, "between words the token is empty");
    assert_eq!(token_at("", 0), Span { start: 0, end: 0 });
}

#[test]
fn a_word_suggests_the_operators_it_could_become() {
    assert_eq!(offered("ta"), ["tag:"]);
    assert_eq!(offered("flaky T"), ["tag:", "tool:"]);
    assert_eq!(offered("s"), ["session:"]);
    assert_eq!(offered("pro"), ["provider:"]);
    let help = OPERATORS.iter().find(|(key, _)| *key == "provider").map(|(_, says)| *says);
    assert_eq!(help, Some("claude, agy, codex or opencode"), "the legend and the suggestion name every CLI");
    assert!(offered("").is_empty() && offered("flaky ").is_empty(), "nothing between words");
    assert!(offered("zzz").is_empty());
}

#[test]
fn each_operator_suggests_its_values() {
    assert_eq!(offered("tag:"), ["tag:bug", "tag:feature"]);
    assert_eq!(offered("tag:fea"), ["tag:feature"]);
    assert_eq!(offered("provider:"), ["provider:claude", "provider:agy", "provider:codex", "provider:opencode"]);
    assert_eq!(offered("provider:co"), ["provider:codex", "provider:opencode"]);
    assert_eq!(offered("in:doc"), ["in:\"docs site\""], "a value with a space is quoted");
    assert_eq!(offered("in:\"docs s"), ["in:\"docs site\""]);
    assert_eq!(offered("from:a"), ["from:assistant"]);
    assert_eq!(offered("IS:"), ["is:bookmarked", "is:archived"]);
    assert_eq!(offered("has:"), ["has:link"]);
    assert_eq!(offered("session:login"), ["session:0b7c3c2e"], "a name matches anywhere");
    assert_eq!(offered("session:5f0"), ["session:5f0d9a64"], "an id by its prefix");
    assert!(offered("tag:bug").is_empty(), "a value typed in full is done");
    assert!(offered("nope:x").is_empty());
}

#[test]
fn a_session_sharing_its_first_block_is_suggested_by_its_whole_id() {
    let (first, second) = ("019b5a01-6f1a-7d4e-8001-000000000001", "019b5a01-9c2b-7d4e-8001-000000000002");
    let sessions =
        vec![(first.into(), "Codex one".into()), (second.into(), "Codex two".into()), ("5f0d9a64-2c1b".into(), "Dark mode".into())];
    let sources = Sources { sessions, ..sources() };
    let text = "session:";
    let Some((Popup::List(list), _)) = popup(text, text.len(), &sources) else { panic!("sessions") };
    let offered: Vec<&str> = list.iter().map(|s| s.insert.as_str()).collect();
    assert_eq!(offered, [&format!("session:{first}"), &format!("session:{second}"), "session:5f0d9a64"], "each names one session");
}

#[test]
fn a_date_operator_offers_the_calendar() {
    assert_eq!(offered("before:"), ["calendar before \"\""]);
    assert_eq!(offered("x after:2026-1"), ["calendar after \"2026-1\""]);
}

#[test]
fn taking_a_suggestion_replaces_the_token_and_spaces_a_value() {
    let text = "flaky ta";
    let Some((Popup::List(list), span)) = popup(text, text.len(), &sources()) else { panic!("operators") };
    assert_eq!(accept(text, span, &list[0].insert), ("flaky tag:".to_owned(), 10), "an operator keeps the caret on its value");
    let text = "tag:b login";
    let Some((Popup::List(list), span)) = popup(text, 5, &sources()) else { panic!("tags") };
    assert_eq!(span, Span { start: 0, end: 5 });
    assert_eq!(accept(text, span, &list[0].insert), ("tag:bug login".to_owned(), 8), "the space already there is kept");
    assert_eq!(accept("from:u", Span { start: 0, end: 6 }, "from:user"), ("from:user ".to_owned(), 10));
    assert_eq!(append_operator("", "tag"), ("tag:".to_owned(), 4));
    assert_eq!(append_operator("flaky  ", "in"), ("flaky in:".to_owned(), 9));
}

#[test]
fn a_month_grid_starts_on_the_sunday_on_or_before_the_first() {
    let dec = Month { year: 2026, month: 12 };
    let grid = dec.grid();
    assert_eq!(grid.len(), CELLS);
    assert_eq!(grid[0], Day { year: 2026, month: 11, day: 29 }, "2026-12-01 is a Tuesday");
    assert_eq!(grid[2], Day { year: 2026, month: 12, day: 1 });
    assert_eq!(grid[CELLS - 1], Day { year: 2027, month: 1, day: 9 });
    let feb = Month { year: 2026, month: 2 }.grid();
    assert_eq!(feb[0], Day { year: 2026, month: 2, day: 1 }, "2026-02-01 is a Sunday");
    let leap = Month { year: 2028, month: 2 }.grid();
    assert!(leap.contains(&Day { year: 2028, month: 2, day: 29 }));
    assert!(grid.windows(2).all(|w| w[0] < w[1]), "days run in order");
}

#[test]
fn months_step_across_years_and_days_read_as_the_query_writes_them() {
    let jan = Month { year: 2027, month: 1 };
    assert_eq!(jan.prev(), Month { year: 2026, month: 12 });
    assert_eq!(jan.prev().next(), jan);
    assert_eq!(jan.label(), "Jan 2027");
    let day = Day { year: 2026, month: 3, day: 7 };
    assert_eq!(day.iso(), "2026-03-07");
    assert_eq!(Day::parse("2026-03-07T10:30"), Some(day));
    assert_eq!(Day::parse("2026-02-30"), None);
    assert!(Month::of(day).contains(day) && !jan.contains(day));
}

#[test]
fn today_is_the_local_day_at_the_clock_passed_in() {
    let noon_utc = 1_796_299_200_000; // 2026-12-03T12:00Z
    assert_eq!(Day::at(noon_utc, 0), Some(Day { year: 2026, month: 12, day: 3 }));
    assert_eq!(Day::at(noon_utc, 13 * 60), Some(Day { year: 2026, month: 12, day: 4 }), "UTC+13 is past midnight");
    assert_eq!(Day::at(noon_utc, -13 * 60), Some(Day { year: 2026, month: 12, day: 2 }));
}

#[test]
fn tool_suggests_every_tool_called_most_used_first_matched_anywhere() {
    assert_eq!(offered("tool:"), ["tool:Bash", "tool:Read", "tool:WebFetch"]);
    assert_eq!(offered("tool:fet"), ["tool:WebFetch"], "anywhere in the name, any case");
    assert_eq!(offered("tool:a"), ["tool:Bash", "tool:Read"], "in the order the sessions use them");
}

#[test]
fn a_calendar_time_reads_as_hh_mm() {
    assert_eq!(time("14:05").as_deref(), Some("14:05"));
    assert_eq!(time(" 9:30 ").as_deref(), Some("09:30"), "a single-digit hour pads");
    for bad in ["24:00", "12:60", "1230", "12:5", "ab:cd", "", "123:00"] {
        assert_eq!(time(bad), None, "{bad:?}");
    }
    assert_eq!(typed_time("2026-12-01T14:00").as_deref(), Some("14:00"));
    assert_eq!(typed_time("2026-12-01"), None);
}

#[test]
fn a_card_stamps_its_moment_on_a_12_hour_clock() {
    let at = |month, day, hour, minute| LocalDateTime::new(2026, month, day, hour, minute).map(stamp);
    assert_eq!(at(10, 20, 19, 19).as_deref(), Some("Oct 20, 07:19 PM"));
    assert_eq!(at(1, 2, 0, 5).as_deref(), Some("Jan 2, 12:05 AM"), "midnight is 12 AM");
    assert_eq!(at(7, 9, 12, 0).as_deref(), Some("Jul 9, 12:00 PM"), "noon is 12 PM");
    assert_eq!(at(12, 31, 9, 9).as_deref(), Some("Dec 31, 09:09 AM"));
}

#[test]
fn the_pills_read_back_each_narrowing_and_the_free_text_last() {
    assert_eq!(pills("plain"), ["\"plain\""]);
    assert_eq!(
        pills(
            "cookie in:web provider:agy from:user after:2026-02-01 before:2026-03-04T18:15 tag:bug is:bookmarked is:archived tool:Bash has:link"
        ),
        [
            "in: web",
            "provider: Antigravity CLI",
            "from: user",
            "after: 2026-02-01",
            "before: 2026-03-04T18:15",
            "tag: bug",
            "⚑ bookmarked",
            "archived",
            "tool: Bash",
            "has link",
            "\"cookie\"",
        ]
    );
    assert_eq!(pills("machine:lab in:web"), ["machine: lab", "in: web"]);
    assert_eq!(pills("host:lab"), ["machine: lab"]);
    assert_eq!(pills("login from:bot"), ["\"login\""], "a malformed operator adds no pill");
    assert!(pills("  ").is_empty());
}
