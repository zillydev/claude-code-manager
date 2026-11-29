//! What a host's `initialize` reported, kept on the host and on disk so a session with no host reads the last
//! report.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What depends on the account and the CLI's version.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ClaudeInfo {
    pub version: String,
    pub models: Vec<ModelInfo>,
    pub output_style: String,
    pub output_styles: Vec<String>,
    /// The account's `subscriptionType`.
    pub plan: Option<String>,
    pub provider: Option<String>,
    pub fast_mode: FastMode,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct FastMode {
    pub state: String,
    pub disabled_reason: Option<String>,
}

/// What depends on the folder: its project skills, agents and plugins, and what a host started with no pick applies.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct FolderInfo {
    pub commands: Vec<CommandInfo>,
    pub agents: Vec<AgentInfo>,
    pub defaults: Option<Defaults>,
}

/// `get_settings` asked right after `initialize` on a host started with no start flags.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Defaults {
    pub model: String,
    pub effort: Option<String>,
    pub thinking_summaries: bool,
    /// `effective.model`: the value the settings name (`opus`), none with no key.
    pub configured: Option<String>,
    /// `effective.modelSettings.<id>.effortLevel`, per resolved id.
    pub efforts: BTreeMap<String, String>,
    /// Epoch ms when the host's `initialize` was written, before it read the settings.
    pub read_at: u64,
}

impl Defaults {
    /// The defaults in a `get_settings` answer; none for any other answer.
    pub fn from_settings(answer: &Value, read_at: u64) -> Option<Defaults> {
        let applied = answer.get("applied")?;
        let effective = answer.get("effective").cloned().unwrap_or(Value::Null);
        let per_model = effective.get("modelSettings").and_then(Value::as_object);
        let efforts = per_model
            .into_iter()
            .flatten()
            .filter_map(|(id, v)| Some((id.clone(), v.get("effortLevel")?.as_str()?.to_string())))
            .collect();
        Some(Defaults {
            model: text(applied, "model")?,
            effort: text(applied, "effort"),
            thinking_summaries: effective.get("showThinkingSummaries").and_then(Value::as_bool).unwrap_or(false),
            configured: text(&effective, "model"),
            efforts,
            read_at,
        })
    }
}

/// The two halves, which the frontend reads as one object.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ChatInfo {
    #[serde(flatten)]
    pub claude: ClaudeInfo,
    #[serde(default)]
    pub folder: FolderInfo,
}

// Claude's own casing inside these lists; a field a newer `claude` drops reads empty, one it adds is ignored.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelInfo {
    pub value: String,
    pub resolved_model: Option<String>,
    pub display_name: String,
    pub description: String,
    pub supports_effort: bool,
    pub supported_effort_levels: Vec<String>,
    pub supports_adaptive_thinking: bool,
    pub supports_fast_mode: bool,
    pub supports_thinking_off: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CommandInfo {
    pub name: String,
    pub description: String,
    pub argument_hint: String,
    pub aliases: Vec<String>,
    pub builtin: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentInfo {
    pub name: String,
    pub description: String,
}

fn list<T: serde::de::DeserializeOwned>(v: Option<&Value>) -> Vec<T> {
    let items = v.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    items.iter().filter_map(|i| serde_json::from_value(i.clone()).ok()).collect()
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

impl ChatInfo {
    /// The info in an `initialize` answer, whose top level is snake_case; none for any other answer. The account's
    /// email and organization are never read.
    pub fn from_initialize(answer: &Value) -> Option<ChatInfo> {
        let version = text(answer, "claude_code_version")?;
        let account = answer.get("account").cloned().unwrap_or(Value::Null);
        let claude = ClaudeInfo {
            version,
            models: list(answer.get("models")),
            output_style: text(answer, "output_style").unwrap_or_default(),
            output_styles: list(answer.get("available_output_styles")),
            plan: text(&account, "subscriptionType"),
            provider: text(&account, "apiProvider"),
            fast_mode: FastMode {
                state: text(answer, "fast_mode_state").unwrap_or_default(),
                disabled_reason: text(answer, "fast_mode_disabled_reason"),
            },
        };
        let folder = FolderInfo { commands: list(answer.get("commands")), agents: list(answer.get("agents")), defaults: None };
        Some(ChatInfo { claude, folder })
    }

    /// A `commands_changed` list, which replaces the folder's commands whole.
    pub fn with_commands(&mut self, commands: &Value) {
        self.folder.commands = list(Some(commands));
    }
}

/// The `CLAUDE_CONFIG_DIR` a chat host gets when one is set: its launch's (the copy's sandbox), else ccm's own.
pub(crate) fn given_config_dir(launch_env: &[(String, String)]) -> Option<String> {
    let launch = launch_env.iter().find(|(k, _)| k == "CLAUDE_CONFIG_DIR").map(|(_, v)| v.clone());
    let set = |v: &String| !v.is_empty();
    launch.filter(set).or_else(|| std::env::var("CLAUDE_CONFIG_DIR").ok().filter(set))
}

/// The Claude config dir a host for this app would run on, canonicalized; none in a copy whose sandbox is refused.
pub fn claude_root() -> Option<PathBuf> {
    let sandbox = crate::agent_bridge::claude_sandbox().ok()?;
    let env: Vec<(String, String)> =
        sandbox.into_iter().map(|r| ("CLAUDE_CONFIG_DIR".to_string(), r.to_string_lossy().into_owned())).collect();
    let root = match given_config_dir(&env) {
        Some(dir) => PathBuf::from(dir),
        None => claude_code_manager_core::store::paths::default_claude_root()?,
    };
    Some(root.canonicalize().unwrap_or(root))
}

/// How many folders a root keeps, the oldest dropped.
pub const FOLDERS: usize = 32;

#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(default)]
struct RootEntry {
    at: i64,
    info: Option<ClaudeInfo>,
    folders: BTreeMap<String, FolderEntry>,
}

#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(default)]
struct FolderEntry {
    at: i64,
    #[serde(flatten)]
    folder: FolderInfo,
}

type Cache = BTreeMap<String, RootEntry>;

fn read(path: &Path) -> Cache {
    let Ok(text) = std::fs::read_to_string(path) else { return Cache::default() };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        eprintln!("chat-info: {}: unreadable, starting over: {e}", path.display());
        Cache::default()
    })
}

fn merge(cache: &mut Cache, root: &Path, cwd: &str, info: &ChatInfo, at: i64) {
    let entry = cache.entry(root.to_string_lossy().into_owned()).or_default();
    entry.at = at;
    entry.info = Some(info.claude.clone());
    // A host with start flags reports no defaults: the folder keeps the last ones a host without them read.
    let kept = entry.folders.get(cwd).and_then(|f| f.folder.defaults.clone());
    let mut folder = info.folder.clone();
    folder.defaults = folder.defaults.or(kept);
    entry.folders.insert(cwd.to_string(), FolderEntry { at, folder });
    while entry.folders.len() > FOLDERS {
        let oldest = entry.folders.iter().min_by_key(|(_, f)| f.at).map(|(k, _)| k.clone());
        oldest.map(|k| entry.folders.remove(&k));
    }
}

fn write(path: &Path, cache: &Cache) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("json.{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(cache)?)?;
    std::fs::rename(&tmp, path)
}

enum Job {
    Remember { root: PathBuf, cwd: String, info: Box<ChatInfo>, at: i64 },
    #[cfg(test)]
    Flush(Sender<()>),
}

/// The one thread that writes a cache file, in the order hosts report.
pub struct Writer(Mutex<Sender<Job>>);

impl Writer {
    pub fn start(path: PathBuf) -> Writer {
        let (tx, rx) = channel::<Job>();
        std::thread::spawn(move || {
            for job in rx {
                match job {
                    Job::Remember { root, cwd, info, at } => {
                        let mut cache = read(&path);
                        merge(&mut cache, &root, &cwd, &info, at);
                        if let Err(e) = write(&path, &cache) {
                            eprintln!("chat-info: {}: {e}", path.display());
                        }
                    }
                    #[cfg(test)]
                    Job::Flush(done) => drop(done.send(())),
                }
            }
        });
        Writer(Mutex::new(tx))
    }

    pub fn remember(&self, root: &Path, cwd: &str, info: &ChatInfo, at: i64) {
        let job = Job::Remember { root: root.to_path_buf(), cwd: cwd.to_string(), info: Box::new(info.clone()), at };
        if let Ok(tx) = self.0.lock() {
            let _ = tx.send(job);
        }
    }

    /// Returns once every job sent before it is written.
    #[cfg(test)]
    fn flush(&self) {
        let (tx, rx) = channel();
        let _ = self.0.lock().unwrap().send(Job::Flush(tx));
        rx.recv().unwrap();
    }
}

/// The app's cache writer, started on first use.
pub fn writer() -> &'static Writer {
    static WRITER: OnceLock<Writer> = OnceLock::new();
    WRITER.get_or_init(|| Writer::start(crate::config::chat_info_path()))
}

/// A root's last report with a folder's part.
#[derive(Debug, PartialEq)]
pub struct Cached {
    pub info: ChatInfo,
    /// When the newer of the two parts was written.
    pub at: i64,
    /// The folder whose commands and agents these are, when it is not the one asked about.
    pub folder_from: Option<String>,
}

/// The cache's report for `root` with `cwd`'s commands and agents, or, when `cwd` never reported, the newest
/// folder's, named in `folder_from`.
pub fn cached_in(path: &Path, root: &Path, cwd: &str) -> Option<Cached> {
    let mut cache = read(path);
    let entry = cache.remove(root.to_string_lossy().as_ref())?;
    let claude = entry.info?;
    let (from, folder) = match entry.folders.get(cwd) {
        Some(f) => (None, Some(f)),
        None => {
            let newest = entry.folders.iter().max_by_key(|(_, f)| f.at);
            (newest.map(|(k, _)| k.clone()), newest.map(|(_, f)| f))
        }
    };
    let at = folder.map_or(entry.at, |f| f.at.max(entry.at));
    let folder = folder.map(|f| f.folder.clone()).unwrap_or_default();
    Some(Cached { info: ChatInfo { claude, folder }, at, folder_from: from })
}

pub fn cached(root: &Path, cwd: &str) -> Option<Cached> {
    cached_in(&crate::config::chat_info_path(), root, cwd)
}

/// Whether `cwd`'s cached defaults, or else the newest folder's, ask for thinking summaries.
pub fn thinking_summaries(root: &Path, cwd: &str) -> bool {
    cached(root, cwd).and_then(|c| c.info.folder.defaults).is_some_and(|d| d.thinking_summaries)
}

/// The settings files whose change can move what a host with no pick applies in `cwd`.
fn settings_files(root: &Path, cwd: &str) -> [PathBuf; 3] {
    let project = Path::new(cwd).join(".claude");
    [root.join("settings.json"), project.join("settings.json"), project.join("settings.local.json")]
}

fn modified_ms(path: &Path) -> Option<u64> {
    let at = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// The defaults a reply may show: only this folder's own (`folder_from` none), and only while no settings file
/// changed at or after the host read them.
pub fn fresh_defaults(defaults: Option<Defaults>, own: bool, root: &Path, cwd: &str) -> Option<Defaults> {
    let d = defaults.filter(|_| own)?;
    let newer = settings_files(root, cwd).iter().any(|f| modified_ms(f).is_some_and(|m| m >= d.read_at));
    (!newer).then_some(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn testdata() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/chat/testdata")
    }

    /// Each recording's name, `meta.claude` and its first initialize answer.
    fn initialize_answers() -> Vec<(String, String, Value)> {
        let mut out = Vec::new();
        let mut names: Vec<PathBuf> = std::fs::read_dir(testdata())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
            .collect();
        names.sort();
        for path in names {
            let text = std::fs::read_to_string(&path).unwrap();
            let mut lines = text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap());
            let meta = lines.next().unwrap()["meta"]["claude"].as_str().unwrap().to_string();
            let answer = lines
                .filter_map(|l| l["stdout"].as_str().map(|s| serde_json::from_str::<Value>(s).unwrap()))
                .find(|v| v["type"] == "control_response" && v["response"]["response"].get("models").is_some())
                .map(|v| v["response"]["response"].clone())
                .unwrap_or_else(|| panic!("{path:?}: no initialize answer"));
            out.push((path.file_stem().unwrap().to_string_lossy().into_owned(), meta, answer));
        }
        assert!(out.len() >= 20);
        out
    }

    #[test]
    fn every_recorded_initialize_answer_gives_its_version() {
        for (name, claude, answer) in initialize_answers() {
            let info = ChatInfo::from_initialize(&answer).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(info.claude.version, claude, "{name}");
            assert!(!info.claude.models.is_empty() && !info.claude.output_styles.is_empty(), "{name}");
            assert_eq!(info.claude.fast_mode.state, "off", "{name}");
        }
        assert_eq!(ChatInfo::from_initialize(&json!({ "model": "claude-sonnet-5-5" })), None, "not an initialize answer");
    }

    #[test]
    fn the_whole_lists_read_with_claudes_own_casing() {
        let (_, _, answer) = initialize_answers().into_iter().find(|(n, _, _)| n == "local-commands").unwrap();
        let info = ChatInfo::from_initialize(&answer).unwrap();
        assert_eq!(info.claude.models.len(), 14);
        let recorded = answer["models"].as_array().unwrap();
        for (m, r) in info.claude.models.iter().zip(recorded) {
            assert_eq!(json!(m.display_name), r["displayName"]);
            assert_eq!(json!(m.supported_effort_levels), r.get("supportedEffortLevels").cloned().unwrap_or(json!([])));
            assert!(!m.value.is_empty());
        }
        assert!(info.claude.models.iter().any(|m| m.supports_effort && !m.supported_effort_levels.is_empty()));
        assert_eq!(info.claude.output_styles, ["default", "Proactive", "Concise", "Explanatory", "Learning"]);
        assert_eq!(info.claude.output_style, "default");
        assert_eq!(info.folder.commands.len(), 70);
        assert_eq!(info.folder.agents.len(), 6);
        assert!(info.folder.commands.iter().all(|c| !c.name.is_empty()));
        assert_eq!(info.claude.fast_mode.disabled_reason.as_deref(), Some("sdk_opt_in_required"));
        assert!(info.claude.plan.is_some() && info.claude.provider.as_deref() == Some("firstParty"));
    }

    #[test]
    fn the_frontend_reads_one_camel_case_object() {
        let mut info = ChatInfo::default();
        info.claude.output_styles = vec!["default".into()];
        info.claude.fast_mode.disabled_reason = Some("x".into());
        let v = serde_json::to_value(&info).unwrap();
        for key in ["version", "models", "outputStyle", "outputStyles", "plan", "provider", "fastMode", "folder"] {
            assert!(v.get(key).is_some(), "{key}: {v}");
        }
        assert_eq!(v["fastMode"]["disabledReason"], "x");
        assert_eq!(serde_json::from_value::<ChatInfo>(v).unwrap(), info);
    }

    #[test]
    fn a_commands_change_replaces_the_folders_commands() {
        let (_, _, answer) = initialize_answers().into_iter().find(|(n, _, _)| n == "local-commands").unwrap();
        let mut info = ChatInfo::from_initialize(&answer).unwrap();
        let agents = info.folder.agents.clone();
        info.with_commands(&json!([{ "name": "only", "description": "d", "argumentHint": "<x>", "future": 1 }]));
        assert_eq!(info.folder.commands, [CommandInfo { name: "only".into(), description: "d".into(), argument_hint: "<x>".into(), ..Default::default() }]);
        assert_eq!(info.folder.agents, agents, "agents are not in the change");
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cm-chat-info-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("chat-info.json")
    }

    fn info(version: &str, command: &str) -> ChatInfo {
        let mut i = ChatInfo::default();
        i.claude.version = version.into();
        i.folder.commands = vec![CommandInfo { name: command.into(), ..Default::default() }];
        i.folder.agents = vec![AgentInfo { name: format!("agent-{command}"), description: String::new() }];
        i
    }

    #[test]
    fn the_cache_keeps_no_email_or_organization() {
        let path = scratch("email");
        let answer = json!({ "claude_code_version": "9.9.9", "models": [],
            "account": { "email": "planted@example.org", "organization": "Planted Org", "subscriptionType": "max", "apiProvider": "firstParty" } });
        let w = Writer::start(path.clone());
        w.remember(Path::new("/root"), "/w", &ChatInfo::from_initialize(&answer).unwrap(), 5);
        w.flush();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("planted@example.org") && !text.contains("Planted Org"), "{text}");
        assert!(text.contains("\"max\""), "the plan is kept: {text}");
    }

    #[test]
    fn the_cache_round_trips_and_keeps_each_folder() {
        let path = scratch("round");
        let w = Writer::start(path.clone());
        let root = Path::new("/sandbox/claude");
        let (a, b) = (info("1.0.0", "a-skill"), info("1.0.1", "b-skill"));
        w.remember(root, "/repo/a", &a, 10);
        w.remember(root, "/repo/b", &b, 20);
        w.flush();
        let got = cached_in(&path, root, "/repo/a").unwrap();
        assert_eq!(got, Cached { info: ChatInfo { claude: b.claude.clone(), folder: a.folder.clone() }, at: 20, folder_from: None });
        assert_eq!(cached_in(&path, root, "/repo/b").unwrap().info, b, "the account's part is the newest report");
        let other = cached_in(&path, root, "/repo/never").unwrap();
        assert_eq!((other.info.folder, other.folder_from.as_deref()), (b.folder.clone(), Some("/repo/b")), "the newest folder, named");
        assert_eq!(cached_in(&path, Path::new("/other/root"), "/repo/a"), None, "another Claude root");
        assert_eq!(cached_in(&path.with_file_name("missing.json"), root, "/repo/a"), None);
    }

    #[test]
    fn the_33rd_folder_drops_the_oldest() {
        let path = scratch("drop");
        let w = Writer::start(path.clone());
        let root = Path::new("/r");
        for n in 0..=FOLDERS {
            w.remember(root, &format!("/f{n}"), &info("1", &format!("c{n}")), 100 + n as i64);
        }
        w.flush();
        assert_eq!(cached_in(&path, root, "/f0").unwrap().folder_from.as_deref(), Some("/f32"), "the oldest went");
        assert_eq!(cached_in(&path, root, "/f1").unwrap().folder_from, None);
        let cache: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(cache["/r"]["folders"].as_object().unwrap().len(), FOLDERS);
    }

    #[test]
    fn writes_sent_back_to_back_land_in_order() {
        let path = scratch("order");
        let w = Writer::start(path.clone());
        let root = Path::new("/r");
        let mut changed = info("1", "first");
        w.remember(root, "/w", &changed, 1);
        changed.with_commands(&json!([{ "name": "second" }]));
        w.remember(root, "/w", &changed, 1);
        w.flush();
        assert_eq!(cached_in(&path, root, "/w").unwrap().info.folder.commands[0].name, "second");
    }

    /// Every `get_settings` answer the recordings hold.
    fn settings_answers() -> Vec<(String, Value)> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(testdata()).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|x| x != "jsonl") {
                continue;
            }
            for line in std::fs::read_to_string(&path).unwrap().lines() {
                let Some(raw) = serde_json::from_str::<Value>(line).unwrap()["stdout"].as_str().map(str::to_string) else { continue };
                let v: Value = serde_json::from_str(&raw).unwrap();
                let body = &v["response"]["response"];
                if v["type"] == "control_response" && body.get("applied").is_some() {
                    out.push((path.file_name().unwrap().to_string_lossy().into_owned(), body.clone()));
                }
            }
        }
        assert!(out.len() >= 10, "{}", out.len());
        out
    }

    #[test]
    fn every_recorded_settings_answer_gives_its_defaults() {
        for (name, answer) in settings_answers() {
            let d = Defaults::from_settings(&answer, 9).unwrap_or_else(|| panic!("{name}: {answer}"));
            assert_eq!(json!(d.model), answer["applied"]["model"], "{name}");
            assert_eq!(json!(d.effort), answer["applied"]["effort"], "{name}");
            assert_eq!(d.configured.as_deref(), answer["effective"]["model"].as_str(), "{name}: absent with no `model`");
            assert_eq!(d.read_at, 9);
            for (id, level) in &d.efforts {
                assert_eq!(answer["effective"]["modelSettings"][id]["effortLevel"], json!(level), "{name}");
            }
        }
        let shaped = json!({ "effective": { "model": "opus", "showThinkingSummaries": true,
            "modelSettings": { "claude-sonnet-5-5": { "effortLevel": "xhigh" }, "claude-haiku-5-5": {} } },
            "applied": { "model": "claude-opus-5-5", "effort": null } });
        let d = Defaults::from_settings(&shaped, 1).unwrap();
        assert_eq!((d.configured.as_deref(), d.effort, d.thinking_summaries), (Some("opus"), None, true));
        assert_eq!(d.efforts, BTreeMap::from([("claude-sonnet-5-5".to_string(), "xhigh".to_string())]), "an entry with no level is none");
        assert_eq!(Defaults::from_settings(&json!({ "model": "x" }), 1), None, "not a get_settings answer");
    }

    fn with_defaults(command: &str, model: &str) -> ChatInfo {
        let mut i = info("1", command);
        i.folder.defaults = Some(Defaults { model: model.into(), read_at: 5, ..Default::default() });
        i
    }

    #[test]
    fn the_defaults_are_cached_per_folder_and_kept_over_a_flagged_hosts_report() {
        let path = scratch("defaults");
        let w = Writer::start(path.clone());
        let root = Path::new("/r");
        w.remember(root, "/a", &with_defaults("a", "claude-opus-5-5"), 1);
        w.remember(root, "/b", &with_defaults("b", "claude-sonnet-5-5"), 2);
        w.remember(root, "/a", &info("1", "a2"), 3);
        w.flush();
        let a = cached_in(&path, root, "/a").unwrap();
        assert_eq!(a.info.folder.defaults.map(|d| d.model).as_deref(), Some("claude-opus-5-5"), "a report without defaults keeps them");
        assert_eq!(a.info.folder.commands[0].name, "a2");
        let never = cached_in(&path, root, "/never").unwrap();
        assert_eq!(never.folder_from.as_deref(), Some("/a"), "the newest folder");
        assert_eq!(fresh_defaults(never.info.folder.defaults, false, root, "/never"), None, "never another folder's");
    }

    #[test]
    fn the_defaults_go_stale_when_a_settings_file_changed_at_or_after_read_at() {
        let dir = scratch("stale").parent().unwrap().to_path_buf();
        let (root, cwd) = (dir.join("root"), dir.join("work"));
        std::fs::create_dir_all(cwd.join(".claude")).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        let cwd = cwd.to_string_lossy().into_owned();
        let at = |path: &Path| modified_ms(path).unwrap();
        let d = |read_at: u64| Some(Defaults { model: "m".into(), read_at, ..Default::default() });
        assert_eq!(fresh_defaults(d(1), true, &root, &cwd), d(1), "no settings files at all");
        for file in [root.join("settings.json"), Path::new(&cwd).join(".claude/settings.json"), Path::new(&cwd).join(".claude/settings.local.json")] {
            std::fs::write(&file, "{}").unwrap();
            let m = at(&file);
            assert_eq!(fresh_defaults(d(m + 1), true, &root, &cwd), d(m + 1), "{file:?} before the read");
            assert_eq!(fresh_defaults(d(m), true, &root, &cwd), None, "{file:?} at the read");
            assert_eq!(fresh_defaults(d(m - 1), true, &root, &cwd), None, "{file:?}: read before it, though the answer came later");
            std::fs::remove_file(&file).unwrap();
        }
    }

    #[test]
    fn the_launchs_config_dir_wins_and_an_empty_one_is_unset() {
        let env = vec![("CLAUDE_CONFIG_DIR".to_string(), "/sandbox".to_string())];
        assert_eq!(given_config_dir(&env).as_deref(), Some("/sandbox"));
        let empty = vec![("CLAUDE_CONFIG_DIR".to_string(), String::new())];
        assert_eq!(given_config_dir(&empty), given_config_dir(&[]), "an empty value is unset");
    }
}
