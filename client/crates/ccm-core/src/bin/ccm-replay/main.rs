//! `ccm-replay`: plays one recorded CLI trace (`tests/fixtures/claude-wire/*.jsonl`, `agy-wire/*.jsonl` or
//! `codex-wire/*.jsonl`) as the CLI that recorded it, for the fault, race and card states a real CLI cannot be made to
//! produce on demand. The test names the trace; nothing here reads a prompt's text.
//!
//!   ccm-replay TRACE [FLAG]... [CLI ARGS]...
//!
//! Without `--strict`, each recorded stdin line waits for a live line with the same protocol key (Claude: `type` and a
//! request's `subtype`; agy and Codex: the JSON-RPC method) and binds the recorded request ids, uuids and session ids
//! (Codex's thread ids and `clientUserMessageId`s) to the live ones; each recorded output line is written with the live
//! ids. A recorded request answered before any other output (`initialize`, a setting) is answered as soon as it
//! arrives, even one the trace holds for later. When the client sends a turn input (Claude `user`, agy
//! `session/prompt`, Codex `turn/start`) that a later step expects, the steps before that one are skipped: the client
//! never sent what they wait for. A live request the trace does not expect gets an empty success, during the trace and
//! after it, until stdin closes. An agy or Codex trace plays one process, its first unless `--proc` names another. The
//! first argument that is not a flag below starts the CLI's own arguments.
//!
//!   --strict REPORT       play the trace as a contract (`contract.rs`): every live line is the next recorded input,
//!                           payload and order, ids bound one to one; a malformed, unexpected, early or out-of-order
//!                           line, or stdin closing before the trace's inputs are all read, is a violation, written to
//!                           REPORT (`violation: …`) with exit status 3, as is a line that is not UTF-8. REPORT gets
//!                           `kept`, the last thing before exit status 0, once the trace is played to its end and
//!                           stdin then closes with nothing more read; `exit N on purpose` for an exit act and
//!                           `error: …` (status 2) when the replay cannot go on or REPORT cannot be written. SIGTERM
//!                           is ignored, so a host closing stdin and then terminating never cuts the verdict short
//!   --proc NAME           agy or Codex: play the process the trace records as NAME (`b`, a resume)
//!   --hold-before MATCH   wait before the output line containing MATCH until a byte is written to the FIFO named by
//!   --release FIFO          the `--release` after it: a writer's non-blocking open fails (ENXIO) until the replay is
//!                           at the hold. One FIFO per hold; closing stdin at a hold ends the replay
//!   --append FILE         Claude: append FILE's lines (live ids in place) to the session file under $CLAUDE_CONFIG_DIR;
//!                           agy: copy the rows of the SQLite database FILE into the session's conversation database
//!                           under $HOME, as agy writes its steps there; Codex: append FILE's lines (live ids in
//!                           place) to the thread's rollout under $CODEX_HOME/sessions
//!   --archive             Codex: move the thread's rollout into $CODEX_HOME/archived_sessions, as `thread/archive` does
//!   --index FILE          Codex: append FILE's lines (live ids in place) to $CODEX_HOME/session_index.jsonl, as
//!                           `thread/name/set` does
//!   --exit-code N         exit with N, or raise SIGNAL (KILL or TERM), at the trace's end or where `--before` or
//!   --signal SIGNAL         `--after` says
//!   --before MATCH, --after MATCH  where the flag before it acts: around the output line containing MATCH (an act
//!                           given neither acts at the trace's end)
//!   --log FILE            append every stdin line to FILE as it is read, before the replay acts on it

mod acts;
mod contract;

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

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
    Index(PathBuf),
    Archive,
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
    strict: Option<PathBuf>,
    proc: Option<String>,
    cli_args: Vec<String>,
}

/// Recorded ids to live ones: a response's id structurally, uuids and session ids as text; and the thread the
/// client last asked Codex to archive.
struct Live {
    wire: Wire,
    session: Option<String>,
    responses: HashMap<String, Value>,
    text: Vec<(String, String)>,
    archived: Option<String>,
}

/// The replay waits at a hold, and stdin has closed: whichever sets its flag second ends the process.
static HOLDING: AtomicBool = AtomicBool::new(false);
static STDIN_CLOSED: AtomicBool = AtomicBool::new(false);

fn main() {
    if let Err(why) = run() {
        contract::note(&format!("error: {why}"));
        eprintln!("ccm-replay: {why}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), String> {
    let mut plan = parse(std::env::args().skip(1).collect())?;
    let text = std::fs::read_to_string(&plan.trace).map_err(|e| format!("{}: {e}", plan.trace.display()))?;
    let (wire, steps, recorded) = load(&text, plan.proc.as_deref())?;
    // agy and Codex name their own session, so the recorded id is the live one (a resumed Codex thread's is bound as the
    // client names it); Claude is started on an id of the client's.
    let recorded_claude = recorded.clone().filter(|_| wire == Wire::Claude);
    let (session, text) = match wire {
        Wire::Claude => {
            let session = session_arg(&plan.cli_args);
            (session.clone(), recorded.zip(session).into_iter().collect())
        }
        Wire::Agy | Wire::Codex => (recorded, Vec::new()),
    };
    let mut live = Live { wire, session, responses: HashMap::new(), text, archived: None };
    let mut log = match &plan.log {
        Some(path) => Some(open_log(path)?),
        None => None,
    };
    contract::start(plan.strict.clone());
    if contract::strict() {
        // A strict replay hears its end from stdin: the SIGTERM a host sends right after closing it must not cut the
        // verdict short, and the host's SIGKILL after its grace still ends a replay that hangs.
        // SAFETY: setting a signal's disposition to ignore touches no memory.
        unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
    }
    let (tx, lines) = mpsc::channel();
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut raw = Vec::new();
        loop {
            raw.clear();
            match stdin.read_until(b'\n', &mut raw) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) if contract::strict() => contract::violation(&format!("stdin: {e}")),
                Err(_) => break,
            }
            let n = contract::read();
            if raw.ends_with(b"\n") {
                raw.pop();
                if raw.ends_with(b"\r") {
                    raw.pop();
                }
            }
            if let Some(log) = log.as_mut()
                && let Err(e) = log_line(log, &raw)
            {
                eprintln!("ccm-replay: --log: {e}");
            }
            let line = match String::from_utf8(raw.clone()) {
                Ok(line) => line,
                Err(_) if contract::strict() => contract::violation(&format!("line {n} is not UTF-8")),
                Err(_) => continue,
            };
            if tx.send(line).is_err() {
                break;
            }
        }
        STDIN_CLOSED.store(true, Ordering::SeqCst);
        if HOLDING.load(Ordering::SeqCst) {
            contract::closed_at_hold();
        }
    });
    if contract::strict() {
        let mut binds = contract::Binds::default();
        if let (Some(recorded), Some(given)) = (&recorded_claude, &live.session) {
            binds.given(recorded, given);
        }
        return strict(&mut plan, &steps, &mut live, binds, &lines);
    }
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

/// `--strict`: the steps in order, each recorded input matched by the next live line (`contract.rs`) and each output
/// played once the inputs before it were read; then stdin must close cleanly with nothing more read before `kept`.
///
/// Unlike the loose replay, no answer is played ahead of a client line recorded before it (`immediate`): every
/// converted host writes its lines in the order the recipes recorded them, so the trace's interleaving is the
/// contract, and a host that waited on an answer the recording shows after its next line would deadlock here rather
/// than pass.
fn strict(
    plan: &mut Plan,
    steps: &[Step],
    live: &mut Live,
    mut binds: contract::Binds,
    lines: &mpsc::Receiver<String>,
) -> Result<(), String> {
    let wire = live.wire;
    let mut read = 0;
    for (i, step) in steps.iter().enumerate() {
        if !step.input {
            play(plan, live, &step.raw)?;
            continue;
        }
        let Ok(line) = lines.recv() else {
            let left = steps[i..].iter().filter(|s| s.input).count();
            contract::violation(&format!("stdin closed with {left} recorded inputs unread, the next {}", step.key));
        };
        read += 1;
        let got =
            serde_json::from_str::<Value>(&line).unwrap_or_else(|e| contract::violation(&format!("line {read} is not JSON ({e}): {line}")));
        if let Err(why) = binds.take(wire, &step.v, &got) {
            let later = steps[i + 1..].iter().position(|s| s.input && binds.fits(wire, &s.v, &got));
            contract::violation(&match later {
                Some(n) => {
                    format!("line {read} is the recorded input {} inputs on ({}), skipping {}: {line}", n + 1, wire.key(&got), step.key)
                }
                None => format!("line {read} is not the recorded {} ({why}): {line}", step.key),
            });
        }
        live.bind(&step.v, &got);
    }
    if let Some((at, _)) = plan.holds.front() {
        contract::violation(&format!("the hold before {at} was never reached"));
    }
    act(&mut plan.acts, |a| matches!(a, At::End), live)?;
    if let Ok(line) = lines.recv() {
        contract::violation(&format!("line {} comes after the trace's end: {line}", read + 1));
    }
    contract::note("kept");
    Ok(())
}

/// Writes one recorded output line with the live ids, after the holds and acts placed before it and before the acts
/// placed after it; the line written.
fn play(plan: &mut Plan, live: &Live, raw: &str) -> Result<String, String> {
    if plan.holds.front().is_some_and(|(m, _)| raw.contains(m.as_str()))
        && let Some((_, Some(fifo))) = plan.holds.pop_front()
    {
        hold(&fifo)?;
    }
    act(&mut plan.acts, |a| matches!(a, At::Before(m) if raw.contains(m.as_str())), live)?;
    let line = live.rewrite(raw);
    emit(&line)?;
    act(&mut plan.acts, |a| matches!(a, At::After(m) if raw.contains(m.as_str())), live)?;
    Ok(line)
}

fn parse(args: Vec<String>) -> Result<Plan, String> {
    let mut args = args.into_iter();
    let mut plan = Plan { trace: args.next().ok_or("usage: ccm-replay TRACE [FLAG]... [CLI ARGS]...")?.into(), ..Plan::default() };
    let mut args = args.peekable();
    while let Some(flag) = args.next_if(|a| FLAGS.contains(&a.as_str()) || a == "--archive") {
        if flag == "--archive" {
            plan.acts.push((Act::Archive, At::End));
            continue;
        }
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--hold-before" => plan.holds.push_back((value, None)),
            "--release" => match plan.holds.back_mut() {
                Some((_, fifo @ None)) => *fifo = Some(value.into()),
                _ => return Err("each --release follows its own --hold-before".into()),
            },
            "--append" => plan.acts.push((Act::Append(value.into()), At::End)),
            "--index" => plan.acts.push((Act::Index(value.into()), At::End)),
            "--exit-code" => plan.acts.push((Act::Exit(value.parse().map_err(|_| format!("--exit-code {value}"))?), At::End)),
            "--signal" => plan.acts.push((Act::Signal(signal(&value)?), At::End)),
            "--log" => plan.log = Some(value.into()),
            "--strict" => plan.strict = Some(value.into()),
            "--proc" => plan.proc = Some(value),
            place => {
                let Some((_, at)) = plan.acts.last_mut() else {
                    return Err(format!("{place} follows no --append, --index, --archive, --exit-code or --signal"));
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

const FLAGS: [&str; 11] =
    ["--hold-before", "--release", "--append", "--index", "--exit-code", "--signal", "--before", "--after", "--log", "--strict", "--proc"];

fn open_log(path: &Path) -> Result<std::fs::File, String> {
    std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// One write per line: replays of several sessions append to one log, where a line written in parts takes in another's.
fn log_line(log: &mut std::fs::File, line: &[u8]) -> std::io::Result<()> {
    log.write_all(&[line, b"\n"].concat())
}

fn signal(name: &str) -> Result<i32, String> {
    match name.trim_start_matches("SIG") {
        "KILL" => Ok(libc::SIGKILL),
        "TERM" => Ok(libc::SIGTERM),
        other => Err(format!("--signal {other}: KILL or TERM")),
    }
}

/// The trace's wire, the steps of process `proc` (agy and Codex; the first recorded when `None`) in order, and the
/// session id a Claude recording was started on, agy's `session/new` answered with or the Codex thread the process
/// opened or first named.
fn load(text: &str, proc: Option<&str>) -> Result<(Wire, Vec<Step>, Option<String>), String> {
    let lines: Vec<Value> = text.lines().filter(|l| !l.trim().is_empty()).map(parsed).collect::<Result<_, _>>()?;
    let rpc = lines.first().is_some_and(|v| v.get("dir").is_some());
    if rpc {
        rows_hold(&lines)?;
    }
    let agy = match (rpc, proc) {
        (true, Some(name)) if lines.iter().any(|v| v["proc"] == name) => Some(Value::from(name)),
        (_, Some(name)) => return Err(format!("--proc {name}: the trace records no process {name}")),
        (first, None) => first.then(|| lines[0]["proc"].clone()),
    };
    let wire = match lines.first() {
        Some(v) if v.get("msg").is_some_and(|m| m.get("jsonrpc").is_none()) => Wire::Codex,
        Some(v) if v.get("msg").is_some() => Wire::Agy,
        _ => Wire::Claude,
    };
    let step = |input: bool, raw: String| parsed(&raw).map(|v| Step { input, key: wire.key(&v), raw, v });
    let steps: Vec<_> = match &agy {
        Some(proc) => {
            lines.iter().filter(|v| &v["proc"] == proc && v["dir"] != "ui").map(|v| step(v["dir"] == "out", v["msg"].to_string())).collect()
        }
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
        Wire::Codex => {
            let at = |p: &str| steps.iter().find_map(|s| s.v.pointer(p).and_then(Value::as_str).map(str::to_owned));
            at("/result/thread/id").or_else(|| at("/params/threadId"))
        }
    };
    Ok((wire, steps, session))
}

/// Each row of an agy or Codex trace is a line the client wrote (`out`) or read (`in`) with its process and the line
/// (`msg`), or a user's input beside them (`ui`), which plays nothing.
fn rows_hold(rows: &[Value]) -> Result<(), String> {
    for (n, row) in rows.iter().enumerate().map(|(n, r)| (n + 1, r)) {
        match row["dir"].as_str() {
            Some("ui") => {}
            Some("in" | "out") if !row["msg"].is_object() => return Err(format!("trace row {n}: an `in` or `out` row without its msg")),
            Some("in" | "out") if !row["proc"].is_string() => return Err(format!("trace row {n}: no proc")),
            Some("in" | "out") => {}
            other => return Err(format!("trace row {n}: dir {other:?} is none of out, in or ui")),
        }
    }
    Ok(())
}

fn session_arg(args: &[String]) -> Option<String> {
    args.iter().position(|a| a == "--session-id" || a == "--resume").and_then(|i| args.get(i + 1)).cloned()
}

fn parsed(line: &str) -> Result<Value, String> {
    serde_json::from_str(line).map_err(|e| format!("{e}: {line}"))
}

impl Live {
    fn bind(&mut self, rec: &Value, live: &Value) {
        if live["method"] == "thread/archive" {
            self.archived = live.pointer("/params/threadId").and_then(Value::as_str).map(str::to_owned);
        }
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
        contract::closed_at_hold();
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
            Act::Append(file) => acts::append(&file, live)?,
            Act::Index(file) => acts::index(&file, live)?,
            Act::Archive => acts::archive(live)?,
            Act::Exit(code) => {
                contract::note(&format!("exit {code} on purpose"));
                eprintln!("ccm-replay: exiting {code} on purpose");
                std::process::exit(code);
            }
            Act::Signal(sig) => {
                contract::note(&format!("signal {sig} on purpose"));
                eprintln!("ccm-replay: raising signal {sig} on purpose");
                // SAFETY: resetting a disposition and raising only deliver a signal to this process.
                unsafe {
                    libc::signal(sig, libc::SIG_DFL);
                    libc::raise(sig);
                }
            }
        }
    }
    Ok(())
}
