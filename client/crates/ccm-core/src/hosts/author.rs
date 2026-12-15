//! What the host adds to its drivers' events before any window hears them, and what it keeps outside itself after a
//! pass: the activity row stamped with the turn's clock and end, a failure's prompt texts, the pending prompts and each
//! provider's info.

use std::collections::BTreeSet;

use ccm_domain::Event;
use ccm_domain::backend::chat::{ChatEvent, ChatInfo, PromptId};
use ccm_domain::machines::host::between_turns;
use ccm_domain::machines::queue::Stage;
use ccm_domain::session::SessionId;

use super::step::Step;

type PendingWrite = (SessionId, Vec<(PromptId, String)>, Option<String>, Vec<PromptId>);

impl Step<'_> {
    /// Completes `event` as the host knows it: an `Activity` gets the turn's clock, end and detached work, and a
    /// `Failure` its prompts' texts. Returns the activity row to send after an event that changed it without being one
    /// (a turn's start or end, detached work).
    pub(super) fn author(&mut self, session: &SessionId, event: &mut ChatEvent) -> Option<ChatEvent> {
        let now = (self.inner.stores.clock)();
        let s = self.st.sessions.get_mut(session)?;
        let changed = s.clock.event(event, now);
        match event {
            ChatEvent::Activity { activity } => {
                s.step = std::mem::take(activity);
                *activity = s.clock.stamp(s.step.clone());
                None
            }
            ChatEvent::Failure { failure } => {
                if failure.texts.is_empty() {
                    failure.texts = s.texts(&failure.prompts);
                }
                None
            }
            // A CLI that could not list its models (Codex's `model/list` failed) leaves the ones known in place.
            ChatEvent::Info { info } if info.models.is_empty() => {
                let known = s.info.as_ref().filter(|i| !i.models.is_empty()).or_else(|| self.st.infos.get(&info.provider));
                info.models = known.map(|i| i.models.clone()).unwrap_or_default();
                None
            }
            // The host is gone, and its row with it.
            ChatEvent::Exit { .. } => None,
            _ if changed => {
                if matches!(event, ChatEvent::TurnEnded { .. }) {
                    s.step = between_turns(&s.step);
                }
                let row = s.clock.stamp(s.step.clone());
                (row != s.activity).then(|| {
                    s.activity = row.clone();
                    ChatEvent::Activity { activity: row }
                })
            }
            _ => None,
        }
    }

    /// Notes what a provider's CLI said of itself, without the session it named; a change, a host's report included,
    /// reaches every session standing in with it, so a never-hosted session follows the newest commands as a fresh
    /// snapshot would.
    /// A report that names no default model (a resumed agy, Claude before its settings) keeps the one cached. Only a
    /// `listed` report's models settle a list read from disk; one that lent the known models leaves its refresh to run.
    pub(super) fn cache_info(&mut self, info: &ChatInfo, listed: bool) {
        if listed {
            self.st.reprobe.remove(&info.provider);
        }
        let cached_default = self.st.infos.get(&info.provider).and_then(|c| c.default_model.clone());
        let info = ChatInfo { session: None, default_model: info.default_model.clone().or(cached_default), ..info.clone() };
        if self.st.infos.get(&info.provider) != Some(&info) {
            self.st.infos.insert(info.provider, info.clone());
            self.infos_changed = true;
            self.emit(Event::ProviderInfo { info });
        }
    }

    pub(super) fn save_infos(&mut self) {
        if std::mem::take(&mut self.infos_changed)
            && let Err(err) = self.inner.stores.infos.save(&self.st.infos)
        {
            eprintln!("ccm-core: saving the chat info cache: {err}");
        }
    }

    /// Tells the windows each session's withdrawable prompts, and how many still wait to run as turns of their own,
    /// whenever either changes: ↑ takes back exactly what the queue would withdraw.
    pub(super) fn sync_withdrawable(&mut self) {
        let mut changed = Vec::new();
        for (id, s) in &mut self.st.sessions {
            let now = (s.queue.withdrawable(), u32::try_from(s.queue.waiting_turns()).unwrap_or(u32::MAX));
            if now != s.withdrawable {
                s.withdrawable.clone_from(&now);
                changed.push((id.clone(), now));
            }
        }
        for (session, (prompts, waiting)) in changed {
            self.note(&session, ChatEvent::Withdrawable { prompts, waiting });
        }
    }

    /// Writes ahead every prompt a queue holds that its CLI never took, and drops those it took or handed back.
    pub(super) fn sync_pending(&mut self) {
        let mut writes: Vec<PendingWrite> = Vec::new();
        for (id, s) in &mut self.st.sessions {
            // A prompt taken is written to the session's file, which the next list shows.
            if s.queue.prompts().iter().any(|p| p.stage == Stage::Taken) {
                self.st.minted.remove(id);
            }
            let untaken = || s.queue.prompts().iter().filter(|p| p.stage != Stage::Taken);
            let now: BTreeSet<PromptId> = untaken().map(|p| p.id.clone()).collect();
            if now == s.pended {
                continue;
            }
            let added = untaken().filter(|p| !s.pended.contains(&p.id)).map(|p| (p.id.clone(), p.text.clone())).collect();
            let removed = s.pended.difference(&now).cloned().collect();
            s.pended = now;
            let folder = self.st.minted.contains_key(id).then(|| s.cwd.to_string_lossy().into_owned());
            writes.push((id.clone(), added, folder, removed));
        }
        for (session, added, folder, removed) in writes {
            if let Err(err) = self.inner.stores.pending.update(&session, &added, folder.as_deref(), &removed) {
                self.emit(Event::Failed { what: "keep pending prompts".into(), error: err.to_string() });
            }
        }
    }
}
