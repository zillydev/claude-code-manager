//! What the host manager keeps outside itself: prompts handed back with no window to take them (`returned.json`),
//! prompts written ahead before the CLI took them (`pending.json`), each provider's last `ChatInfo` (`chat-info.rune.json`),
//! a folder's git branch and the clock. The real backend keeps them on disk; the fake and the tests in memory, where a
//! test reads what a restart would find.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use ccm_domain::backend::chat::{ChatInfo, PromptId};
use ccm_domain::session::{Provider, SessionId};

use crate::persist::{InfoStore, PendingStore, ReturnedStore};
use crate::util::lock;

/// Epoch milliseconds, as the backend reads them.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// The system clock in epoch milliseconds, the production `Clock`.
pub fn wall_clock() -> Clock {
    Arc::new(crate::util::now_ms::<i64>)
}

/// The git branch checked out in a folder, if it is in a repository.
pub type BranchOf = Arc<dyn Fn(&Path) -> Option<String> + Send + Sync>;

/// Keeps prompts a torn-down host never read when no window is left to take them (`returned.json`).
pub trait ReturnedPrompts: Send + Sync {
    /// Appends each session's texts after any already kept.
    fn keep(&self, unread: Vec<(SessionId, Vec<String>)>) -> io::Result<()>;
    /// Removes and returns what is kept for `session`, oldest first.
    fn take(&self, session: &SessionId) -> io::Result<Vec<String>>;
}

/// Prompts sent and not yet taken by their CLI, written ahead so a crash of the app loses none of them.
pub trait PendingPrompts: Send + Sync {
    /// `session`'s pending prompts are now `added` more and `removed` fewer. `folder` is the session's while its CLI
    /// has written no file for it, so a crash hands `added` to that folder's start screen.
    fn update(&self, session: &SessionId, added: &[(PromptId, String)], folder: Option<&str>, removed: &[PromptId]) -> io::Result<()>;
    /// The session was renamed `to` (agy minted its id).
    fn rekey(&self, from: &SessionId, to: &SessionId) -> io::Result<()>;
}

/// Each provider's newest `ChatInfo`, so a session never hosted still lists models and commands.
pub trait InfoCache: Send + Sync {
    fn load(&self) -> io::Result<BTreeMap<Provider, ChatInfo>>;
    fn save(&self, infos: &BTreeMap<Provider, ChatInfo>) -> io::Result<()>;
}

/// Everything `Hosts` keeps outside itself.
#[derive(Clone)]
pub struct HostStores {
    pub returned: Arc<dyn ReturnedPrompts>,
    pub pending: Arc<dyn PendingPrompts>,
    pub infos: Arc<dyn InfoCache>,
    pub branch_of: BranchOf,
    pub clock: Clock,
}

impl HostStores {
    /// `returned` with everything else in memory, the wall clock and no branches.
    pub fn returning(returned: Arc<dyn ReturnedPrompts>) -> HostStores {
        HostStores { returned, ..HostStores::memory(&MemoryPrompts::default()) }
    }

    /// Everything in `prompts` and a fresh memory, on the wall clock.
    pub fn memory(prompts: &MemoryPrompts) -> HostStores {
        HostStores {
            returned: Arc::new(prompts.clone()),
            pending: Arc::new(prompts.clone()),
            infos: Arc::new(MemoryInfos::default()),
            branch_of: Arc::new(|_: &Path| None),
            clock: wall_clock(),
        }
    }
}

/// Returned and pending prompts in memory, readable as a restart would find them. Clones share them.
#[derive(Clone, Default)]
pub struct MemoryPrompts(Arc<Mutex<Prompts>>);

#[derive(Default)]
struct Prompts {
    returned: BTreeMap<SessionId, Vec<String>>,
    pending: BTreeMap<SessionId, Vec<(PromptId, String)>>,
    /// The folder of each pending session its CLI has written no file for yet.
    folders: BTreeMap<SessionId, String>,
}

impl MemoryPrompts {
    /// Seeded as a restart finds the stores: `pending` (an app that crashed) is handed back after `returned`.
    pub fn seeded(returned: BTreeMap<SessionId, Vec<String>>, pending: &BTreeMap<SessionId, Vec<(PromptId, String)>>) -> MemoryPrompts {
        let mut returned = returned;
        for (session, prompts) in pending {
            returned.entry(session.clone()).or_default().extend(prompts.iter().map(|(_, text)| text.clone()));
        }
        returned.retain(|_, texts| !texts.is_empty());
        MemoryPrompts(Arc::new(Mutex::new(Prompts { returned, ..Prompts::default() })))
    }

    pub fn returned(&self) -> BTreeMap<SessionId, Vec<String>> {
        lock(&self.0).returned.clone()
    }

    pub fn pending(&self) -> BTreeMap<SessionId, Vec<(PromptId, String)>> {
        lock(&self.0).pending.clone()
    }

    /// The folder of each pending session its CLI has written no file for yet.
    pub fn pending_folders(&self) -> BTreeMap<SessionId, String> {
        lock(&self.0).folders.clone()
    }
}

impl ReturnedPrompts for MemoryPrompts {
    fn keep(&self, unread: Vec<(SessionId, Vec<String>)>) -> io::Result<()> {
        let kept = &mut lock(&self.0).returned;
        for (session, texts) in unread.into_iter().filter(|(_, t)| !t.is_empty()) {
            kept.entry(session).or_default().extend(texts);
        }
        Ok(())
    }

    fn take(&self, session: &SessionId) -> io::Result<Vec<String>> {
        Ok(lock(&self.0).returned.remove(session).unwrap_or_default())
    }
}

impl PendingPrompts for MemoryPrompts {
    fn update(&self, session: &SessionId, added: &[(PromptId, String)], folder: Option<&str>, removed: &[PromptId]) -> io::Result<()> {
        let prompts = &mut *lock(&self.0);
        let entry = prompts.pending.entry(session.clone()).or_default();
        entry.retain(|(id, _)| !removed.contains(id));
        entry.extend(added.iter().cloned());
        if entry.is_empty() {
            prompts.pending.remove(session);
            prompts.folders.remove(session);
        } else if let Some(folder) = folder.filter(|_| !added.is_empty()) {
            prompts.folders.insert(session.clone(), folder.to_owned());
        }
        Ok(())
    }

    fn rekey(&self, from: &SessionId, to: &SessionId) -> io::Result<()> {
        let prompts = &mut *lock(&self.0);
        if let Some(moved) = prompts.pending.remove(from) {
            prompts.pending.entry(to.clone()).or_default().extend(moved);
        }
        if let Some(folder) = prompts.folders.remove(from) {
            prompts.folders.insert(to.clone(), folder);
        }
        Ok(())
    }
}

/// Provider infos in memory. Clones share them.
#[derive(Clone, Default)]
pub struct MemoryInfos(Arc<Mutex<BTreeMap<Provider, ChatInfo>>>);

impl InfoCache for MemoryInfos {
    fn load(&self) -> io::Result<BTreeMap<Provider, ChatInfo>> {
        Ok(lock(&self.0).clone())
    }

    fn save(&self, infos: &BTreeMap<Provider, ChatInfo>) -> io::Result<()> {
        lock(&self.0).clone_from(infos);
        Ok(())
    }
}

impl ReturnedPrompts for ReturnedStore {
    fn keep(&self, unread: Vec<(SessionId, Vec<String>)>) -> io::Result<()> {
        self.keep_all(unread)
    }

    fn take(&self, session: &SessionId) -> io::Result<Vec<String>> {
        ReturnedStore::take(self, session)
    }
}

impl PendingPrompts for PendingStore {
    fn update(&self, session: &SessionId, added: &[(PromptId, String)], folder: Option<&str>, removed: &[PromptId]) -> io::Result<()> {
        PendingStore::update(self, session, added, folder, removed)
    }

    fn rekey(&self, from: &SessionId, to: &SessionId) -> io::Result<()> {
        PendingStore::rekey(self, from, to)
    }
}

impl InfoCache for InfoStore {
    fn load(&self) -> io::Result<BTreeMap<Provider, ChatInfo>> {
        InfoStore::load(self)
    }

    fn save(&self, infos: &BTreeMap<Provider, ChatInfo>) -> io::Result<()> {
        InfoStore::save(self, infos)
    }
}
