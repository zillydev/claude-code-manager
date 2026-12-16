use super::*;
use ccm_domain::{
    Provider, SessionRow,
    backend::{ComposerDoc, MetaDoc, chat::ChatInfo},
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::mpsc::{self, SyncSender};

#[derive(Default, Clone, Serialize, Deserialize)]
struct Snapshot {
    sessions: Vec<SessionRow>,
    meta: MetaDoc,
    composer: ComposerDoc,
    providers: BTreeMap<Provider, ChatInfo>,
    home: Option<String>,
    last_seen_ms: Option<i64>,
}

fn path(root: &Path, id: &str) -> Option<PathBuf> {
    Some(root.join("machines").join(format!("{}.json", uuid::Uuid::parse_str(id).ok()?)))
}

#[derive(Default)]
struct Entry {
    snapshot: Snapshot,
    dirty: bool,
}

pub(super) struct Cache {
    root: PathBuf,
    snapshots: Arc<Mutex<BTreeMap<String, Entry>>>,
    wake: SyncSender<Option<mpsc::Sender<()>>>,
}

impl Cache {
    pub fn new(root: PathBuf) -> Result<Self, String> {
        let snapshots = Arc::new(Mutex::new(BTreeMap::<String, Entry>::new()));
        let pending = snapshots.clone();
        let (wake, rx) = mpsc::sync_channel::<Option<mpsc::Sender<()>>>(1);
        let dir = root.clone();
        crate::util::thread("ccm-cache", move || {
            for done in rx {
                let dirty: Vec<_> = lock(&pending)
                    .iter_mut()
                    .filter_map(|(id, entry)| std::mem::take(&mut entry.dirty).then(|| (id.clone(), entry.snapshot.clone())))
                    .collect();
                for (id, snapshot) in dirty {
                    if let Some(file) = path(&dir, &id)
                        && let Err(e) = crate::persist::write_json(&file, &snapshot)
                    {
                        eprintln!("ccm: could not save machine snapshot: {e}");
                    }
                }
                if let Some(tx) = done {
                    tx.send(()).ok();
                }
            }
        })
        .map_err(|e| e.to_string())?;
        Ok(Self { root, snapshots, wake })
    }

    pub fn load(&self, machine: &MachineConfig, out: &mut Vec<Event>) -> MachineSnapshot {
        let mut state = MachineSnapshot {
            id: machine.id.clone().map(MachineId::Remote),
            label: machine.label.clone(),
            home: None,
            last_seen_ms: None,
            status: MachineStatus::Connecting,
        };
        if let Some(id) = &machine.id
            && let Some(file) = path(&self.root, id)
            && let Ok(bytes) = std::fs::read(file)
            && let Ok(mut snapshot) = serde_json::from_slice::<Snapshot>(&bytes)
        {
            let machine = MachineId::Remote(id.clone());
            for row in &mut snapshot.sessions {
                row.machine.clone_from(&machine);
            }
            state.home = snapshot.home.clone();
            state.last_seen_ms = snapshot.last_seen_ms;
            lock(&self.snapshots).insert(id.clone(), Entry { snapshot: snapshot.clone(), dirty: false });
            let mut emit = |event| out.push(scoped(&machine, None, event));
            emit(Event::Sessions(snapshot.sessions));
            emit(Event::Meta { rev: 0, doc: snapshot.meta });
            emit(Event::Composer { rev: 0, doc: snapshot.composer });
            for info in snapshot.providers.into_values() {
                emit(Event::ProviderInfo { info });
            }
        }
        state
    }

    pub fn observe(&self, machine: &MachineId, event: &Event, now: i64) {
        let MachineId::Remote(id) = machine else { return };
        let mut snapshots = lock(&self.snapshots);
        let entry = snapshots.entry(id.clone()).or_default();
        let snapshot = &mut entry.snapshot;
        match event {
            Event::Sessions(rows) => snapshot.sessions.clone_from(rows),
            Event::Meta { doc, .. } => snapshot.meta.clone_from(doc),
            Event::Composer { doc, .. } => snapshot.composer.clone_from(doc),
            Event::ProviderInfo { info } => {
                snapshot.providers.insert(info.provider, info.clone());
            }
            Event::Machine(m) if matches!(m.status, MachineStatus::Connected { .. }) => snapshot.home.clone_from(&m.home),
            _ => return,
        }
        snapshot.last_seen_ms = Some(now);
        entry.dirty = true;
        self.wake.try_send(None).ok();
    }

    pub fn flush(&self) {
        let (tx, rx) = mpsc::channel();
        if self.wake.send(Some(tx)).is_ok() {
            rx.recv().ok();
        }
    }
}
