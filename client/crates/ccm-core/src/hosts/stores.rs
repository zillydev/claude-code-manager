//! What the host manager keeps outside itself: prompts handed back with no window to take them (`returned.json`),
//! prompts written ahead before the CLI took them (`pending.json`), each provider's last `ChatInfo` (`chat-info.json`),
//! a folder's git branch, where a moved folder's work goes on and the clock. The real backend keeps them on disk.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ccm_domain::backend::chat::{ChatInfo, PromptId, ReturnedPrompt};
use ccm_domain::session::{Provider, SessionId};

use crate::persist::{InfoStore, PendingStore, ReturnedStore, Unread};
use crate::util::lock;

/// Epoch milliseconds, as the backend reads them.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// The system clock in epoch milliseconds, the production `Clock`.
pub fn wall_clock() -> Clock {
    Arc::new(crate::util::now_ms::<i64>)
}

/// The git branch checked out in a folder, if it is in a repository.
pub type BranchOf = Arc<dyn Fn(&Path) -> Option<String> + Send + Sync>;

/// Where the work of a missing folder goes on, if its workspace moved; an error says why it cannot go on there yet.
pub type MovedTo = Arc<dyn Fn(&Path) -> Result<Option<PathBuf>, String> + Send + Sync>;

/// Keeps prompts a torn-down host never read when no window is left to take them (`returned.json`), and the ids of
/// every prompt handed back to a box until a host of the session has made sure its CLI never runs them.
pub trait ReturnedPrompts: Send + Sync {
    fn path(&self) -> Option<&Path> {
        None
    }

    /// Appends each session's prompts after any already kept, each under its id where it is known (kept once).
    fn keep(&self, unread: Vec<Unread>) -> io::Result<()>;
    /// Offers pending deliveries with stable ids until acknowledged.
    fn delivery(&self, session: &SessionId) -> io::Result<Vec<(PromptId, ReturnedPrompt)>>;
    /// Notes each session's prompts as handed back to a box.
    fn give_back(&self, given: Vec<(SessionId, Vec<PromptId>)>) -> io::Result<()>;
    /// The prompts noted for `session`, oldest first.
    fn given_back(&self, session: &SessionId) -> io::Result<Vec<PromptId>>;
    /// Forgets `prompts` of those noted for `session`.
    fn forget_given_back(&self, session: &SessionId, prompts: &[PromptId]) -> io::Result<()>;
}

/// Prompts sent and not yet taken by their CLI, written ahead so a crash of the app loses none of them.
pub trait PendingPrompts: Send + Sync {
    fn path(&self) -> Option<&Path> {
        None
    }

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
    pub moved_to: MovedTo,
    pub clock: Clock,
}

impl HostStores {
    /// `returned`, with pending prompts dropped, provider infos in memory, the wall clock and no branches.
    pub fn returning(returned: Arc<dyn ReturnedPrompts>) -> HostStores {
        HostStores {
            returned,
            pending: Arc::new(DroppedPending),
            infos: Arc::new(MemoryInfos::default()),
            branch_of: Arc::new(|_: &Path| None),
            moved_to: Arc::new(|_: &Path| Ok(None)),
            clock: wall_clock(),
        }
    }
}

/// Pending prompts kept nowhere, for a test that never restarts from a crash.
struct DroppedPending;

impl PendingPrompts for DroppedPending {
    fn update(&self, _: &SessionId, _: &[(PromptId, String)], _: Option<&str>, _: &[PromptId]) -> io::Result<()> {
        Ok(())
    }

    fn rekey(&self, _: &SessionId, _: &SessionId) -> io::Result<()> {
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
    fn path(&self) -> Option<&Path> {
        Some(self.path())
    }

    fn keep(&self, unread: Vec<Unread>) -> io::Result<()> {
        self.keep_all(unread)
    }

    fn delivery(&self, session: &SessionId) -> io::Result<Vec<(PromptId, ReturnedPrompt)>> {
        ReturnedStore::delivery(self, session)
    }

    fn give_back(&self, given: Vec<(SessionId, Vec<PromptId>)>) -> io::Result<()> {
        ReturnedStore::give_back(self, given)
    }

    fn given_back(&self, session: &SessionId) -> io::Result<Vec<PromptId>> {
        ReturnedStore::given_back(self, session)
    }

    fn forget_given_back(&self, session: &SessionId, prompts: &[PromptId]) -> io::Result<()> {
        ReturnedStore::forget_given_back(self, session, prompts)
    }
}

impl PendingPrompts for PendingStore {
    fn path(&self) -> Option<&Path> {
        Some(self.path())
    }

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
