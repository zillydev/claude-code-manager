//! `returned.json`: prompts Claude never read, kept per session when hosts are torn down with no window to take them
//! back, and handed to the session's composer when it is next shown. A text alone is kept as a string
//! (`{"<session>": ["text", …]}`); a prompt with images keeps them beside its text (`{"text": "…", "images": […]}`);
//! one whose prompt is known names it (`{"prompt": "<id>", "text": "…"}`, with its `images` if any), so a crash
//! recovery finding the prompt still pending, or run again, keeps it once. The ids
//! of every prompt handed back to a box live beside it in `<stem>-prompts.json` (`{"<session>": ["<prompt id>", …]}`)
//! until a host of the session has made sure its CLI never runs them on its own (Codex, whose queue outlives its
//! process); a host that ends before it could leaves them for the next. While `<stem>-prompts.json` does not exist, the
//! ids are read from the Rune bundle's `<stem>-prompts.rune.json`, which the first write removes.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ccm_domain::backend::chat::{ImageAttachment, PromptId, ReturnedPrompt};
use ccm_domain::session::SessionId;
use serde::{Deserialize, Serialize};

use super::file::{self, OnDisk};

/// A kept prompt, under its id where the keeper knew it. Untagged, tried in order: a string is a text alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
enum KeptText {
    Prompt {
        prompt: PromptId,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<ImageAttachment>,
    },
    Images {
        text: String,
        images: Vec<ImageAttachment>,
    },
    Text(String),
}

impl From<(Option<PromptId>, ReturnedPrompt)> for KeptText {
    fn from((prompt, ReturnedPrompt { text, images }): (Option<PromptId>, ReturnedPrompt)) -> KeptText {
        match prompt {
            Some(prompt) => KeptText::Prompt { prompt, text, images },
            None if images.is_empty() => KeptText::Text(text),
            None => KeptText::Images { text, images },
        }
    }
}

impl KeptText {
    fn prompt(&self) -> Option<&PromptId> {
        match self {
            KeptText::Prompt { prompt, .. } => Some(prompt),
            KeptText::Images { .. } | KeptText::Text(_) => None,
        }
    }

    fn into_returned(self) -> ReturnedPrompt {
        match self {
            KeptText::Prompt { text, images, .. } | KeptText::Images { text, images } => ReturnedPrompt { text, images },
            KeptText::Text(text) => ReturnedPrompt::from(text),
        }
    }
}

type Kept = BTreeMap<String, Vec<KeptText>>;

/// One session's prompts to keep, each under its id where it is known.
pub type Unread = (SessionId, Vec<(Option<PromptId>, ReturnedPrompt)>);
type Given = BTreeMap<String, Vec<PromptId>>;

/// The returned-prompts file at one path. Every store on the path shares one lock, so two windows taking one
/// session's texts at once hand them to one of them.
#[derive(Clone, Debug)]
pub struct ReturnedStore {
    path: PathBuf,
    given: PathBuf,
    rune_given: PathBuf,
    lock: Arc<Mutex<u64>>,
}

impl ReturnedStore {
    /// The file at `path`; nothing is read until the first call.
    pub fn new(path: impl Into<PathBuf>) -> ReturnedStore {
        let path: PathBuf = path.into();
        let stem = path.file_stem().map_or_else(|| "returned".into(), |s| s.to_string_lossy().into_owned());
        let given = path.with_file_name(format!("{stem}-prompts.json"));
        let rune_given = path.with_file_name(format!("{stem}-prompts.rune.json"));
        let lock = file::lock_for(&path);
        ReturnedStore { path, given, rune_given, lock }
    }

    // The delivery file and its prompt IDs have the same writers in the daemon and each shim.
    fn hold(&self) -> (std::sync::MutexGuard<'_, u64>, file::AcrossProcesses) {
        (file::hold(&self.lock), file::hold_across(&self.path))
    }

    /// The file this store reads and writes.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends `returned`, whose prompts are unknown, after any already kept for `session`; nothing to keep writes
    /// nothing.
    pub fn keep(&self, session: &SessionId, returned: Vec<ReturnedPrompt>) -> io::Result<()> {
        self.keep_all([(session.clone(), returned.into_iter().map(|r| (None, r)).collect())])
    }

    /// `keep` for every torn-down host at once, in one write, each text under its prompt's id where it is known; a
    /// prompt already kept for its session is kept once.
    pub fn keep_all(&self, unread: impl IntoIterator<Item = Unread>) -> io::Result<()> {
        let _held = self.hold();
        let (mut kept, malformed) = self.read()?;
        let mut changed = false;
        for (session, texts) in unread {
            let session = kept.entry(session.into()).or_default();
            for text in texts.into_iter().map(KeptText::from) {
                if text.prompt().is_none_or(|p| !session.iter().any(|k| k.prompt() == Some(p))) {
                    session.push(text);
                    changed = true;
                }
            }
        }
        kept.retain(|_, texts| !texts.is_empty());
        if !changed {
            return Ok(());
        }
        if malformed {
            file::set_aside(&self.path)?;
        }
        file::write_json(&self.path, &kept)
    }

    /// Assign durable delivery ids even to legacy text-only entries before offering them to a client.
    pub fn delivery(&self, session: &SessionId) -> io::Result<Vec<(PromptId, ReturnedPrompt)>> {
        let _held = self.hold();
        let (mut kept, _) = self.read()?;
        let Some(texts) = kept.get_mut(session.as_str()) else { return Ok(Vec::new()) };
        let mut changed = false;
        let mut result = Vec::new();
        for entry in texts {
            let message = entry.clone().into_returned();
            let id = match entry.prompt() {
                Some(id) => id.clone(),
                None => {
                    changed = true;
                    let id = crate::hosts::new_prompt_id();
                    *entry = (Some(id.clone()), message.clone()).into();
                    id
                }
            };
            result.push((id, message));
        }
        if changed {
            file::write_json(&self.path, &kept)?;
        }
        Ok(result)
    }

    /// Only the offered ids are consumed, so a late or repeated acknowledgement cannot lose a newer prompt.
    pub fn acknowledge(&self, session: &SessionId, prompts: &[PromptId]) -> io::Result<()> {
        let _held = self.hold();
        let (mut kept, _) = self.read()?;
        let Some(texts) = kept.get_mut(session.as_str()) else { return Ok(()) };
        let before = texts.len();
        texts.retain(|t| t.prompt().is_none_or(|p| !prompts.contains(p)));
        if before == texts.len() {
            return Ok(());
        }
        if texts.is_empty() {
            kept.remove(session.as_str());
        }
        if kept.is_empty() { file::remove_if_present(&self.path) } else { file::write_json(&self.path, &kept) }
    }

    /// Removes and returns the prompts kept for `session`, oldest first; the file goes once nothing is kept in it.
    pub fn take(&self, session: &SessionId) -> io::Result<Vec<ReturnedPrompt>> {
        let _held = self.hold();
        let (mut kept, _) = self.read()?;
        let Some(texts) = kept.remove(session.as_str()) else { return Ok(Vec::new()) };
        if kept.is_empty() {
            file::remove_if_present(&self.path)?;
        } else {
            file::write_json(&self.path, &kept)?;
        }
        Ok(texts.into_iter().map(KeptText::into_returned).collect())
    }

    /// Notes the ids of prompts handed back to a box, after any already noted for each session. However many there are,
    /// each stays until `forget_given_back`: a Codex row whose id was dropped would run after its text went back.
    pub fn give_back(&self, given: impl IntoIterator<Item = (SessionId, Vec<PromptId>)>) -> io::Result<()> {
        let _held = self.hold();
        let (mut noted, broken) = self.noted()?;
        let mut changed = false;
        for (session, prompts) in given {
            let ids = noted.entry(session.into()).or_default();
            for prompt in prompts {
                if !ids.contains(&prompt) {
                    ids.push(prompt);
                    changed = true;
                }
            }
        }
        if !changed {
            return Ok(());
        }
        if let Some(broken) = broken {
            file::set_aside(broken)?;
        }
        self.store_noted(&noted)
    }

    /// The ids noted for `session`, oldest first.
    pub fn given_back(&self, session: &SessionId) -> io::Result<Vec<PromptId>> {
        let _held = self.hold();
        let (mut noted, _) = self.noted()?;
        Ok(noted.remove(session.as_str()).unwrap_or_default())
    }

    /// Forgets `prompts` of those noted for `session`: a host made sure its CLI never runs them. The file goes once
    /// nothing is noted in it.
    pub fn forget_given_back(&self, session: &SessionId, prompts: &[PromptId]) -> io::Result<()> {
        let _held = self.hold();
        let (mut noted, _) = self.noted()?;
        let Some(ids) = noted.get_mut(session.as_str()) else { return Ok(()) };
        let before = ids.len();
        ids.retain(|p| !prompts.contains(p));
        if ids.len() == before {
            return Ok(());
        }
        if ids.is_empty() {
            noted.remove(session.as_str());
        }
        self.store_noted(&noted)
    }

    /// Forgets every id noted for `sessions`, which were deleted: no host of theirs will settle them.
    pub fn forget_sessions(&self, sessions: &[SessionId]) -> io::Result<()> {
        let _held = self.hold();
        let (mut noted, _) = self.noted()?;
        let before = noted.len();
        noted.retain(|id, _| !sessions.iter().any(|s| s.as_str() == id));
        if noted.len() == before {
            return Ok(());
        }
        self.store_noted(&noted)
    }

    /// The noted ids, read from the Rune-named file while `<stem>-prompts.json` does not exist; and the file that did
    /// not parse, if one did not (it notes nothing then, and is set aside before a write replaces it). A Rune-named file
    /// that cannot be read notes nothing: it only ever held ids of prompts already handed back.
    fn noted(&self) -> io::Result<(Given, Option<&Path>)> {
        match file::read_doc::<Given>(&self.given)? {
            OnDisk::Doc(noted) => return Ok((noted, None)),
            OnDisk::Malformed => return Ok((Given::default(), Some(&self.given))),
            OnDisk::Missing => {}
        }
        match file::read_doc::<Given>(&self.rune_given) {
            Ok(OnDisk::Doc(noted)) => Ok((noted, None)),
            Ok(OnDisk::Malformed) => Ok((Given::default(), Some(&self.rune_given))),
            Ok(OnDisk::Missing) => Ok((Given::default(), None)),
            Err(err) => {
                eprintln!("ccm-core: reading {}: {err}", self.rune_given.display());
                Ok((Given::default(), None))
            }
        }
    }

    /// Writes `noted` to `<stem>-prompts.json`, or removes it once nothing is noted, then removes the Rune-named file so
    /// it is never read again. That removal is best-effort: a Rune-named file left behind can only bring back ids of
    /// prompts already handed back, and the next write tries again.
    fn store_noted(&self, noted: &Given) -> io::Result<()> {
        if noted.is_empty() {
            file::remove_if_present(&self.given)?;
        } else {
            file::write_json(&self.given, noted)?;
        }
        if let Err(err) = file::remove_if_present(&self.rune_given) {
            eprintln!("ccm-core: removing {}: {err}", self.rune_given.display());
        }
        Ok(())
    }

    /// What the file keeps, and whether it did not parse (it keeps nothing then, and is set aside before a keep
    /// replaces it). An unreadable file is an error.
    fn read(&self) -> io::Result<(Kept, bool)> {
        Ok(match file::read_doc::<Kept>(&self.path)? {
            OnDisk::Doc(kept) => (kept, false),
            OnDisk::Missing => (Kept::default(), false),
            OnDisk::Malformed => (Kept::default(), true),
        })
    }
}
