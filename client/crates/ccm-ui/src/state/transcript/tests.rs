//! The transcript's own rules without Rune: a view's life (a fresh view per session, stale answers dropped), deltas
//! folded exactly (late results included, twice changes nothing), and rows as a pure function of the turns, the mode,
//! the folds and the marks, each keeping its key across deltas.

use ccm_domain::backend::transcript::{Block, ToolResult, Transcript, TranscriptDelta, Turn, TurnKind, TurnStats};
use ccm_domain::find::matcher::{FindOpts, Matcher};
use ccm_domain::marks::RefKind;
use ccm_domain::{Provider, SessionId, appearance};

use super::rows::Gap;
use super::{FoldKey, Land, Landing, Part, RowKind, Sources, TranscriptView};
use crate::views::transcript::ctx::RowCtx;

mod context;
mod lane;
mod live;
mod pictures;
mod unread;

fn sid(n: u32) -> SessionId {
    SessionId::new(format!("{n:08x}-5e55-4000-8000-{n:012x}")).unwrap_or_else(|e| panic!("{e}"))
}

fn turn(uuid: &str, kind: TurnKind) -> Turn {
    let uuids = if uuid.is_empty() { Vec::new() } else { vec![uuid.to_owned()] };
    Turn { uuid: uuid.into(), uuids, sent_as: None, merged_uuids: vec![], message_ids: vec![], fork_uuid: None, at_ms: None, kind }
}

fn user(uuid: &str, text: &str) -> Turn {
    turn(uuid, TurnKind::User { text: text.into(), images: vec![] })
}

fn reply(uuid: &str, blocks: Vec<Block>) -> Turn {
    turn(
        uuid,
        TurnKind::Assistant {
            model: Some("claude-opus-4-5".into()),
            effort: None,
            fast: None,
            context_tokens: None,
            block_times: Vec::new(),
            blocks,
        },
    )
}

fn text(t: &str) -> Block {
    Block::Text { text: t.into() }
}

fn bash_call(id: &str) -> Block {
    Block::ToolCall {
        id: id.into(),
        name: "Bash".into(),
        input_json: "{}".into(),
        summary: "ls".into(),
        result: None,
        context_tokens: None,
    }
}

fn transcript(n: u32, turns: Vec<Turn>) -> Transcript {
    Transcript {
        machine: Default::default(),
        session: sid(n),
        provider: Some(Provider::Claude),
        title: "t".into(),
        latest_prompt: None,
        turns,
        branch: None,
        stats: TurnStats::default(),
    }
}

fn rebuild(tv: &mut TranscriptView, mode: &str, bookmarks: &[String]) {
    rebuild_with(tv, mode, bookmarks, None, (false, false), None);
}

fn rebuild_finding(tv: &mut TranscriptView, mode: &str, bookmarks: &[String], find: Option<super::Query<'_>>) {
    rebuild_with(tv, mode, bookmarks, find, (false, false), None);
}

/// `rebuild`, with a turn running in the session when `running`.
fn rebuild_running(tv: &mut TranscriptView, mode: &str, bookmarks: &[String], running: bool) {
    rebuild_with(tv, mode, bookmarks, None, (running, false), None);
}

/// `rebuild` with a turn running whose opening prompt the file does not hold yet.
fn rebuild_opening(tv: &mut TranscriptView) {
    rebuild_with(tv, "default", &[], None, (true, true), None);
}

/// `rebuild` in session folder `cwd`, with every option; the image files it asks to read.
fn rebuild_with(
    tv: &mut TranscriptView,
    mode: &str,
    bookmarks: &[String],
    find: Option<super::Query<'_>>,
    (running, opening): (bool, bool),
    cwd: Option<&str>,
) -> std::collections::BTreeSet<String> {
    let chip = |s: &SessionId, _: RefKind| Some(format!("fork {}", &s.as_str()[..4]));
    let clock = |at: Option<i64>| at.map_or_else(|| "--:--".to_owned(), |ms| ms.to_string());
    let pictures = std::collections::BTreeMap::new();
    let sources = Sources {
        mode: appearance::by_id(mode),
        derived: &[],
        bookmarks,
        lineage: None,
        chip: &chip,
        clock: &clock,
        find,
        cwd,
        pictures: &pictures,
        running,
        opening,
    };
    tv.rebuild(&sources).into_iter().map(|k| k.path).collect()
}

fn opened(turns: Vec<Turn>) -> TranscriptView {
    let mut tv = TranscriptView::default();
    assert_eq!(tv.opening(1, sid(1), false), None);
    assert!(tv.opened(1, transcript(1, turns)));
    rebuild(&mut tv, "default", &[]);
    tv
}

fn keys(tv: &TranscriptView) -> Vec<&str> {
    tv.rows().iter().map(|r| r.key.as_str()).collect()
}

#[test]
fn a_view_loads_until_its_answer_lands_or_its_own_open_fails() {
    let mut tv = TranscriptView::default();
    assert!(!tv.loading(), "no view, nothing coming");
    tv.opening(1, sid(1), false);
    assert!(tv.loading());
    assert!(tv.opened(1, transcript(1, vec![user("u1", "hi")])));
    assert!(!tv.loading(), "landed");
    tv.opening(2, sid(2), false);
    assert!(!tv.open_failed(1), "a closed view's failure is not this one's");
    assert!(tv.loading());
    assert!(tv.open_failed(2));
    assert!(!tv.loading(), "no transcript is coming");
    tv.opening(3, sid(2), false);
    assert!(tv.loading(), "a new open may land again");
}

#[test]
fn a_fresh_view_replaces_the_last_and_a_stale_answer_drops() {
    let mut tv = TranscriptView::default();
    assert_eq!(tv.opening(1, sid(1), false), None);
    assert_eq!(tv.opening(2, sid(2), false), Some(1), "the old view is closed");
    assert!(!tv.opened(1, transcript(1, vec![user("u1", "old")])), "an answer to the closed view drops");
    assert!(!tv.opened(2, transcript(1, vec![user("u1", "wrong session")])));
    assert!(tv.opened(2, transcript(2, vec![user("u2", "hi")])));
    assert!(!tv.delta(1, TranscriptDelta { from: 1, turns: vec![user("x", "late")], ..TranscriptDelta::default() }));
    assert_eq!(tv.turns().len(), 1);
    let version = tv.version();
    assert_eq!(tv.closing(), Some(2));
    assert!(tv.transcript().is_none() && tv.view().is_none() && tv.version() > version, "the list redraws empty");
    assert_eq!(tv.closing(), None, "nothing left to close");
}

#[test]
fn a_late_result_settles_its_call_and_only_that_row_rebuilds() {
    let mut tv = opened(vec![user("u1", "go"), reply("a1", vec![bash_call("t1")]), user("u2", "next")]);
    let before: Vec<u64> = tv.rows().iter().map(|r| r.rev).collect();
    let result = ToolResult::text("t1", "file.rs", false);
    let delta = TranscriptDelta { from: 3, results: vec![result], ..TranscriptDelta::default() };
    assert!(tv.delta(1, delta.clone()));
    rebuild(&mut tv, "default", &[]);
    let after: Vec<u64> = tv.rows().iter().map(|r| r.rev).collect();
    assert_eq!((before[0] == after[0], before[1] == after[1], before[2] == after[2]), (true, false, true));
    let TurnKind::Assistant { blocks, .. } = &tv.turns()[1].kind else { panic!("a reply") };
    assert!(matches!(&blocks[0], Block::ToolCall { result: Some(r), .. } if r.text == "file.rs"));
    let rows = tv.rows().to_vec();
    assert!(tv.delta(1, delta));
    rebuild(&mut tv, "default", &[]);
    assert_eq!(tv.rows(), rows, "the same delta twice changes nothing drawn");
}

#[test]
fn a_growing_reply_keeps_its_row_key() {
    let mut tv = opened(vec![user("u1", "go"), reply("a1", vec![text("Hel")])]);
    let first = keys(&tv).join(" ");
    let grown = TranscriptDelta { from: 1, turns: vec![reply("a1", vec![text("Hello, world.")])], ..TranscriptDelta::default() };
    assert!(tv.delta(1, grown));
    rebuild(&mut tv, "default", &[]);
    assert_eq!(keys(&tv).join(" "), first);
    assert_eq!(first, "turn:u1 turn:a1");
}

#[test]
fn the_mode_decides_which_rows_draw_and_resets_the_folds() {
    let system = turn("", TurnKind::System { text: "Context low.".into() });
    let thinking = reply("a0", vec![Block::thinking("")]);
    let mut tv = opened(vec![user("u1", "go"), thinking, reply("a1", vec![Block::thinking("Plan it."), text("Done.")]), system]);
    assert_eq!(keys(&tv), ["turn:u1", "turn:a1", "turn:#3"], "real thinking alone draws no row");
    let RowKind::Turn(tr) = &tv.rows()[1].kind else { panic!("a turn") };
    assert_eq!(tr.blocks, [0, 1]);
    assert!(!tr.is_open(Some(0), Part::Thinking), "∴ starts folded in Default");
    tv.folds.set(FoldKey::new("a1", Some(0), Part::Thinking), true);
    rebuild(&mut tv, "default", &[]);
    let RowKind::Turn(tr) = &tv.rows()[1].kind else { panic!("a turn") };
    assert!(tr.is_open(Some(0), Part::Thinking), "the reader opened it");
    tv.mode_changed();
    rebuild(&mut tv, "conversation", &[]);
    assert_eq!(keys(&tv), ["turn:u1", "turn:a1"], "Conversation drops the system line");
    let RowKind::Turn(tr) = &tv.rows()[1].kind else { panic!("a turn") };
    assert_eq!(tr.blocks, [1], "and the ∴ line");
    rebuild(&mut tv, "truncated", &[]);
    let RowKind::Turn(tr) = &tv.rows()[1].kind else { panic!("a turn") };
    assert!(tr.is_open(Some(0), Part::Thinking), "Truncated opens ∴ itself");
}

#[test]
fn gaps_follow_what_is_above_and_bookmarks_mark_their_turn() {
    let peer = |u: &str| {
        turn(
            u,
            TurnKind::PeerMessage {
                kind: ccm_domain::backend::transcript::PeerKind::Teammate,
                from: "r".into(),
                color: None,
                tag: None,
                text: "ok".into(),
            },
        )
    };
    let compaction = turn("c1", TurnKind::Compaction { messages_before: 4, summary: None });
    let turns = vec![compaction, user("u1", "go"), reply("a1", vec![text("x")]), peer("p1"), peer("p2"), turn("i1", TurnKind::Interrupted)];
    let mut tv = opened(turns);
    rebuild(&mut tv, "default", &["u1".to_owned()]);
    let gaps: Vec<Gap> = tv.rows().iter().map(|r| r.gap).collect();
    assert_eq!(gaps, [Gap::Divider, Gap::Divider, Gap::Row, Gap::Stacked, Gap::Stacked, Gap::Row]);
    let RowKind::Turn(tr) = &tv.rows()[1].kind else { panic!("a turn") };
    assert!(tr.bookmarked);
    let mut tv = opened(vec![reply("a1", vec![text("x")]), turn("i1", TurnKind::Interrupted)]);
    rebuild(&mut tv, "default", &[]);
    assert_eq!(tv.rows()[1].gap, Gap::Tucked, "Stopped by you tucks under the reply it stopped");
}

#[test]
fn a_jump_lands_on_its_turn_or_records_the_miss() {
    let system = turn("s1", TurnKind::System { text: "x".into() });
    let mut tv = opened(vec![user("u1", "go"), system, reply("a1", vec![text("x")])]);
    assert!(matches!(tv.take_landing(), Some(Landing::Bottom)), "a new transcript lands at its bottom");
    tv.jump_to("a1".into());
    assert!(matches!(tv.take_landing(), Some(Landing::Row(2))));
    assert!(tv.take_landing().is_none(), "a landing is taken once");
    rebuild(&mut tv, "conversation", &[]);
    tv.jump_to("s1".into());
    assert!(matches!(tv.take_landing(), Some(Landing::Stay)), "a landed view stays where the reader is");
    assert_eq!(tv.miss().map(|m| m.message.as_str()), Some("s1"), "the mode hides it: the banner's to offer");
    let mut fresh = TranscriptView::default();
    fresh.opening(3, sid(3), false);
    fresh.jump_to("u1".into());
    assert!(fresh.take_landing().is_none(), "nothing lands before the turns arrive");
    assert!(fresh.opened(3, transcript(3, vec![user("u1", "go")])));
    assert_eq!(fresh.land, Some(Land::Message("u1".into())), "the jump waits for them");
    fresh.jump_to("gone".into());
    assert!(matches!(fresh.take_landing(), Some(Landing::Bottom)), "a view not landed yet misses to its bottom");
}

#[test]
fn a_measured_height_replaces_the_estimate_and_tops_add_up() {
    let long_reply = "line\n".repeat(30);
    let tv = opened(vec![user("u1", "hi"), reply("a1", vec![text("one")]), reply("a2", vec![text(&long_reply)])]);
    let (rows, turns) = (tv.rows(), tv.turns());
    let mut h = super::Heights::default();
    let guess: Vec<f32> = rows.iter().map(|r| h.height(r, turns.get(r.turn))).collect();
    assert_eq!(guess.len(), 3);
    assert!(guess[2] > guess[1], "a long reply estimates taller than a short one: {guess:?}");
    assert!(h.measured(&rows[0].key, [0.0, 0.0, 0.0, 40.0]));
    assert!(!h.measured(&rows[0].key, [0.0, 0.0, 0.0, 40.25]), "a move within the slop is no change");
    assert!(h.measured(&rows[0].key, [0.0, 0.0, 0.0, 50.0]));
    assert_eq!(h.height(&rows[0], turns.first()), 50.0, "a measure wins over the estimate");
    let summed = h.tops(rows, &[], turns, tv.version());
    assert_eq!(summed.tops, [0.0, 50.0, 50.0 + guess[1]]);
    assert_eq!(summed.total, 50.0 + guess[1] + guess[2]);
    assert!(std::rc::Rc::ptr_eq(&summed, &h.tops(rows, &[], turns, tv.version())), "nothing changed: the same sums");
    assert!(h.measured(&rows[2].key, [0.0, 0.0, 0.0, 7.0]));
    let again = h.tops(rows, &[], turns, tv.version());
    assert_eq!(again.total, 50.0 + guess[1] + 7.0, "a moved measure sums them again");
}

#[test]
fn a_fork_origin_names_a_listed_parent_and_shows_an_unlisted_ones_short_id() {
    let mut tv = opened(vec![user("u1", "copied"), user("u2", "mine")]);
    let clock = |_: Option<i64>| String::new();
    let opencode = SessionId::new("ses_0d43eb1c2ffeAbCdEfGhIjKlMn").unwrap();
    for (from, listed, want) in [(sid(7), true, "Parent title"), (sid(7), false, "00000007"), (opencode, false, "ses_0d43eb1c")] {
        let lineage = ccm_domain::LineageRefs { forked_from: Some(from.clone()), fork_boundary: Some("u1".into()), ..Default::default() };
        let chip = |_: &SessionId, _: RefKind| listed.then(|| "Parent title".to_owned());
        let sources = Sources {
            mode: appearance::by_id("default"),
            derived: &[],
            bookmarks: &[],
            lineage: Some(&lineage),
            chip: &chip,
            clock: &clock,
            find: None,
            cwd: None,
            pictures: &std::collections::BTreeMap::new(),
            running: false,
            opening: false,
        };
        tv.rebuild(&sources);
        let origin = tv.rows().iter().find_map(|r| match &r.kind {
            RowKind::Origin { parent, label, listed, .. } => Some((parent.clone(), label.clone(), *listed)),
            _ => None,
        });
        assert_eq!(origin, Some((from, want.to_owned(), listed)));
    }
}

#[test]
fn a_width_change_rebuilds_only_the_rows_that_may_hold_a_table() {
    let table = "| a | b |\n|---|---|\n| 1 | 2 |";
    let mut tool = bash_call("t1");
    if let Block::ToolCall { result, .. } = &mut tool {
        *result = Some(ToolResult::text("t1", "x | y", false));
    }
    let turns = vec![user("u1", "go"), reply("a1", vec![text("Prose only.")]), reply("a2", vec![text(table)]), reply("a3", vec![tool])];
    let mut tv = opened(turns);
    let tables: Vec<bool> = tv.rows().iter().map(|r| r.tables).collect();
    assert_eq!(tables, [false, false, true, true], "a `|` anywhere in a turn's text marks its row");
    let theme = crate::tokens::theme(&ccm_domain::backend::settings::Config::default(), true);
    let (narrow, wide) = (
        RowCtx::new(&theme, appearance::by_id("default"), Some(600.0), Default::default(), &[]),
        RowCtx::new(&theme, appearance::by_id("default"), Some(900.0), Default::default(), &[]),
    );
    let moved: Vec<bool> = tv.rows().iter().map(|r| narrow.version(r) != wide.version(r)).collect();
    assert_eq!(moved, tables, "only a row that may hold a table builds again at another width");

    let grown = TranscriptDelta { from: 1, turns: vec![reply("a1", vec![text(table)])], ..TranscriptDelta::default() };
    assert!(tv.delta(1, grown));
    rebuild(&mut tv, "default", &[]);
    assert_eq!(tv.rows().iter().map(|r| r.tables).collect::<Vec<_>>(), [false, true], "a delta that adds a table marks its row");
}

/// The card row `at` draws for block `block`.
fn card_at(tv: &TranscriptView, at: usize, block: usize) -> super::CardRef {
    let Some(RowKind::Turn(tr)) = tv.rows().get(at).map(|r| &r.kind) else { panic!("row {at} is no turn") };
    tr.card(block).cloned().unwrap_or_else(|| panic!("no card at block {block}"))
}

#[test]
fn a_turns_cards_are_read_once_per_revision_and_a_diff_kept_only_while_its_card_is_open() {
    let edit = Block::ToolCall {
        id: "t1".into(),
        name: "Edit".into(),
        input_json: r#"{"file_path":"/a.rs","old_string":"a","new_string":"b"}"#.into(),
        summary: "/a.rs".into(),
        result: None,
        context_tokens: None,
    };
    let mut tv = opened(vec![user("u1", "go"), reply("a1", vec![edit, bash_call("t2")])]);
    let first = card_at(&tv, 1, 0);
    assert!(first.is_diff());
    rebuild(&mut tv, "everything", &[]);
    assert!(std::sync::Arc::ptr_eq(&first.0, &card_at(&tv, 1, 0).0), "a mode switch reads no turn again");
    let key = super::diff_key(&tv.rows()[1].key, 0);
    assert_eq!(tv.diff(&key).files().len(), 1, "an open edit keeps its diff");
    let late = ToolResult::text("t2", "done", false);
    assert!(tv.delta(1, TranscriptDelta { from: 2, results: vec![late], ..TranscriptDelta::default() }));
    rebuild(&mut tv, "everything", &[]);
    assert!(!std::sync::Arc::ptr_eq(&first.0, &card_at(&tv, 1, 0).0), "a settled call reads its turn again");
    assert!(card_at(&tv, 1, 1).output.is_some());
    rebuild(&mut tv, "default", &[]);
    assert!(tv.diff(&key).files().is_empty(), "a closed card's diff goes");
}

#[test]
fn a_new_name_reads_again_only_the_cards_that_read_it() {
    let call = |id: &str, name: &str, input: &str, result: &str| Block::ToolCall {
        id: id.into(),
        name: name.into(),
        input_json: input.into(),
        summary: String::new(),
        result: Some(ToolResult::text(id, result, false)),
        context_tokens: None,
    };
    let update = call("t1", "TaskUpdate", r#"{"taskId":"3","status":"completed"}"#, "Updated task #3 status");
    let stop = call("t2", "TaskStop", r#"{"task_id":"b7k2"}"#, "stopped");
    let mut tv = opened(vec![user("u1", "go"), reply("a1", vec![update, stop, bash_call("t3")])]);
    let (update, stop, bash) = (card_at(&tv, 1, 0), card_at(&tv, 1, 1), card_at(&tv, 1, 2));
    assert_eq!(update.summary, "#3");
    let create = call("t4", "TaskCreate", r#"{"subject":"Port the cache"}"#, "Task #3 created successfully: Port the cache");
    let more = TranscriptDelta { from: 2, turns: vec![user("u2", "more"), reply("a2", vec![create])], ..TranscriptDelta::default() };
    assert!(tv.delta(1, more));
    rebuild(&mut tv, "default", &[]);
    assert_eq!(card_at(&tv, 1, 0).summary, "#3 Port the cache", "the update reads the created task's subject");
    assert!(!std::sync::Arc::ptr_eq(&update.0, &card_at(&tv, 1, 0).0));
    assert!(std::sync::Arc::ptr_eq(&stop.0, &card_at(&tv, 1, 1).0), "a card whose names read the same stands");
    assert!(std::sync::Arc::ptr_eq(&bash.0, &card_at(&tv, 1, 2).0), "a card that reads no name stands");
}

#[test]
fn hidden_tool_calls_keep_a_question_only_where_its_card_reads_the_answer() {
    let ask = |id: &str, result: &str| Block::ToolCall {
        id: id.into(),
        name: "AskUserQuestion".into(),
        input_json: r#"{"questions":[{"question":"Which database?","options":[{"label":"SQLite"}]}]}"#.into(),
        summary: "Which database?".into(),
        result: Some(ToolResult::text(id, result, false)),
        context_tokens: None,
    };
    let answered = ask("q1", r#"User has answered your questions: "Which database?"="SQLite"."#);
    // The domain keeps any `"=` result; the answer names no question the card asked, so no bubble draws.
    let unmatched = ask("q2", r#"User has answered your questions: "Which db?"="SQLite"."#);
    let mut tv = opened(vec![user("u1", "go"), reply("a1", vec![answered, unmatched, text("Done.")])]);
    rebuild(&mut tv, "conversation", &[]);
    let RowKind::Turn(tr) = &tv.rows()[1].kind else { panic!("a turn") };
    assert_eq!(tr.blocks, [0, 2], "the unmatched question draws nothing");
    assert!(card_at(&tv, 1, 0).answer.is_some());
    rebuild(&mut tv, "default", &[]);
    let RowKind::Turn(tr) = &tv.rows()[1].kind else { panic!("a turn") };
    assert_eq!(tr.blocks, [0, 1, 2], "shown tool calls draw it as a card");
}

#[test]
fn a_find_step_rebuilds_only_the_rows_it_leaves_and_lands_on_as_a_full_rebuild_would() {
    let thought = |t: &str| Block::Thinking { text: t.into(), summarized: true };
    let mut tv = opened(vec![
        user("u1", "needle one"),
        reply("a1", vec![thought("a needle in thought"), text("plain")]),
        user("u2", "nothing here"),
        reply("a2", vec![text("needle and needle")]),
    ]);
    let matcher = Matcher::compile("needle", FindOpts::default()).unwrap_or_else(|e| panic!("{e}"));
    let query = super::Query { matcher: &matcher, tools: false, rev: 1, start: None };
    rebuild_finding(&mut tv, "default", &[], Some(query));
    let mode = appearance::by_id("default");
    let thinking = FoldKey::new(&tv.row(1).unwrap_or_else(|| panic!("no reply row")).id, Some(0), Part::Thinking);
    for step in 0..2 * tv.search().hits().len() {
        let untouched: Vec<u64> = tv.rows().iter().map(|r| r.rev).collect();
        let was = tv.search().active_hit().map(|h| h.turn);
        assert!(tv.move_find(mode, |s| s.step(step % 3 != 2)));
        let stepped = tv.rows().to_vec();
        let now = tv.search().active_hit().map(|h| h.turn);
        for (row, rev) in stepped.iter().zip(&untouched).filter(|(r, _)| ![was, now].contains(&Some(r.turn))) {
            assert_eq!(row.rev, *rev, "step {step}: {} is not the match's row, so it keeps its memo", row.key);
        }
        assert_eq!(tv.folds().is_revealed(&thinking), now == Some(1), "step {step}: find opens the thought only while on it");
        rebuild_finding(&mut tv, "default", &[], Some(query));
        assert_eq!(tv.rows(), &stepped[..], "step {step}: the patched rows are the rows a full rebuild draws");
    }
}

/// A call the file holds with no result yet is still running while its session's turn runs, so its card leaves the
/// result's place empty as the live card did; once the turn is over a call with no result says so. Only the last
/// reply's calls can still run.
#[test]
fn a_settled_call_with_no_result_is_pending_only_in_a_running_turns_last_reply() {
    let mut tv = opened(vec![user("u1", "go"), reply("a1", vec![bash_call("t1")]), user("u2", "more"), reply("a2", vec![bash_call("t2")])]);
    let pending = |tv: &TranscriptView| -> Vec<bool> {
        tv.rows()
            .iter()
            .filter_map(|r| match &r.kind {
                RowKind::Turn(tr) if !tr.cards.is_empty() => Some(tr.pending),
                _ => None,
            })
            .collect()
    };
    rebuild_running(&mut tv, "default", &[], true);
    assert_eq!(pending(&tv), [false, true], "the running turn's last reply");
    rebuild_running(&mut tv, "default", &[], false);
    assert_eq!(pending(&tv), [false, false], "the turn ended");
    // Stopped with its call unanswered, then a follow-up sent: the new turn has saved no reply yet.
    let stopped =
        TranscriptDelta { from: 4, turns: vec![turn("", TurnKind::Interrupted), user("u3", "again")], ..TranscriptDelta::default() };
    assert!(tv.delta(1, stopped));
    rebuild_running(&mut tv, "default", &[], true);
    assert_eq!(pending(&tv), [false, false], "an earlier turn's call says it has no result");
}

/// Opens session `n` over `tv`, lands it (a fresh view at its bottom, as Rune scrolls there) and returns the landing.
fn switch_to(tv: &mut TranscriptView, view: u64, n: u32, turns: Vec<Turn>) -> Option<Landing> {
    tv.opening(view, sid(n), false);
    assert!(tv.opened(view, transcript(n, turns)));
    rebuild(tv, "default", &[]);
    tv.take_landing()
}

/// The reader of `tv` has scrolled so row `first` shows `at` points below the viewport's top.
fn scrolled_to(tv: &mut TranscriptView, first: usize, at: f32) {
    tv.scroll.viewport_at([0.0, 100.0, 400.0, 300.0]);
    tv.scroll.bottom(false);
    tv.scroll.showing(first..first + 2);
    let key = tv.rows()[first].key.clone();
    tv.heights.measured(&key, [0.0, 100.0 + at, 400.0, 40.0]);
}

fn long(prefix: &str) -> Vec<Turn> {
    (0..8).flat_map(|i| [user(&format!("{prefix}u{i}"), "go"), reply(&format!("{prefix}a{i}"), vec![text("x")])]).collect()
}

#[test]
fn a_session_switched_back_to_lands_on_the_row_it_was_scrolled_to() {
    let mut tv = TranscriptView::default();
    assert!(matches!(switch_to(&mut tv, 1, 1, long("a")), Some(Landing::Bottom)));
    scrolled_to(&mut tv, 5, 12.0);
    assert!(matches!(switch_to(&mut tv, 2, 2, long("b")), Some(Landing::Bottom)), "a session never scrolled lands at its bottom");
    match switch_to(&mut tv, 3, 1, long("a")) {
        Some(Landing::Keep(key, at)) => assert_eq!((key.as_str(), at), ("turn:aa2", 12.0)),
        _ => panic!("the session returns to the row that was on screen"),
    }
}

#[test]
fn a_session_left_at_the_bottom_stays_pinned_there() {
    let mut tv = TranscriptView::default();
    switch_to(&mut tv, 1, 1, long("a"));
    scrolled_to(&mut tv, 5, 12.0);
    switch_to(&mut tv, 2, 2, long("b"));
    switch_to(&mut tv, 3, 1, long("a"));
    scrolled_to(&mut tv, 14, 0.0);
    tv.scroll.bottom(true);
    switch_to(&mut tv, 4, 2, long("b"));
    assert!(matches!(switch_to(&mut tv, 5, 1, long("a")), Some(Landing::Bottom)), "the saved row is forgotten at the bottom");
}

#[test]
fn leaving_before_the_restored_rows_report_their_layout_keeps_the_saved_row() {
    let mut tv = TranscriptView::default();
    switch_to(&mut tv, 1, 1, long("a"));
    scrolled_to(&mut tv, 5, 12.0);
    switch_to(&mut tv, 2, 2, long("b"));
    tv.scroll.bottom(true);
    assert!(matches!(switch_to(&mut tv, 3, 1, long("a")), Some(Landing::Keep(..))));
    switch_to(&mut tv, 4, 2, long("b"));
    match switch_to(&mut tv, 5, 1, long("a")) {
        Some(Landing::Keep(key, at)) => assert_eq!((key.as_str(), at), ("turn:aa2", 12.0)),
        _ => panic!("the last view's bottom says nothing of the restored one"),
    }
}

/// Session 1's turns with a system line, which Conversation hides, after its third exchange (and last when `last`).
fn with_system(last: bool) -> Vec<Turn> {
    let mut turns = long("a");
    let system = turn("", TurnKind::System { text: "Context low.".into() });
    if last {
        turns.push(system);
    } else {
        turns.insert(6, system);
    }
    turns
}

/// Session 1 scrolled with its system line at the top, then shown again in Conversation after a switch away.
fn back_without_the_kept_row(last: bool) -> Option<Landing> {
    let mut tv = TranscriptView::default();
    switch_to(&mut tv, 1, 1, with_system(last));
    let at = tv.rows().iter().position(|r| r.key.starts_with("turn:#")).unwrap_or_else(|| panic!("the system row"));
    scrolled_to(&mut tv, at, 12.0);
    switch_to(&mut tv, 2, 2, long("b"));
    tv.opening(3, sid(1), false);
    assert!(tv.opened(3, transcript(1, with_system(last))));
    rebuild(&mut tv, "conversation", &[]);
    tv.take_landing()
}

#[test]
fn a_remembered_row_the_mode_hides_lands_on_the_next_row_at_the_top() {
    match back_without_the_kept_row(false) {
        Some(Landing::Keep(key, at)) => assert_eq!((key.as_str(), at), ("turn:au3", 0.0), "the next drawn row, at the top"),
        _ => panic!("the next drawn row tops the view"),
    }
    assert!(matches!(back_without_the_kept_row(true), Some(Landing::Bottom)), "nothing drawn after it: the bottom");
}

#[test]
fn a_jump_overrides_the_remembered_position() {
    let mut tv = TranscriptView::default();
    switch_to(&mut tv, 1, 1, long("a"));
    scrolled_to(&mut tv, 5, 12.0);
    switch_to(&mut tv, 2, 2, long("b"));
    tv.opening(3, sid(1), false);
    tv.jump_to("aa3".into());
    assert!(tv.opened(3, transcript(1, long("a"))));
    rebuild(&mut tv, "default", &[]);
    assert!(matches!(tv.take_landing(), Some(Landing::Row(_))), "a bookmark or find hit wins over the saved position");
}

#[test]
fn a_rewound_branch_neither_saves_nor_restores_a_position() {
    let mut tv = TranscriptView::default();
    switch_to(&mut tv, 1, 1, long("a"));
    scrolled_to(&mut tv, 5, 12.0);
    tv.opening(2, sid(1), true);
    assert!(tv.opened(2, transcript(1, long("a"))));
    assert_eq!(tv.land, Some(Land::Bottom));
}

#[test]
fn only_the_newest_positions_are_remembered() {
    let mut m = super::memory::Memory::default();
    let keep = |n: usize| Land::Keep { key: format!("turn:{n}"), turn: n, at: 0.0 };
    for n in 0..=super::memory::CAP as u32 {
        m.save(&sid(n), Some(keep(n as usize)));
    }
    assert_eq!(m.get(&sid(0)), None, "the oldest goes past the cap");
    assert!(m.get(&sid(1)).is_some() && m.get(&sid(super::memory::CAP as u32)).is_some());
    m.save(&sid(1), None);
    assert_eq!(m.get(&sid(1)), None);
}

#[test]
fn a_replys_relative_image_paths_are_read_in_the_sessions_folder_and_skipped_without_one() {
    let said = "Saved `screenshots/a.png`, [b](./shots/b.png), `../up/c.gif` and `/abs/d.png`; screenshots/plain.png is text.";
    let turns = || vec![user("u1", "Shots?"), reply("a1", vec![text(said)])];
    let wanted = |cwd: Option<&str>| {
        let mut tv = opened(turns());
        rebuild_with(&mut tv, "default", &[], None, (false, false), cwd).into_iter().collect::<Vec<_>>()
    };
    let read = ["/abs/d.png", "/w/app/../up/c.gif", "/w/app/screenshots/a.png", "/w/app/shots/b.png"];
    assert_eq!(wanted(Some("/w/app")), read, "each relative path joined to the folder, the absolute one as written");
    assert_eq!(wanted(None), ["/abs/d.png"], "no folder: the relative paths are never read, so nothing draws for them");
    assert_eq!(wanted(Some("w/app")), ["/abs/d.png"], "a relative folder is no folder");
}
