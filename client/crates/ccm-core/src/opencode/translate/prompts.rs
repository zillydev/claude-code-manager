//! ccm's prompts from the send to the turn that takes them. Each carries its `PromptId` in its metadata, which the
//! service keeps, so it is known again after any restart; a `/command` cannot, and is known by what it puts in the inbox.

use ccm_domain::backend::chat::{ChatEvent, ImageAttachment, PromptId, PromptStage};
use claude_code_manager_core::store::opencode::ids::message_uuid;
use serde_json::{Value, json};

use super::calls::{For, Timer, ms};
use super::turn::{Owner, Stop, Taken, error_message};
use super::{Out, Stamp, Translator};
use crate::opencode::api::{self, Request};
use crate::opencode::lists::COMPACT;
use crate::timing;
use crate::util::str_at;

/// Why a prompt that was sent comes back though nobody here stopped it.
const PARKED: &str = "Another OpenCode window stopped this before it started.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Plain,
    /// `/compact`. `theirs`: another client's compaction waited already, and ours is that one.
    Compact {
        theirs: bool,
    },
    /// A command of the folder's, whose prompt the service writes.
    Command,
}

/// A prompt the service has not taken into a turn.
#[derive(Debug)]
pub(super) struct Sent {
    pub prompt: PromptId,
    text: String,
    pub kind: Kind,
    /// The message it becomes; empty until a command's is seen.
    pub message: String,
    request: Request,
    /// To be posted once it is known whose the open turn is.
    pub asking: bool,
    /// The id of the call that posted it last; 0 before the first.
    pub post: u64,
    /// When it was first posted.
    said_ms: i64,
    /// When the service was first known to have it.
    pub had_ms: Option<i64>,
    /// A call to take it back went out.
    pub withdrawn: bool,
    /// Taken back because it waited in an idle session.
    parked: bool,
    /// What the user reads when it comes back so; nothing where the failure of a turn that did not get to it was told.
    why: Option<String>,
}

impl Sent {
    /// The service has it.
    pub fn arrived(&mut self, now: i64) {
        self.asking = false;
        self.had_ms.get_or_insert(now);
    }

    /// A command that was posted and made no prompt so far.
    fn is_silent(&self) -> bool {
        self.kind == Kind::Command && self.message.is_empty() && !self.asking
    }

    /// Since when the service has a command that made no prompt so far.
    pub fn silent_since(&self) -> Option<i64> {
        self.had_ms.filter(|_| self.is_silent())
    }
}

/// What an item of the inbox, or the row it became, says of who sent it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Item {
    pub ours: Option<PromptId>,
    /// Somebody else sent it: a prompt, or a compaction that nobody signs.
    foreign: bool,
    /// The background job whose result it is.
    job: Option<String>,
}

impl Item {
    /// `at` holds the `metadata`: an item's payload, or a row. A compaction the turn made by itself has a row alone.
    pub fn read(kind: &str, at: &Value) -> Item {
        let metadata = &at["metadata"];
        Item {
            ours: metadata["ccm"]["prompt"].as_str().map(|p| PromptId(p.to_owned())),
            foreign: kind == "user" || (kind == "compaction" && str_at(at, "reason") != Some("auto")),
            // A `/goal` has a `source` too, and is no job.
            job: metadata.get("source").and_then(|_| ["shellID", "childID"].iter().find_map(|k| str_at(metadata, k))).map(str::to_owned),
        }
    }

    /// Whether it can be what a `/command` of ours made: a prompt or a note of the service's own that nobody signed.
    fn unsigned(&self, kind: &str) -> bool {
        self.ours.is_none() && self.job.is_none() && matches!(kind, "user" | "synthetic")
    }
}

pub(super) fn stage(prompt: &PromptId, stage: PromptStage) -> ChatEvent {
    ChatEvent::Prompt { prompt: prompt.clone(), stage }
}

impl Translator {
    pub(super) fn send(&mut self, out: &mut Out, prompt: PromptId, text: String, images: Vec<ImageAttachment>, now: i64) {
        let message = self.mint.message(now);
        let (kind, request) = self.request_for(&prompt, &text, &images, &message);
        let message = if kind == Kind::Command { String::new() } else { message };
        self.ours.push(Sent {
            prompt,
            text,
            kind,
            message,
            request,
            asking: true,
            post: 0,
            said_ms: now,
            had_ms: None,
            withdrawn: false,
            parked: false,
            why: Some(PARKED.to_owned()),
        });
        self.post_or_ask(out, now);
    }

    fn request_for(&self, prompt: &PromptId, text: &str, images: &[ImageAttachment], message: &str) -> (Kind, Request) {
        let files: Vec<Value> = images.iter().map(|i| json!({"uri": format!("data:{};base64,{}", i.media_type, i.base64)})).collect();
        let mut body = json!({"id": message, "text": text, "metadata": {"ccm": {"prompt": prompt.0}}});
        if let Some(typed) = text.strip_prefix('/') {
            let (name, args) = typed.split_once(char::is_whitespace).unwrap_or((typed, ""));
            if name == COMPACT {
                return (Kind::Compact { theirs: false }, api::compact(&self.session, message));
            }
            if self.lists.has_command(name) {
                let mut body = json!({"name": name, "text": args.trim_start()});
                if !files.is_empty() {
                    body["files"] = json!(files);
                }
                return (Kind::Command, api::command(&self.session, body));
            }
            if let Some(skill) = self.lists.skill(name) {
                let end = name.encode_utf16().count() + 1;
                body["skills"] = json!([{"id": skill, "mention": {"start": 0, "end": end, "text": format!("/{name}")}}]);
            }
        }
        if !files.is_empty() {
            body["files"] = json!(files);
        }
        (Kind::Plain, api::prompt(&self.session, body))
    }

    /// Posts every prompt that waited to know whose the turn is, in order.
    pub(super) fn post_asking(&mut self, out: &mut Out, now: i64) {
        self.who = None;
        self.calls.unset(Timer::Active);
        for at in 0..self.ours.len() {
            if !self.ours[at].asking {
                continue;
            }
            let (prompt, request) = (self.ours[at].prompt.clone(), self.ours[at].request.clone());
            let post = self.call(out, request, For::Post(prompt.clone()));
            let sent = &mut self.ours[at];
            if sent.post == 0 {
                sent.said_ms = now;
            }
            (sent.asking, sent.post) = (false, post);
            if !sent.message.is_empty() {
                out.events.push(ChatEvent::PromptSettled { prompt: prompt.clone(), uuid: message_uuid(&sent.message).to_string() });
            }
            if self.turn.is_some() {
                out.events.push(stage(&prompt, PromptStage::Steering));
            }
        }
    }

    /// The prompts no call was made for. One whose call got no answer may be with the service and stays, to be taken back.
    pub(super) fn take_unsent(&mut self) -> Vec<Sent> {
        let (unsent, posted) = std::mem::take(&mut self.ours).into_iter().partition(|s| s.asking && s.post == 0);
        self.ours = posted;
        self.ours.iter_mut().for_each(|s| s.asking = false);
        unsent
    }

    /// The answer to the call that posted `prompt`.
    pub(super) fn posted(&mut self, out: &mut Out, prompt: &PromptId, status: u16, body: &Value, now: i64) {
        let bound = str_at(&body["data"], "id").unwrap_or_default();
        // One that waited already may be an earlier one of ours.
        let ours = self.ours.iter().any(|s| s.message == bound && s.kind != Kind::Compact { theirs: true });
        let Some(sent) = self.ours.iter_mut().find(|s| s.prompt == *prompt) else { return };
        // A compaction posted again whose first post arrived after all.
        let had = status == 409 && matches!(sent.kind, Kind::Compact { .. });
        if !had && !(200..300).contains(&status) {
            let reason = str_at(body, "message").unwrap_or("OpenCode refused this prompt").to_owned();
            return self.let_go(out, prompt, Some(reason), now);
        }
        sent.arrived(now);
        if matches!(sent.kind, Kind::Compact { .. }) && !bound.is_empty() && bound != sent.message {
            (sent.message, sent.kind) = (bound.to_owned(), Kind::Compact { theirs: !ours });
            if sent.withdrawn && !ours {
                // Stopped meanwhile: the other client's goes on without it.
                return self.let_go(out, prompt, None, now);
            }
            out.events.push(ChatEvent::PromptSettled { prompt: prompt.clone(), uuid: message_uuid(bound).to_string() });
        }
    }

    pub(super) fn enqueued(&mut self, out: &mut Out, data: &Value, now: i64) {
        let Some(message) = str_at(data, "inboxID") else { return };
        let kind = str_at(&data["item"], "type").unwrap_or_default();
        let item = Item::read(kind, &data["item"]["payload"]);
        if let Some(sent) = self.ours.iter_mut().find(|s| s.message == message) {
            sent.arrived(now);
        } else if item.unsigned(kind) {
            self.bind_command(out, message, now, now);
        }
        self.inbox.insert(message.to_owned(), item);
    }

    /// Whether a command of ours that made no prompt was at work at `at`.
    pub(super) fn ran_command(&self, at: i64) -> bool {
        self.ours.iter().any(|s| s.is_silent() && s.said_ms <= at)
            || self.family.commands.iter().any(|(from, to)| (from..=to).contains(&&at))
    }

    /// `sent` is waited for no longer. What a command started may be heard of only later.
    pub(super) fn note_command(&mut self, sent: &Sent, now: i64) {
        if sent.is_silent() {
            self.family.commands.push((sent.said_ms, now));
        }
    }

    /// Takes `message`, made at `at` by nobody known, for the prompt of the oldest command that has none.
    pub(super) fn bind_command(&mut self, out: &mut Out, message: &str, at: i64, now: i64) {
        let Some(sent) = self.ours.iter_mut().find(|s| s.is_silent() && s.said_ms <= at) else { return };
        message.clone_into(&mut sent.message);
        sent.arrived(now);
        out.events.push(ChatEvent::PromptSettled { prompt: sent.prompt.clone(), uuid: message_uuid(message).to_string() });
        if sent.withdrawn {
            self.withdraw_call(out, message);
        }
    }

    pub(super) fn is_unsigned(kind: &str, row: &Value) -> bool {
        Item::read(kind, row).unsigned(kind) && row["metadata"]["notice"].is_null()
    }

    /// A command that made no prompt within a second did what it does without a turn.
    pub(super) fn command_ran(&mut self, out: &mut Out, now: i64) {
        let limit = now - ms(timing::OPENCODE_LOOK);
        let ran: Vec<Sent> = self.ours.extract_if(.., |s| s.silent_since().is_some_and(|at| at <= limit)).collect();
        if ran.is_empty() {
            return;
        }
        ran.iter().for_each(|s| self.note_command(s, now));
        let over = self.turn.is_none() && self.ours.is_empty() && self.stop.is_none();
        if over {
            out.events.push(ChatEvent::TurnEnded { ok: true, interrupted: false, local: true, text: None });
        }
        out.events.extend(ran.iter().map(|s| stage(&s.prompt, PromptStage::Completed)));
        if over {
            self.idle_if_done(out, now);
        }
    }

    pub(super) fn inbox_cancelled(&mut self, out: &mut Out, message: &str, now: i64) {
        let item = self.inbox.remove(message).unwrap_or_default();
        self.forget_returned(message, &item);
        while let Some(sent) = self.ours.iter().find(|s| s.message == message) {
            let (prompt, why) = (sent.prompt.clone(), sent.why.clone().filter(|_| sent.parked));
            // One notice says it for all that waited.
            let last = self.ours.iter().filter(|s| s.parked).count() == 1;
            self.let_go(out, &prompt, why.filter(|_| last), now);
        }
    }

    /// An item went into the turn that runs.
    pub(super) fn delivered(&mut self, out: &mut Out, message: &str, stamp: Stamp, now: i64) {
        // Every item's arrival was heard or read, but for one that is not worth guessing whose it is.
        let item = self.inbox.remove(message).unwrap_or(Item { foreign: true, ..Item::default() });
        if self.turn.is_none() {
            if self.owed.is_some() {
                return self.own(self.owner_of(message, &item));
            }
            self.begin(out, stamp, now);
        }
        let stopping = self.stop.is_some();
        self.deliver(out, message, &item, now);
        if !stopping && self.stop.is_some() {
            self.interrupt_turn(out);
        }
    }

    /// Counts `message` to the open turn. Said again it changes nothing.
    pub(super) fn deliver(&mut self, out: &mut Out, message: &str, item: &Item, now: i64) {
        let before = self.ours.len();
        // Several, where two compactions became one.
        while let Some(at) = self.ours.iter().position(|s| s.message == message) {
            self.take_prompt(out, at, now);
        }
        let Some(turn) = self.turn.as_mut().filter(|t| !t.has(message)) else { return };
        turn.messages.push(message.to_owned());
        if self.ours.len() < before {
            return;
        }
        self.own(self.owner_of(message, item));
        if !self.forget_returned(message, item) {
            return;
        }
        let Some(turn) = &mut self.turn else { return };
        if self.stop.is_none() && turn.owner == Owner::Ours {
            // Its text is in the box again: it must not be answered as well. What waits would never run after that.
            self.stop = Some(Stop { met: true, ..Stop::default() });
            self.take_back(out);
        }
    }

    /// Whether the text of the prompt that became `message` is in the box again.
    pub(super) fn is_returned(&self, message: &str, item: &Item) -> bool {
        self.returned.contains_key(message) || item.ours.as_ref().is_some_and(|p| self.returned.contains_key(&p.0))
    }

    /// The service has done with it, whether it ran.
    fn forget_returned(&mut self, message: &str, item: &Item) -> bool {
        let signed = item.ours.as_ref().is_some_and(|p| self.returned.remove(&p.0).is_some());
        self.returned.remove(message).is_some() || signed
    }

    /// Whose a turn is that was given `item`, which became `message`.
    pub(super) fn owner_of(&self, message: &str, item: &Item) -> Owner {
        match item {
            _ if self.is_returned(message, item) => Owner::Ours,
            Item { ours: Some(_), .. } => Owner::Ours,
            Item { job: Some(job), .. } => self.job_owner(job),
            Item { foreign: true, .. } => Owner::Shared,
            Item { .. } => Owner::Unknown,
        }
    }

    fn take_prompt(&mut self, out: &mut Out, at: usize, now: i64) {
        let sent = self.ours.remove(at);
        let Some(turn) = &mut self.turn else { return };
        let first = turn.prompts.is_empty();
        out.events.push(stage(&sent.prompt, if first { PromptStage::Started } else { PromptStage::Steered }));
        out.events.push(ChatEvent::PromptSettled { prompt: sent.prompt.clone(), uuid: message_uuid(&sent.message).to_string() });
        turn.prompts.push(Taken { prompt: sent.prompt, message: sent.message, text: sent.text });
        if let Some(stop) = &mut self.stop {
            stop.met = true;
        }
        self.own(if sent.kind == (Kind::Compact { theirs: true }) { Owner::Shared } else { Owner::Ours });
        self.activity(out, Some("requesting"), now);
    }

    /// The service will never run `prompt`: it goes back to the box, once a Stop under way has settled.
    pub(super) fn let_go(&mut self, out: &mut Out, prompt: &PromptId, reason: Option<String>, now: i64) {
        if let Some(at) = self.ours.iter().position(|s| s.prompt == *prompt) {
            let sent = self.ours.remove(at);
            self.note_command(&sent, now);
        }
        self.cancel(out, prompt.clone(), reason);
        if self.stop.is_none() {
            self.idle_if_done(out, now);
        }
    }

    pub(super) fn cancel(&mut self, out: &mut Out, prompt: PromptId, reason: Option<String>) {
        match &mut self.stop {
            Some(stop) => {
                let at = stop.cancelled.len() - stop.unsent;
                stop.cancelled.insert(at, prompt);
            }
            None => {
                out.events.push(stage(&prompt, PromptStage::Cancelled));
                out.events.extend(reason.map(refused));
            }
        }
    }

    /// Takes back every prompt the service has and no turn took, oldest first.
    pub(super) fn take_back(&mut self, out: &mut Out) {
        let mut theirs = Vec::new();
        for at in 0..self.ours.len() {
            let sent = &mut self.ours[at];
            if sent.asking || std::mem::replace(&mut sent.withdrawn, true) {
                continue;
            }
            let message = sent.message.clone();
            if sent.kind == (Kind::Compact { theirs: true }) {
                theirs.push(sent.prompt.clone());
            } else if !message.is_empty() {
                self.withdraw_call(out, &message);
            }
        }
        self.ours.retain(|s| !theirs.contains(&s.prompt));
        for prompt in theirs {
            self.cancel(out, prompt, None);
        }
    }

    /// Takes back those of our waiting prompts that `which` names: no turn starts for them any more, and they would run
    /// with whatever wakes the session next. The newest first, as each goes back on top of the box.
    pub(super) fn park(&mut self, out: &mut Out, which: impl Fn(&Sent) -> bool, now: i64) {
        for at in (0..self.ours.len()).rev() {
            let sent = &mut self.ours[at];
            if sent.asking || sent.withdrawn || sent.message.is_empty() || !which(sent) {
                continue;
            }
            if sent.kind == (Kind::Compact { theirs: true }) {
                let (prompt, why) = (sent.prompt.clone(), sent.why.clone());
                self.let_go(out, &prompt, why, now);
                continue;
            }
            (sent.withdrawn, sent.parked) = (true, true);
            let message = sent.message.clone();
            self.withdraw_call(out, &message);
        }
    }

    /// A turn failed with `error` before it got to the prompts that wait, and the service starts none for those it failed
    /// over. `told`: the user reads of the failure as the turn's.
    pub(super) fn not_reached(&mut self, error: &Value, told: bool) {
        let failed_ms = self.ended.0;
        for sent in self.ours.iter_mut().filter(|s| s.post != 0 && s.said_ms <= failed_ms) {
            sent.why = (!told).then(|| error_message(error).to_owned());
        }
    }

    /// Posts `prompt` again, whose post got no answer and which was found nowhere, unless it was stopped since. A command
    /// takes no id, so it may run already.
    pub(super) fn post_again(&mut self, out: &mut Out, prompt: &PromptId, now: i64) {
        let over = self.stop.is_some() || self.closing;
        let Some(sent) = self.ours.iter_mut().find(|s| s.prompt == *prompt && s.had_ms.is_none()) else { return };
        if sent.kind == Kind::Command || (over && !sent.withdrawn) {
            return self.let_go(out, prompt, None, now);
        }
        if sent.withdrawn {
            return;
        }
        sent.asking = true;
        self.post_or_ask(out, now);
    }
}

pub(super) fn refused(reason: String) -> ChatEvent {
    ChatEvent::Refused { what: "send".into(), reason }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_says_whether_somebody_else_sent_it() {
        let read = |kind: &str, at: Value| {
            let item = Item::read(kind, &at);
            (item.foreign, item.unsigned(kind))
        };
        assert_eq!(read("user", json!({"text": "x"})), (true, true), "a terminal's, or what a command made");
        assert!(!read("user", json!({"metadata": {"ccm": {"prompt": "p1"}}})).1);
        assert_eq!(read("compaction", json!({"reason": "manual"})), (true, false));
        assert_eq!(read("compaction", json!({"reason": "auto"})), (false, false), "the turn made it by itself");
        assert_eq!(read("synthetic", json!({"metadata": {"source": "shell", "shellID": "sh_1"}})), (false, false), "a job's result");
        assert_eq!(read("synthetic", json!({"metadata": {"source": "goal", "goalID": "g"}})), (false, true), "what `/goal` made");
    }
}
