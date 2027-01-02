pub mod agy;
mod claude;
mod claude_discover;
pub mod codex;
pub mod discover_cache;
pub(crate) mod json_file;
pub mod lineage;
pub mod opencode;
pub(crate) mod par;
pub mod paths;
pub mod recorded;
pub mod session_meta;
pub mod spawn_parents;
pub mod sqlite;
pub(crate) mod turn_find;
pub mod watcher;

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::time::SystemTime;

use anyhow::{anyhow, Result};
use uuid::Uuid;

use crate::session::summary::SessionSummary;
use paths::Roots;

pub use claude::{agent_id, open_agent, open_session, trash_session};
pub use discover_cache::{CacheStats, DiscoverCache};

/// What a render does with the part of a reply its CLI is still writing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Generating {
    /// Drawn as far as written: a reader with no stream of its own sees the reply grow.
    #[default]
    Draw,
    /// Left out until finished: a reader that draws the reply from the stream itself would otherwise draw it twice.
    Leave,
}

/// Which tool wrote a session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Claude,
    Agy,
    Codex,
    OpenCode,
}

impl Provider {
    /// Every provider, in the order lists show them.
    pub const ALL: [Self; 4] = [Self::Claude, Self::Agy, Self::Codex, Self::OpenCode];

    /// Classify a session by its path: Agy's are `<agy>/conversations/<uuid>.db` and the exports under
    /// `<agy>/brain/<uuid>/.system_generated/logs/`, Codex's `rollout-<time>-<uuid>.jsonl`, OpenCode's an
    /// [`opencode::Locator`]. `None` for an empty path: a session with no file yet.
    pub fn try_from_path(path: &Path) -> Option<Self> {
        if path.as_os_str().is_empty() {
            return None;
        }
        if codex::rollout_id(path).is_some() {
            return Some(Self::Codex);
        }
        if opencode::Locator::parse(path).is_some() {
            return Some(Self::OpenCode);
        }
        let agy = agy::SessionFiles::from_db(path).is_some() || paths::agy_db_from_transcript(path).is_some();
        Some(if agy { Self::Agy } else { Self::Claude })
    }

    pub fn from_path(path: &Path) -> Self {
        Self::try_from_path(path).unwrap_or(Self::Claude)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Agy => "agy",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
        }
    }

    /// The provider [`Self::as_str`] calls `name`.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == name)
    }

    /// The CLI's own name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Agy => "Antigravity CLI",
            Self::Codex => "Codex CLI",
            Self::OpenCode => "OpenCode",
        }
    }

    /// What [`Self::parse`] takes, for an error to say: "claude, agy, codex or opencode".
    pub fn one_of() -> String {
        either(Self::ALL.map(|p| p.as_str().to_string()))
    }
}

/// "a, b or c".
fn either<const N: usize>(words: [String; N]) -> String {
    match words.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => words.concat(),
    }
}

/// Whether a session is at `path`: a file, or a row of OpenCode's database.
pub fn exists(path: &Path) -> bool {
    opencode::Locator::parse(path).map_or_else(|| path.is_file(), |session| session.exists())
}

/// Every session under the given roots. Errors on individual entries are
/// swallowed (returned alongside successes).
pub struct Discovery {
    pub sessions: Vec<SessionSummary>,
    pub warnings: Vec<String>,
    /// Every tool called in the discovered sessions, most used first.
    pub tool_counts: Vec<ToolCount>,
}

/// A tool and how many times it was called across the discovered sessions.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ToolCount {
    pub name: String,
    pub count: usize,
}

/// What one provider's discovery found under its root.
#[derive(Default)]
pub(crate) struct Found {
    pub sessions: Vec<SessionSummary>,
    pub warnings: Vec<String>,
    pub tools: HashMap<String, usize>,
}

/// Discover every provider's sessions, most recently changed first, parsing only files `cache` has no entry for.
/// A root that does not exist holds no sessions; a root that can't be read is an error only when no other root could be.
pub fn discover(roots: &Roots, cache: &DiscoverCache) -> Result<Discovery> {
    let found = {
        let mut inner = cache.lock();
        let claude = roots.claude.as_deref().map(|root| claude_discover::discover(root, &mut inner));
        inner.flush();
        let agy = roots.agy.as_deref().map(agy::discover::discover);
        let codex = roots.codex.as_deref().map(codex::discover::discover);
        [claude, agy, codex, roots.opencode.as_ref().map(opencode::discover::discover)]
    };
    let mut sessions = Vec::new();
    let mut warnings = Vec::new();
    let mut tools: HashMap<String, usize> = HashMap::new();
    let mut failures: Vec<anyhow::Error> = Vec::new();
    let mut read = 0usize;
    for found in found.into_iter().flatten() {
        match found {
            Ok(f) => {
                read += 1;
                sessions.extend(f.sessions);
                warnings.extend(f.warnings);
                for (name, n) in f.tools {
                    *tools.entry(name).or_insert(0) += n;
                }
            }
            Err(e) => failures.push(e),
        }
    }
    if read == 0 {
        return Err(match failures.is_empty() {
            true => anyhow!("no session root to read: none of {} could be located", either(Provider::ALL.map(|p| format!("{}'s", p.label())))),
            false => failures.swap_remove(0),
        });
    }
    warnings.extend(failures.iter().map(|e| e.to_string()));
    sessions.sort_by_key(|s| std::cmp::Reverse(s.mtime));

    let mut tool_counts: Vec<ToolCount> = tools.into_iter().map(|(name, count)| ToolCount { name, count }).collect();
    tool_counts.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    Ok(Discovery { sessions, warnings, tool_counts })
}

/// Whether a process outside ccm has a session open, and what it has recorded itself as doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum External {
    /// Open and mid-run.
    Running,
    /// Open and waiting: at its prompt, or on a permission it asked for.
    Parked,
    /// Not open in any process.
    Free,
}

/// A session the activity scan found worth a look, as its files leave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivitySample {
    pub id: String,
    /// The newest conversation turn's time; `None` for a session with none yet.
    pub last_event_at: Option<SystemTime>,
    pub awaiting_input: bool,
    /// `None` where its files can't say: always for Claude Code and Codex, and for an OpenCode session no service runs.
    pub external: Option<External>,
}

/// Cheap activity probe for the sidebar running/unread poll: the sessions that could be doing something. Those are the
/// ones changed within `recent_secs`, the Agy ones a process holds open and the OpenCode ones with a turn open.
pub fn scan_activity(roots: &Roots, recent_secs: u64) -> Vec<ActivitySample> {
    let mut out = Vec::new();
    if let Some(root) = &roots.claude {
        out.extend(claude::scan_activity(root, recent_secs).into_iter().map(|(id, at, awaiting_input)| ActivitySample {
            id: id.to_string(),
            last_event_at: Some(at),
            awaiting_input,
            external: None,
        }));
    }
    if let Some(root) = &roots.agy {
        out.extend(agy::discover::scan_activity(root, recent_secs));
    }
    if let Some(root) = &roots.codex {
        out.extend(codex::discover::scan_activity(root, recent_secs));
    }
    if let Some(home) = &roots.opencode {
        out.extend(opencode::discover::scan_activity(home, recent_secs));
    }
    out
}

/// Order-independent, change-sensitive hash of a set of `(path, stat)`.
/// Used to detect when the session set or any file changed (cheap re-discovery
/// trigger for the shared poller).
pub fn signature_of<K: Ord + std::hash::Hash>(mut entries: Vec<(String, K)>) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    entries.sort();
    let mut h = DefaultHasher::new();
    entries.hash(&mut h);
    h.finish()
}

/// A cheap probe that changes when any session under the roots is added, removed or modified,
/// without parsing one.
pub fn dir_signature(roots: &Roots) -> u64 {
    let parts = (
        roots.claude.as_deref().map(claude::signature),
        roots.agy.as_deref().map(agy::discover::signature),
        roots.codex.as_deref().map(codex::discover::signature),
        roots.opencode.as_ref().map(opencode::discover::signature),
    );
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut h);
    h.finish()
}

/// One message's preview for views that show it without opening the session.
#[derive(Debug, Clone)]
pub struct MessagePreview {
    pub snippet: String,
    pub ts: Option<chrono::DateTime<chrono::Utc>>,
    pub tool: Option<ToolPreview>,
    /// Who wrote what the snippet shows; `None` for a turn that is neither a prompt nor a reply.
    pub role: Option<PreviewRole>,
}

/// Who wrote a previewed message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewRole {
    User,
    Assistant,
}

/// One-line, ~60-char previews of specific messages in one session file, each with its time: for views that
/// show a message without opening its session (the bookmark browser).
pub fn message_previews(path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, MessagePreview> {
    if wanted.is_empty() {
        return HashMap::new();
    }
    match Provider::from_path(path) {
        Provider::Claude => claude::message_previews(path, wanted),
        Provider::Agy => agy::transcript::previews(path, wanted),
        Provider::Codex => codex::transcript::previews(path, wanted),
        Provider::OpenCode => opencode::transcript::previews(path, wanted),
    }
}

pub(crate) fn pick_tool<'a>(calls: &'a [ToolPreview], prefer: Option<&str>) -> Option<&'a ToolPreview> {
    prefer
        .and_then(|want| calls.iter().find(|c| c.name.eq_ignore_ascii_case(want)))
        .or_else(|| calls.first())
}

/// Plain-text form of a tool preview, for consumers that only read `snippet`.
pub(crate) fn tool_line(t: &ToolPreview) -> String {
    format!("{}: {}", t.name, t.summary)
}

pub(crate) fn one_line_truncated(s: &str, max: usize) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max {
        collapsed
    } else {
        let t: String = collapsed.chars().take(max.saturating_sub(1)).collect();
        format!("{t}…")
    }
}

/// A tool call as a result card shows it when there is no text to excerpt. The name
/// stays raw; the UI owns how tool names display.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ToolPreview {
    pub name: String,
    pub summary: String,
}

/// A single matching message from a cross-session search.
#[derive(Debug, Clone, serde::Serialize)]
pub struct MessageHit {
    pub session_id: String,
    pub uuid: Option<Uuid>,
    pub role: String,
    /// Epoch seconds, when the line carried a timestamp.
    pub ts: Option<i64>,
    pub snippet: String,
    /// Occurrences of the query across the message's conversation text
    /// (0 when the hit satisfied a query-less filter).
    pub match_count: usize,
    /// Set when the message has no text to excerpt and is previewed by a tool call instead.
    pub tool: Option<ToolPreview>,
}

/// One candidate file for [`search_messages`], with an optional uuid restriction
/// (the `is:bookmarked` path passes the session's bookmark uuids here so every
/// query shape flows through one engine).
#[derive(Debug, Clone)]
pub struct SearchFile {
    pub path: std::path::PathBuf,
    pub session_id: String,
    pub only_uuids: Option<Vec<Uuid>>,
}

/// Message-level filters. `text` empty = no content requirement (some other
/// filter must narrow instead — callers enforce that).
#[derive(Debug, Clone, Default)]
pub struct MessageFilters {
    pub text: String,
    pub role: Option<String>,
    pub after: Option<i64>,
    pub before: Option<i64>,
    pub tool: Option<String>,
    pub has_link: bool,
    pub limit: usize,
    /// Matches to skip before collecting — the "Load more" continuation.
    /// Stateless by design: a re-scan with the raw-line prefilter is cheap, and
    /// unlike a cursor it cannot go stale when files grow between pages.
    pub skip: usize,
}

pub(crate) struct Hits<'a>(&'a mut dyn FnMut(MessageHit) -> bool);

impl Hits<'_> {
    pub(crate) fn push(&mut self, hit: MessageHit) -> bool {
        (self.0)(hit)
    }
}

/// A page in provider traversal order. A full page can have a continuation.
pub fn search_messages(files: &[SearchFile], f: &MessageFilters) -> (Vec<MessageHit>, bool) {
    let mut skipped = 0;
    let mut out = Vec::new();
    visit_messages(files, f, |hit| {
        if skipped < f.skip {
            skipped += 1;
            return true;
        }
        out.push(hit);
        out.len() < f.limit
    });
    let truncated = out.len() >= f.limit;
    (out, truncated)
}

/// Visit matches until the callback returns false. The collector owns ordering and pagination.
pub fn visit_messages(
    files: &[SearchFile],
    f: &MessageFilters,
    mut visit: impl FnMut(MessageHit) -> bool,
) {
    let query_lower = f.text.to_lowercase();
    let mut hits = Hits(&mut visit);
    for sf in files {
        let more = match (Provider::from_path(&sf.path), &sf.only_uuids) {
            (Provider::Claude, _) => claude::search_file(sf, f, &query_lower, &mut hits),
            (Provider::Agy, Some(only)) => agy::transcript::search_turns(sf, only, f, &query_lower, &mut hits),
            (Provider::Agy, None) => agy::transcript::search_lines(sf, f, &query_lower, &mut hits),
            (Provider::Codex, _) => codex::transcript::search(sf, f, &query_lower, &mut hits),
            (Provider::OpenCode, _) => opencode::transcript::search(sf, f, &query_lower, &mut hits),
        };
        if !more {
            break;
        }
    }
}

/// Discord-style multi-excerpt snippet: a window (~40 chars before / ~70
/// after) around each of the first [`MAX_WINDOWS`] occurrences, overlapping
/// windows merged, non-contiguous ones joined by " … ", whitespace collapsed.
/// Returns the snippet plus the TOTAL occurrence count (the card's ×N badge —
/// it may exceed the excerpts shown). An empty/absent query yields the text's
/// head and count 0. Char-based so multi-byte text can't split a codepoint.
pub(crate) fn snippet_excerpts(text: &str, query_lower: &str) -> (String, usize) {
    const BEFORE: usize = 40;
    const AFTER: usize = 70;
    const MAX_WINDOWS: usize = 3;

    let chars: Vec<char> = text.chars().collect();
    if query_lower.is_empty() {
        let end = 180.min(chars.len());
        let mut out = chars[..end].iter().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        if end < chars.len() {
            out.push('…');
        }
        return (out, 0);
    }

    // Every occurrence, as char offsets (byte offsets would split multi-byte).
    let lower: Vec<char> = text.to_lowercase().chars().collect();
    let needle: Vec<char> = query_lower.chars().collect();
    let mut positions = Vec::new();
    if !needle.is_empty() && lower.len() >= needle.len() {
        let mut i = 0;
        while i + needle.len() <= lower.len() {
            if lower[i..i + needle.len()] == needle[..] {
                positions.push(i);
                i += needle.len(); // non-overlapping, like the find bar
            } else {
                i += 1;
            }
        }
    }
    if positions.is_empty() {
        // Defensive: caller checked containment, but lowercasing can shift
        // char counts in exotic scripts — fall back to the text's head.
        let (head, _) = snippet_excerpts(text, "");
        return (head, 0);
    }

    // Windows around the first MAX_WINDOWS occurrences, merged when they touch.
    let mut windows: Vec<(usize, usize)> = Vec::new();
    for &p in positions.iter().take(MAX_WINDOWS) {
        let start = p.saturating_sub(BEFORE);
        let end = (p + needle.len() + AFTER).min(chars.len());
        match windows.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => windows.push((start, end)),
        }
    }

    let mut parts = Vec::new();
    for &(start, end) in &windows {
        parts.push(chars[start..end].iter().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" "));
    }
    let mut out = String::new();
    if windows.first().is_some_and(|w| w.0 > 0) {
        out.push('…');
    }
    out.push_str(&parts.join(" … "));
    if windows.last().is_some_and(|w| w.1 < chars.len()) {
        out.push('…');
    }
    (out, positions.len())
}

#[cfg(test)]
mod tests {
    use super::agy::testkit::{temp_root, Fixture};
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn snippet_excerpts_single_match_windows_and_counts() {
        let text = format!("{} needle {}", "a".repeat(100), "b".repeat(200));
        let (snip, n) = snippet_excerpts(&text, "needle");
        assert_eq!(n, 1);
        assert!(snip.starts_with('…') && snip.ends_with('…'));
        assert!(snip.contains("needle"));
        // window is ~40 before + ~70 after, so nowhere near the full 300 chars
        assert!(snip.chars().count() < 160, "len={}", snip.chars().count());
    }

    #[test]
    fn snippet_excerpts_spread_matches_get_separate_windows() {
        let text = format!(
            "first needle here {} second needle there {} third needle end {} fourth needle tail",
            "x".repeat(300),
            "y".repeat(300),
            "z".repeat(300),
        );
        let (snip, n) = snippet_excerpts(&text, "needle");
        assert_eq!(n, 4, "counts ALL occurrences");
        // …but only the first 3 windows are excerpted
        assert_eq!(snip.matches("needle").count(), 3);
        assert_eq!(snip.matches(" … ").count(), 2, "non-contiguous windows joined by ellipsis: {snip}");
        assert!(snip.contains("first needle") && snip.contains("second needle") && snip.contains("third needle"));
        assert!(!snip.contains("fourth"));
    }

    #[test]
    fn snippet_excerpts_close_matches_merge_into_one_window() {
        let (snip, n) = snippet_excerpts("the needle and the needle again", "needle");
        assert_eq!(n, 2);
        assert!(!snip.contains(" … "), "adjacent windows merge: {snip}");
        assert_eq!(snip, "the needle and the needle again");
    }

    #[test]
    fn snippet_excerpts_case_insensitive_and_multibyte_safe() {
        let (snip, n) = snippet_excerpts("Needle — ünïcödé NEEDLE", "needle");
        assert_eq!(n, 2);
        assert!(snip.contains("Needle") && snip.contains("NEEDLE"));
    }

    #[test]
    fn snippet_excerpts_empty_query_heads_text() {
        let (snip, n) = snippet_excerpts(&"w".repeat(400), "");
        assert_eq!(n, 0);
        assert!(snip.ends_with('…') && snip.chars().count() <= 181);
    }

    #[test]
    fn signature_of_is_order_independent_and_change_sensitive() {
        let a = signature_of(vec![("/p/x.jsonl".into(), 10u64), ("/p/y.jsonl".into(), 20)]);
        let b = signature_of(vec![("/p/y.jsonl".into(), 20u64), ("/p/x.jsonl".into(), 10)]);
        assert_eq!(a, b, "same entries, any order → same signature");

        let c = signature_of(vec![("/p/x.jsonl".into(), 11u64), ("/p/y.jsonl".into(), 20)]);
        assert_ne!(a, c, "a changed mtime → different signature");

        let d = signature_of(vec![("/p/x.jsonl".into(), 10u64)]);
        assert_ne!(a, d, "a removed entry → different signature");
    }

    #[test]
    fn a_path_names_its_provider() {
        let id = "11111111-2222-3333-4444-555555555555";
        let agy = [
            format!("/r/conversations/{id}.db"),
            format!("/r/brain/{id}/.system_generated/logs/transcript_full.jsonl"),
            format!("/r/brain/{id}/.system_generated/logs/transcript.jsonl"),
        ];
        for path in agy {
            assert_eq!(Provider::try_from_path(Path::new(&path)), Some(Provider::Agy), "{path}");
        }
        let claude = format!("/r/projects/-work-app/{id}.jsonl");
        assert_eq!(Provider::try_from_path(Path::new(&claude)), Some(Provider::Claude));
        // A session with no file yet has no path to classify.
        assert_eq!(Provider::try_from_path(Path::new("")), None);
        assert_eq!(Provider::from_path(Path::new("")), Provider::Claude);
        assert_eq!(serde_json::to_string(&Provider::Agy).unwrap(), "\"agy\"");
        assert_eq!(serde_json::from_str::<Provider>("\"claude\"").unwrap(), Provider::Claude);
        assert_eq!((Provider::Claude.as_str(), Provider::Agy.as_str()), ("claude", "agy"));
        let rollout = format!("/r/sessions/2026/12/07/rollout-2026-12-07T03-34-44-{id}.jsonl");
        assert_eq!(Provider::try_from_path(Path::new(&rollout)), Some(Provider::Codex));
        assert_eq!(serde_json::to_string(&Provider::Codex).unwrap(), "\"codex\"");
        // Only a database under `conversations/` is an Agy session; any other names none by itself.
        for other in ["/tmp/copied.db".to_string(), format!("/tmp/{id}.db"), "/r/conversations/notes.db".to_string()] {
            assert_ne!(Provider::try_from_path(Path::new(&other)), Some(Provider::Agy), "{other}");
        }
    }

    #[test]
    fn every_provider_is_listed_under_the_word_it_is_stored_as() {
        // serde's refusal names every variant of the enum, so one `ALL` lacks shows here.
        let refused = serde_json::from_str::<Provider>(r#""none""#).unwrap_err().to_string();
        let variants: Vec<&str> = refused.split('`').skip(3).step_by(2).collect();
        assert_eq!(variants, Provider::ALL.map(Provider::as_str), "add the variant to `Provider::ALL`, in its place: {refused}");
        for p in Provider::ALL {
            assert_eq!(Provider::parse(p.as_str()), Some(p));
            assert_eq!(serde_json::to_value(p).unwrap(), p.as_str());
        }
        assert_eq!((Provider::parse("Codex"), Provider::parse("")), (None, None));
        assert_eq!(Provider::one_of(), "claude, agy, codex or opencode");
        let none = discover(&Roots::default(), &DiscoverCache::in_memory()).err().unwrap().to_string();
        assert_eq!(none, "no session root to read: none of Claude Code's, Antigravity CLI's, Codex CLI's or OpenCode's could be located");
    }

    /// A Claude root with one session that calls `Bash` once, and an Agy root with one that calls
    /// `run_command` twice and `Bash` once.
    fn both(tag: &str) -> (PathBuf, Roots, String, String) {
        let root = temp_root(tag);
        let claude = root.join("claude");
        let proj = claude.join("projects").join("-work-app");
        fs::create_dir_all(&proj).unwrap();
        let claude_id = Uuid::parse_str("00000000-0000-0000-0000-00000000c1a0").unwrap();
        fs::write(
            proj.join(format!("{claude_id}.jsonl")),
            concat!(
                r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000001c1","timestamp":"2026-09-10T05:00:00Z","cwd":"/work/app","message":{"role":"user","content":"find the needle"}}"#, "\n",
                r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000002c1","parentUuid":"00000000-0000-0000-0000-0000000001c1","timestamp":"2026-09-10T05:00:01Z","message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"tool_use","id":"t","name":"Bash","input":{}},{"type":"text","text":"needle found"}]}}"#, "\n",
            ),
        )
        .unwrap();
        let agy = root.join("agy");
        let agy_id = Uuid::parse_str("00000000-0000-0000-0000-000000000a61").unwrap();
        let mut s = Fixture::new(&agy, agy_id, "/work/other");
        s.user("where is the needle")
            .planner("", &[("run_command", serde_json::json!({})), ("run_command", serde_json::json!({})), ("Bash", serde_json::json!({}))])
            .result("a")
            .result("b")
            .result("c")
            .planner("the needle is here", &[]);
        s.write();
        (root, Roots { claude: Some(claude), agy: Some(agy), ..Roots::default() }, claude_id.to_string(), agy_id.to_string())
    }

    #[test]
    fn discovery_lists_both_providers_and_adds_up_their_tools() {
        let (root, roots, claude_id, agy_id) = both("both");
        let disc = discover(&roots, &DiscoverCache::in_memory()).unwrap();
        assert!(disc.warnings.is_empty(), "{:?}", disc.warnings);
        let found: Vec<(&str, Provider, &str)> =
            disc.sessions.iter().map(|s| (s.id.as_str(), s.provider, s.project_label.as_str())).collect();
        // The Agy session was written a moment ago; the Claude one too, a moment earlier.
        assert_eq!(found, vec![(agy_id.as_str(), Provider::Agy, "other"), (claude_id.as_str(), Provider::Claude, "app")]);
        assert_eq!(disc.tool_counts, vec![
            ToolCount { name: "Bash".into(), count: 2 },
            ToolCount { name: "run_command".into(), count: 2 },
        ]);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_missing_root_holds_no_sessions_and_no_root_at_all_is_an_error() {
        let (root, roots, claude_id, agy_id) = both("missing-root");
        let nowhere = root.join("nope");
        let only_claude = discover(&Roots { claude: roots.claude.clone(), agy: Some(nowhere.clone()), ..Roots::default() }, &DiscoverCache::in_memory()).unwrap();
        assert_eq!(only_claude.sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec![claude_id]);
        assert!(only_claude.warnings.is_empty());
        let only_agy = discover(&Roots { claude: Some(nowhere.clone()), agy: roots.agy.clone(), ..Roots::default() }, &DiscoverCache::in_memory()).unwrap();
        assert_eq!(only_agy.sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec![agy_id]);
        // A provider left out is not looked at.
        assert_eq!(discover(&Roots { agy: roots.agy.clone(), ..Roots::default() }, &DiscoverCache::in_memory()).unwrap().sessions.len(), 1);
        assert!(discover(&Roots { claude: Some(nowhere.clone()), agy: Some(nowhere), ..Roots::default() }, &DiscoverCache::in_memory()).unwrap().sessions.is_empty());
        assert!(discover(&Roots::default(), &DiscoverCache::in_memory()).is_err());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_root_that_cannot_be_read_is_an_error_only_when_nothing_else_can() {
        let (root, roots, claude_id, _) = both("unreadable-root");
        // A file where the sessions directory should be: reading it fails, and not as "missing".
        let broken = root.join("broken");
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join("conversations"), "").unwrap();
        let disc = discover(&Roots { claude: roots.claude.clone(), agy: Some(broken.clone()), ..Roots::default() }, &DiscoverCache::in_memory()).unwrap();
        assert_eq!(disc.sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec![claude_id]);
        assert_eq!(disc.warnings.len(), 1, "{:?}", disc.warnings);
        assert!(discover(&Roots { agy: Some(broken), ..Roots::default() }, &DiscoverCache::in_memory()).is_err());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn one_search_covers_both_providers_and_pages_across_them() {
        let (root, roots, claude_id, agy_id) = both("search-both");
        let disc = discover(&roots, &DiscoverCache::in_memory()).unwrap();
        let files: Vec<SearchFile> = [&claude_id, &agy_id]
            .iter()
            .map(|id| {
                let s = disc.sessions.iter().find(|s| s.id == **id).unwrap();
                SearchFile { path: s.file_path.clone(), session_id: s.id.clone(), only_uuids: None }
            })
            .collect();
        let needle = |limit, skip| {
            search_messages(&files, &MessageFilters { text: "needle".into(), limit, skip, ..Default::default() })
        };
        let (all, truncated) = needle(10, 0);
        assert!(!truncated);
        assert_eq!(all.iter().map(|h| (h.session_id.as_str(), h.role.as_str())).collect::<Vec<_>>(), vec![
            (claude_id.as_str(), "user"),
            (claude_id.as_str(), "assistant"),
            (agy_id.as_str(), "user"),
            (agy_id.as_str(), "assistant"),
        ]);
        // A page that ends inside the first file leaves the second for the next page.
        let (page, truncated) = needle(3, 0);
        assert!(truncated);
        assert_eq!(page.len(), 3);
        let (rest, _) = needle(3, 3);
        assert_eq!(rest.iter().map(|h| (h.session_id.as_str(), h.role.as_str())).collect::<Vec<_>>(), vec![(agy_id.as_str(), "assistant")]);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_signature_and_the_scan_cover_both_roots() {
        let (root, roots, claude_id, agy_id) = both("sig-both");
        let base = dir_signature(&roots);
        assert_eq!(dir_signature(&roots), base);
        assert_ne!(dir_signature(&Roots { claude: roots.claude.clone(), ..Roots::default() }), base);
        Fixture::new(roots.agy.as_ref().unwrap(), Uuid::new_v4(), "/work/other").write();
        assert_ne!(dir_signature(&roots), base, "a new Agy session");

        let scanned = scan_activity(&roots, 60);
        let of = |id: &str| scanned.iter().find(|a| a.id == id).unwrap_or_else(|| panic!("{id} was not scanned"));
        assert_eq!((of(&claude_id).awaiting_input, of(&claude_id).external), (true, None));
        assert_eq!((of(&agy_id).awaiting_input, of(&agy_id).external), (true, Some(External::Free)));
        fs::remove_dir_all(&root).ok();
    }
}
