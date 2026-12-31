//! What a search lists: matches by name, alias or path, the archived ones and the unregistered folders folded.

use super::*;

#[test]
fn a_search_folds_the_workspaces_put_away_with_their_repo() {
    let doc = without_cm();
    let uuid = ["▾ 1 archived match | ", "  claude-manager · UUID Projects | 2m"];
    assert_eq!(lines(&doc, &searching("uuid")), uuid, "nothing active matches");
    // The repo itself and the three workspaces under it.
    assert_eq!(lines(&doc, &searching("claude-manager")), ["claude-manager/worktrees/x | 3d", "▸ 4 archived matches | "]);
    assert_eq!(
        lines(&doc, &searching("u")),
        [
            "Home · Rune Virtualizer | 4h",
            "wb · New feature | 1d",
            "Work · Checkout timeout | no sessions",
            "▸ 1 unregistered folder | 3d",
            "▸ 4 archived matches | "
        ]
    );
    let shown = lines(&doc, &Show { archived: true, ..searching("u") });
    let put_away = ["claude-manager · UUID Projects | 2m", "claude-manager | archived 1d", "claude-manager · Selector | 1h"];
    assert_eq!(shown[3..6], put_away, "after the active ones, the ones named so first");
}

#[test]
fn a_search_lists_matches_by_name_alias_or_path_and_folds_the_archived_ones() {
    assert_eq!(lines(&doc(), &searching("todo")), ["claude-manager · Selector | 1h", "▸ 1 archived match | "]);
    let old = ["▾ 1 archived match | ", "  claude-manager · Old Todo | archived 3w"];
    assert_eq!(lines(&doc(), &searching("old to")), old, "nothing active matches");
    let open = Folds { matches: Some(true), ..Folds::default() };
    assert_eq!(lines(&doc(), &Show { folds: open, ..searching("todo") }).len(), 3);
    let shown = lines(&doc(), &Show { archived: true, ..searching("todo") });
    assert_eq!(shown.last().map(String::as_str), Some("claude-manager · Old Todo | archived 3w"));
    assert_eq!(lines(&doc(), &searching("/w/rune")), ["Home · Rune Virtualizer | 4h"], "a path");
    assert_eq!(lines(&doc(), &searching("bench")), ["/tmp/bench | 1d"], "an unregistered folder");
    assert_eq!(lines(&doc(), &searching("kb")), Vec::<String>::new(), "a knowledge base is no project");
    assert_eq!(lines(&doc(), &searching("hooks")), ["Home · Shared Hooks | 3h"], "and none of its repos");
    assert_eq!(lines(&doc(), &Show { query: "rune", ..browsing("work") }), Vec::<String>::new(), "another space's");

    let (folds, places) = (Folds::default(), Places::default());
    let scope = Scope {
        space: None,
        query: "uuid",
        archived: false,
        picked: None,
        folds: &folds,
        places: &places,
        now_ms: NOW,
        counts: Counts::Sessions,
    };
    let rows = picker_rows(&doc(), &tallies(), scope);
    assert_eq!(rows[0].hit.clone().and_then(|hit| rows[0].label.name.get(hit)), Some("UUID"));
    let rows = picker_rows(&doc(), &tallies(), Scope { query: "todo", ..scope });
    assert_eq!((rows[0].alias.as_deref(), &rows[0].hit), (Some("proj-todo"), &None));
}

#[test]
fn a_plain_word_matches_names_and_one_with_a_slash_the_folders_too() {
    let none = Vec::<String>::new();
    for word in ["home", "repos", "work", "tmp", "worktrees"] {
        assert_eq!(lines(&doc(), &searching(word)), none, "{word}: in folders only");
    }
    assert_eq!(lines(&doc(), &searching("/tmp")), ["/tmp/bench | 1d"]);
    let work = ["Work · New case | no sessions", "core · API-534 | 12m", "Work · Checkout timeout | no sessions"];
    let mut found = lines(&doc(), &searching("work/w/"));
    found.sort();
    let mut work = work.map(str::to_owned);
    work.sort();
    assert_eq!(found, work);
}

#[test]
fn a_search_says_where_each_workspace_is_and_a_repo_s_name_finds_the_ones_under_it() {
    let found = ["claude-manager | 3 sessions, 2m", "claude-manager · UUID Projects | 2m", "claude-manager · Selector | 1h"];
    let found: Vec<String> =
        found.into_iter().chain(["▸ 1 unregistered folder | 3d", "▸ 1 archived match | "]).map(str::to_owned).collect();
    assert_eq!(lines(&doc(), &searching("claude")), found, "the repo itself first");
    let within = Show { query: "e", ..browsing("home") };
    assert!(lines(&doc(), &within).contains(&"Rune Virtualizer | 4h".to_owned()), "its space goes unsaid where only it is searched");

    let mut twins = doc();
    twins.repos.push(repo("wb2", "work", "wb"));
    let shown = lines(&twins, &searching("wb"));
    assert_eq!(shown, ["Home · wb | 1 session, 1d", "Work · wb | no sessions", "wb · New feature | 1d"], "two repos of one name");
}

#[test]
fn a_search_folds_unregistered_folders_only_beside_registered_matches() {
    let open = Folds { strays: true, ..Folds::default() };
    let shown = lines(&doc(), &Show { folds: open, ..searching("claude") });
    assert_eq!(shown[3..], ["▾ 1 unregistered folder | 3d", "  claude-manager/worktrees/x | 3d", "▸ 1 archived match | "]);
    assert_eq!(lines(&doc(), &searching("worktrees/x")), ["claude-manager/worktrees/x | 3d"], "alone, with no row over it");
}
