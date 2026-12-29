//! Asking Codex its models before any of its sessions runs: one `codex app-server` that answers `initialize`, then
//! `model/list` page by page (following `nextCursor`), with no thread and no model turn, and exits on stdin's end.

use std::time::Duration;

use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatInfo, ModelChoice};
use serde_json::{Value, json};

use super::rpc::{self, Incoming};
use super::{APP_SERVER_ARGS, ENV_REMOVE};
use crate::driver::{DriverError, DriverSpec};
use crate::process::{Heard, converse};
use crate::util::str_at;

const INITIALIZE: u64 = 1;

/// What `codex app-server` lists, run as `spec` says in `spec.cwd`; `within` bounds the whole run.
pub fn probe(spec: &DriverSpec, within: Duration) -> Result<ChatInfo, DriverError> {
    let mut listing = Listing::default();
    let command = spec.command(&APP_SERVER_ARGS, &ENV_REMOVE);
    let asked = converse(command, &[rpc::initialize(INITIALIZE)], true, within, |heard, say| match heard {
        Heard::Line(line) => listing.hear(line, say),
        Heard::End { .. } => None,
    });
    asked.map_err(|why| DriverError::Spawn(format!("{}: {why}", spec.program.display())))
}

/// The pages heard so far, and the id the page asked for now answers to.
#[derive(Default)]
struct Listing {
    version: Option<String>,
    asked: u64,
    models: Vec<ModelChoice>,
    default_model: Option<String>,
}

impl Listing {
    fn hear(&mut self, line: &str, say: &mut Vec<String>) -> Option<Result<ChatInfo, String>> {
        let Some(Incoming::Response { id, outcome }) = rpc::parse(line) else { return None };
        let id = id.as_u64()?;
        let result = match outcome {
            Ok(result) => result,
            Err(err) => return Some(Err(err.to_string())),
        };
        if id == INITIALIZE {
            self.version = str_at(&result, "userAgent").and_then(version);
            say.push(rpc::initialized());
            self.ask(None, say);
            return None;
        }
        if id != self.asked {
            return None;
        }
        let page = models_page(&result);
        self.models.extend(page.models);
        self.default_model = self.default_model.take().or(page.default_model);
        match page.next_cursor {
            Some(cursor) => {
                self.ask(Some(cursor), say);
                None
            }
            None => Some(Ok(ChatInfo {
                provider: Provider::Codex,
                version: self.version.take(),
                models: std::mem::take(&mut self.models),
                default_model: self.default_model.take(),
                ..ChatInfo::default()
            })),
        }
    }

    fn ask(&mut self, cursor: Option<String>, say: &mut Vec<String>) {
        self.asked = self.asked.max(INITIALIZE) + 1;
        let params = cursor.map_or_else(|| json!({}), |cursor| json!({"cursor": cursor}));
        say.push(rpc::request(self.asked, "model/list", params));
    }
}

/// One `model/list` answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// The entries not `hidden`, in the CLI's order.
    pub models: Vec<ModelChoice>,
    /// The entry marked `isDefault`, when this page holds it.
    pub default_model: Option<String>,
    pub next_cursor: Option<String>,
}

/// A `model/list` result: each entry's `model` (else its `id`), `displayName`, `description`, its
/// `supportedReasoningEfforts` as the row's levels, and `defaultReasoningEffort`. Nothing collapses or resolves.
pub fn models_page(result: &Value) -> Page {
    let entries = result.get("data").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let mut page = Page { next_cursor: str_at(result, "nextCursor").map(str::to_owned), ..Page::default() };
    for entry in entries.iter().filter(|e| e.get("hidden").and_then(Value::as_bool) != Some(true)) {
        let Some(id) = str_at(entry, "model").or_else(|| str_at(entry, "id")).filter(|id| !id.is_empty()) else { continue };
        if entry.get("isDefault").and_then(Value::as_bool) == Some(true) {
            page.default_model.get_or_insert_with(|| id.to_owned());
        }
        let efforts = entry.get("supportedReasoningEfforts").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let fast_description = fast_tier_description(entry);
        let default_fast = (str_at(entry, "defaultServiceTier") == Some("priority")).then_some(true);
        page.models.push(ModelChoice {
            id: id.to_owned(),
            label: str_at(entry, "displayName").filter(|l| !l.is_empty()).unwrap_or(id).to_owned(),
            efforts: efforts.iter().filter_map(|e| str_at(e, "reasoningEffort")).map(str::to_owned).collect(),
            description: str_at(entry, "description").filter(|d| !d.is_empty()).map(str::to_owned),
            default_effort: str_at(entry, "defaultReasoningEffort").map(str::to_owned),
            fast_description,
            default_fast,
            ..ModelChoice::default()
        });
    }
    page
}

/// The `"priority"` ("Fast") service tier's description when `entry` advertises it in `serviceTiers` or
/// `additionalSpeedTiers`; `None` when the model offers no Fast tier.
fn fast_tier_description(entry: &Value) -> Option<String> {
    if let Some(tiers) = entry.get("serviceTiers").and_then(Value::as_array)
        && let Some(priority) = tiers.iter().find(|t| str_at(t, "id") == Some("priority"))
    {
        let desc = str_at(priority, "description").filter(|d| !d.is_empty()).unwrap_or("Faster responses");
        return Some(desc.to_owned());
    }
    let speeds = entry.get("additionalSpeedTiers").and_then(Value::as_array)?;
    speeds.iter().any(|s| s.as_str() == Some("fast")).then(|| "Faster responses".to_owned())
}

/// The CLI's version from `initialize`'s `userAgent` (`<client>/0.175.0 (Mac OS …) …`).
pub(super) fn version(agent: &str) -> Option<String> {
    let (_, rest) = agent.split_once('/')?;
    rest.split_whitespace().next().filter(|v| !v.is_empty()).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_entries_drop_and_the_cursor_is_followed() {
        let first = json!({"data": [
            {"id": "a", "model": "a", "displayName": "A", "hidden": false, "isDefault": true, "defaultReasoningEffort": "low",
             "supportedReasoningEfforts": [{"reasoningEffort": "low"}, {"reasoningEffort": "ultra"}, {"reasoningEffort": "zany"}]},
            {"id": "h", "model": "h", "displayName": "H", "hidden": true},
        ], "nextCursor": "c2"});
        let mut listing = Listing::default();
        let mut say = Vec::new();
        let agent = json!({"id": 1, "result": {"userAgent": "ccm/0.175.0 (Mac OS 27; arm64)"}}).to_string();
        assert!(listing.hear(&agent, &mut say).is_none());
        assert_eq!(say, [rpc::initialized(), rpc::request(2, "model/list", json!({}))]);
        say.clear();
        assert!(listing.hear(&json!({"id": 2, "result": first}).to_string(), &mut say).is_none());
        assert_eq!(say, [rpc::request(3, "model/list", json!({"cursor": "c2"}))]);
        let last =
            json!({"data": [{"id": "b", "displayName": "B", "description": "", "supportedReasoningEfforts": []}], "nextCursor": null});
        let info = listing.hear(&json!({"id": 3, "result": last}).to_string(), &mut say);
        let info = info.unwrap_or_else(|| panic!("the last page decides")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(info.version.as_deref(), Some("0.175.0"));
        assert_eq!(info.default_model.as_deref(), Some("a"));
        let ids: Vec<&str> = info.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"], "hidden left out, the CLI's order kept");
        assert_eq!(info.models[0].efforts, ["low", "ultra", "zany"], "a level outside EFFORTS keeps its place");
        assert_eq!((info.models[0].default_effort.as_deref(), info.models[1].description.as_deref()), (Some("low"), None));
    }

    #[test]
    fn a_later_page_refused_lists_nothing() {
        let mut listing = Listing::default();
        let mut say = Vec::new();
        let agent = json!({"id": 1, "result": {"userAgent": "ccm/0.175.0"}}).to_string();
        assert!(listing.hear(&agent, &mut say).is_none());
        let first = json!({"data": [{"id": "a", "displayName": "A", "hidden": false}], "nextCursor": "c2"});
        assert!(listing.hear(&json!({"id": 2, "result": first}).to_string(), &mut say).is_none());
        let refused = json!({"id": 3, "error": {"code": -32603, "message": "page gone"}}).to_string();
        assert_eq!(listing.hear(&refused, &mut say), Some(Err("page gone (-32603)".to_owned())), "no partial list");
    }

    #[test]
    fn a_refused_request_is_the_probes_error() {
        let refused = json!({"id": 1, "error": {"code": -32600, "message": "not now"}}).to_string();
        let got = Listing::default().hear(&refused, &mut Vec::new());
        assert_eq!(got, Some(Err("not now (-32600)".to_owned())));
    }

    #[test]
    fn service_tiers_parse_fast_description_and_default() {
        let page = models_page(&json!({"data": [
            {
                "id": "gpt-6.3-astra",
                "displayName": "GPT-6.3-Astra",
                "defaultReasoningEffort": "medium",
                "defaultServiceTier": "priority",
                "serviceTiers": [{"id": "priority", "name": "Fast", "description": "2x speed, increased usage"}]
            },
            {
                "id": "gpt-legacy",
                "displayName": "GPT-Legacy",
                "additionalSpeedTiers": ["fast"]
            },
            {
                "id": "gpt-plain",
                "displayName": "GPT-Plain"
            }
        ]}));
        assert_eq!(page.models[0].fast_description.as_deref(), Some("2x speed, increased usage"));
        assert_eq!(page.models[0].default_fast, Some(true));
        assert_eq!(page.models[1].fast_description.as_deref(), Some("Faster responses"));
        assert_eq!(page.models[1].default_fast, None);
        assert_eq!((page.models[2].fast_description.as_deref(), page.models[2].default_fast), (None, None));
    }
}
