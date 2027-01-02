//! What leaves the box: a prompt in a send mode (after the `/` verdict, `/model` and `/effort` opening the menu
//! instead), a line break, ↑/↓ recall, pasted and dropped images, the queue's take-back and Send now, and a failure
//! notice's actions.

use ccm_core::hosts::new_prompt_id;
use ccm_domain::SessionId;
use ccm_domain::backend::chat::{ChatCommand, ImageAttachment, PromptId, SendMode};
use ccm_domain::machines::queue::{Direction, history_entries, recall_step, session_prompts};

use super::Line;
use crate::chat::attach::{attachment, refusal_line};
use crate::chat::model::model_command;
use crate::chat::notice::{RETRY_PROMPT, edit_into};
use crate::chat::slash::{Verdict, verdict};
use crate::chat::stash::IMAGES_UNREAD;
use crate::state::State;
use crate::state::catalog::{Again, Picture};

impl State {
    /// The box holds something to send: text, or an image alone.
    pub fn box_has_content(&self) -> bool {
        !self.chat.draft.text.trim().is_empty() || self.box_has_images()
    }

    /// Enter steers foreground work (or queues where the CLI cannot steer).
    pub fn submit(&mut self, anyway: bool) -> Option<PromptId> {
        self.submit_as(SendMode::Steer, anyway)
    }

    /// The box sent in `mode` with no card to answer: `/model` and `/effort` open the menu, a refused command says why on
    /// the line, anything else is sent. Returns the prompt sent, if one was.
    pub fn submit_as(&mut self, mode: SendMode, anyway: bool) -> Option<PromptId> {
        // An unreachable machine's draft stays in the box, never queued to go out on reconnect.
        if !self.reaches_active() {
            return None;
        }
        // A waiting card owns the box (`QueueKey::Swallow`), so no path (a single-line secret's Shift+Enter) sends it.
        if self.chat().is_some_and(|c| !c.lock.may_close_idle()) {
            return None;
        }
        let text = self.chat.draft.text.trim().to_owned();
        let provider = self.chat_provider()?;
        if model_command(&text) {
            self.set_box(String::new());
            self.store_draft();
            self.open_model_menu();
            return None;
        }
        if self.start_moving() {
            self.chat.line = Some(Line { text: "The new place is still opening. Send again in a moment.".into(), send_anyway: false });
            return None;
        }
        // The notice over the box says so and offers the workspace back.
        if !self.box_has_content() || self.starts_in_archived(mode) {
            return None;
        }
        if !anyway && let Verdict::Refuse(refusal) = verdict(&text, self.chat_commands().as_ref(), provider) {
            self.chat.line = Some(Line { text: refusal.text, send_anyway: refusal.send_anyway });
            return None;
        }
        let others = !text.is_empty() || !self.chat.attachments.is_empty();
        if !self.chat.restoring.is_empty() && !(anyway && others) {
            self.chat.line = Some(Line { text: IMAGES_UNREAD.into(), send_anyway: others });
            return None;
        }
        let images = self.chat.attachments.iter().map(|a| &a.image);
        // A new workspace's session has no id yet; every id is as long as this one.
        let unborn = SessionId::new("00000000-0000-0000-0000-000000000000").ok()?;
        let session = self.active.as_ref().or(self.chat.lazy.as_ref().map(|_| &unborn))?;
        if !ccm_core::transport::framing::prompt_fits(session, self.key.to_string(), &text, mode, images) {
            self.chat.line = Some(Line {
                text: "Message exceeds 32 MiB after encoding. Shorten the text or remove an image.".into(),
                send_anyway: false,
            });
            return None;
        }
        if self.chat.lazy.is_some() {
            self.lazy_send();
            return None;
        }
        // Sent without the images not read yet; a send refused above keeps them in the draft.
        self.chat.restoring.clear();
        Some(self.send_box(text, mode))
    }

    /// `text`, made of what the box holds, sent with its images; the box empties.
    pub(super) fn send_box(&mut self, text: String, mode: SendMode) -> PromptId {
        let images = std::mem::take(&mut self.chat.attachments).into_iter().map(|a| a.image).collect();
        // A pop still waiting on its blobs is called off: its entry stays stashed rather than land behind a send.
        self.chat.pending_stash = None;
        self.chat.recall = None;
        self.set_box(String::new());
        self.store_draft();
        self.send_prompt(text, images, mode)
    }

    /// The line's Send anyway: the box goes as typed.
    pub fn send_anyway(&mut self) {
        self.chat.line = None;
        self.submit(true);
    }

    /// `text` to the shown session as a new prompt in `mode`; the start screen is done with, though the session's texts
    /// stay its folder's until its CLI takes a prompt.
    pub(super) fn send_prompt(&mut self, text: String, images: Vec<ImageAttachment>, mode: SendMode) -> PromptId {
        let mode = self.composer_turn().send_mode(mode);
        let prompt = new_prompt_id();
        if let Some(fresh) = self.chat.fresh.as_mut().filter(|f| !f.sent) {
            fresh.sent = true;
            self.shared.first_send(&fresh.session, &fresh.cwd, fresh.tab);
        }
        self.chat.line = None;
        self.send_chat(ChatCommand::Send { prompt: prompt.clone(), text, images, mode });
        if let Some(session) = self.active.clone() {
            self.unarchive_sent(&session);
        }
        // What the user talks to is theirs to follow, so it leaves its supervisor's group.
        if let Some(worker) = self.viewing_worker().cloned() {
            self.set_promoted(worker, true);
        }
        prompt
    }

    /// ⇧Enter, ⌥Enter and ⌃J: a line break at the selection.
    pub fn newline(&mut self) {
        self.chat.draft.insert("\n");
        self.box_edited();
    }

    /// `\` then Enter: the backslash before the caret (or before the selection, which goes too) becomes the line break.
    pub fn backslash_newline(&mut self) {
        let (start, end) = self.chat.draft.range();
        if self.chat.draft.text.get(..start).is_some_and(|before| before.ends_with('\\')) {
            self.chat.draft.set_selection(start - 1, end);
        }
        self.newline();
    }

    /// ↑ or ↓ through the session's prompts (the transcript's, those sent since, those withdrawn); false when the key
    /// belongs to the field (a selection, the caret off the first or last line, nothing to step to).
    pub fn recall(&mut self, dir: Direction) -> bool {
        let turns = self.transcript.turns();
        let chat = self.chat();
        let pending: Vec<String> =
            chat.map(|c| c.live.prompts().iter().filter(|p| p.is_taken()).map(|p| p.text.clone()).collect()).unwrap_or_default();
        let timed = chat.map(|c| c.timed.as_slice()).unwrap_or_default();
        let entries = history_entries(session_prompts(turns, &pending, timed));
        let range = self.chat.draft.range();
        let Some(step) = recall_step(dir, &self.chat.draft.text, range, &entries, self.chat.recall.as_ref()) else { return false };
        self.chat.draft.replace_text(step.text);
        self.chat.recall = step.recall;
        self.chat.slash = None;
        self.box_edited();
        true
    }

    /// ↑ in an empty box with prompts queued: every waiting prompt comes back, oldest first, ahead of the box's text.
    pub fn take_back(&mut self) -> bool {
        let Some(session) = self.active.clone() else { return false };
        let ids = self.chat().map(|c| c.withdrawable()).unwrap_or_default();
        let text = |id: &PromptId| self.chat().and_then(|c| c.queued().find(|p| p.prompt == *id).map(|p| p.text.clone()));
        let asked: Vec<(PromptId, String)> = ids.iter().filter_map(|id| Some((id.clone(), text(id)?))).collect();
        // Each one claimed app-wide as it is asked for: one another window asked for first is that window's.
        let taken: Vec<(PromptId, String)> =
            asked.into_iter().filter(|(id, _)| self.shared.take_back(&session, &self.key, id, false)).collect();
        let any = !taken.is_empty();
        self.chat.taking.extend(taken);
        any
    }

    /// An image's bytes pasted or read from a dropped file: attached, or the line says why not.
    pub fn attach(&mut self, name: Option<String>, bytes: &[u8]) {
        match attachment(bytes) {
            Ok(image) => {
                self.attach_image(name, image);
                self.lazy_edited();
                self.store_draft();
            }
            Err(why) => self.chat.line = Some(Line { text: refusal_line(why, name.as_deref()), send_anyway: false }),
        }
    }

    /// The user changed the box on a start screen.
    pub(super) fn lazy_edited(&mut self) {
        if let Some(screen) = &mut self.chat.lazy {
            screen.edited = true;
        }
    }

    /// Image files dropped on the pane or chosen in the panel: the backend reads them, and each attaches once read. Each
    /// is read afresh, so a file overwritten since an earlier drop attaches as it is now.
    pub fn attach_files(&mut self, paths: Vec<std::path::PathBuf>) {
        let paths: Vec<String> = paths.into_iter().map(|p| p.display().to_string()).collect();
        self.chat.files_asked = self.shared.want_pictures(None, paths.iter().cloned().collect(), Again::Afresh);
        self.chat.files.extend(paths);
        self.chat_files();
    }

    /// Dropped files whose read came back attach, in the order dropped; a failed read says why.
    pub(super) fn chat_files(&mut self) {
        if self.data.versions.pictures < self.chat.files_asked {
            return;
        }
        let files = std::mem::take(&mut self.chat.files);
        for path in files {
            let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned());
            match self.data.pictures.get(&None).and_then(|m| m.get(&path)).cloned() {
                Some(Picture::Read(image)) => {
                    use base64::Engine;
                    let bytes = base64::engine::general_purpose::STANDARD.decode(&image.base64).unwrap_or_default();
                    self.attach(name, &bytes);
                }
                Some(Picture::Missing(why)) => {
                    self.chat.line = Some(Line { text: format!("{}: {why}", name.unwrap_or(path)), send_anyway: false })
                }
                Some(Picture::Asked) | None => self.chat.files.push(path),
            }
        }
    }

    pub fn remove_attachment(&mut self, at: usize) {
        if at < self.chat.attachments.len() {
            self.chat.attachments.remove(at);
            self.lazy_edited();
            self.store_draft();
        }
    }

    /// A failure notice's Retry: the turn goes again as `continue`, the draft left alone and the box focused.
    pub fn retry(&mut self) {
        if self.archived_here().is_some() {
            return;
        }
        self.send_prompt(RETRY_PROMPT.to_owned(), Vec::new(), SendMode::Queue);
        self.chat.draft.focused = true;
    }

    /// A failure notice's Edit: the failed turn's prompts back in the box, ahead of what it holds.
    pub fn edit_failed(&mut self) {
        let Some(texts) = self.chat().and_then(|c| c.failure.as_ref()).map(|f| f.texts.clone()) else { return };
        let (text, caret) = edit_into(&self.chat.draft.text, &texts);
        self.set_box(text);
        self.chat.draft.set_selection(caret, caret);
        self.chat.draft.focused = true;
        self.dismiss_notice();
    }

    /// The notice the fold holds now goes from this window until another takes its place.
    pub fn dismiss_notice(&mut self) {
        let Some(id) = self.active.clone() else { return };
        let at = self.chat().map_or(0, |c| c.notice_at);
        self.chat.dismissed.insert((id, at));
    }

    pub fn dismiss_line(&mut self) {
        self.chat.line = None;
    }
}
