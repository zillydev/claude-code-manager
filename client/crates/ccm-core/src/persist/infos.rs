//! `chat-info.json`: what each provider's CLI last said of itself (models, commands, modes), a host's report or a probe's answer, so a
//! session that was never hosted lists them right after a restart. A cache: a file that does not parse reads as empty and the next save
//! replaces it. While the file is missing, malformed (the Tauri app's per-root cache under the same name) or holds no provider, a store
//! with a fallback reads that file instead; saves go to the store's own path and remove the fallback, so it is never read again.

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
    fallback: Option<PathBuf>,
    lock: Arc<Mutex<u64>>,
}

impl InfoStore {
    pub fn new(path: impl Into<PathBuf>) -> InfoStore {
        let path = path.into();
        let lock = file::lock_for(&path);
        InfoStore { path, fallback: None, lock }
    }

    /// The store at `path`, reading `fallback` until `path` holds a provider's info or the first save removes it.
    pub fn with_fallback(path: impl Into<PathBuf>, fallback: impl Into<PathBuf>) -> InfoStore {
        InfoStore { fallback: Some(fallback.into()), ..InfoStore::new(path) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The cached infos; Agy's read one row per model, as a cache written with an id per thinking level holds them.
    pub fn load(&self) -> io::Result<BTreeMap<Provider, ChatInfo>> {
        let _held = file::hold(&self.lock);
        let read = |path: &Path| -> io::Result<BTreeMap<Provider, ChatInfo>> {
            Ok(match file::read_doc(path)? {
                OnDisk::Doc(infos) => infos,
                OnDisk::Missing | OnDisk::Malformed => BTreeMap::new(),
            })
        };
        let mut infos = read(&self.path)?;
        if infos.is_empty()
            && let Some(fallback) = &self.fallback
        {
            infos = read(fallback)?;
        }
        if let Some(agy) = infos.get_mut(&Provider::Agy) {
            agy.models = collapse_levels(std::mem::take(&mut agy.models));
            agy.default_model = agy.default_model.as_deref().map(|m| split_unlisted(&agy.models, m).0.to_owned());
        }
        Ok(infos)
    }

    pub fn save(&self, infos: &BTreeMap<Provider, ChatInfo>) -> io::Result<()> {
        let _held = file::hold(&self.lock);
        file::write_json(&self.path, infos)?;
        self.fallback.as_deref().map_or(Ok(()), file::remove_if_present)
    }
}
