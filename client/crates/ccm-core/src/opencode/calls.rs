//! What ccm asks the service with no session hosted: what it offers, the account's limits, a fork, an archive, and
//! whether a workspace's guard runs. Every call blocks.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ccm_domain::backend::chat::ChatInfo;
use ccm_domain::session::{Provider, SessionId};
use ccm_domain::usage::{HOUR_MS, Meter, UsageBucket, UsageSnapshot, WEEK_MS};
use claude_code_manager_core::registry::guard::OPENCODE_PLUGIN;
use claude_code_manager_core::store::opencode::transcript::fork_before;
use serde_json::Value;

use super::api::{self, Request};
use super::lists::{List, Lists, loaded, still_loading};
use super::service::{Service, restart};
use super::whose::{Whose, whose};
use super::{Home, Locator, rules, unknown};
use crate::driver::{DriverError, DriverSpec, NativeCall, NativeDone, UsageFailure};
use crate::http::{self, Abort, Endpoint};
use crate::service_driver::{NoService, Reach};
use crate::timing;
use crate::usage::percent;
use crate::util::str_at;

/// Why a session is not archived: OpenCode would archive it and let it run on.
pub const WORKING: &str = "OpenCode is working on this session; stop it first, then delete again.";

/// A service that answers, asked one thing after another.
struct Client {
    service: Service,
    at: Endpoint,
    version: String,
}

/// An answer that is no success: its status, and the service's word on it.
struct Refusal {
    status: u16,
    why: String,
}

impl From<Refusal> for DriverError {
    fn from(refusal: Refusal) -> DriverError {
        DriverError::Refused(refusal.why)
    }
}

impl Client {
    /// `start`: a service that does not run is started.
    fn open(service: Service, start: bool) -> Result<Client, NoService> {
        let reached = service.reach(start, &Abort::default())?;
        Ok(Client { service, at: reached.at, version: reached.version })
    }

    /// The whole answer to `request`; most hold what was asked for as `data`.
    fn call(&self, request: Request) -> Result<Value, Refusal> {
        let Request { method, path, body } = request;
        let body = body.map(|body| body.to_string());
        let answered = http::call(&self.at, method, &path, body.as_deref().map(str::as_bytes), timing::SERVICE_CALL, &Abort::default());
        let (status, body) =
            answered.map_err(|e| Refusal { status: 0, why: format!("OpenCode's background service did not answer: {e}") })?;
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        if (200..300).contains(&status) {
            return Ok(body);
        }
        Err(Refusal { status, why: str_at(&body, "message").unwrap_or("OpenCode refused it").to_owned() })
    }

    /// `call` about the session at `place`, which the service may not have.
    fn of_session(&self, place: &Locator, request: Request) -> Result<Value, DriverError> {
        self.call(request).map_err(|refusal| match refusal.status {
            404 => DriverError::Refused(unknown(&place.db, place.exists())),
            _ => refusal.into(),
        })
    }

    /// The plugins of `folder` once it has loaded them; `None` when it is still at it after `within`.
    fn plugins(&self, folder: &str, within: Duration) -> Result<Option<Vec<Value>>, Refusal> {
        let mut listed = Ok(None);
        timing::poll_every(within, timing::OPENCODE_PLUGINS, || {
            listed = self.call(api::list("plugin", folder)).map(|body| loaded(&body).cloned());
            !matches!(listed, Ok(None))
        });
        listed
    }
}

fn unreached(why: NoService) -> DriverError {
    match why {
        NoService::NotRunning => DriverError::NotRunning,
        NoService::Refused(why) => DriverError::Refused(why),
    }
}

/// What the service offers in `spec`'s folder.
pub fn probe(spec: &DriverSpec) -> Result<ChatInfo, DriverError> {
    let client = Client::open(Service::of(spec)?, spec.start_service).map_err(unreached)?;
    let folder = spec.cwd.to_string_lossy();
    if client.plugins(&folder, timing::OPENCODE_PLUGINS_MAX)?.is_none() {
        return Err(DriverError::Refused(still_loading(&folder)));
    }
    let mut lists = Lists::default();
    for list in List::ALL {
        // A chat does without a list the service would not give, too.
        if let Ok(body) = client.call(api::list(list.path(), &folder)) {
            lists.set(list, &body["data"]);
        }
    }
    Ok(lists.describe(&ChatInfo { provider: Provider::OpenCode, version: Some(client.version), ..ChatInfo::default() }))
}

/// The limits of the account that `spec`'s folder is signed in to. A service that does not run, or that does not know
/// this experimental call, shows none.
pub fn usage(spec: &DriverSpec) -> Result<UsageSnapshot, UsageFailure> {
    let service = Service::of(spec).map_err(|_| UsageFailure::Missing)?;
    let client = Client::open(service, false).map_err(|why| match why {
        NoService::NotRunning => UsageFailure::Missing,
        NoService::Refused(why) => UsageFailure::Failed(why),
    })?;
    let body = client.call(api::limits(&spec.cwd.to_string_lossy())).map_err(|_| UsageFailure::Missing)?;
    limits(&body["data"])
}

/// The Go allowance's windows as OpenCode's own dialog names them, and how long each runs; a month has no one length.
const GO: [(&str, &str, Option<i64>); 3] =
    [("rolling", "Go · 5-hour", Some(5 * HOUR_MS)), ("weekly", "Go · Weekly", Some(WEEK_MS)), ("monthly", "Go · Monthly", None)];

fn limits(info: &Value) -> Result<UsageSnapshot, UsageFailure> {
    let none = || UsageFailure::NoLimits("OpenCode reports no limits for this sign-in".into());
    let bucket = |id: String, label: String, used: f64, resets: &Value, window_ms: Option<i64>| {
        #[allow(clippy::cast_possible_truncation)]
        let resets_at_ms = resets.as_f64().map(|at| at as i64);
        UsageBucket { id, label, used_percent: percent(used), resets_at_ms, window_ms }
    };
    let go = GO.into_iter().filter_map(|(id, label, window)| {
        let meter = &info["go"][id];
        Some(bucket(format!("go/{id}"), label.to_owned(), meter["percent"].as_f64()?, &meter["resetsAt"], window))
    });
    let budgets = info["budgets"].as_array().into_iter().flatten().filter_map(|budget| {
        let (limit, spent) = (budget["limit"].as_f64()?, budget["spent"].as_f64()?);
        let used = if limit > 0.0 { spent / limit * 100.0 } else { 100.0 };
        Some(bucket(format!("budget/{}", str_at(budget, "id")?), budget_label(budget), used, &budget["resetsAt"], None))
    });
    let buckets: Vec<UsageBucket> = go.chain(budgets).collect();
    if buckets.is_empty() { Err(none()) } else { Ok(UsageSnapshot { plan: None, buckets, meter: Meter::default() }) }
}

/// What a budget covers, by its vendors' and models' names.
fn budget_label(budget: &Value) -> String {
    let listed = |key: &str| budget[key].as_array().into_iter().flatten();
    let names: Vec<&str> = listed("vendors").filter_map(Value::as_str).chain(listed("models").filter_map(|m| str_at(m, "name"))).collect();
    match names.as_slice() {
        [first, _, _, ..] => format!("Monthly budget · {first} and {} more", names.len() - 1),
        [] => "Monthly budget".to_owned(),
        few => format!("Monthly budget · {}", few.join(", ")),
    }
}

/// Forks or archives a session through the service, which is started for it.
pub fn native(spec: &DriverSpec, call: &NativeCall) -> Result<NativeDone, DriverError> {
    let service = Service::of(spec)?;
    let place = |session: &SessionId| Locator { db: service.home.db.clone(), id: session.as_str().to_owned() };
    match call {
        NativeCall::Fork { session, point } => fork(service.clone(), &place(session), point),
        NativeCall::Archive { session } => archive(service.clone(), &place(session)),
    }
}

/// Never repeated: each call makes a copy.
fn fork(service: Service, place: &Locator, point: &str) -> Result<NativeDone, DriverError> {
    let before = fork_before(place, point).map_err(|e| DriverError::Refused(format!("{e:#}")))?;
    let client = Client::open(service, true).map_err(unreached)?;
    let made = client.of_session(place, api::fork(&place.id, before.as_deref()))?;
    let made = &made["data"];
    let id = str_at(made, "id").and_then(|id| SessionId::new(id).ok());
    let id = id.ok_or_else(|| DriverError::Refused("OpenCode's fork named no session".into()))?;
    // A copy takes its original's rules, so one whose chat asks would ask in the terminal too.
    let theirs = made["permissions"].as_array().map(Vec::as_slice).unwrap_or_default();
    if let Some(rules) = rules::change(theirs, None)
        && let Err(refusal) = client.call(api::set_permissions(id.as_str(), &rules))
    {
        eprintln!("ccm-core: {id} keeps the rules of the session it was forked from: {}", refusal.why);
    }
    Ok(NativeDone::Forked(id))
}

fn archive(service: Service, place: &Locator) -> Result<NativeDone, DriverError> {
    let client = Client::open(service, true).map_err(unreached)?;
    let session = client.of_session(place, api::session(&place.id))?;
    if client.works_on(&place.id, &session["data"]) {
        return Err(DriverError::Refused(WORKING.into()));
    }
    client.of_session(place, api::archive(&place.id))?;
    Ok(NativeDone::Archived)
}

impl Client {
    /// Whether anybody runs a turn of `session`, as read, or a job that it started.
    fn works_on(&self, id: &str, session: &Value) -> bool {
        let jobs = self.call(api::jobs(id)).unwrap_or_default();
        if jobs["data"].as_array().into_iter().flatten().any(|job| str_at(job, "status") == Some("running")) {
            return true;
        }
        let time = &session["time"];
        let Some(busy) = time["busy"].as_i64().filter(|busy| *busy > time["idle"].as_i64().unwrap_or(0)) else { return false };
        let mut active = false;
        // Just started, it lists nothing for a moment.
        timing::poll_every(timing::OPENCODE_LOOK, timing::OPENCODE_LOOK, || {
            active = self.call(api::active()).is_ok_and(|body| body["data"].get(id).is_some());
            active
        });
        whose(Some(busy), active, &if active { Vec::new() } else { self.service.holders() }) != Whose::Nobody
    }
}

/// What is wrong with the guard of each of `workspaces` that the service of `home` has open now, by the workspace, and what
/// to do: nothing where none runs. OpenCode leaves out a plugin that fails to load without a word, and the tools then run unguarded.
pub fn unguarded(home: &Home, workspaces: &[PathBuf]) -> Vec<(PathBuf, String)> {
    let Ok(client) = Client::open(Service::at(home), false) else { return Vec::new() };
    let open = client.call(api::open_folders()).unwrap_or_default();
    let open: Vec<&Path> = open.as_array().into_iter().flatten().filter_map(|o| str_at(o, "directory")).map(Path::new).collect();
    let mut found = Vec::new();
    for workspace in workspaces {
        for folder in open.iter().filter(|folder| folder.starts_with(workspace)) {
            let folder = folder.to_string_lossy();
            let fault = match client.plugins(&folder, timing::OPENCODE_GUARD) {
                Ok(Some(plugins)) => guard_fault(&plugins, &workspace.join(OPENCODE_PLUGIN.0))
                    .map(|fault| format!("{fault} Run ccm space sync, then {}", restart(home))),
                Ok(None) => Some(still_loading(&folder)),
                Err(_) => None,
            };
            if let Some(why) = fault {
                found.push((workspace.clone(), why));
                break;
            }
        }
    }
    found
}

/// What is wrong with the guard at `file` among a folder's `plugins`.
fn guard_fault(plugins: &[Value], file: &Path) -> Option<String> {
    let state = |plugin: &&Value, state: &str| str_at(&plugin["state"], "status") == Some(state);
    let at = |plugin: &&Value| str_at(&plugin["source"], "path").is_some_and(|path| Path::new(path) == file);
    if let Some(failed) = plugins.iter().find(|p| state(p, "failed") && at(p)) {
        return Some(format!(
            "OpenCode could not load {}: {}.",
            file.display(),
            str_at(&failed["state"], "error").unwrap_or("no reason given")
        ));
    }
    let active = plugins.iter().any(|p| state(&p, "active") && str_at(p, "id") == Some(OPENCODE_PLUGIN.1));
    (!active).then(|| format!("OpenCode runs without {}; look for \"-{}\" in its settings.", file.display(), OPENCODE_PLUGIN.1))
}
