//! Each scenario shows what its name promises.

use std::collections::BTreeSet;

use ccm_core::fake::hooks::STREAM;
use ccm_core::fake::{Beat, ScenarioData, Start, scenario_data};
use ccm_domain::backend::request::{PermissionKind, RequestBody, RequestCard, RequestSource};
use ccm_domain::backend::transcript::{Block, TurnKind};
use ccm_domain::lineage::{LineageEdge, build_tree};
use ccm_domain::{Provider, SessionState};

fn scenario(name: &str) -> ScenarioData {
    scenario_data(name).unwrap_or_else(|| panic!("no scenario {name}"))
}

fn beats(data: &ScenarioData) -> Vec<&Beat> {
    data.scripts.values().flat_map(|s| s.replies.iter().flat_map(|r| r.beats.iter())).collect()
}

fn cards(data: &ScenarioData) -> Vec<&RequestCard> {
    beats(data).into_iter().filter_map(|b| if let Beat::Ask(card) = b { Some(card) } else { None }).collect()
}

fn texts(data: &ScenarioData) -> Vec<String> {
    let mut out = Vec::new();
    for turn in data.transcripts.values().flat_map(|t| &t.turns) {
        match &turn.kind {
            TurnKind::User { text, .. } => out.push(text.clone()),
            TurnKind::Assistant { blocks, .. } => out.extend(blocks.iter().map(|b| match b {
                Block::Text { text } | Block::Thinking { text, .. } | Block::Narration { text } => text.clone(),
                Block::ToolCall { result, .. } => result.as_ref().map(|r| r.text.clone()).unwrap_or_default(),
            })),
            TurnKind::Bash { output, stderr, .. } => out.extend(output.iter().chain(stderr).cloned()),
            _ => {}
        }
    }
    out
}

#[test]
fn the_inbox_mixes_projects_providers_states_and_meta() {
    let data = scenario("inbox");
    assert_eq!(data.rows.len(), 12);
    let projects: BTreeSet<&str> = data.rows.iter().map(|r| r.project.as_str()).collect();
    assert_eq!(projects, BTreeSet::from(["core", "docs-site", "web-app"]));
    assert!(data.rows.iter().any(|r| r.provider == Provider::Agy) && data.rows.iter().any(|r| r.provider == Provider::Claude));
    let count = |f: &dyn Fn(&ccm_domain::SessionRow) -> bool| data.rows.iter().filter(|r| f(r)).count();
    assert_eq!(count(&|r| r.state == SessionState::Running), 2);
    assert_eq!(count(&|r| r.state == SessionState::AwaitingInput), 2);
    assert_eq!(count(&|r| r.state == SessionState::Idle && r.awaiting_input), 3, "unread");
    assert!(count(&|r| r.state == SessionState::Idle && !r.awaiting_input) >= 3);
    let meta = data.meta.sessions.values();
    assert!(
        meta.clone().any(|m| m.alias.is_some()) && meta.clone().any(|m| !m.bookmarks.is_empty()) && meta.clone().any(|m| m.note.is_some())
    );
    assert!(data.meta.tags.iter().any(|t| t.archived));
    assert_eq!(data.live.len(), 4, "the running and awaiting sessions start live");
}

#[test]
fn the_long_session_has_two_thousand_turns_of_every_kind() {
    let data = scenario("long-session");
    let turns = &data.transcripts.values().next().unwrap_or_else(|| panic!("no session")).turns;
    assert!(turns.len() >= 2000, "{} turns", turns.len());
    let kinds: BTreeSet<String> = turns.iter().map(|t| format!("{:?}", t.kind).split([' ', '{']).next().unwrap_or("").to_owned()).collect();
    assert_eq!(kinds.len(), 10, "{kinds:?}");
}

#[test]
fn the_torture_scenario_carries_every_hard_case() {
    let all = texts(&scenario("torture-formatting"));
    let any = |f: &dyn Fn(&String) -> bool| all.iter().any(f);
    assert!(any(&|t| t.lines().count() >= 10_000), "a 10k-line tool output");
    assert!(any(&|t| t.lines().count() >= 3_000 && t.starts_with("```rust")), "a huge code block");
    assert!(any(&|t| t.lines().next().is_some_and(|l| l.matches('|').count() > 40)), "a wide table");
    assert!(any(&|t| t.split_whitespace().any(|w| w.len() >= 10_000)), "a long unbroken line");
    assert!(any(&|t| t.contains('\u{1b}')), "ANSI");
    assert!(any(&|t| t.contains('\u{200d}')), "a ZWJ sequence");
    assert!(any(&|t| t.chars().any(|c| ('\u{0590}'..='\u{06ff}').contains(&c))), "RTL text");
    assert!(any(&|t| t.is_empty()) && any(&|t| !t.is_empty() && t.trim().is_empty()), "empty and whitespace turns");
    assert!(any(&|t| t.contains("\n-    let x = 1;\n+    let x = 2;")), "a diff");
}

#[test]
fn the_cards_are_the_ones_each_scenario_names() {
    let claude = scenario("claude-question");
    let [card] = cards(&claude)[..] else { panic!("one card") };
    let RequestBody::Questions { questions } = &card.body else { panic!("questions") };
    assert_eq!((card.source, questions.len()), (RequestSource::ClaudeQuestion, 2));
    assert!(questions[0].options.iter().all(|o| o.preview.is_some()) && questions[1].multi_select);

    let interaction = scenario("agy-interaction-question");
    let [card] = cards(&interaction)[..] else { panic!("one card") };
    let RequestBody::Questions { questions } = &card.body else { panic!("questions") };
    assert_eq!((card.source, questions.len(), questions[0].multi_select), (RequestSource::AgyInteraction, 1, false));

    let form = scenario("agy-elicitation-form");
    let [card] = cards(&form)[..] else { panic!("one card") };
    let RequestBody::Questions { questions } = &card.body else { panic!("questions") };
    let keys: Vec<(&str, Option<&str>)> = questions.iter().map(|q| (q.key.as_str(), q.other.as_deref())).collect();
    assert_eq!(keys, [("q1", Some("q1_other")), ("q2", Some("q2_other")), ("q10", Some("q10_other"))]);
    assert_eq!((card.source, questions[1].multi_select), (RequestSource::AgyForm, true));

    let warning = scenario("permission-warning");
    let permissions: Vec<_> = cards(&warning)
        .into_iter()
        .filter_map(|c| if let RequestBody::Permission(p) = &c.body { Some((c.source, p)) } else { None })
        .collect();
    let agy = permissions.iter().find(|(s, _)| *s == RequestSource::AgyPermission).map(|(_, p)| p);
    let always = agy.and_then(|p| p.options.iter().find(|o| o.kind == PermissionKind::AllowAlways));
    assert!(always.is_some_and(|o| o.warning.as_ref().is_some_and(|w| w.message.is_some())), "allow_always carries its warning");
    let claude = permissions.iter().find(|(s, _)| *s == RequestSource::ClaudePermission).map(|(_, p)| p);
    assert!(claude.is_some_and(|p| p.default_deny && p.reason.as_deref().is_some_and(|r| r.starts_with("Safety check:"))));
}

#[test]
fn the_live_scenarios_start_mid_turn_or_queued() {
    let queued = scenario("queued-three");
    let [start] = &queued.live[..] else { panic!("one live session") };
    assert_eq!((start.prompts.len(), start.hold.clone()), (4, vec![STREAM.to_owned()]));
    for (name, hold) in [("claude-streaming", "stream-2"), ("agy-streaming", "stream-1")] {
        let data = scenario(name);
        assert_eq!(data.live.iter().flat_map(|l| l.hold.iter()).collect::<Vec<_>>(), [hold], "{name}");
    }
}

#[test]
fn the_error_states_cover_every_failure_and_start() {
    let data = scenario("error-states");
    let failures: Vec<_> = beats(&data).into_iter().filter_map(|b| if let Beat::Fail(f) = b { Some(f) } else { None }).collect();
    let kinds: BTreeSet<&str> = failures.iter().map(|f| f.kind.as_str()).collect();
    let expected = ["authentication_failed", "quota_exhausted", "rate_limit", "server_error", "validation_required"];
    assert_eq!(kinds, BTreeSet::from(expected));
    assert!(failures.iter().any(|f| f.kind == "rate_limit" && f.resets_at.is_some()));
    assert!(failures.iter().any(|f| f.kind == "validation_required" && f.action_url.is_some()));
    assert!(beats(&data).iter().any(|b| matches!(b, Beat::Crash { .. })));
    let starts: Vec<&Start> = data.scripts.values().map(|s| &s.start).collect();
    assert!(starts.iter().any(|s| matches!(s, Start::SpawnError(_))) && starts.iter().any(|s| matches!(s, Start::ExitAtStart { .. })));
}

#[test]
fn the_family_is_three_levels_of_forks_and_copies_and_the_cycle_ends() {
    let data = scenario("lineage-family");
    let root = data.rows.iter().find(|r| r.title == "Storage layer").map(|r| r.id.clone()).unwrap_or_else(|| panic!("no root"));
    let tree = build_tree(&data.rows, &root);
    assert_eq!(tree.len(), 6);
    assert_eq!(tree.iter().map(|n| n.depth).max(), Some(2));
    let edges: BTreeSet<String> = tree.iter().map(|n| format!("{:?}", n.edge)).collect();
    assert_eq!(edges.len(), 3, "root, forked and copied: {edges:?}");
    assert!(tree.iter().any(|n| n.edge == LineageEdge::Copied && n.depth == 2));
    let looped = data.rows.iter().find(|r| r.title == "Loop A").map(|r| r.id.clone()).unwrap_or_else(|| panic!("no loop"));
    assert_eq!(build_tree(&data.rows, &looped).len(), 2, "each of the pair once");
}

#[test]
fn the_rewound_branch_shares_the_tip_up_to_where_it_turns() {
    let data = scenario("rewound-branch");
    let [branch] = &data.branches[..] else { panic!("one branch") };
    let tip = &data.transcripts[&branch.session];
    assert_eq!(tip.turns[..2], branch.turns[..2]);
    assert_ne!(tip.turns.last(), branch.turns.last());
    assert_eq!(branch.branch.as_deref(), branch.turns.last().map(|t| t.uuid.as_str()));
}
