//! The live smoke (`make test-client-live`): the real binary on the installed claude, agy, codex and opencode, on the
//! test's own sandbox (`--live`). A walk per CLI runs at once, each tallied (`live_sandbox::tally`; Codex's skips
//! without a Codex sign-in, and OpenCode's, on a scripted model, without an `opencode`). The Claude and Agy walks: a
//! new session in a folder inside the sandbox, a reply, a follow-up, a Stop once the third reply streams, then a quit
//! while idle; the Claude session's row names the title Claude wrote for it. As soon as the Claude walk ends a second
//! run forks its session from the first reply and finds the run's token across the providers, every hit saying it, and
//! jumps to the first hit, whose session (by the id Details shows) holds it on disk; once both walks are over a third
//! forks the Agy session the same way. The Codex and OpenCode walks: `+ New → Codex` with Auto-approve off asks to
//! write a file, which the card allows, and the id the CLI knows the session by replaces its own once wherever it is
//! named (`minted_once`); the draft it leaves is sent by a second run, which opens the session by its deep link with
//! two windows open, as a turn of the reopened session. Each run is checked on disk through `Store` and for orphans.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

use ccm_core::store::{DiscoverCache, Roots, SessionFile, Store};
use ccm_core::testkit::opencode;
use ccm_domain::Provider;
use ccm_domain::backend::transcript::{Block, Transcript, TurnKind};

use crate::support::live::{
    ASK, Action, Backend, COMPOSER, CWD, DRAFT, FIRST, LAST, LiveJob, RUN, SESSION, STATUS, TAB, again, ask, asked_file, asking_settings,
    find_count, hit_cards, hit_sessions, last_row, minted_once, no_orphans, reply_row, run_token, shut_down_once, spawn_live,
    spawn_live_after,
};
use crate::support::live_sandbox::{Sandbox, tally};

const SLOW: &str = "Count slowly from 1 to 500, one number per line.";
/// Tall enough that every session header global find lists, and a stopped count, is laid out without scrolling.
const TALL: &str = "1280x2400";

/// A finished walk: its session as the sandbox holds it, and the folder it ran in.
struct Walked {
    provider: Provider,
    session: String,
    transcript: Transcript,
    cwd: PathBuf,
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn walk_each_cli_then_fork_find_and_reopen() {
    let sandbox = Sandbox::new();
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let run = run_token(std::process::id() ^ nanos);
    let claude_dir = sandbox.workdir(Provider::Claude, &run);
    let agy_dir = sandbox.workdir(Provider::Agy, &run);
    let codex_dir = sandbox.workdir(Provider::Codex, &run);
    let opencode_dir = sandbox.workdir(Provider::OpenCode, &run);
    let (sandbox, run) = (&sandbox, run.as_str());
    std::thread::scope(|scope| {
        let codex = scope.spawn(|| tally(Provider::Codex, "live-codex", || asking_walk(sandbox, run, Provider::Codex, &codex_dir)));
        let opencode = scope.spawn(|| {
            tally(Provider::OpenCode, "live-opencode", || {
                let _service = sandbox.opencode(Some(&serde_json::Value::Null));
                asking_walk(sandbox, run, Provider::OpenCode, &opencode_dir);
            })
        });
        let (done, claude_done) = mpsc::channel();
        let claude = scope.spawn(move || {
            tally(Provider::Claude, "live-claude", || {
                let walked = walk(sandbox, run, Provider::Claude, &claude_dir);
                let _ = done.send(());
                let sessions = fork_and_find(sandbox, run, &walked, &["live-claude"]);
                // The other walks may still be on their first prompt: the Claude session and its fork are certain.
                assert!(sessions >= 2, "find listed {sessions} sessions holding {run}, not the Claude session and its fork");
            })
        });
        let agy = scope.spawn(|| tally(Provider::Agy, "live-agy", || walk(sandbox, run, Provider::Agy, &agy_dir)));
        let agy = joined(agy).unwrap_or_else(|| panic!("only Codex's and OpenCode's walks skip"));
        if claude_done.recv().is_err() {
            joined(claude);
            panic!("the Claude walk ended without its session");
        }
        tally(Provider::Agy, "live-fork-find-agy", || {
            let sessions = fork_and_find(sandbox, run, &agy, &["live-agy", "live-claude"]);
            assert!(sessions >= 3, "find listed {sessions} sessions holding {run}: the Claude and Agy sessions and the Agy fork at least");
        });
        joined(claude);
        joined(codex);
        joined(opencode);
    });
}

/// A walk's outcome, its panic carried on into the test's.
fn joined<T>(walk: std::thread::ScopedJoinHandle<'_, T>) -> T {
    walk.join().unwrap_or_else(|e| std::panic::resume_unwind(e))
}

/// The new-session walk for `provider` in `cwd`: its marks all passed, `on_quit` ran, nothing outlived it, its session
/// is on disk holding both answered prompts and the stopped count, and a Claude session's row names Claude's title.
fn walk(sandbox: &Sandbox, run: &str, provider: Provider, cwd: &Path) -> Walked {
    let (name, script) = match provider {
        Provider::Claude => ("live-claude", "live-claude.json"),
        Provider::Agy => ("live-agy", "live-agy.json"),
        Provider::Codex | Provider::OpenCode => unreachable!("this walk runs Claude and Agy; the others' is asking_walk"),
    };
    let tokens = [(RUN, run.to_owned()), (CWD, cwd.display().to_string())];
    let job = LiveJob {
        name,
        script,
        at: "end",
        backend: Backend::Live(sandbox),
        size: None,
        tokens: &tokens,
        actions: &[],
        config: &[],
        unwaited: &[],
    };
    let live = spawn_live(&job);
    live.reached(&["start", "created", "asked", "replied", "asked-again", "followed", "writing", "stopped", "idle", "end"]);
    shut_down_once(&live);
    no_orphans(&live, &[cwd.to_path_buf()]);
    let session = live.session().unwrap_or_else(|| panic!("{name}: no ccm-live: session line:\n{}", live.stderr.join("\n")));
    let file = stored(sandbox, provider, &session);
    let transcript = opened(sandbox, &session);
    let (ok, after) = (format!("ok {run}"), format!("after {run}"));
    assert!(answered(&transcript, &ok, &ok), "{name}: {ok:?} asked and answered in {transcript:#?}");
    assert!(answered(&transcript, &after, "after"), "{name}: {after:?} asked and answered in {transcript:#?}");
    stopped_count(name, &transcript);
    if provider == Provider::Claude {
        let title = ai_title(&file).unwrap_or_else(|| panic!("{name}: Claude wrote no ai-title line to {}", file.display()));
        let row = live.tree.texts_under(&format!("session:{session}"));
        assert!(row.contains(&title.as_str()), "{name}: the session's row names Claude's title {title:?}: {row:?}");
        println!("{name}: claude titled the session {title:?}");
    }
    Walked { provider, session, transcript, cwd: cwd.to_path_buf() }
}

/// Forks `source` from its first reply and finds `run` globally: the fork is beside its source, every hit says `run`,
/// the first hit opens a session holding it on disk, and the number of sessions find lists comes back. It starts once the
/// walks `after` ended.
fn fork_and_find(sandbox: &Sandbox, run: &str, source: &Walked, after: &[&str]) -> usize {
    let name = match source.provider {
        Provider::Claude => "live-fork-find-claude",
        Provider::Agy => "live-fork-find-agy",
        Provider::Codex | Provider::OpenCode => unreachable!("this walk forks Claude and Agy sessions"),
    };
    let tokens = [
        (RUN, run.to_owned()),
        (SESSION, source.session.clone()),
        (FIRST, reply_row(&source.transcript)),
        (LAST, last_row(&source.transcript)),
    ];
    let job = LiveJob {
        name,
        script: "live-fork-find.json",
        at: "end",
        backend: Backend::Live(sandbox),
        size: Some(TALL),
        tokens: &tokens,
        actions: &[],
        config: &[],
        unwaited: &[],
    };
    let live = spawn_live_after(&job, after);
    live.reached(&["start", "shown", "opened", "forked", "searching", "found", "jumped", "details", "end"]);
    shut_down_once(&live);
    no_orphans(&live, std::slice::from_ref(&source.cwd));
    let forks = live.forked();
    let [fork] = forks.as_slice() else { panic!("{name}: one fork, not {forks:?}") };
    let (from, made) = (stored(sandbox, source.provider, &source.session), stored(sandbox, source.provider, fork));
    assert_eq!(made.parent(), from.parent(), "{name}: the fork {} beside its source {}", made.display(), from.display());
    let fork_transcript = opened(sandbox, fork);
    let ok = format!("ok {run}");
    assert!(answered(&fork_transcript, &ok, &ok), "{name}: the fork holds the first prompt and its reply: {fork_transcript:#?}");
    if let (Some(searching), Some(found)) = (live.mark("searching"), live.mark("found")) {
        println!(
            "{name}: global find over the sandbox took {:.0} ms from Enter to the first session's header",
            (found - searching) * 1000.0
        );
    }
    let hits = find_count(&live.tree);
    assert!(hits >= 3, "{name}: find counted {hits} hits for {run}: {:?}", live.tree.text("find-count"));
    let cards = hit_cards(&live.tree);
    assert!(!cards.is_empty() && cards.iter().all(|c| c.contains(run)), "{name}: every hit says {run}: {cards:?}");
    let target = live.tree.text("details-session").unwrap_or_else(|| panic!("{name}: Details names no session"));
    assert!(holds(&opened(sandbox, target), run), "{name}: the first hit opened {target}, which holds no {run} on disk");
    println!("{name}: the first hit opened {target}");
    hit_sessions(&live.tree)
}

/// `+ New → Codex` (or OpenCode) in `cwd` on `asking_settings`: the session asks to write a file, the card allows it and the
/// reply comes; the one rekey to the CLI's own id reaches the sidebar, Details, the status file and the draft left in
/// the box (`minted_once`); then `reopen` sends that draft, on the `composer.json` this run left.
fn asking_walk(sandbox: &Sandbox, run: &str, provider: Provider, cwd: &Path) {
    let name = format!("live-{}", provider.as_str());
    let draft = again(provider, run);
    let tokens = [(CWD, cwd.display().to_string()), (TAB, provider.as_str().to_owned()), (ASK, ask(provider, run)), (DRAFT, draft.clone())];
    let actions = [("drafted", Action::Read(STATUS)), ("end", Action::Read(COMPOSER))];
    let settings = asking_settings();
    let job = LiveJob {
        name: &name,
        script: "live-ask.json",
        at: "end",
        backend: Backend::Live(sandbox),
        size: None,
        tokens: &tokens,
        actions: &actions,
        config: &[settings],
        unwaited: &[],
    };
    let live = spawn_live(&job);
    live.reached(&["start", "created", "asked", "approval", "replied", "drafted", "details", "end"]);
    shut_down_once(&live);
    no_orphans(&live, &[cwd.to_path_buf()]);
    let (made, id) = minted_once(&live, &draft);
    let asked = cwd.join(asked_file(provider, run));
    assert!(asked.is_file(), "{name}: the allowed command wrote {}", asked.display());
    let transcript = opened(sandbox, &id);
    let ok = format!("ok {run}");
    assert!(answered(&transcript, &ok, &ok), "{name}: {ok:?} asked and answered in {transcript:#?}");
    println!("{name}: {id} minted for {made}");
    reopen(sandbox, run, provider, (&id, &transcript), live.read(COMPOSER), cwd);
}

/// Opens session `id` (holding `transcript`) by its deep link with a second window open and sends the draft
/// `asking_walk` left in `composer`, which the reopened session answers under the same id.
fn reopen(sandbox: &Sandbox, run: &str, provider: Provider, (id, transcript): (&str, &Transcript), composer: &str, cwd: &Path) {
    let name = format!("live-{}-reopen", provider.as_str());
    let tokens = [(SESSION, id.to_owned()), (LAST, last_row(transcript))];
    let left = [(COMPOSER, composer.to_owned())];
    let job = LiveJob {
        name: &name,
        script: "live-reopen.json",
        at: "end",
        backend: Backend::Live(sandbox),
        size: None,
        tokens: &tokens,
        actions: &[],
        config: &left,
        unwaited: &[],
    };
    let live = spawn_live_after(&job, &[&format!("live-{}", provider.as_str())]);
    live.reached(&["start", "opened", "asked", "replied", "listed", "end"]);
    shut_down_once(&live);
    no_orphans(&live, &[cwd.to_path_buf()]);
    let open = live.tree.label("open-head").unwrap_or_default();
    assert!(open.ends_with("2 windows"), "{name}: the link opened with two windows: {open:?}");
    assert!(live.rekeys().is_empty() && live.forked().is_empty(), "{name}: the reopened session keeps {id}: {:?}", live.stderr);
    let again = format!("again {run}");
    let reopened = opened(sandbox, id);
    assert!(answered(&reopened, &again, "again"), "{name}: the draft {again:?} sent and answered in {reopened:#?}");
}

/// The session's file in the sandbox: Claude's one `projects/*/<id>.jsonl` (its folder is whatever Claude made of the cwd,
/// shortened when long), Agy's non-empty `conversations/<id>.db`.
fn stored(sandbox: &Sandbox, provider: Provider, id: &str) -> PathBuf {
    match provider {
        Provider::Claude => {
            let projects = sandbox.claude.join("projects");
            let folders = std::fs::read_dir(&projects).unwrap_or_else(|e| panic!("{}: {e}", projects.display()));
            let found: Vec<PathBuf> =
                folders.filter_map(Result::ok).map(|f| f.path().join(format!("{id}.jsonl"))).filter(|p| p.is_file()).collect();
            let [file] = found.as_slice() else { panic!("one {id}.jsonl under {}, not {found:?}", projects.display()) };
            file.clone()
        }
        Provider::Agy => {
            let file = sandbox.agy_store().join("conversations").join(format!("{id}.db"));
            let size = std::fs::metadata(&file).map_or(0, |m| m.len());
            assert!(size > 0, "{} is a non-empty file", file.display());
            file
        }
        Provider::Codex | Provider::OpenCode => unreachable!("the asking walk's sessions are read through `opened` alone"),
    }
}

/// The last `aiTitle` Claude wrote to its session file `file`.
fn ai_title(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let lines = text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok());
    lines.filter(|v| v["type"] == "ai-title").filter_map(|v| v["aiTitle"].as_str().map(str::to_owned)).next_back()
}

/// Session `id` as discovery lists it and the store renders it, read from the sandbox alone.
fn opened(sandbox: &Sandbox, id: &str) -> Transcript {
    let roots = Roots {
        claude: Some(sandbox.claude.clone()),
        agy: Some(sandbox.agy_store()),
        codex: Some(sandbox.codex_root()),
        opencode: Some(opencode::home(&sandbox.opencode_home())),
    };
    let store = Store::new(roots, DiscoverCache::in_memory());
    let rows = store.discover().unwrap_or_else(|e| panic!("discovering the sandbox: {e}")).rows;
    let row = rows.iter().find(|r| r.id.as_str() == id).unwrap_or_else(|| panic!("discovery lists no {id} in the sandbox"));
    store.open(&SessionFile::from(row), None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("opening {id}: {e}")).transcript
}

/// Whether a prompt holding `prompt` is followed by a reply whose text holds `reply`, case aside.
fn answered(transcript: &Transcript, prompt: &str, reply: &str) -> bool {
    let Some(asked) = transcript.turns.iter().position(|t| matches!(&t.kind, TurnKind::User { text, .. } if text.contains(prompt))) else {
        return false;
    };
    replies_after(transcript, asked).any(|text| text.to_lowercase().contains(reply))
}

/// Whether a prompt or a reply says `token`.
fn holds(transcript: &Transcript, token: &str) -> bool {
    let prompts = transcript.turns.iter().filter_map(|t| match &t.kind {
        TurnKind::User { text, .. } => Some(text.as_str()),
        _ => None,
    });
    prompts.chain(replies_after(transcript, 0)).any(|text| text.contains(token))
}

fn replies_after(transcript: &Transcript, at: usize) -> impl Iterator<Item = &str> {
    transcript.turns[at..].iter().flat_map(|t| match &t.kind {
        TurnKind::Assistant { blocks, .. } => {
            blocks.iter().filter_map(|b| if let Block::Text { text } = b { Some(text.as_str()) } else { None }).collect()
        }
        _ => Vec::new(),
    })
}

/// The count was asked once and the Stop cut it short: no reply after it reaches 500.
fn stopped_count(name: &str, transcript: &Transcript) {
    let asked: Vec<usize> = transcript
        .turns
        .iter()
        .enumerate()
        .filter_map(|(i, t)| matches!(&t.kind, TurnKind::User { text, .. } if text.contains(SLOW)).then_some(i))
        .collect();
    let [at] = asked.as_slice() else { panic!("{name}: the count asked once, not at {asked:?}: {transcript:#?}") };
    let finished = replies_after(transcript, *at).any(|text| text.lines().any(|line| line.trim() == "500"));
    assert!(!finished, "{name}: the count ran to 500, so the Stop interrupted nothing: {transcript:#?}");
}
