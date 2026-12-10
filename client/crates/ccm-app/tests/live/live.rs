//! The live smoke (`make test-client-live`): the real binary on the installed claude and agy, on the test's own sandbox
//! (`--live`). A Claude walk and an Agy walk run at once: a new session in a folder inside the sandbox, a reply, a
//! follow-up, a Stop once the third reply streams, then a quit while idle; the Claude session's row names the title
//! Claude wrote for it. As soon as the Claude walk ends a second run forks its session from the first reply and finds
//! the run's token across both providers; once both walks are over a third forks the Agy session the same way. Each run
//! is checked on disk through `Store` and for orphans.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

use ccm_core::store::{DiscoverCache, Roots, SessionFile, Store};
use ccm_domain::Provider;
use ccm_domain::backend::transcript::{Block, Transcript, TurnKind};

use crate::support::live::{
    Backend, CWD, FIRST, LAST, LiveJob, LiveRun, RUN, SESSION, find_count, hit_sessions, last_row, no_orphans, reply_row, shut_down_once,
    spawn_live,
};
use crate::support::live_sandbox::Sandbox;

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
fn walk_new_reply_follow_up_stop_then_fork_and_find() {
    let sandbox = Sandbox::new();
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let run = format!("live{:08x}", std::process::id() ^ nanos);
    let claude_dir = sandbox.workdir(Provider::Claude, &run);
    let agy_dir = sandbox.workdir(Provider::Agy, &run);
    let (sandbox, run) = (&sandbox, run.as_str());
    std::thread::scope(|scope| {
        let (done, claude_done) = mpsc::channel();
        let claude = scope.spawn(move || {
            let walked = walk(sandbox, run, Provider::Claude, &claude_dir);
            let _ = done.send(());
            let sessions = fork_and_find(sandbox, run, &walked);
            // The Agy walk may still be on its first prompt: the Claude session and its fork are certain.
            assert!(sessions >= 2, "find listed {sessions} sessions holding {run}, not the Claude session and its fork");
        });
        let agy = scope.spawn(|| walk(sandbox, run, Provider::Agy, &agy_dir));
        let agy = agy.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
        if claude_done.recv().is_err() {
            claude.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            panic!("the Claude walk ended without its session");
        }
        let sessions = fork_and_find(sandbox, run, &agy);
        assert!(sessions >= 3, "find listed {sessions} sessions holding {run}: the Claude and Agy sessions and the Agy fork at least");
        claude.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
    });
}

/// The new-session walk for `provider` in `cwd`: its marks all passed, `on_quit` ran, nothing outlived it, its session
/// is on disk holding both answered prompts and the stopped count, and a Claude session's row names Claude's title.
fn walk(sandbox: &Sandbox, run: &str, provider: Provider, cwd: &Path) -> Walked {
    let (name, script) = match provider {
        Provider::Claude => ("live-claude", "live-claude.json"),
        Provider::Agy => ("live-agy", "live-agy.json"),
        Provider::Codex => unreachable!("this walk runs Claude and Agy; Codex's live tests are ccm-core's"),
    };
    let tokens = [(RUN, run.to_owned()), (CWD, cwd.display().to_string())];
    let job =
        LiveJob { name, script, at: "end", backend: Backend::Live(sandbox), size: None, tokens: &tokens, actions: &[], unwaited: &[] };
    let live = spawn_live(&job);
    report(&live);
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

/// Forks `source` from its first reply and finds `run` globally: the fork is beside its source, and the number of
/// sessions find lists comes back.
fn fork_and_find(sandbox: &Sandbox, run: &str, source: &Walked) -> usize {
    let name = match source.provider {
        Provider::Claude => "live-fork-find-claude",
        Provider::Agy => "live-fork-find-agy",
        Provider::Codex => unreachable!("this walk runs Claude and Agy; Codex's live tests are ccm-core's"),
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
        unwaited: &[],
    };
    let live = spawn_live(&job);
    report(&live);
    live.reached(&["start", "shown", "opened", "forked", "searching", "found", "end"]);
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
    hit_sessions(&live.tree)
}

fn report(live: &LiveRun) {
    let marks: Vec<String> = live.marks.iter().map(|(m, at)| format!("{m} {at:.1}s")).collect();
    println!("{}: {}", live.name, marks.join(", "));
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
        Provider::Codex => unreachable!("this walk runs Claude and Agy; Codex's live tests are ccm-core's"),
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
    let roots = Roots { claude: Some(sandbox.claude.clone()), agy: Some(sandbox.agy_store()), codex: None };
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
