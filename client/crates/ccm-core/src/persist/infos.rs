//! `chat-info.rune.json`: what each provider's CLI last said of itself (models, commands, modes), a host's report or a probe's answer, so a
//! session that was never hosted lists them right after a restart. A cache: a file that does not parse reads as empty and the next save
//! replaces it.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatInfo, collapse_levels, split_unlisted};

use super::file::{self, OnDisk};

#[derive(Clone, Debug)]
pub struct InfoStore {
    path: PathBuf,
    lock: Arc<Mutex<u64>>,
}

impl InfoStore {
    pub fn new(path: impl Into<PathBuf>) -> InfoStore {
        let path = path.into();
        let lock = file::lock_for(&path);
        InfoStore { path, lock }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The cached infos; Agy's read one row per model, as a cache written with an id per thinking level holds them.
    pub fn load(&self) -> io::Result<BTreeMap<Provider, ChatInfo>> {
        let _held = file::hold(&self.lock);
        let mut infos: BTreeMap<Provider, ChatInfo> = match file::read_doc(&self.path)? {
            OnDisk::Doc(infos) => infos,
            OnDisk::Missing | OnDisk::Malformed => BTreeMap::new(),
        };
        if let Some(agy) = infos.get_mut(&Provider::Agy) {
            agy.models = collapse_levels(std::mem::take(&mut agy.models));
            agy.default_model = agy.default_model.as_deref().map(|m| split_unlisted(&agy.models, m).0.to_owned());
        }
        Ok(infos)
    }

    pub fn save(&self, infos: &BTreeMap<Provider, ChatInfo>) -> io::Result<()> {
        let _held = file::hold(&self.lock);
        file::write_json(&self.path, infos)
    }
}
