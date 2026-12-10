//! `ccm-replay`: plays one recorded CLI trace (`tests/fixtures/claude-wire/*.jsonl`, `agy-wire/*.jsonl` or
//! `codex-wire/*.jsonl`) as the CLI
//! that recorded it, for the fault, race and card states a real CLI cannot be made to produce on demand. The test names
//! the trace; nothing here reads a prompt's text.
//!
//!   ccm-replay TRACE [FLAG]... [CLI ARGS]...
//!
//! Each recorded stdin line waits for a live line with the same protocol key (Claude: `type` and a request's
//! `subtype`; agy and Codex: the JSON-RPC method) and binds the recorded request ids, uuids and session ids (Codex's
//! thread ids and `clientUserMessageId`s) to the live ones;
//! each recorded output line is written with the live ids. A recorded request answered before any other output
//! (`initialize`, a setting) is answered as soon as it arrives, even one the trace holds for later. When the client sends a turn input (Claude `user`,
//! agy `session/prompt`, Codex `turn/start`) that a later step expects, the steps before that one are skipped: the client never sent what
//! they wait for. A live request the trace does not expect gets an empty success, during the trace and after it,
//! until stdin closes. An agy or Codex trace plays its first process only. The first argument that is not a flag below starts
//! the CLI's own arguments.
//!
//!   --hold-before MATCH   wait before the output line containing MATCH until a byte is written to the FIFO named by
//!   --release FIFO          the `--release` after it: a writer's non-blocking open fails (ENXIO) until the replay is
//!                           at the hold. One FIFO per hold; closing stdin at a hold ends the replay
//!   --append FILE         Claude: append FILE's lines (live ids in place) to the session file under $CLAUDE_CONFIG_DIR;
//!                           agy: copy the rows of the SQLite database FILE into the session's conversation database
//!                           under $HOME, as agy writes its steps there; Codex: append FILE's lines (live ids in
//!                           place) to the thread's rollout under $CODEX_HOME/sessions
//!   --exit-code N         exit with N, or raise SIGNAL (KILL or TERM), at the trace's end or where `--before` or
//!   --signal SIGNAL         `--after` says
//!   --before MATCH, --after MATCH  where the flag before it acts: around the output line containing MATCH
//!   --log FILE            append every stdin line to FILE as it is read, before the replay acts on it

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use claude_code_manager_core::store::paths::encode_project_dir;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq)]
enum Wire {
    Claude,
    Agy,
    /// `codex app-server`: agy's JSON-RPC without the `jsonrpc` member.
    Codex,
}

impl Wire {
    /// What pairs a recorded stdin line with a live one.
    fn key(self, v: &Value) -> String {
        match self {
            Wire::Claude => format!("{}/{}/{}", v["type"], v["request"]["subtype"], v["response"]["request_id"]),
            Wire::Agy | Wire::Codex => v.get("method").map_or_else(|| format!("response/{}", v["id"]), Value::to_string),
        }
    }

    /// Where a request from the client keeps its id. agy numbers its own requests from 1 too, and a client's answer
    /// echoes that id, so only a line with a method is a request.
    fn request_at(self, v: &Value) -> Option<&'static str> {
        match self {
            Wire::Claude => (v["type"] == "control_request").then_some("/request_id"),
            Wire::Agy | Wire::Codex => (v.get("method").is_some() && v.get("id").is_some()).then_some("/id"),
        }
    }

    /// Where an answer to the client's request names that request.
    fn answer_at(self, v: &Value) -> Option<&'static str> {
        match self {
            Wire::Claude => (v["type"] == "control_response").then_some("/response/request_id"),
            Wire::Agy | Wire::Codex => v.get("method").is_none().then_some("/id"),
        }
    }

    /// What starts a turn.
    fn turn_input(self, v: &Value) -> bool {
        match self {
            Wire::Claude => v["type"] == "user",
            Wire::Agy => v["method"] == "session/prompt",
            Wire::Codex => v["method"] == "turn/start",
        }
    }

    /// Answers a live request the trace does not expect with an empty success; anything else is dropped.
    fn acknowledge(self, v: &Value) -> Result<(), String> {
        let Some(id) = self.request_at(v).and_then(|at| v.pointer(at)) else { return Ok(()) };
        emit(
            &match self {
                Wire::Claude => json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": {}}}),
                Wire::Agy => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
                Wire::Codex => json!({"id": id, "result": {}}),
            }
            .to_string(),
        )
    }
}

/// Each recorded request whose answer comes before any other output, by index, with its answer's index.
fn immediate(wire: Wire, steps: &[Step]) -> HashMap<usize, usize> {
    let mut pairs = HashMap::new();
    for (i, step) in steps.iter().enumerate().filter(|(_, s)| s.input) {
        let Some(id) = wire.request_at(&step.v).and_then(|at| step.v.pointer(at)) else { continue };
        for (k, out) in steps.iter().enumerate().skip(i + 1).filter(|(_, s)| !s.input) {
            match wire.answer_at(&out.v).and_then(|at| out.v.pointer(at)) {
                Some(answers) if answers == id => {
                    pairs.insert(i, k);
                    break;
                }
                Some(_) => {}
                None => break,
            }
        }
    }
    pairs
}

/// One recorded line: what the CLI read (`input`) or wrote, as recorded.
struct Step {
    input: bool,
    raw: String,
    v: Value,
    key: String,
}

enum Act {
    Append(PathBuf),
    Exit(i32),
    Signal(i32),
}

enum At {
    Before(String),
    After(String),
    End,
}

#[derive(Default)]
struct Plan {
    trace: PathBuf,
    /// Each hold's match and the FIFO that releases it.
    holds: VecDeque<(String, Option<PathBuf>)>,
    acts: Vec<(Act, At)>,
    log: Option<PathBuf>,
    cli_args: Vec<String>,
}

/// Recorded ids to live ones: a response's id structurally, uuids and session ids as text.
struct Live {
    wire: Wire,
    session: Option<String>,
    responses: HashMap<String, Value>,
    text: Vec<(String, String)>,
}

/// The replay waits at a hold, and stdin has closed: whichever sets its flag second ends the process.
static HOLDING: AtomicBool = AtomicBool::new(false);
static STDIN_CLOSED: AtomicBool = AtomicBool::new(false);

fn main() {
    if let Err(why) = run() {
        eprintln!("ccm-replay: {why}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), String> {
    let mut plan = parse(std::env::args().skip(1).collect())?;
    let text = std::fs::read_to_string(&plan.trace).map_err(|e| format!("{}: {e}", plan.trace.display()))?;
    let (wire, steps, recorded) = load(&text)?;
    // agy and Codex name their own session, so the recorded id is the live one (a resumed Codex thread's is bound as the
    // client names it); Claude is started on an id of the client's.
    let (session, text) = match wire {
        Wire::Claude => {
            let session = session_arg(&plan.cli_args);
            (session.clone(), recorded.zip(session).into_iter().collect())
        }
        Wire::Agy | Wire::Codex => (recorded, Vec::new()),
    };
    let mut live = Live { wire, session, responses: HashMap::new(), text };
    let mut log = match &plan.log {
        Some(path) => Some(open_log(path)?),
        None => None,
    };
    let (tx, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Some(log) = log.as_mut()
                && let Err(e) = writeln!(log, "{line}").and_then(|()| log.flush())
            {
                eprintln!("ccm-replay: --log: {e}");
            }
            if tx.send(line).is_err() {
                break;
            }
        }
        STDIN_CLOSED.store(true, Ordering::SeqCst);
        if HOLDING.load(Ordering::SeqCst) {
            std::process::exit(0);
        }
    });
    let immediate = immediate(wire, &steps);
    let answered: HashSet<usize> = immediate.values().copied().collect();
    let mut pending: VecDeque<Value> = VecDeque::new();
    // Requests answered on arrival ahead of their place in the trace.
    let mut consumed = HashSet::new();
    let mut i = 0;
    while let Some(step) = steps.get(i) {
        if consumed.contains(&i) {
            i += 1;
            continue;
        }
        if !step.input {
            if !answered.contains(&i) {
                play(&mut plan, &live, &step.raw)?;
            }
            i += 1;
            continue;
        }
        let got = match pending.iter().position(|l| wire.key(l) == step.key) {
            Some(at) => pending.remove(at),
            None => loop {
                let Ok(line) = lines.recv() else { std::process::exit(0) };
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                let k = wire.key(&v);
                if k == step.key {
                    break Some(v);
                }
                let later = (i + 1..steps.len()).find(|&j| steps[j].input && steps[j].key == k && !consumed.contains(&j));
                match later {
                    // The client waits on this answer (Claude holds the first prompt for `get_settings`).
                    Some(j) if immediate.contains_key(&j) => {
                        live.bind(&steps[j].v, &v);
                        play(&mut plan, &live, &steps[immediate[&j]].raw)?;
                        consumed.insert(j);
                    }
                    Some(j) if wire.turn_input(&v) && !wire.turn_input(&step.v) => {
                        i = j;
                        break Some(v);
                    }
                    Some(_) => pending.push_back(v),
                    None => wire.acknowledge(&v)?,
                }
            },
        };
        if let Some(got) = got {
            live.bind(&steps[i].v, &got);
        }
        if let Some(&answer) = immediate.get(&i) {
            play(&mut plan, &live, &steps[answer].raw)?;
        }
        i += 1;
    }
    act(&mut plan.acts, |a| matches!(a, At::End), &live)?;
    for v in pending.into_iter().chain(lines.into_iter().filter_map(|l| serde_json::from_str::<Value>(&l).ok())) {
        wire.acknowledge(&v)?;
    }
    Ok(())
}

/// Writes one recorded output line with the live ids, after the holds and acts placed before it and before the acts
/// placed after it.
fn play(plan: &mut Plan, live: &Live, raw: &str) -> Result<(), String> {
    if plan.holds.front().is_some_and(|(m, _)| raw.contains(m.as_str()))
        && let Some((_, Some(fifo))) = plan.holds.pop_front()
    {
        hold(&fifo)?;
    }
    act(&mut plan.acts, |a| matches!(a, At::Before(m) if raw.contains(m.as_str())), live)?;
    emit(&live.rewrite(raw))?;
    act(&mut plan.acts, |a| matches!(a, At::After(m) if raw.contains(m.as_str())), live)
}

fn parse(args: Vec<String>) -> Result<Plan, String> {
    let mut args = args.into_iter();
    let mut plan = Plan { trace: args.next().ok_or("usage: ccm-replay TRACE [FLAG]... [CLI ARGS]...")?.into(), ..Plan::default() };
    let mut args = args.peekable();
    while let Some(flag) = args.next_if(|a| FLAGS.contains(&a.as_str())) {
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--hold-before" => plan.holds.push_back((value, None)),
            "--release" => match plan.holds.back_mut() {
                Some((_, fifo @ None)) => *fifo = Some(value.into()),
                _ => return Err("each --release follows its own --hold-before".into()),
            },
            "--append" => plan.acts.push((Act::Append(value.into()), At::End)),
            "--exit-code" => plan.acts.push((Act::Exit(value.parse().map_err(|_| format!("--exit-code {value}"))?), At::End)),
            "--signal" => plan.acts.push((Act::Signal(signal(&value)?), At::End)),
            "--log" => plan.log = Some(value.into()),
            place => {
                let Some((_, at)) = plan.acts.last_mut() else {
                    return Err(format!("{place} follows no --append, --exit-code or --signal"));
                };
                *at = if place == "--before" { At::Before(value) } else { At::After(value) };
            }
        }
    }
    if plan.acts.iter().any(|(a, at)| matches!((a, at), (Act::Append(_), At::End))) {
        return Err("--append needs --before or --after".into());
    }
    if plan.holds.iter().any(|(_, fifo)| fifo.is_none()) {
        return Err("each --hold-before needs its own --release".into());
    }
    plan.cli_args = args.collect();
    Ok(plan)
}

const FLAGS: [&str; 8] = ["--hold-before", "--release", "--append", "--exit-code", "--signal", "--before", "--after", "--log"];

fn open_log(path: &PathBuf) -> Result<std::fs::File, String> {
    std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn signal(name: &str) -> Result<i32, String> {
    match name.trim_start_matches("SIG") {
        "KILL" => Ok(libc::SIGKILL),
        "TERM" => Ok(libc::SIGTERM),
        other => Err(format!("--signal {other}: KILL or TERM")),
    }
}

/// The trace's wire, its steps in order, and the session id a Claude recording was started on or agy's `session/new`
/// answered with.
fn load(text: &str) -> Result<(Wire, Vec<Step>, Option<String>), String> {
    let lines: Vec<Value> = text.lines().filter(|l| !l.trim().is_empty()).map(parsed).collect::<Result<_, _>>()?;
    let agy = lines.first().filter(|v| v.get("msg").is_some()).map(|v| v["proc"].clone());
    let wire = match lines.first() {
        Some(v) if v.get("msg").is_some_and(|m| m.get("jsonrpc").is_none()) => Wire::Codex,
        Some(v) if v.get("msg").is_some() => Wire::Agy,
        _ => Wire::Claude,
    };
    let step = |input: bool, raw: String| parsed(&raw).map(|v| Step { input, key: wire.key(&v), raw, v });
    let steps: Vec<_> = match &agy {
        Some(proc) => lines.iter().filter(|v| &v["proc"] == proc).map(|v| step(v["dir"] == "out", v["msg"].to_string())).collect(),
        None => lines
            .iter()
            .filter_map(|v| match (v["stdin"].as_str(), v["stdout"].as_str()) {
                (Some(raw), _) => Some(step(true, raw.to_owned())),
                (_, Some(raw)) => Some(step(false, raw.to_owned())),
                _ => None,
            })
            .collect(),
    };
    let args: Vec<String> =
        lines.iter().filter_map(|v| v["meta"]["args"].as_array()).flatten().filter_map(|a| a.as_str().map(str::to_owned)).collect();
    let steps: Vec<Step> = steps.into_iter().collect::<Result<_, _>>()?;
    let session = match wire {
        Wire::Claude => session_arg(&args),
        Wire::Agy => steps.iter().find_map(|s| s.v.pointer("/result/sessionId").and_then(Value::as_str).map(str::to_owned)),
        Wire::Codex => steps.iter().find_map(|s| s.v.pointer("/result/thread/id").and_then(Value::as_str).map(str::to_owned)),
    };
    Ok((wire, steps, session))
}

fn session_arg(args: &[String]) -> Option<String> {
    args.iter().position(|a| a == "--session-id" || a == "--resume").and_then(|i| args.get(i + 1)).cloned()
}

fn parsed(line: &str) -> Result<Value, String> {
    serde_json::from_str(line).map_err(|e| format!("{e}: {line}"))
}

impl Live {
    fn bind(&mut self, rec: &Value, live: &Value) {
        let request = |v: &Value| self.wire.request_at(v).and_then(|at| v.pointer(at)).cloned();
        if let (Some(r), Some(l)) = (request(rec), request(live)) {
            self.responses.insert(r.to_string(), l.clone());
        }
        for k in ["/uuid", "/session_id", "/params/sessionId", "/params/threadId", "/params/clientUserMessageId"] {
            if let (Some(r), Some(l)) = (rec.pointer(k).and_then(Value::as_str), live.pointer(k).and_then(Value::as_str))
                && r != l
                && !self.text.iter().any(|(from, _)| from == r)
            {
                self.text.push((r.to_owned(), l.to_owned()));
            }
        }
    }

    /// A recorded line with the live ids: a response's id structurally, then every bound uuid and session id as text.
    fn rewrite(&self, raw: &str) -> String {
        let mut v = parsed(raw).unwrap_or(Value::Null);
        let at = self.wire.answer_at(&v);
        let live = at.and_then(|at| v.pointer(at)).and_then(|id| self.responses.get(&id.to_string())).cloned();
        let mut line = match (live, at.and_then(|at| v.pointer_mut(at))) {
            (Some(live), Some(id)) => {
                *id = live;
                v.to_string()
            }
            _ => raw.to_owned(),
        };
        for (from, to) in &self.text {
            line = line.replace(from.as_str(), to);
        }
        line
    }
}

fn emit(line: &str) -> Result<(), String> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}").and_then(|()| out.flush()).map_err(|e| format!("stdout: {e}"))
}

/// Blocks until a byte is written to `fifo`, or until stdin closes, which ends the replay. The replay keeps a write end
/// of its own, so a writer's open and close never read as the release: macOS can lose a close that lands while the
/// reader's blocking open is still waking, leaving it waiting for an EOF that already happened.
fn hold(fifo: &PathBuf) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    HOLDING.store(true, Ordering::SeqCst);
    if STDIN_CLOSED.load(Ordering::SeqCst) {
        std::process::exit(0);
    }
    let open = |read: bool, nonblock: bool| {
        let flags = if nonblock { libc::O_NONBLOCK } else { 0 };
        std::fs::OpenOptions::new().read(read).write(!read).custom_flags(flags).open(fifo)
    };
    // The non-blocking read end lets our own write end open; with it held, the blocking read end opens at once.
    let released = open(true, true).and_then(|probe| {
        let own = open(false, true)?;
        let mut reader = open(true, false)?;
        drop(probe);
        let read = reader.read_exact(&mut [0]);
        drop(own);
        read
    });
    HOLDING.store(false, Ordering::SeqCst);
    released.map_err(|e| format!("{}: {e}", fifo.display()))
}

/// Runs the acts `here` picks, in the order they were given.
fn act(acts: &mut Vec<(Act, At)>, here: impl Fn(&At) -> bool, live: &Live) -> Result<(), String> {
    let (now, later): (Vec<_>, Vec<_>) = std::mem::take(acts).into_iter().partition(|(_, at)| here(at));
    *acts = later;
    for (what, _) in now {
        match what {
            Act::Append(file) => append(&file, live)?,
            Act::Exit(code) => {
                eprintln!("ccm-replay: exiting {code} on purpose");
                std::process::exit(code);
            }
            Act::Signal(sig) => {
                eprintln!("ccm-replay: raising signal {sig} on purpose");
                // SAFETY: raise only delivers a signal to this process.
                unsafe { libc::raise(sig) };
            }
        }
    }
    Ok(())
}

/// Appends `file` where the real CLI writes this session: Claude's `.jsonl` for this cwd, agy's conversation database.
fn append(file: &PathBuf, live: &Live) -> Result<(), String> {
    let Some(session) = &live.session else {
        return Err("--append needs the session: Claude's --session-id or --resume, agy's session/new, Codex's thread".into());
    };
    match live.wire {
        Wire::Claude => append_lines(file, live, session),
        Wire::Agy => append_steps(file, session),
        Wire::Codex => append_rollout(file, live, &live.rewrite(session)),
    }
}

fn append_lines(file: &PathBuf, live: &Live, session: &str) -> Result<(), String> {
    let config = std::env::var_os("CLAUDE_CONFIG_DIR").ok_or("--append needs CLAUDE_CONFIG_DIR")?;
    let cwd = std::env::current_dir().map_err(|e| format!("cwd: {e}"))?;
    let dir = PathBuf::from(config).join("projects").join(encode_project_dir(&cwd.to_string_lossy()));
    let lines = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let body: String = lines.lines().filter(|l| !l.trim().is_empty()).map(|l| live.rewrite(l) + "\n").collect();
    let path = dir.join(format!("{session}.jsonl"));
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::OpenOptions::new().create(true).append(true).open(&path))
        .and_then(|mut out| out.write_all(body.as_bytes()))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Appends `file`'s lines to thread `thread`'s rollout under `$CODEX_HOME/sessions/`, made under a dated folder when
/// the thread has none yet.
fn append_rollout(file: &PathBuf, live: &Live, thread: &str) -> Result<(), String> {
    let home = PathBuf::from(std::env::var_os("CODEX_HOME").ok_or("--append needs CODEX_HOME")?);
    let suffix = format!("-{thread}.jsonl");
    let path = find_rollout(&home.join("sessions"), &suffix)
        .unwrap_or_else(|| home.join("sessions/2026/12/10").join(format!("rollout-2026-12-10T09-48-00{suffix}")));
    let lines = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let body: String = lines.lines().filter(|l| !l.trim().is_empty()).map(|l| live.rewrite(l) + "\n").collect();
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::OpenOptions::new().create(true).append(true).open(&path))
        .and_then(|mut out| out.write_all(body.as_bytes()))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The file under `dir` whose name ends in `suffix`, at any depth.
fn find_rollout(dir: &Path, suffix: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_rollout(&path, suffix) {
                return Some(found);
            }
        } else if path.file_name().is_some_and(|n| n.to_string_lossy().ends_with(suffix)) {
            return Some(path);
        }
    }
    None
}

/// Copies every table's rows of the database `file` into `$HOME/.gemini/antigravity-cli/conversations/<session>.db`,
/// creating the tables it lacks, in one transaction.
fn append_steps(file: &Path, session: &str) -> Result<(), String> {
    let home = std::env::var_os("HOME").ok_or("--append needs HOME")?;
    let dir = PathBuf::from(home).join(".gemini/antigravity-cli/conversations");
    let path = dir.join(format!("{session}.db"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let copy = || -> rusqlite::Result<()> {
        let mut db = rusqlite::Connection::open(&path)?;
        db.execute("ATTACH DATABASE ?1 AS src", [file.to_string_lossy()])?;
        let tables: Vec<(String, String)> = db
            .prepare("SELECT name, sql FROM src.sqlite_master WHERE type = 'table'")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let tx = db.transaction()?;
        for (name, sql) in tables {
            let columns = sql.find('(').map_or("", |at| &sql[at..]);
            tx.execute_batch(&format!("CREATE TABLE IF NOT EXISTS main.\"{name}\" {columns}"))?;
            tx.execute(&format!("INSERT INTO main.\"{name}\" SELECT * FROM src.\"{name}\""), [])?;
        }
        tx.commit()
    };
    copy().map_err(|e| format!("{}: {e}", path.display()))
}
