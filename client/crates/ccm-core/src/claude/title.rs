//! The title Claude generates for a session ccm runs. `claude -p` (entrypoint `sdk-cli`) never titles one itself, so
//! while the session file holds no title ccm asks with `generate_session_title` and `persist`: as soon as Claude starts
//! a typed prompt (it answers mid-turn, in about two seconds on 2.1.337), and again once a model turn ends while still
//! untitled. Claude writes the `ai-title` line the session list reads, and answers with a rename or an earlier title
//! untouched instead of making one.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;

use ccm_domain::backend::chat::PromptId;
use ccm_domain::naming::UserLine;
use ccm_domain::session::Provider;
use claude_code_manager_core::session::event::{Event, MessageContent, UserBlock};
use serde_json::Value;

use crate::driver::{DriverSpec, TitleHint};

/// Answers without a title (a prompt too short to name, a failed call, a CLI without the request) before ccm stops.
const TRIES: u8 = 3;
/// Characters of a prompt sent as the description: Claude cuts its input to this many.
const DESCRIPTION_MAX: usize = 2000;

/// Claude's own switches off its title call, which an explicit `generate_session_title` would go around. Only the
/// CLI's process environment is read: the same keys in the user's `settings.json` `env` are not seen.
const OPT_OUTS: [&str; 2] = ["CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "CLAUDE_CODE_DISABLE_TERMINAL_TITLE"];

/// Whether the environment a CLI started from `spec` gets (the spec's own, else this process's) turns Claude's
/// titling off: ccm's automatic asks, an untitled session's `ai-title` and a new fork's alias, then ask nothing.
pub fn titles_opted_out(spec: &DriverSpec) -> bool {
    let var = |key: &str| match spec.env.iter().rev().find(|(k, _)| k == key) {
        Some((_, v)) => Some(v.clone()),
        None if spec.env_remove.iter().any(|k| k == key) => None,
        None => std::env::var(key).ok(),
    };
    OPT_OUTS.iter().any(|key| var(key).is_some_and(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "false")))
}

/// What a session's file says to title it with: `None` once it holds a rename or a generated title, or when it is a
/// fork (a `forkedFrom` stamp or a `derived-from` line), whose first prompt is its parent's and whose alias ccm
/// generates from its own turns instead; else its first typed prompt. An unreadable file still asks, since Claude
/// answers a title the file holds untouched.
pub fn title_hint(file: &Path) -> Option<TitleHint> {
    let Ok(file) = std::fs::File::open(file) else { return Some(TitleHint::default()) };
    let mut first_prompt = None;
    for line in BufReader::new(file).split(b'\n') {
        let Ok(line) = line else { break };
        let Ok(line) = std::str::from_utf8(&line) else { continue };
        // Past the first prompt only title and fork lines matter, and one can come anywhere, so every other line skips
        // the parse.
        let marks = ["ai-title", "custom-title", "forkedFrom", "derived-from"];
        if first_prompt.is_some() && !marks.iter().any(|m| line.contains(m)) {
            continue;
        }
        match serde_json::from_str::<Event>(line) {
            Ok(Event::AiTitle(t)) if !t.ai_title.trim().is_empty() => return None,
            Ok(Event::CustomTitle(t)) if !t.custom_title.trim().is_empty() => return None,
            Ok(Event::DerivedFrom(_)) => return None,
            Ok(ev) if ev.forked_from_session().is_some() => return None,
            Ok(ev) if first_prompt.is_none() => first_prompt = typed_prompt(&ev),
            _ => {}
        }
    }
    Some(TitleHint { first_prompt, asker: None })
}

/// A main-chain prompt the user typed, cut to `DESCRIPTION_MAX`; never a command, a tool result or CLI machinery.
fn typed_prompt(ev: &Event) -> Option<String> {
    let Event::User(u) = ev else { return None };
    let tool_result =
        matches!(&u.message.content, MessageContent::Blocks(b) if b.iter().any(|b| matches!(b, UserBlock::ToolResult { .. })));
    if u.is_meta == Some(true) || u.is_compact_summary == Some(true) || u.is_sidechain || tool_result {
        return None;
    }
    UserLine::classify(Provider::Claude, &u.message.content.text()).typed().map(|t| t.chars().take(DESCRIPTION_MAX).collect())
}

#[derive(Debug, Default)]
pub(super) struct Title {
    wanted: bool,
    asking: bool,
    tries: u8,
    /// What to ask with: the session's first prompt (from its file, else the first model turn's), replaced by a later
    /// one only once Claude finds it too short.
    description: Option<String>,
    /// Each prompt's text by its uuid while the session is untitled, until its turn ends.
    prompts: HashMap<String, String>,
}

impl Title {
    /// A title to ask for, first with `first_prompt` when there is one; the default asks nothing.
    pub(super) fn wanted(first_prompt: Option<String>) -> Title {
        Title { wanted: true, description: first_prompt, ..Title::default() }
    }

    pub(super) fn prompt(&mut self, prompt: &PromptId, text: &str) {
        if self.wanted && !text.trim().is_empty() {
            self.prompts.insert(prompt.0.clone(), text.chars().take(DESCRIPTION_MAX).collect());
        }
    }

    /// Claude started `prompt`'s turn: the description to ask with at once, while untitled and no ask is out. Only a
    /// typed prompt asks, as a slash command may never reach the model; it is then asked with and not again at its
    /// turn's end.
    pub(super) fn started(&mut self, prompt: &str) -> Option<String> {
        if !self.wanted || self.asking {
            return None;
        }
        if self.description.is_none() {
            let text = self.prompts.get(prompt).filter(|t| UserLine::classify(Provider::Claude, t).typed().is_some())?;
            self.description = Some(text.clone());
            self.prompts.remove(prompt);
        }
        self.ask()
    }

    /// A `result` line: the description to ask with, when a model turn ended while untitled and no ask is out. An
    /// interrupted or failed turn asks too, since its prompt still says what the session is; a local command never does.
    pub(super) fn turn_ended(&mut self, result: &Value) -> Option<String> {
        let ids = result.get("user_message_uuids").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        let texts: Vec<String> = ids.filter_map(|id| self.prompts.remove(id)).collect();
        if !self.wanted || result.get("num_turns").and_then(Value::as_u64) == Some(0) {
            return None;
        }
        if self.description.is_none() {
            self.description = texts.into_iter().next();
        }
        if self.asking {
            return None;
        }
        self.ask()
    }

    fn ask(&mut self) -> Option<String> {
        let description = self.description.clone()?;
        self.asking = true;
        self.tries += 1;
        Some(description)
    }

    /// Claude's answer: a title ends the asking, and so does the last of `TRIES` answers without one. `null` means the
    /// description was too short to name, so the next turn's prompt is asked with; a refusal keeps it for a retry.
    pub(super) fn answered(&mut self, title: Option<&str>, refused: bool) {
        self.asking = false;
        if title.is_some_and(|t| !t.trim().is_empty()) || self.tries >= TRIES {
            self.wanted = false;
            self.description = None;
            self.prompts.clear();
        } else if !refused {
            self.description = None;
        }
    }
}
