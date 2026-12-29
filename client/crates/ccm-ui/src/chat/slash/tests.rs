//! The menu's rows, ranking, highlights and completion, and the send verdict, over the command list Claude Code 2.1.332
//! recorded (`ccm-core/tests/fixtures/claude-wire/slash-commands.jsonl`).

use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatInfo, SendMode, SlashCommand};
use serde_json::Value;

use super::*;

const RECORDING: &str = include_str!("../../../../ccm-core/tests/fixtures/claude-wire/slash-commands.jsonl");
const C: Provider = Provider::Claude;

/// The `initialize` answer's commands, read as the Claude driver reads them.
fn recorded() -> Vec<SlashCommand> {
    let answer = RECORDING
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|l| l.get("stdout").and_then(Value::as_str).and_then(|s| serde_json::from_str::<Value>(s).ok()))
        .find(|v| v.pointer("/response/response/commands").is_some())
        .unwrap_or_else(|| panic!("the recording answers initialize"));
    let text = |c: &Value, key: &str| c.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    let Some(commands) = answer.pointer("/response/response/commands").and_then(Value::as_array) else { panic!("a list") };
    commands
        .iter()
        .map(|c| SlashCommand {
            name: text(c, "name"),
            description: text(c, "description"),
            argument_hint: Some(text(c, "argumentHint")).filter(|h| !h.is_empty()),
            aliases: c
                .get("aliases")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            builtin: c.get("builtin").and_then(Value::as_bool).unwrap_or(false),
        })
        .collect()
}

fn info(commands: Vec<SlashCommand>) -> ChatInfo {
    ChatInfo { provider: C, commands, ..ChatInfo::default() }
}

fn own() -> CommandList {
    list(Some(&info(recorded())), true).unwrap_or_else(|| panic!("a list"))
}

fn other() -> CommandList {
    list(Some(&info(recorded())), false).unwrap_or_else(|| panic!("a list"))
}

fn row<'a>(l: &'a CommandList, name: &str) -> Option<&'a Row> {
    l.rows.iter().find(|r| r.name == name)
}

#[test]
fn the_list_reads_sources_aliases_and_drops_another_folders_own() {
    assert_eq!(list(None, true), None);
    let l = own();
    assert_eq!(l.rows.len(), 72, "Claude lists /model and /effort itself");
    let cmd = row(&l, "slash-cmd").cloned();
    let want = Row {
        name: "slash-cmd".into(),
        description: "A project command for the slash recording".into(),
        hint: Some("<word>".into()),
        aliases: Vec::new(),
        builtin: false,
        source: Some(Source::Project),
    };
    assert_eq!(cmd, Some(want));
    assert_eq!(row(&l, "slash-skill").and_then(|r| r.source), Some(Source::Project));
    let chrome = row(&l, "chrome-browser");
    assert_eq!(
        chrome.map(|r| (r.source, r.aliases.clone())),
        Some((Some(Source::Synced), vec!["anthropic-skills:chrome-browser".to_string()]))
    );
    let review = row(&l, "code-review");
    assert_eq!(review.map(|r| (r.source, r.builtin, r.aliases.clone())), Some((None, true, vec!["review".to_string()])));
    assert!(l.rows.iter().filter(|r| r.source == Some(Source::Synced)).count() >= 10);
    assert!(l.rows.iter().all(|r| !r.description.ends_with("(project)") && !r.description.ends_with("(claude.ai sync)")));
    let o = other();
    assert!(!o.own && o.rows.iter().all(|r| r.builtin || r.source == Some(Source::Synced)));
    assert!(row(&o, "context").is_some() && row(&o, "chrome-browser").is_some());
    assert!(row(&o, "slash-cmd").is_none() && row(&o, "slash-skill").is_none());
}

#[test]
fn the_client_lists_what_it_runs_itself_when_the_cli_does_not() {
    let compact =
        SlashCommand { name: "compact".into(), description: "Compact".into(), argument_hint: None, aliases: Vec::new(), builtin: true };
    let Some(l) = list(Some(&info(vec![compact.clone()])), true) else { panic!("a list") };
    assert_eq!(l.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["compact", "model", "effort"]);
    let agy = ChatInfo { provider: Provider::Agy, commands: vec![compact], ..ChatInfo::default() };
    let Some(a) = list(Some(&agy), true) else { panic!("a list") };
    assert_eq!(a.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["compact", "model", "effort"], "Agy has efforts too");
}

#[test]
fn the_menu_offers_neither_internal_nor_refused_commands() {
    let l = own();
    let names: Vec<&str> = menu_rows(&l, C).iter().map(|r| r.name.as_str()).collect();
    for gone in ["__remote-workflow", "clear", "mcp", "fast"] {
        assert!(!names.contains(&gone), "{gone}");
    }
    for kept in ["compact", "context", "config", "doctor", "model", "effort", "slash-cmd", "chrome-browser", "code-review"] {
        assert!(names.contains(&kept), "{kept}");
    }
    assert!(menu_rows(&l, C).iter().all(|r| verdict(&format!("/{}", r.name), Some(&l), C) == Verdict::Send));
}

#[test]
fn first_word_and_the_menu_query() {
    for (text, word) in [("/context", "/context"), ("/model opus", "/model"), ("/slash-cmd\nmore", "/slash-cmd")] {
        assert_eq!(first_word(text), Some(word));
    }
    assert_eq!(first_word("/anthropic-skills:docs x"), Some("/anthropic-skills:docs"));
    for text in ["/usr/bin is…", "/a/b", "/", "/ x", "hello /context", " /context", ""] {
        assert_eq!(first_word(text), None, "{text:?}");
    }
    assert_eq!(menu_query("/", 1), Some(""));
    assert_eq!(menu_query("/co", 3), Some("co"));
    assert_eq!(menu_query("/co", 1), Some("co"));
    assert_eq!(menu_query("/slash-cdm hello", 10), Some("slash-cdm"));
    assert_eq!(menu_query("/slash-cdm hello", 5), Some("slash-cdm"));
    assert_eq!(menu_query("/a\nb", 2), Some("a"));
    for (text, caret) in [("/co", 0), ("/co hello", 4), ("/co hello", 9), ("/a\nb", 4), ("/usr/bin", 4), ("hi", 2), ("", 0)] {
        assert_eq!(menu_query(text, caret), None, "{text:?} at {caret}");
    }
}

fn rows(spec: &[(&str, &[&str], &str)]) -> Vec<Row> {
    spec.iter()
        .map(|(name, aliases, description)| Row {
            name: (*name).into(),
            description: (*description).into(),
            hint: None,
            aliases: aliases.iter().map(|a| a.to_string()).collect(),
            builtin: true,
            source: None,
        })
        .collect()
}

fn ranked(query: &str) -> Vec<(String, u8, Option<String>)> {
    let all = rows(&[
        ("zeta", &[], "mentions co here"),
        ("cost-report", &[], ""),
        ("usage", &["cost", "stats"], ""),
        ("deco", &[], ""),
        ("alpha", &["rococo"], ""),
        ("co", &[], ""),
        ("cobalt", &[], ""),
        ("beta", &["copilot"], ""),
        ("nothing", &[], ""),
    ]);
    let refs: Vec<&Row> = all.iter().collect();
    rank(&refs, query).iter().map(|r| (r.row.name.clone(), r.tier, r.alias.map(str::to_string))).collect()
}

#[test]
fn a_query_ranks_whole_names_then_starts_then_insides() {
    let empty = ranked("");
    assert!(empty.iter().all(|(_, tier, alias)| *tier == 0 && alias.is_none()));
    let names: Vec<&str> = empty.iter().map(|(n, ..)| n.as_str()).collect();
    assert_eq!(names, ["alpha", "beta", "co", "cobalt", "cost-report", "deco", "nothing", "usage", "zeta"]);
    let s = |n: &str, t: u8, a: Option<&str>| (n.to_string(), t, a.map(str::to_string));
    let co = vec![
        s("co", 0, None),
        s("cobalt", 1, None),
        s("cost-report", 1, None),
        s("beta", 2, Some("copilot")),
        s("usage", 2, Some("cost")),
        s("deco", 3, None),
        s("alpha", 4, Some("rococo")),
        s("zeta", 5, None),
    ];
    assert_eq!(ranked("co"), co);
    assert_eq!(ranked("CO"), co, "case never matters");
    assert_eq!(ranked("cost").first(), Some(&s("usage", 0, Some("cost"))));
    assert_eq!(ranked("qqq"), []);
}

#[test]
fn the_first_highlight_is_a_start_match_and_never_a_refused_name() {
    let l = own();
    let menu = menu_rows(&l, C);
    let hl = |q: &str| first_highlight(&rank(&menu, q), q, C).map(str::to_string);
    assert_eq!(hl(""), rank(&menu, "").first().map(|r| r.row.name.clone()));
    for (q, want) in [("slash-c", "slash-cmd"), ("conte", "context"), ("review", "code-review"), ("cost", "usage")] {
        assert_eq!(hl(q).as_deref(), Some(want), "{q}");
    }
    for q in ["help", "ompact", "chrome", "Chrome", "plan", "clear", "qqqq"] {
        assert_eq!(hl(q), None, "{q}");
    }
    assert!(TERMINAL_ONLY.iter().all(|name| hl(name).is_none()));
}

#[test]
fn the_highlight_sticks_where_the_user_moved_it_and_wraps() {
    let all = rows(&[("compact", &[], ""), ("context", &[], ""), ("usage", &[], "")]);
    let refs: Vec<&Row> = all.iter().collect();
    let active = |q: &str, moved| active_row(&rank(&refs, q), q, moved, C);
    assert_eq!(active("co", None), Some("compact"));
    assert_eq!(active("co", Some(("co", "context"))), Some("context"));
    assert_eq!(active("con", Some(("co", "compact"))), Some("context"), "a new query starts over");
    let names = ["a", "b", "c"];
    assert_eq!(step_row(&names, None, true), Some("a"));
    assert_eq!(step_row(&names, None, false), Some("c"));
    assert_eq!(step_row(&names, Some("c"), true), Some("a"));
    assert_eq!(step_row(&names, Some("a"), false), Some("c"));
    assert_eq!(step_row(&[], None, true), None);
}

#[test]
fn picking_completing_and_the_argument_hint() {
    assert_eq!(with_command("/co", "compact"), "/compact");
    assert_eq!(with_command("/slash-cdm hello", "slash-cmd"), "/slash-cmd hello");
    assert_eq!(with_command("/conte\nline two\n\nline four", "context"), "/context\nline two\n\nline four");
    assert_eq!(with_command("/", "advisor"), "/advisor");
    assert_eq!(complete("/slash", "slash-cmd"), "/slash-cmd ");
    assert_eq!(complete("/slash x", "slash-cmd"), "/slash-cmd x");
    let l = own();
    assert_eq!(ghost("/slash-cmd ", 11, &l.rows), Some("<word>"));
    assert_eq!(ghost("/slash-skill ", 13, &l.rows), Some("[topic]"));
    for (text, caret) in [
        ("/slash-cmd ", 10),
        ("/slash-cmd", 10),
        ("/slash-cmd x", 12),
        ("/slash-cmd  ", 12),
        ("/context ", 9),
        ("/nope ", 6),
        ("/review ", 8),
    ] {
        assert_eq!(ghost(text, caret, &l.rows), None, "{text:?}");
    }
}

#[test]
fn listed_by_name_or_alias_at_the_start() {
    let l = own();
    assert!(listed("/context", Some(&l)));
    assert!(listed("  /slash-cmd hello", Some(&l)));
    for text in ["/no-such-command-zz", "/usr/bin is that a folder?", "explain /context"] {
        assert!(!listed(text, Some(&l)), "{text}");
    }
    assert!(!listed("/context", None));
}

fn refused(text: &str, l: Option<&CommandList>) -> Option<Refusal> {
    match verdict(text, l, C) {
        Verdict::Send => None,
        Verdict::Refuse(r) => Some(r),
    }
}

#[test]
fn the_verdict_sends_plain_text_and_listed_commands() {
    let (o, x) = (own(), other());
    for l in [Some(&o), Some(&x), None] {
        for text in ["hello", "explain /clear", "", "/", "/usr/bin is that a folder?", "  /compact"] {
            assert_eq!(refused(text, l), None, "{text:?}");
        }
    }
    for text in [
        "/context",
        "/compact keep the tests",
        "/model opus",
        "/config",
        "/doctor",
        "/review 12",
        "/cost",
        "/slash-cmd hello",
        "/anthropic-skills:docs",
    ] {
        assert_eq!(refused(text, Some(&o)), None, "{text}");
    }
    for text in ["/nope", "/slash-cmd hello", "/clearly", "/mcpx"] {
        assert_eq!(refused(text, Some(&x)), None, "another folder's list refuses nothing unlisted: {text}");
        assert_eq!(refused(text, None), None);
    }
}

#[test]
fn the_verdict_refuses_with_the_line_that_says_why() {
    let o = own();
    let line = |text: &str, l: Option<&CommandList>| refused(text, l).map(|r| (r.text, r.send_anyway));
    let fast = Some(("Fast mode works only in the claude CLI: run claude in a terminal and type /fast there.".to_string(), false));
    for text in ["/fast", "/fast on", " /fast off"] {
        assert_eq!(line(text, Some(&o)), fast);
        assert_eq!(line(text, None), fast);
    }
    let shell = Some(("Shell commands don't run from here: run them in your own terminal.".to_string(), false));
    assert_eq!(line("!ls", None), shell);
    assert_eq!(line(" !git status", Some(&o)), shell);
    let clear = Some(("/clear isn't available here: use + New to start a new session.".to_string(), false));
    for text in ["/clear", "/clear foo", "/reset", "/new"] {
        assert_eq!(line(text, None), clear, "{text}");
    }
    let cli_only = |name: &str| Some((format!("/{name} works only in the claude CLI: run claude in a terminal and type it there."), false));
    assert_eq!(line("/help", None), cli_only("help"));
    assert_eq!(line("/resume abc", Some(&o)), cli_only("resume"));
    assert_eq!(line("/mcp", None), cli_only("mcp"));
    let nope = Some(("Claude doesn't list /nope here. It may work if you run claude in a terminal.".to_string(), true));
    assert_eq!(line("/nope", Some(&o)), nope);
    assert!(line("/clearly", Some(&o)).is_some_and(|(_, anyway)| anyway));
}

#[test]
fn antigravity_meets_only_its_own_refusals() {
    let agy = |text: &str| verdict(text, None, Provider::Agy);
    assert_eq!(agy("/help"), Verdict::Send, "the terminal-only names are Claude's");
    assert_eq!(agy("/fast"), Verdict::Send);
    let Verdict::Refuse(clear) = agy("/clear") else { panic!("refused") };
    assert_eq!(clear.text, "/clear isn't available here: use + New to start a new session.");
    let agy_list = ChatInfo { provider: Provider::Agy, ..ChatInfo::default() };
    let l = list(Some(&agy_list), true);
    let Verdict::Refuse(unlisted) = verdict("/nope", l.as_ref(), Provider::Agy) else { panic!("refused") };
    assert_eq!(unlisted.text, "Antigravity doesn't list /nope here. It may work if you run agy in a terminal.");
}

#[test]
fn opencode_meets_only_its_own_refusals() {
    let command = |name: &str| SlashCommand {
        name: name.into(),
        description: String::new(),
        argument_hint: None,
        aliases: Vec::new(),
        builtin: true,
    };
    let info = ChatInfo { provider: Provider::OpenCode, commands: vec![command("init"), command("compact")], ..ChatInfo::default() };
    let l = list(Some(&info), true);
    let said = |text: &str| match verdict(text, l.as_ref(), Provider::OpenCode) {
        Verdict::Send => None,
        Verdict::Refuse(refusal) => Some((refusal.text, refusal.send_anyway)),
    };
    assert_eq!((said("/init"), said("/compact now")), (None, None));
    let unlisted = "OpenCode doesn't list /share here. It may work if you run opencode in a terminal.";
    assert_eq!(said("/share"), Some((unlisted.to_owned(), true)));
    assert_eq!(said("/new"), Some(("/clear isn't available here: use + New to start a new session.".to_owned(), false)));
    let offered: Vec<&str> = l.iter().flat_map(|l| menu_rows(l, Provider::OpenCode)).map(|r| r.name.as_str()).collect();
    assert_eq!(offered, ["init", "compact", "model", "effort"], "and the window's own two");
}

#[test]
fn menu_lines() {
    assert_eq!(no_match_line("qq"), "No command matches /qq");
    assert_eq!(no_list_line(C), "Claude lists its commands once it has started in this folder. Send a message, then type / again.");
    assert_eq!(not_own_line(Provider::Agy), "This folder's own commands show once Antigravity has started here.");
    assert_eq!(row_hint("usage"), "/usage: Enter runs it, Tab completes it");
    assert_eq!((Source::Project.tag(), Source::Synced.tag()), ("project", "claude.ai"));
}

#[test]
fn the_open_menus_keys() {
    use rune::{Key, KeyEvent, Mods};
    let none = Mods::default();
    let k =
        |key: Key, mods: Mods, in_word: bool, hi: bool| slash_key(&crate::chat::keys::Press::bare(&KeyEvent { key, mods }), in_word, hi);
    assert_eq!(k(Key::Down, none, true, false), Some(SlashKey::Step(true)));
    assert_eq!(k(Key::Up, none, true, true), Some(SlashKey::Step(false)));
    assert_eq!(k(Key::Enter, none, true, true), Some(SlashKey::Pick(SendMode::Steer)));
    assert_eq!(k(Key::Enter, Mods { ctrl: true, ..none }, true, true), Some(SlashKey::Pick(SendMode::Interrupt)), "⌃Enter interrupts");
    assert_eq!(k(Key::Enter, Mods { cmd: true, ..none }, true, true), Some(SlashKey::Pick(SendMode::Queue)), "⌘Enter queues");
    assert_eq!(k(Key::Enter, none, true, false), Some(SlashKey::Close), "nothing highlighted: the text goes as typed");
    assert_eq!(k(Key::Tab, none, true, false), Some(SlashKey::Complete));
    assert_eq!(k(Key::Enter, Mods { shift: true, ..none }, true, true), None, "⇧Enter is the box's newline");
    assert_eq!(k(Key::Text("a".into()), none, true, true), None, "typing narrows the query");
    assert_eq!(k(Key::Down, none, false, true), Some(SlashKey::Close), "the caret left the command word");
    let e = KeyEvent { key: Key::Enter, mods: none };
    let composing = crate::chat::keys::Press { composing: true, ..crate::chat::keys::Press::bare(&e) };
    assert_eq!(slash_key(&composing, true, true), None);
}
