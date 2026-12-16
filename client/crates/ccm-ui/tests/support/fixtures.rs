//! The one fixture root, `ccm-core/tests/fixtures/`, laid out the way the CLIs keep their sessions, and the 2,000-turn
//! session generator, the one fixture built at test time.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::Value;

/// What the backend's clock reads at the start: 2026-12-07T00:00:00Z, after every fixture's newest line.
pub const NOW_MS: i64 = 1_796_601_600_000;

pub const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../ccm-core/tests/fixtures");

/// Each laid-out session's id by its fixture's name (`claude-edit-diff`, `lineage-family/fork-a`, `agy-tool-cards`).
pub type Ids = BTreeMap<String, String>;

/// A parsed store `.jsonl` session ready to stamp into any destination root without re-parsing JSON.
struct SessionTemplate {
    name: String,
    id: String,
    orig_cwd: String,
    newest_ms: Option<i64>,
    raw_text: String,
    companion: Option<PathBuf>,
}

/// An Agy `.db` fixture ready to copy into `<dir>/agy-home/...`.
struct DbTemplate {
    name: String,
    id: String,
    src: PathBuf,
}

struct StoreTemplates {
    sessions: Vec<SessionTemplate>,
    dbs: Vec<DbTemplate>,
}

fn store_templates() -> &'static StoreTemplates {
    static TEMPLATES: OnceLock<StoreTemplates> = OnceLock::new();
    TEMPLATES.get_or_init(|| {
        let store = Path::new(FIXTURES).join("store");
        let manifest = std::fs::read_to_string(store.join("MANIFEST.txt")).unwrap_or_else(|e| panic!("MANIFEST.txt: {e}"));
        let mut sessions = Vec::new();
        let mut dbs = Vec::new();
        for path in sorted(&store) {
            let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
            match path.extension().and_then(|e| e.to_str()) {
                Some("jsonl") => {
                    let companion = store.join(&name);
                    sessions.push(parse_session_template(name, &path, companion.is_dir().then_some(companion)));
                }
                Some("db") => {
                    let line = manifest.lines().find(|l| l.starts_with(&format!("{name}.db\t")));
                    let id = line.and_then(|l| l.split("conversation ").nth(1)).and_then(|r| r.get(..36));
                    let id = id.unwrap_or_else(|| panic!("MANIFEST.txt names no conversation for {name}.db")).to_owned();
                    dbs.push(DbTemplate { name, id, src: path });
                }
                None if path.is_dir() && !store.join(format!("{name}.jsonl")).is_file() => {
                    for file in sorted(&path).into_iter().filter(|f| f.extension().is_some_and(|e| e == "jsonl")) {
                        let member = file.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
                        sessions.push(parse_session_template(format!("{name}/{member}"), &file, None));
                    }
                }
                _ => {}
            }
        }
        StoreTemplates { sessions, dbs }
    })
}

fn parse_session_template(name: String, file: &Path, companion: Option<PathBuf>) -> SessionTemplate {
    let raw_text = std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let lines: Vec<Value> = raw_text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let head = lines.iter().find(|v| v["sessionId"].is_string() && v["cwd"].is_string());
    let Some(head) = head else { panic!("{}: no line names its session and cwd", file.display()) };
    let id = head["sessionId"].as_str().unwrap_or_default().to_owned();
    let orig_cwd = head["cwd"].as_str().unwrap_or_default().to_owned();
    let newest_ms = lines.iter().filter_map(|v| epoch_ms(v["timestamp"].as_str()?)).max();
    if let Some(ms) = newest_ms.filter(|&ms| ms >= NOW_MS) {
        panic!(
            "{}: its newest line ({}) is not before the backend's clock NOW_MS ({}), so it outranks a turn a test lands \
             now: shift the capture's timestamps into the other captures' window (as MANIFEST.txt says of shapes/mermaid)",
            file.display(),
            iso(ms),
            iso(NOW_MS)
        );
    }
    SessionTemplate { name, id, orig_cwd, newest_ms, raw_text, companion }
}

pub(super) fn write_session(id: &str, orig_cwd: &str, newest_ms: Option<i64>, raw_text: &str, dir: &Path) -> PathBuf {
    let dir_s = dir.display().to_string();
    let text = raw_text.replace("\"cwd\":\"/work", &format!("\"cwd\":\"{dir_s}/work"));
    let cwd = orig_cwd.strip_prefix("/work").map_or_else(|| orig_cwd.to_owned(), |rest| format!("{dir_s}/work{rest}"));
    if cwd.starts_with(&dir_s) {
        std::fs::create_dir_all(&cwd).unwrap_or_else(|e| panic!("{cwd}: {e}"));
    }
    let at = dir.join("claude/projects").join(project_dir(&cwd)).join(format!("{id}.jsonl"));
    if let Some(parent) = at.parent() {
        std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("{}: {e}", parent.display()));
    }
    std::fs::write(&at, text.as_bytes()).unwrap_or_else(|e| panic!("{}: {e}", at.display()));
    if let Some(ms) = newest_ms {
        let opened = std::fs::File::options().write(true).open(&at);
        let dated = opened.and_then(|f| f.set_modified(UNIX_EPOCH + Duration::from_millis(ms.unsigned_abs())));
        dated.unwrap_or_else(|e| panic!("{}: {e}", at.display()));
    }
    at
}

/// Lays every store fixture out under `dir`: `claude/projects/` as it is; each `store/<name>.jsonl` at
/// `claude/projects/<cwd>/<sessionId>.jsonl` with `store/<name>/` as its companion folder (`subagents/`); each file
/// of a `store/<family>/` with no such session as a session of its own; each `store/<name>.db` as agy's
/// `conversations/<id>.db`, its id from `MANIFEST.txt`. A Claude session's scrubbed `/work…` folder becomes
/// `<dir>/work…`, made on disk, so a host resumes it in a folder that exists. Every session file is dated by its
/// newest line, so nothing reads as just written.
pub fn lay_out(dir: &Path) -> Ids {
    let fixtures = Path::new(FIXTURES);
    copy_tree(&fixtures.join("claude"), &dir.join("claude"));
    let templates = store_templates();
    let mut ids = Ids::new();
    for tpl in &templates.sessions {
        let at = write_session(&tpl.id, &tpl.orig_cwd, tpl.newest_ms, &tpl.raw_text, dir);
        if let Some(companion) = &tpl.companion {
            copy_tree(companion, &at.with_extension(""));
        }
        ids.insert(tpl.name.clone(), tpl.id.clone());
    }
    for db in &templates.dbs {
        let to = dir.join("agy-home/.gemini/antigravity-cli/conversations").join(format!("{}.db", db.id));
        copy(&db.src, &to);
        ids.insert(db.name.clone(), db.id.clone());
    }
    ids
}

/// crates/core's sanitized Codex roots, one per flow (`testdata/codex/<flow>/`).
const CODEX_FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../crates/core/testdata/codex");

/// The Codex sessions a picture or test lays out beside the shared ones, by the name `Ids` gives each.
pub const CODEX_SESSIONS: [(&str, &str, &str); 5] = [
    ("codex-commands", "commands", "01a24c05-d534-7320-9a90-502c272b95e4"),
    ("codex-mixed", "mixed", "01a24b03-9630-7562-9a54-1889928564ad"),
    ("codex-parent", "fork", "01a24d62-881b-7c73-9b4a-04823550e761"),
    ("codex-fork", "fork", "01a24d62-e411-7652-b8d5-f70025787fed"),
    ("codex-spawn", "spawn", "01a24d63-5351-7683-ad12-4da816810fc5"),
];

/// Lays the Codex fixtures out as `<dir>/codex` (`CODEX_HOME`): each flow's rollouts under `sessions/`, dated by their
/// newest line, and their thread names in one `session_index.jsonl`.
pub fn lay_out_codex(dir: &Path, ids: &mut Ids) {
    let home = dir.join("codex");
    let mut names = String::new();
    let flows: std::collections::BTreeSet<&str> = CODEX_SESSIONS.iter().map(|(_, flow, _)| *flow).collect();
    for flow in flows {
        let from = Path::new(CODEX_FIXTURES).join(flow);
        copy_tree(&from.join("sessions"), &home.join("sessions"));
        names.push_str(&std::fs::read_to_string(from.join("session_index.jsonl")).unwrap_or_default());
    }
    std::fs::write(home.join("session_index.jsonl"), names).unwrap_or_else(|e| panic!("{}: {e}", home.display()));
    date_rollouts(&home.join("sessions"));
    ids.extend(CODEX_SESSIONS.iter().map(|(name, _, id)| ((*name).to_owned(), (*id).to_owned())));
}

/// Dates every rollout under `dir` by its newest line, as Codex left it.
fn date_rollouts(dir: &Path) {
    for path in sorted(dir) {
        if path.is_dir() {
            date_rollouts(&path);
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let newest =
            text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|v| epoch_ms(v["timestamp"].as_str()?)).max();
        if let Some(ms) = newest {
            let opened = std::fs::File::options().write(true).open(&path);
            opened
                .and_then(|f| f.set_modified(UNIX_EPOCH + Duration::from_millis(ms.unsigned_abs())))
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        }
    }
}

/// A message the transcript shows of a Claude fixture session, as a bookmark or a find hit names it: each typed prompt,
/// and each reply by the first assistant line after its prompt (the turn's uuid) with the reply's text.
#[derive(Clone)]
pub struct Message {
    pub uuid: String,
    pub user: bool,
    pub text: String,
}

/// Fixture `name`'s messages (`store/<name>.jsonl`), in file order.
pub fn messages(name: &str) -> Vec<Message> {
    static CACHE: OnceLock<Mutex<BTreeMap<String, Vec<Message>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Some(hit) = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(name) {
        return hit.clone();
    }
    let file = Path::new(FIXTURES).join("store").join(format!("{name}.jsonl"));
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let mut out: Vec<Message> = Vec::new();
    for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        let Some(uuid) = v["uuid"].as_str() else { continue };
        match v["type"].as_str() {
            Some("user") if v["message"]["content"].is_string() && v["isMeta"] != true => {
                let text = v["message"]["content"].as_str().unwrap_or_default().to_owned();
                out.push(Message { uuid: uuid.to_owned(), user: true, text });
            }
            Some("assistant") => {
                let said: String = v["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect();
                match out.last_mut() {
                    Some(last) if !last.user => last.text.push_str(&said),
                    _ => out.push(Message { uuid: uuid.to_owned(), user: false, text: said }),
                }
            }
            _ => {}
        }
    }
    cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(name.to_owned(), out.clone());
    out
}

/// Claude Code's project folder name for `cwd`: every character but a letter or digit becomes `-`.
fn project_dir(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// A Claude session of `turns` copies of `claude-edit-diff.jsonl`'s turn (a prompt, Read, Edit twice, a reply),
/// chained one after another under fresh ids and later times, each prompt ending `Step <n>.`, laid out under `dir` as `lay_out` lays out a fixture; its
/// id. Only the long-list cases need a session that size, so it is built here rather than checked in.
pub fn long_session(dir: &Path, turns: u32) -> String {
    if turns == 2_000 {
        static LONG_2000: OnceLock<SessionTemplate> = OnceLock::new();
        let tpl = LONG_2000.get_or_init(|| build_repeated("claude-edit-diff", 2_000, 0xffff_ffff));
        write_session(&tpl.id, &tpl.orig_cwd, tpl.newest_ms, &tpl.raw_text, dir);
        return tpl.id.clone();
    }
    repeated(dir, "claude-edit-diff", turns, 0xffff_ffff)
}

/// `long_session` over store fixture `template`'s turns, `copies` times, as session number `session`.
pub fn repeated(dir: &Path, template: &str, copies: u32, session: u32) -> String {
    let tpl = build_repeated(template, copies, session);
    write_session(&tpl.id, &tpl.orig_cwd, tpl.newest_ms, &tpl.raw_text, dir);
    tpl.id
}

enum LinePart {
    Lit(String),
    Parent,
    Step,
    Ts(i64),
    Id { index: usize, uuid: bool, raw: String },
}

/// Compiles `s` into literal chunks and substitution slots so each of `copies` turns emits with no per-turn JSON parse.
fn compile_line(s: &str, ids: &[String], base_ms: Option<i64>) -> Vec<LinePart> {
    let mut patterns: Vec<(&str, u8, usize)> = Vec::with_capacity(ids.len() + 3);
    patterns.push(("\"__CCM_PARENT__\"", 0, 0));
    patterns.push(("__CCM_STEP__", 1, 0));
    if base_ms.is_some() {
        patterns.push(("__CCM_TS__", 2, 0));
    }
    for (i, id) in ids.iter().enumerate() {
        patterns.push((id.as_str(), 3, i));
    }
    let mut parts = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        let mut best: Option<(usize, usize, u8, usize)> = None;
        for &(pat, kind, idx) in &patterns {
            if let Some(pos) = rest.find(pat) {
                let better = match best {
                    None => true,
                    Some((bpos, blen, _, _)) => pos < bpos || (pos == bpos && pat.len() > blen),
                };
                if better {
                    best = Some((pos, pat.len(), kind, idx));
                }
            }
        }
        let Some((pos, len, kind, idx)) = best else {
            parts.push(LinePart::Lit(rest.to_owned()));
            break;
        };
        if pos > 0 {
            parts.push(LinePart::Lit(rest[..pos].to_owned()));
        }
        match kind {
            0 => parts.push(LinePart::Parent),
            1 => parts.push(LinePart::Step),
            2 => parts.push(LinePart::Ts(base_ms.unwrap_or(0))),
            _ => parts.push(LinePart::Id { index: idx, uuid: ids[idx].len() == 36, raw: ids[idx].clone() }),
        }
        rest = &rest[pos + len..];
    }
    parts
}

fn build_repeated(template_name: &str, copies: u32, session: u32) -> SessionTemplate {
    let file = Path::new(FIXTURES).join(format!("store/{template_name}.jsonl"));
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let template: Vec<Value> =
        text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v["uuid"].is_string()).collect();
    let head = template.iter().find(|v| v["sessionId"].is_string() && v["cwd"].is_string());
    let Some(head) = head else { panic!("{}: no line names its session and cwd", file.display()) };
    let recorded = head["sessionId"].as_str().unwrap_or_default().to_owned();
    let orig_cwd = head["cwd"].as_str().unwrap_or_default().to_owned();
    let times: Vec<i64> = template.iter().filter_map(|v| epoch_ms(v["timestamp"].as_str()?)).collect();
    let (first, last) = (times.iter().min().copied().unwrap_or(0), times.iter().max().copied().unwrap_or(0));
    let span = last - first + 1_000;
    let mut ids = Vec::new();
    template.iter().for_each(|v| collect_ids(v, &recorded, &mut ids));
    let first_prompt = template.iter().position(|v| v["type"] == "user" && v["message"]["content"].is_string());
    let id = numbered(session, 0);
    let last_uuid = template.last().and_then(|v| v["uuid"].as_str()).map(|u| {
        let idx = ids.iter().position(|x| x == u);
        (u.to_owned(), idx)
    });
    let mut compiled = Vec::with_capacity(template.len());
    let mut approx_turn_len = 0usize;
    for (k, line) in template.iter().enumerate() {
        let mut v = line.clone();
        let base_ms = v["timestamp"].as_str().and_then(epoch_ms);
        if k == 0 {
            v["parentUuid"] = Value::String("__CCM_PARENT__".into());
        }
        if Some(k) == first_prompt
            && let Some(said) = v["message"]["content"].as_str()
        {
            v["message"]["content"] = Value::String(format!("{said} Step __CCM_STEP__."));
        }
        if base_ms.is_some() {
            v["timestamp"] = Value::String("__CCM_TS__".into());
        }
        let s = v.to_string().replace(&recorded, &id);
        approx_turn_len += s.len() + 32;
        compiled.push(compile_line(&s, &ids, base_ms));
    }
    let mut out = String::with_capacity(approx_turn_len * copies as usize);
    let mut prev_parent: Option<String> = None;
    for n in 0..copies {
        for parts in &compiled {
            for part in parts {
                match part {
                    LinePart::Lit(s) => out.push_str(s),
                    LinePart::Parent => match &prev_parent {
                        None => out.push_str("null"),
                        Some(p) => {
                            out.push('"');
                            out.push_str(p);
                            out.push('"');
                        }
                    },
                    LinePart::Step => {
                        let _ = write!(&mut out, "{n}");
                    }
                    LinePart::Ts(base) => {
                        let _ = write_iso(&mut out, *base + i64::from(n) * span);
                    }
                    LinePart::Id { index, uuid: true, .. } => {
                        let _ = write_numbered(&mut out, n, *index);
                    }
                    LinePart::Id { uuid: false, raw, .. } => {
                        out.push_str(raw);
                        out.push('_');
                        let _ = write!(&mut out, "{n}");
                    }
                }
            }
            out.push('\n');
        }
        prev_parent = last_uuid.as_ref().map(|(raw, idx)| match idx {
            Some(i) if raw.len() == 36 => numbered(n, *i),
            Some(_) => format!("{raw}_{n}"),
            None => raw.clone(),
        });
    }
    let newest_ms = (copies > 0).then(|| last + i64::from(copies - 1) * span).filter(|_| !times.is_empty());
    SessionTemplate { name: template_name.to_owned(), id, orig_cwd, newest_ms, raw_text: out, companion: None }
}

fn write_numbered(out: &mut String, turn: u32, i: usize) -> std::fmt::Result {
    write!(out, "{turn:08x}-{i:04x}-4000-8000-{:012x}", u64::from(turn) << 16 | i as u64)
}

fn write_iso(out: &mut String, ms: i64) -> std::fmt::Result {
    let (days, rem) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let (y, m, d) = civil_from_days(days);
    let (h, min, s, milli) = (rem / 3_600_000, rem / 60_000 % 60, rem / 1_000 % 60, rem % 1_000);
    write!(out, "{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}.{milli:03}Z")
}

/// Every uuid and `toolu_`/`msg_`/`req_` id in `v` but the session's own, once each.
fn collect_ids(v: &Value, session: &str, ids: &mut Vec<String>) {
    match v {
        Value::String(s) => {
            let uuid =
                s.len() == 36 && s.char_indices().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() });
            let api = ["toolu_", "msg_", "req_"].iter().any(|p| s.starts_with(p)) && !s.contains(char::is_whitespace);
            if (uuid || api) && s != session && !ids.contains(s) {
                ids.push(s.clone());
            }
        }
        Value::Array(items) => items.iter().for_each(|i| collect_ids(i, session, ids)),
        Value::Object(map) => map.values().for_each(|i| collect_ids(i, session, ids)),
        _ => {}
    }
}

fn numbered(turn: u32, i: usize) -> String {
    format!("{turn:08x}-{i:04x}-4000-8000-{:012x}", u64::from(turn) << 16 | i as u64)
}

/// Milliseconds since the epoch of an RFC 3339 UTC time as Claude Code writes them (`2026-12-06T15:23:01.123Z`).
pub fn epoch_ms(ts: &str) -> Option<i64> {
    let num = |r: std::ops::Range<usize>| ts.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let secs = days_from_civil(y, m, d) * 86_400 + num(11..13)? * 3_600 + num(14..16)? * 60 + num(17..19)?;
    let frac =
        ts.get(19..).filter(|f| f.starts_with('.')).map_or(0, |f| f[1..].chars().take(3).collect::<String>().parse::<i64>().unwrap_or(0));
    Some(secs * 1_000 + frac)
}

pub fn iso(ms: i64) -> String {
    let (days, rem) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let (y, m, d) = civil_from_days(days);
    let (h, min, s, milli) = (rem / 3_600_000, rem / 60_000 % 60, rem / 1_000 % 60, rem % 1_000);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}.{milli:03}Z")
}

/// Howard Hinnant's days-from-civil and its inverse (proleptic Gregorian, day 0 = 1970-01-01).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn sorted(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
    paths.sort();
    paths
}

/// What a laid-out file no line dates is dated: the start of the day the store fixtures were captured, before every
/// dated session's newest line. Left at the copy's own time, it would outrank them from that hour of the day on.
const UNDATED: &str = "2026-12-06T00:00:00.000Z";

fn copy(from: &Path, to: &Path) {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("{}: {e}", parent.display()));
    }
    std::fs::copy(from, to).unwrap_or_else(|e| panic!("{} -> {}: {e}", from.display(), to.display()));
    let ms = epoch_ms(UNDATED).unwrap_or_else(|| panic!("{UNDATED}"));
    let dated =
        std::fs::File::options().write(true).open(to).and_then(|f| f.set_modified(UNIX_EPOCH + Duration::from_millis(ms.unsigned_abs())));
    dated.unwrap_or_else(|e| panic!("{}: {e}", to.display()));
}

/// Where session `id`'s file lies under `root`'s Claude projects.
pub fn session_file(root: &Path, id: &str) -> PathBuf {
    let projects = root.join("claude/projects");
    let dirs = std::fs::read_dir(&projects).unwrap_or_else(|e| panic!("{}: {e}", projects.display()));
    let found = dirs.filter_map(Result::ok).map(|d| d.path().join(format!("{id}.jsonl"))).find(|p| p.is_file());
    found.unwrap_or_else(|| panic!("no file for {id} under {}", projects.display()))
}

/// `lineage-family/fork-a` with the reply its fork was cut after (`noted.`) grown far taller than a window, so its
/// fork-origin divider sits well below the reply's top; the file keeps its date. For `Seed::copy`'s `prepare`.
pub fn tall_fork_origin(root: &Path, ids: &mut Ids) {
    const PARAGRAPH: &str = "This paragraph pads the reply the fork was cut after, so the reply stands far taller than the window.";
    let Some(id) = ids.get("lineage-family/fork-a") else { panic!("no lineage-family/fork-a") };
    let file = session_file(root, id);
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let long = vec![PARAGRAPH; 60].join("\\n\\n");
    let grown = text.replacen("\"text\":\"noted.\"", &format!("\"text\":\"noted.\\n\\n{long}\""), 1);
    assert_ne!(grown, text, "fork-a's reply says `noted.`");
    let dated = std::fs::metadata(&file).and_then(|m| m.modified()).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    std::fs::write(&file, grown).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let redated = std::fs::File::options().write(true).open(&file).and_then(|f| f.set_modified(dated));
    redated.unwrap_or_else(|e| panic!("{}: {e}", file.display()));
}

pub fn copy_tree(from: &Path, to: &Path) {
    for path in sorted(from) {
        let dest = to.join(path.file_name().unwrap_or_default());
        if path.is_dir() { copy_tree(&path, &dest) } else { copy(&path, &dest) }
    }
}

/// Store fixture `name` written under `root` as a new session `id` run in `cwd` (made on disk), its turns shifted so the
/// newest lands at `newest_ms`: a remote machine's session for `fleet`.
pub fn clone_session(name: &str, root: &Path, id: &str, cwd: &Path, newest_ms: i64) {
    let templates = store_templates();
    let Some(tpl) = templates.sessions.iter().find(|t| t.name == name) else { panic!("no store fixture {name}") };
    let shift = newest_ms - tpl.newest_ms.unwrap_or(newest_ms);
    let mut text = String::new();
    for line in tpl.raw_text.lines() {
        let Ok(mut value) = serde_json::from_str::<Value>(line) else { continue };
        if let Some(at) = value["timestamp"].as_str().and_then(epoch_ms) {
            value["timestamp"] = Value::String(iso(at + shift));
        }
        if value["sessionId"].is_string() {
            value["sessionId"] = Value::String(id.to_owned());
        }
        if value["cwd"].is_string() {
            value["cwd"] = Value::String(cwd.display().to_string());
        }
        let _ = writeln!(text, "{value}");
    }
    std::fs::create_dir_all(cwd).unwrap_or_else(|e| panic!("{}: {e}", cwd.display()));
    let at = root.join("claude/projects").join(project_dir(&cwd.display().to_string())).join(format!("{id}.jsonl"));
    std::fs::create_dir_all(at.parent().unwrap_or(root)).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&at, text).unwrap_or_else(|e| panic!("{}: {e}", at.display()));
    let opened = std::fs::File::options().write(true).open(&at);
    opened.and_then(|f| f.set_modified(UNIX_EPOCH + Duration::from_millis(newest_ms.unsigned_abs()))).unwrap_or_else(|e| panic!("{e}"));
}
