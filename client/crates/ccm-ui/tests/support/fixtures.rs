//! The one fixture root, `ccm-core/tests/fixtures/`, laid out the way the CLIs keep their sessions, and the 2,000-turn
//! session generator, the one fixture built at test time.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::Value;

pub const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../ccm-core/tests/fixtures");

/// Each laid-out session's id by its fixture's name (`claude-edit-diff`, `lineage-family/fork-a`, `agy-tool-cards`).
pub type Ids = BTreeMap<String, String>;

/// Lays every store fixture out under `dir`: `claude/projects/` as it is; each `store/<name>.jsonl` at
/// `claude/projects/<cwd>/<sessionId>.jsonl` with `store/<name>/` as its companion folder (`subagents/`); each file
/// of a `store/<family>/` with no such session as a session of its own; each `store/<name>.db` as agy's
/// `conversations/<id>.db`, its id from `MANIFEST.txt`. Every session file is dated by its newest line, so nothing
/// reads as just written.
pub fn lay_out(dir: &Path) -> Ids {
    let (fixtures, claude) = (Path::new(FIXTURES), dir.join("claude"));
    copy_tree(&fixtures.join("claude"), &claude);
    let store = fixtures.join("store");
    let manifest = std::fs::read_to_string(store.join("MANIFEST.txt")).unwrap_or_else(|e| panic!("MANIFEST.txt: {e}"));
    let mut ids = Ids::new();
    for path in sorted(&store) {
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
        match path.extension().and_then(|e| e.to_str()) {
            Some("jsonl") => {
                let (id, at) = session(&path, &claude);
                let companion = store.join(&name);
                if companion.is_dir() {
                    copy_tree(&companion, &at.with_extension(""));
                }
                ids.insert(name, id);
            }
            Some("db") => {
                let line = manifest.lines().find(|l| l.starts_with(&format!("{name}.db\t")));
                let id = line.and_then(|l| l.split("conversation ").nth(1)).and_then(|r| r.get(..36));
                let id = id.unwrap_or_else(|| panic!("MANIFEST.txt names no conversation for {name}.db")).to_owned();
                let to = dir.join("agy-home/.gemini/antigravity-cli/conversations").join(format!("{id}.db"));
                copy(&path, &to);
                ids.insert(name, id);
            }
            None if path.is_dir() && !store.join(format!("{name}.jsonl")).is_file() => {
                for file in sorted(&path).into_iter().filter(|f| f.extension().is_some_and(|e| e == "jsonl")) {
                    let member = file.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
                    ids.insert(format!("{name}/{member}"), session(&file, &claude).0);
                }
            }
            _ => {}
        }
    }
    ids
}

/// Copies one session file to `projects/<cwd>/<sessionId>.jsonl` under `claude`, dated by its newest line: its id
/// and where it went.
fn session(file: &Path, claude: &Path) -> (String, PathBuf) {
    let text = std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let lines: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let head = lines.iter().find(|v| v["sessionId"].is_string() && v["cwd"].is_string());
    let Some(head) = head else { panic!("{}: no line names its session and cwd", file.display()) };
    let (id, cwd) = (head["sessionId"].as_str().unwrap_or_default(), head["cwd"].as_str().unwrap_or_default());
    let at = claude.join("projects").join(project_dir(cwd)).join(format!("{id}.jsonl"));
    copy(file, &at);
    let newest = lines.iter().filter_map(|v| epoch_ms(v["timestamp"].as_str()?)).max();
    if let Some(ms) = newest {
        let opened = std::fs::File::options().write(true).open(&at);
        let dated = opened.and_then(|f| f.set_modified(UNIX_EPOCH + Duration::from_millis(ms.unsigned_abs())));
        dated.unwrap_or_else(|e| panic!("{}: {e}", at.display()));
    }
    (id.to_owned(), at)
}

/// Claude Code's project folder name for `cwd`: every character but a letter or digit becomes `-`.
fn project_dir(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// A Claude session of `turns` copies of `claude-edit-diff.jsonl`'s turn (a prompt, Read, Edit twice, a reply),
/// chained one after another under fresh ids and later times, at `claude/projects/-work/<id>.jsonl` under `dir`; its
/// id. Only the long-list cases need a session that size, so it is built here rather than checked in.
pub fn long_session(dir: &Path, turns: u32) -> String {
    let file = Path::new(FIXTURES).join("store/claude-edit-diff.jsonl");
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let template: Vec<Value> =
        text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v["uuid"].is_string()).collect();
    let recorded = template.iter().find_map(|v| v["sessionId"].as_str()).unwrap_or_default().to_owned();
    let times: Vec<i64> = template.iter().filter_map(|v| epoch_ms(v["timestamp"].as_str()?)).collect();
    let (first, last) = (times.iter().min().copied().unwrap_or(0), times.iter().max().copied().unwrap_or(0));
    let span = last - first + 1_000;
    let mut ids = Vec::new();
    template.iter().for_each(|v| collect_ids(v, &recorded, &mut ids));
    let id = numbered(0xffff_ffff, 0);
    let (mut out, mut parent) = (String::new(), Value::Null);
    for n in 0..turns {
        for (k, line) in template.iter().enumerate() {
            let mut text = line.to_string().replace(&recorded, &id);
            for (i, old) in ids.iter().enumerate() {
                let new = if old.len() == 36 { numbered(n, i) } else { format!("{old}_{n}") };
                text = text.replace(old.as_str(), &new);
            }
            let mut v: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}"));
            if k == 0 {
                v["parentUuid"] = parent.clone();
            }
            if let Some(ms) = v["timestamp"].as_str().and_then(epoch_ms) {
                v["timestamp"] = Value::String(iso(ms + i64::from(n) * span));
            }
            parent = v["uuid"].clone();
            out.push_str(&v.to_string());
            out.push('\n');
        }
    }
    let at = dir.join("claude/projects/-work").join(format!("{id}.jsonl"));
    std::fs::create_dir_all(dir.join("claude/projects/-work")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&at, out).unwrap_or_else(|e| panic!("{}: {e}", at.display()));
    id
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

fn iso(ms: i64) -> String {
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

fn copy(from: &Path, to: &Path) {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("{}: {e}", parent.display()));
    }
    std::fs::copy(from, to).unwrap_or_else(|e| panic!("{} -> {}: {e}", from.display(), to.display()));
}

pub fn copy_tree(from: &Path, to: &Path) {
    for path in sorted(from) {
        let dest = to.join(path.file_name().unwrap_or_default());
        if path.is_dir() { copy_tree(&path, &dest) } else { copy(&path, &dest) }
    }
}
