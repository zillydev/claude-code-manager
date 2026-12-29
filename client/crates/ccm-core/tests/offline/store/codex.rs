//! Codex sessions through the store, from crates/core's sanitized rollouts copied into a temp `CODEX_HOME`: rows, the
//! rendered transcript (tools, a fork's parent turns), fork and delete left to Codex, global find and the live tail.
//! Nothing runs `codex`.

use std::path::{Path, PathBuf};

use ccm_core::store::{DiscoverCache, NATIVE, Roots, SearchRequest, Selection, SessionFile, Store};
use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use ccm_domain::{Provider, SessionRow};
use claude_code_manager_core::store::codex::testkit::fixture;

use super::{file, row, rows, temp};

const COMMANDS: &str = "01a24c05-d534-7320-9a90-502c272b95e4";
pub const PARENT: &str = "01a24d62-881b-7c73-9b4a-04823550e761";
pub const FORK: &str = "01a24d62-e411-7652-b8d5-f70025787fed";
const SPAWNER: &str = "01a24d63-5351-7683-ad12-4da816810fc5";
const SPAWNED: &str = "01a24d63-694b-70e1-bf18-58f3b284b54e";

/// A `CODEX_HOME` under `dir` holding the fixtures' rollouts and thread names.
pub fn codex_home(dir: &Path, fixtures: &[&str]) -> PathBuf {
    let home = dir.join("codex");
    let mut names = String::new();
    for name in fixtures {
        copy_tree(&fixture(name).join("sessions"), &home.join("sessions"));
        names.push_str(&std::fs::read_to_string(fixture(name).join("session_index.jsonl")).unwrap_or_default());
    }
    std::fs::write(home.join("session_index.jsonl"), names).unwrap_or_else(|e| panic!("{e}"));
    home
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap_or_else(|e| panic!("{}: {e}", to.display()));
    for e in std::fs::read_dir(from).unwrap_or_else(|e| panic!("{}: {e}", from.display())).flatten() {
        let dest = to.join(e.file_name());
        if e.path().is_dir() {
            copy_tree(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), &dest).unwrap_or_else(|err| panic!("{}: {err}", dest.display()));
        }
    }
}

fn codex_store(home: &Path) -> Store {
    Store::new(Roots { codex: Some(home.to_path_buf()), ..Roots::default() }, DiscoverCache::in_memory())
}

fn opened(store: &Store, rows: &[SessionRow], id: &str) -> Vec<Turn> {
    let opened = store.open(&file(rows, id), None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("open {id}: {e}"));
    assert_eq!(opened.transcript.provider, Some(Provider::Codex));
    opened.transcript.turns
}

fn calls(turns: &[Turn]) -> Vec<(String, String)> {
    let blocks = turns.iter().flat_map(|t| match &t.kind {
        TurnKind::Assistant { blocks, .. } => blocks.as_slice(),
        _ => &[],
    });
    blocks.filter_map(|b| if let Block::ToolCall { id, name, .. } = b { Some((name.clone(), id.clone())) } else { None }).collect()
}

#[test]
fn codex_sessions_are_listed_as_codex_rows_and_a_spawned_agent_is_not() {
    let (_tmp, dir) = temp();
    let home = codex_home(&dir, &["commands", "mixed", "fork", "spawn"]);
    let rows = rows(&codex_store(&home));
    assert!(rows.iter().all(|r| r.provider == Provider::Codex), "{rows:#?}");
    for id in [COMMANDS, PARENT, FORK, SPAWNER] {
        row(&rows, id);
    }
    assert!(!rows.iter().any(|r| r.id.as_str() == SPAWNED), "a spawned agent is its parent's child");
    let commands = row(&rows, COMMANDS);
    assert!(commands.file_path.ends_with(&format!("{COMMANDS}.jsonl")), "{commands:?}");
    assert_eq!(commands.title, "Review fake-code removal", "the thread's name in session_index.jsonl");
}

#[test]
fn a_codex_transcript_draws_commands_patches_searches_image_views_and_reasoning() {
    let (_tmp, dir) = temp();
    let home = codex_home(&dir, &["commands", "mixed"]);
    let store = codex_store(&home);
    let rows = rows(&store);
    let commands = opened(&store, &rows, COMMANDS);
    let shell = calls(&commands);
    assert!(!shell.is_empty() && shell.iter().all(|(name, id)| name == "exec_command" && id.starts_with("exec-")), "{shell:?}");
    let thinking = commands.iter().any(|t| matches!(&t.kind, TurnKind::Assistant { blocks, .. } if blocks.iter().any(|b| matches!(b, Block::Thinking { summarized: true, .. }))));
    assert!(thinking, "a reasoning summary draws as a summarized thought");
    // Every reply carries the rollout items it shows: a live item is retired against them by id.
    let reply = commands.iter().find(|t| matches!(t.kind, TurnKind::Assistant { .. })).unwrap_or_else(|| panic!("a reply"));
    assert!(reply.uuids.iter().any(|u| u.starts_with("msg_")) && reply.uuids.iter().any(|u| u.starts_with("exec-")), "{:?}", reply.uuids);

    let mixed = opened(&store, &rows, "01a24b03-9630-7562-9a54-1889928564ad");
    let names: Vec<String> = calls(&mixed).into_iter().map(|(n, _)| n).collect();
    for want in ["exec_command", "web__run", "view_image", "apply_patch"] {
        assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
    }
}

#[test]
fn a_codex_fork_holds_its_parent_s_turns_once_and_its_row_names_where_they_end() {
    let (_tmp, dir) = temp();
    let home = codex_home(&dir, &["fork"]);
    let store = codex_store(&home);
    let rows = rows(&store);
    let parent = opened(&store, &rows, PARENT);
    let fork = opened(&store, &rows, FORK);
    assert_eq!(&fork[..parent.len()], parent.as_slice(), "the parent's turns, as the parent draws them");
    assert_eq!(fork.len(), parent.len() + 2, "and the fork's own prompt and reply");
    let lineage = &row(&rows, FORK).lineage;
    assert_eq!(lineage.forked_from.as_ref().map(|p| p.as_str()), Some(PARENT));
    let last = parent.last().map(|t| t.uuid.clone());
    assert_eq!((lineage.fork_boundary.clone(), lineage.forked_from_message.clone()), (last.clone(), last));
    let own = store.open(&file(&rows, FORK), None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("{e}")).transcript.stats;
    assert_eq!(own.messages, 2, "counted on the fork's own lines");

    // With the parent's rollout gone the fork stands alone, and its row says the boundary is unknown.
    std::fs::remove_file(&file(&rows, PARENT).path).unwrap_or_else(|e| panic!("{e}"));
    let alone = super::rows(&store);
    assert_eq!(row(&alone, FORK).lineage.fork_boundary, None);
    assert_eq!(opened(&store, &alone, FORK).len(), 2);
}

#[test]
fn the_store_never_copies_or_removes_a_codex_rollout() {
    let (_tmp, dir) = temp();
    let home = codex_home(&dir, &["commands"]);
    let store = codex_store(&home);
    let target = file(&rows(&store), COMMANDS);
    for message in ["01a24c05-e9ab-7f80-a17f-ffc950a924c0", "no-uuid"] {
        assert_eq!(store.fork(&target, message), Err(NATIVE.to_owned()));
    }
    let deleted = store.delete(std::slice::from_ref(&target));
    assert_eq!(deleted.refused, [(target.id.clone(), NATIVE.to_owned())], "{deleted:?}");
    assert!(target.path.is_file(), "the rollout stays");
}

#[test]
fn global_find_reads_codex_sessions() {
    let (_tmp, dir) = temp();
    let home = codex_home(&dir, &["fork", "commands"]);
    let store = codex_store(&home);
    let rows = rows(&store);
    let fork = opened(&store, &rows, FORK);
    let Some(TurnKind::User { text, .. }) = fork.get(fork.len() - 2).map(|t| &t.kind) else { panic!("the fork's prompt") };
    let word = text.split_whitespace().max_by_key(|w| w.len()).unwrap_or_default().to_owned();
    let page = store.search(&rows, &SearchRequest { query: word.clone(), text: word.clone(), ..Default::default() });
    assert!(page.hits.iter().any(|h| h.session.as_str() == FORK && h.role == "user"), "{word}: {:#?}", page.hits);
    let select = Selection { provider: Some(Provider::Codex), ..Default::default() };
    let codex_only = SearchRequest { query: word.clone(), text: word, select, ..Default::default() };
    assert!(!store.search(&rows, &codex_only).hits.is_empty());
}

#[test]
fn a_codex_tail_draws_items_as_codex_flushes_them() {
    let (_tmp, dir) = temp();
    let home = codex_home(&dir, &["resume"]);
    let store = codex_store(&home);
    let target: SessionFile = file(&rows(&store), PARENT);
    let whole = std::fs::read_to_string(&target.path).unwrap_or_else(|e| panic!("{e}"));
    // The first turn done and the second's prompt flushed, its reply not yet.
    let cut = whole.lines().position(|l| l.contains("\"ordinal\":30,")).unwrap_or_else(|| panic!("ordinal 30"));
    let lines: Vec<&str> = whole.lines().collect();
    std::fs::write(&target.path, lines[..cut].join("\n") + "\n").unwrap_or_else(|e| panic!("{e}"));
    let opened = store.open(&target, None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("{e}"));
    let shown = opened.transcript.turns.len();
    assert!(matches!(opened.transcript.turns.last().map(|t| &t.kind), Some(TurnKind::User { .. })), "ends on the waiting prompt");
    let mut tail = opened.tail.unwrap_or_else(|| panic!("a tail"));
    assert_eq!(tail.step(ccm_core::store::Generating::Draw), Ok(None), "nothing new");

    super::append(&target.path, &(lines[cut..].join("\n") + "\n"));
    let delta = tail.step(ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("{e}")).unwrap_or_else(|| panic!("a delta"));
    assert_eq!(delta.from as usize, shown, "{delta:?}");
    assert!(matches!(delta.turns.as_slice(), [Turn { kind: TurnKind::Assistant { .. }, .. }]), "the reply: {delta:?}");
}
