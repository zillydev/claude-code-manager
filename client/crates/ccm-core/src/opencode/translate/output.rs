//! What a running command prints, read as it comes: the service sends no event for it.

use ccm_domain::backend::chat::ChatEvent;
use serde_json::Value;

use super::calls::{For, Timer, ms};
use super::{Out, Translator};
use crate::opencode::api;
use crate::timing;
use crate::util::str_at;

#[derive(Debug)]
pub(super) struct Shell {
    id: String,
    /// The call that runs it, by its id in the transcript.
    pub tool_id: String,
    cursor: u64,
    pub asking: bool,
}

impl Translator {
    /// The call names what it started: a command, whose output is then read, or a subagent.
    pub(super) fn call_started(&mut self, out: &mut Out, message: &str, data: &Value, now: i64) {
        let Some(call) = str_at(data, "id") else { return };
        let (metadata, tool_id) = (&data["metadata"], self.stream.tool_id(message, call));
        self.jobs_started(out, tool_id.as_deref(), metadata);
        let read = |shell: &str| self.stream.shells.iter().any(|s| s.id == shell);
        if let Some(shell) = str_at(metadata, "shellID").filter(|shell| !read(shell))
            && let Some(tool_id) = tool_id.filter(|_| self.stream.runs(message, call))
        {
            self.stream.shells.push(Shell { id: shell.to_owned(), tool_id, cursor: 0, asking: false });
            self.watch_output(now);
        }
    }

    pub(super) fn watch_output(&mut self, now: i64) {
        if self.stream.shells.iter().any(|s| !s.asking) {
            self.calls.set(Timer::Output, now + ms(timing::OPENCODE_OUTPUT));
        }
    }

    pub(super) fn read_output(&mut self, out: &mut Out) {
        for at in 0..self.stream.shells.len() {
            let shell = &mut self.stream.shells[at];
            if !std::mem::replace(&mut shell.asking, true) {
                let (id, cursor) = (shell.id.clone(), shell.cursor);
                self.call(out, api::output(&id, cursor, &self.folder), For::Output(id.clone()));
            }
        }
    }

    pub(super) fn output_lost(&mut self, shell: &str, now: i64) {
        self.stream.shells.iter_mut().filter(|s| s.id == shell).for_each(|s| s.asking = false);
        self.watch_output(now);
    }

    pub(super) fn output_read(&mut self, out: &mut Out, shell: &str, data: Option<&Value>, now: i64) {
        let Some(at) = self.stream.shells.iter().position(|s| s.id == shell) else { return };
        let Some(data) = data else {
            self.stream.shells.remove(at);
            return;
        };
        let shell = &mut self.stream.shells[at];
        (shell.asking, shell.cursor) = (false, data["cursor"].as_u64().unwrap_or(shell.cursor));
        let text = str_at(data, "output").unwrap_or_default().to_owned();
        if !text.is_empty() {
            out.events.push(ChatEvent::ToolOutputDelta { tool_id: shell.tool_id.clone(), text });
        }
        self.watch_output(now);
    }
}
