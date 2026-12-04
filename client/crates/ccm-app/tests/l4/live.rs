//! L4 live smoke (`make test-client-l4`): the real binary on the installed claude and agy, confined to the agents' lanes
//! by `--live-lanes`. A Claude walk and an Agy walk run at once: a new session in a scratch folder inside the lane, a
//! reply, a follow-up, a Stop once the third reply streams, then a quit while idle. As soon as the Claude walk ends a
//! second run forks its session from the first reply and finds the run's token across both lanes; once both walks are
//! over a third forks the Agy session the same way. Each run is checked on disk through `Store` and for orphans.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

use ccm_core::real::lanes::{self, Lanes};
use ccm_core::store::{DiscoverCache, Roots, SessionFile, Store};
use ccm_domain::Provider;
use ccm_domain::backend::transcript::{Block, Transcript, TurnKind};

use crate::support::live::{
    Backend, CWD, FIRST, LAST, LiveJob, LiveRun, RUN, SESSION, find_count, hit_sessions, last_row, no_orphans, reply_row, shut_down_once,
    spawn_live,
};

const SLOW: &str = "Count slowly from 1 to 500, one number per line.";
/// Tall enough that every session header global find lists, and a stopped count, is laid out without scrolling.
const TALL: &str = "1280x2400";

/// A folder inside a lane that a walk's session starts in, removed when the test ends however it ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(lane: &Path, name: &str) -> Scratch {
        let dir = lane.join(name);
        std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        Scratch(dir.canonicalize().unwrap_or_else(|e| panic!("{}: {e}", dir.display())))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("{}: {e}", self.0.display());
        }
    }
}

/// A finished walk: its session as the lane holds it, and the folder it ran in.
struct Walked {
    provider: Provider,
    session: String,
    transcript: Transcript,
    cwd: PathBuf,
}

#[test]
#[ignore = "L4: make test-client-l4"]
fn lanes_walk_new_reply_follow_up_stop_then_fork_and_find() {
    let lanes = lanes::claimed().unwrap_or_else(|why| panic!("{why}"));
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let run = format!("l4{:08x}", std::process::id() ^ nanos);
    let claude_dir = Scratch::new(&lanes.claude, &format!("ccm-l4-{run}-claude"));
    let agy_dir = Scratch::new(&lanes.agy_home, &format!("ccm-l4-{run}-agy"));
    let (lanes, run) = (&lanes, run.as_str());
    std::thread::scope(|scope| {
        let (done, claude_done) = mpsc::channel();
        let claude = scope.spawn(move || {
            let walked = walk(lanes, run, Provider::Claude, &claude_dir.0);
            let _ = done.send(());
            let sessions = fork_and_find(lanes, run, &walked);
            // The Agy walk may still be on its first prompt: the Claude session and its fork are certain.
            assert!(sessions >= 2, "find listed {sessions} sessions holding {run}, not the Claude session and its fork");
        });
        let agy = scope.spawn(|| walk(lanes, run, Provider::Agy, &agy_dir.0));
        let agy = agy.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
        if claude_done.recv().is_err() {
            claude.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            panic!("the Claude walk ended without its session");
        }
        let sessions = fork_and_find(lanes, run, &agy);
        assert!(sessions >= 3, "find listed {sessions} sessions holding {run}: the Claude and Agy sessions and the Agy fork at least");
        claude.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
    });
}

/// The new-session walk for `provider` in `cwd`: its marks all passed, `on_quit` ran, nothing outlived it, and its
/// session is on disk holding both answered prompts and the stopped count.
fn walk(lanes: &Lanes, run: &str, provider: Provider, cwd: &Path) -> Walked {
    let (name, script) = match provider {
        Provider::Claude => ("live-claude", "live-claude.json"),
        Provider::Agy => ("live-agy", "live-agy.json"),
    };
    let tokens = [(RUN, run.to_owned()), (CWD, cwd.display().to_string())];
    let job = LiveJob { name, script, at: "end", backend: Backend::Lanes, size: None, tokens: &tokens, actions: &[], unwaited: &[] };
    let live = spawn_live(&job);
    report(&live);
    live.reached(&["start", "created", "asked", "replied", "asked-again", "followed", "writing", "stopped", "idle", "end"]);
    shut_down_once(&live);
    no_orphans(&live, &[cwd.to_path_buf()]);
    let session = live.session().unwrap_or_else(|| panic!("{name}: no ccm-live: session line:\n{}", live.stderr.join("\n")));
    stored(lanes, provider, &session);
    let transcript = opened(lanes, &session);
    let (ok, after) = (format!("ok {run}"), format!("after {run}"));
    assert!(answered(&transcript, &ok, &ok), "{name}: {ok:?} asked and answered in {transcript:#?}");
    assert!(answered(&transcript, &after, "after"), "{name}: {after:?} asked and answered in {transcript:#?}");
    stopped_count(name, &transcript);
    Walked { provider, session, transcript, cwd: cwd.to_path_buf() }
}

/// Forks `source` from its first reply and finds `run` globally: the fork is beside its source, and the number of
/// sessions find lists comes back.
fn fork_and_find(lanes: &Lanes, run: &str, source: &Walked) -> usize {
    let name = match source.provider {
        Provider::Claude => "live-fork-find-claude",
        Provider::Agy => "live-fork-find-agy",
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
        backend: Backend::Lanes,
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
    let (from, made) = (stored(lanes, source.provider, &source.session), stored(lanes, source.provider, fork));
    assert_eq!(made.parent(), from.parent(), "{name}: the fork {} beside its source {}", made.display(), from.display());
    let fork_transcript = opened(lanes, fork);
    let ok = format!("ok {run}");
    assert!(answered(&fork_transcript, &ok, &ok), "{name}: the fork holds the first prompt and its reply: {fork_transcript:#?}");
    if let (Some(searching), Some(found)) = (live.mark("searching"), live.mark("found")) {
        println!("{name}: global find over the lanes took {:.0} ms from Enter to the first session's header", (found - searching) * 1000.0);
    }
    let hits = find_count(&live.tree);
    assert!(hits >= 3, "{name}: find counted {hits} hits for {run}: {:?}", live.tree.text("find-count"));
    hit_sessions(&live.tree)
}

fn report(live: &LiveRun) {
    let marks: Vec<String> = live.marks.iter().map(|(m, at)| format!("{m} {at:.1}s")).collect();
    println!("{}: {}", live.name, marks.join(", "));
}

/// The session's file in its lane: Claude's one `projects/*/<id>.jsonl` (its folder is whatever Claude made of the cwd,
/// shortened when long), Agy's non-empty `conversations/<id>.db`.
fn stored(lanes: &Lanes, provider: Provider, id: &str) -> PathBuf {
    match provider {
        Provider::Claude => {
            let projects = lanes.claude.join("projects");
            let folders = std::fs::read_dir(&projects).unwrap_or_else(|e| panic!("{}: {e}", projects.display()));
            let found: Vec<PathBuf> =
                folders.filter_map(Result::ok).map(|f| f.path().join(format!("{id}.jsonl"))).filter(|p| p.is_file()).collect();
            let [file] = found.as_slice() else { panic!("one {id}.jsonl under {}, not {found:?}", projects.display()) };
            file.clone()
        }
        Provider::Agy => {
            let file = lanes.agy_store().join("conversations").join(format!("{id}.db"));
            let size = std::fs::metadata(&file).map_or(0, |m| m.len());
            assert!(size > 0, "{} is a non-empty file", file.display());
            file
        }
    }
}

/// Session `id` as discovery lists it and the store renders it, read from both lanes alone.
fn opened(lanes: &Lanes, id: &str) -> Transcript {
    let roots = Roots { claude: Some(lanes.claude.clone()), agy: Some(lanes.agy_store()) };
    let store = Store::new(roots, DiscoverCache::in_memory());
    let rows = store.discover().unwrap_or_else(|e| panic!("discovering the lanes: {e}")).rows;
    let row = rows.iter().find(|r| r.id.as_str() == id).unwrap_or_else(|| panic!("discovery lists no {id} in the lanes"));
    store.open(&SessionFile::from(row), None).unwrap_or_else(|e| panic!("opening {id}: {e}")).transcript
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
