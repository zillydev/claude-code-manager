//! `pending.json`: prompts sent and not yet taken by their CLI, written ahead on every send and dropped once the CLI
//! takes them or they go back to the composer (`{"<session>": [{"prompt", "text", "pid", "started", "folder"}]}`). A
//! backend starting with entries a dead process wrote (the app crashed) moves their texts into `returned.json`, so the
//! next showing hands them back as a quit or a CLI crash would; a new session's, which no list will show, go into its
//! folder's start-screen draft instead.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ccm_domain::backend::chat::{PromptId, ReturnedPrompt};
use ccm_domain::session::SessionId;
use serde::{Deserialize, Serialize};

use ccm_domain::backend::composer::{ComposerCommand, folder_key};
use ccm_domain::machines::queue::return_to_box;

use super::file::{self, OnDisk};
use super::{ComposerStore, ReturnedStore, Unread};
use crate::process::{process_alive, process_started};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    prompt: PromptId,
    text: String,
    /// The process that wrote it: an installed app and a dev build share the config dir, and neither may recover a
    /// prompt the other still holds.
    pid: u32,
    /// When that process started: a later process given the same pid is not its writer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started: Option<u64>,
    /// The folder of a session its CLI has written no file for yet: no list shows it, so a crash hands the text to
    /// this folder's start screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
}

type Pending = BTreeMap<String, Vec<Entry>>;

/// The pending-prompts file at one path; every store on it shares one lock.
#[derive(Clone, Debug)]
pub struct PendingStore {
    path: PathBuf,
    lock: Arc<Mutex<u64>>,
}

impl PendingStore {
    /// The file at `path`; nothing is read until the first call.
    pub fn new(path: impl Into<PathBuf>) -> PendingStore {
        let path = path.into();
        let lock = file::lock_for(&path);
        PendingStore { path, lock }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `session`'s prompts: `added` written ahead (under `folder` while the session has no file of its own),
    /// `removed` dropped; nothing to change writes nothing.
    pub fn update(&self, session: &SessionId, added: &[(PromptId, String)], folder: Option<&str>, removed: &[PromptId]) -> io::Result<()> {
        let pid = std::process::id();
        let started = i32::try_from(pid).ok().and_then(process_started);
        let folder = folder.map(str::to_owned);
        self.change(|pending| {
            let entries = pending.entry(session.as_str().to_owned()).or_default();
            entries.retain(|e| !removed.contains(&e.prompt));
            entries.extend(added.iter().map(|(prompt, text)| Entry {
                prompt: prompt.clone(),
                text: text.clone(),
                pid,
                started,
                folder: folder.clone(),
            }));
        })
    }

    /// The session was renamed `to`: its prompts follow it.
    pub fn rekey(&self, from: &SessionId, to: &SessionId) -> io::Result<()> {
        self.change(|pending| {
            if let Some(moved) = pending.remove(from.as_str()) {
                pending.entry(to.as_str().to_owned()).or_default().extend(moved);
            }
        })
    }

    /// Every pending prompt, by session, oldest first.
    pub fn read(&self) -> io::Result<BTreeMap<SessionId, Vec<(PromptId, String)>>> {
        let _held = file::hold(&self.lock);
        let _across = file::hold_across(&self.path);
        let (pending, _) = self.load()?;
        Ok(pending
            .into_iter()
            .filter_map(|(id, entries)| Some((SessionId::new(id).ok()?, entries.into_iter().map(|e| (e.prompt, e.text)).collect())))
            .collect())
    }

    /// At startup: the prompts of processes that are gone go into `returned` with their ids noted as given back (a new
    /// session's into its folder's draft in `composer`, unnoted: no CLI ever held it), and leave `pending.json` last. Each write keeps what an
    /// earlier one cut short already holds (kept texts name their prompts, the noted ids are a set, a draft already
    /// topped with a folder's texts is left), so a recovery cut short at any write and run again hands each prompt back
    /// exactly once. The number moved.
    pub fn recover(&self, returned: &ReturnedStore, composer: &ComposerStore, now_ms: i64) -> io::Result<usize> {
        let _held = file::hold(&self.lock);
        let _across = file::hold_across(&self.path);
        let (mut pending, malformed) = self.load()?;
        let mut orphans: Vec<Unread> = Vec::new();
        let mut given: Vec<(SessionId, Vec<PromptId>)> = Vec::new();
        let mut folders: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (id, entries) in &mut pending {
            let (live, dead): (Vec<Entry>, Vec<Entry>) = std::mem::take(entries).into_iter().partition(alive);
            *entries = live;
            let mut texts = Vec::new();
            let ids: Vec<PromptId> = dead.iter().filter(|e| e.folder.is_none()).map(|e| e.prompt.clone()).collect();
            for e in dead {
                match e.folder {
                    Some(folder) => folders.entry(folder).or_default().push(e.text),
                    None => texts.push((Some(e.prompt), ReturnedPrompt::from(e.text))),
                }
            }
            if let Ok(session) = SessionId::new(id.clone()) {
                if !ids.is_empty() {
                    given.push((session.clone(), ids));
                }
                if !texts.is_empty() {
                    orphans.push((session, texts));
                }
            }
        }
        let moved = orphans.iter().map(|(_, texts)| texts.len()).chain(folders.values().map(Vec::len)).sum();
        if moved == 0 && !malformed {
            return Ok(0);
        }
        returned.keep_all(orphans)?;
        returned.give_back(given)?;
        for (folder, texts) in folders {
            let key = folder_key(&folder);
            let stored = composer.load(now_ms)?.doc;
            let draft = stored.draft(&key);
            if !on_top(draft, &texts) {
                let (text, attachments) = (return_to_box(draft, &texts), stored.draft_attachments(&key).to_vec());
                composer.apply(ComposerCommand::SetDraft { key, text, attachments }, now_ms)?;
            }
        }
        if malformed {
            file::set_aside(&self.path)?;
        }
        self.store(pending)?;
        Ok(moved)
    }

    fn change(&self, edit: impl FnOnce(&mut Pending)) -> io::Result<()> {
        let _held = file::hold(&self.lock);
        let _across = file::hold_across(&self.path);
        let (mut pending, malformed) = self.load()?;
        let before = pending.clone();
        edit(&mut pending);
        pending.retain(|_, entries| !entries.is_empty());
        if pending == before && !malformed {
            return Ok(());
        }
        if malformed {
            file::set_aside(&self.path)?;
        }
        self.store(pending)
    }

    /// Writes `pending`; the file goes once nothing is pending.
    fn store(&self, mut pending: Pending) -> io::Result<()> {
        pending.retain(|_, entries| !entries.is_empty());
        if !pending.is_empty() {
            return file::write_json(&self.path, &pending);
        }
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// What the file holds, and whether it did not parse (it holds nothing then, and is set aside before a write).
    fn load(&self) -> io::Result<(Pending, bool)> {
        Ok(match file::read_doc::<Pending>(&self.path)? {
            OnDisk::Doc(pending) => (pending, false),
            OnDisk::Missing => (Pending::new(), false),
            OnDisk::Malformed => (Pending::new(), true),
        })
    }
}

/// Whether `draft` already starts with `texts` as `return_to_box` puts them there: a recovery cut short after writing
/// the draft left them on top.
fn on_top(draft: &str, texts: &[String]) -> bool {
    let top = return_to_box("", texts);
    top.is_empty() || draft.strip_prefix(top.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with("\n\n"))
}

/// Whether the writer of an entry still runs. Recovery runs before this process writes any, so one naming this pid
/// is a dead process's whose pid was reused, as is a live pid that started at another time; pid 0 names no process
/// (`kill` would ask about our own group).
fn alive(entry: &Entry) -> bool {
    let Ok(pid) = i32::try_from(entry.pid) else { return false };
    let same_start = || entry.started.is_none_or(|at| process_started(pid).is_none_or(|now| now == at));
    pid != 0 && entry.pid != std::process::id() && process_alive(pid) && same_start()
}
