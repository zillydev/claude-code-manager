//! A recording as a contract: whether a live request is the recorded one, once the ids ccm mints and the folder it works
//! in are bound to the recorded ones, and what the recording said back under the live ones.

use serde_json::{json, Map, Value};

use super::times::Times;

/// What a session's environment must not hold, since it replaces the service's whole: what ccm takes from every CLI it
/// starts because it names another session or program, and what one `opencode` tells the next, its password included.
const NOT_IN_ENVIRONMENT: &str = "\
    AGENT AI_AGENT ANTIGRAVITY_CONVERSATION_ID CLAUDECODE CLAUDE_CODE_BRIDGE_CHILD_HELD_TO_AUTO \
    CLAUDE_CODE_BRIDGE_SESSION_ID CLAUDE_CODE_CHILD_NOTES_DIR CLAUDE_CODE_CHILD_SESSION \
    CLAUDE_CODE_CHROME_MCP_ORG_DENIED CLAUDE_CODE_ENTRYPOINT CLAUDE_CODE_EVAL_INTERVIEW_SESSION \
    CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS CLAUDE_CODE_EXECPATH CLAUDE_CODE_HOST_WORKTREE \
    CLAUDE_CODE_HOST_WORKTREE_FENCE CLAUDE_CODE_INVOKED_SKILLS CLAUDE_CODE_LAUNCHED_BY_SESSION_IDS \
    CLAUDE_CODE_MESSAGING_SOCKET CLAUDE_CODE_MESSAGING_TOKEN CLAUDE_CODE_SESSION_ATTENDED CLAUDE_CODE_SESSION_ID \
    CLAUDE_CODE_SSE_PORT CLAUDE_CODE_STARTER_MAY_HOLD_CONNECTOR_FILE CLAUDE_EFFORT CLAUDE_PID CODEX_THREAD_ID OPENCODE \
    OPENCODE_CLIENT OPENCODE_CONFIG OPENCODE_CONFIG_CONTENT OPENCODE_PASSWORD OPENCODE_SERVER_PASSWORD \
    OPENCODE_SESSION_ID OPENCODE_TERMINAL";
/// The one variable a recording keeps of a session's environment, which is the recorder's own.
pub(super) const SESSION_VAR: &str = "CCM_SESSION_ID";

/// A recorded request.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Ask {
    pub method: String,
    pub path: String,
    /// `Null` for none.
    pub body: Value,
}

impl Ask {
    pub fn line(&self) -> String {
        format!("{} {}", self.method, self.path)
    }
}

/// What ccm makes up, so that a recording cannot foretell it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Session,
    Message,
    Prompt,
    Folder,
}

impl Kind {
    /// The start OpenCode insists on.
    fn prefix(self) -> &'static str {
        match self {
            Kind::Session => "ses_",
            Kind::Message => "msg_",
            Kind::Prompt => "",
            Kind::Folder => "/",
        }
    }

    /// What stands at pointer `at` of the body sent to a route ending in `call`.
    fn at(call: &str, at: &str) -> Option<Kind> {
        match (call, at) {
            ("session", "/id") => Some(Kind::Session),
            ("prompt" | "compact", "/id") => Some(Kind::Message),
            ("prompt", "/metadata/ccm/prompt") => Some(Kind::Prompt),
            ("session", "/location/directory") | ("move", "/directory") => Some(Kind::Folder),
            _ => None,
        }
    }
}

/// What of a recording is something else in its playing.
#[derive(Debug, Clone, Default)]
pub(super) struct Binds {
    /// Each recorded name of ccm's and the live one it stands for, one to one.
    names: Vec<(Kind, String, String)>,
    pub times: Times,
}

impl Binds {
    /// Binds `recorded` to `live` unless either stands for another already.
    pub fn bind(&mut self, kind: Kind, recorded: &str, live: &str) -> Result<(), String> {
        if let Some((_, _, bound)) = self.names.iter().find(|(k, r, _)| *k == kind && r == recorded) {
            return if bound == live { Ok(()) } else { Err(format!("expected {bound}, got {live}")) };
        }
        if let Some((_, other, _)) = self.names.iter().find(|(k, _, l)| *k == kind && l == live) {
            return Err(format!("{live} already stands for the recorded {other}, not for {recorded}"));
        }
        if live.len() <= kind.prefix().len() || !live.starts_with(kind.prefix()) {
            return Err(format!("expected a name like {recorded}, got {live:?}"));
        }
        self.names.push((kind, recorded.to_owned(), live.to_owned()));
        // The longest first, as one folder may lie in another.
        self.names.sort_by_key(|(_, recorded, _)| std::cmp::Reverse(recorded.len()));
        Ok(())
    }

    /// Whether `live` is `recorded`; if so what it names for the first time is bound, else what differs.
    pub fn take(&mut self, recorded: &Ask, live: &Ask) -> Result<(), String> {
        let mut binds = self.clone();
        binds.compare(recorded, live).map_err(|why| format!("{} is not the recorded {}: {why}", live.line(), recorded.line()))?;
        *self = binds;
        Ok(())
    }

    fn compare(&mut self, recorded: &Ask, live: &Ask) -> Result<(), String> {
        if recorded.method != live.method {
            return Err("another method".to_owned());
        }
        let ((route, query), (live_route, live_query)) = (split(&recorded.path), split(&live.path));
        let (segments, live_segments) = (route.split('/'), live_route.split('/'));
        if segments.clone().count() != live_segments.clone().count() {
            return Err("another path".to_owned());
        }
        for (segment, live) in segments.zip(live_segments) {
            self.same(&decode(segment), &decode(live))?;
        }
        if query.len() != live_query.len() {
            return Err("another query".to_owned());
        }
        for ((key, value), (live_key, live)) in query.iter().zip(&live_query) {
            if key != live_key {
                return Err(format!("expected ?{key}, got ?{live_key}"));
            }
            if key == "location[directory]" { self.bind(Kind::Folder, value, live) } else { self.same(value, live) }
                .map_err(|why| format!("at ?{key}: {why}"))?;
        }
        let call = route.rsplit('/').next().unwrap_or_default();
        if call == "environment" {
            return self.environment(&recorded.body, &live.body);
        }
        self.body(call, &recorded.body, &live.body, "")
    }

    fn body(&mut self, call: &str, recorded: &Value, live: &Value, at: &str) -> Result<(), String> {
        let said = |why: String| format!("at {}: {why}", if at.is_empty() { "/" } else { at });
        match (recorded, live) {
            (Value::String(r), Value::String(l)) => match Kind::at(call, at) {
                Some(kind) => self.bind(kind, r, l).map_err(said),
                None => self.same(r, l).map_err(said),
            },
            (Value::Object(r), Value::Object(l)) => {
                for key in r.keys().chain(l.keys().filter(|key| !r.contains_key(*key))) {
                    let at = format!("{at}/{key}");
                    match (r.get(key), l.get(key)) {
                        (Some(r), Some(l)) => self.body(call, r, l, &at)?,
                        (r, l) => return Err(format!("at {at}: expected {}, got {}", shown(r), shown(l))),
                    }
                }
                Ok(())
            }
            (Value::Array(r), Value::Array(l)) if r.len() == l.len() => {
                r.iter().zip(l).enumerate().try_for_each(|(n, (r, l))| self.body(call, r, l, &format!("{at}/{n}")))
            }
            _ if recorded == live => Ok(()),
            _ => Err(said(format!("expected {recorded}, got {live}"))),
        }
    }

    /// Everything else in it is the environment of whoever recorded, so only what any must be is asked of it.
    fn environment(&self, recorded: &Value, live: &Value) -> Result<(), String> {
        let variables = &live["variables"];
        let text = |variables: &Value, key: &str| variables[key].as_str().unwrap_or_default().to_owned();
        self.same(&text(&recorded["variables"], SESSION_VAR), &text(variables, SESSION_VAR)).map_err(|why| format!("{SESSION_VAR}: {why}"))?;
        if text(variables, "PATH").is_empty() {
            return Err("PATH is not set, and no command is found without it".to_owned());
        }
        if let Some(key) = NOT_IN_ENVIRONMENT.split_whitespace().find(|key| variables.get(key).is_some()) {
            return Err(format!("{key} is set, which names another session or program"));
        }
        if let Some((key, value)) = variables.as_object().into_iter().flatten().find(|(_, value)| !value.is_string()) {
            return Err(format!("{key} is no text but {value}"));
        }
        if *live == json!({ "variables": variables }) { Ok(()) } else { Err(format!("it holds more than variables: {live}")) }
    }

    fn same(&self, recorded: &str, live: &str) -> Result<(), String> {
        let expected = self.live_text(recorded);
        if expected == live { Ok(()) } else { Err(format!("expected {expected:?}, got {live:?}")) }
    }

    /// Whether ccm named `live` before.
    pub fn has(&self, kind: Kind, live: &str) -> bool {
        self.names.iter().any(|(k, _, bound)| *k == kind && bound == live)
    }

    /// `recorded` as ccm is to hear it.
    pub fn live(&self, recorded: &Value) -> Value {
        match recorded {
            Value::String(text) => Value::String(self.live_text(text)),
            Value::Number(number) => number.as_i64().map_or_else(|| recorded.clone(), |number| json!(self.times.live(number))),
            Value::Array(items) => items.iter().map(|item| self.live(item)).collect(),
            Value::Object(fields) => Value::Object(fields.iter().map(|(key, value)| (key.clone(), self.live(value))).collect::<Map<_, _>>()),
            other => other.clone(),
        }
    }

    fn live_text(&self, text: &str) -> String {
        // A prompt's id may be as short as `p1`, so it stands for itself alone.
        if let Some((.., live)) = self.names.iter().find(|(kind, recorded, _)| *kind == Kind::Prompt && recorded == text) {
            return live.clone();
        }
        swap(text, self.names.iter().filter(|(kind, ..)| *kind != Kind::Prompt).map(|(_, recorded, live)| (recorded.as_str(), live.as_str())))
    }
}

/// `text` with each `from` in it that is no part of a longer name as its `to`; the first that fits is taken.
pub(super) fn swap<'a>(text: &str, names: impl Iterator<Item = (&'a str, &'a str)> + Clone) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(next) = rest.chars().next() {
        let ends = |after: &str| !after.starts_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_');
        let met = names.clone().find_map(|(from, to)| rest.strip_prefix(from).filter(|after| ends(after)).map(|after| (to, after)));
        match met {
            Some((to, after)) => {
                out.push_str(to);
                rest = after;
            }
            None => {
                out.push(next);
                rest = &rest[next.len_utf8()..];
            }
        }
    }
    out
}

fn shown(value: Option<&Value>) -> String {
    value.map_or_else(|| "nothing".to_owned(), Value::to_string)
}

/// A path's route, and its query decoded.
pub(super) fn split(path: &str) -> (&str, Vec<(String, String)>) {
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let pairs = query.split('&').filter(|pair| !pair.is_empty()).map(|pair| pair.split_once('=').unwrap_or((pair, "")));
    (route, pairs.map(|(key, value)| (decode(key), decode(value))).collect())
}

fn decode(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [byte, after @ ..] = rest {
        let code = (*byte == b'%').then(|| text.get(text.len() - after.len()..)?.get(..2)).flatten();
        let code = code.and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(code.unwrap_or(*byte));
        rest = if code.is_some() { &after[2..] } else { after };
    }
    String::from_utf8_lossy(&out).into_owned()
}
