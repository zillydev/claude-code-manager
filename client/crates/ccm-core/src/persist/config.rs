//! `config.json`: the settings document. Loading migrates and clamps; saving replaces the whole document (last writer
//! wins) and drops keys `Config` does not know, such as the retired `integrations.preciseStatus`.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ccm_domain::backend::settings::Config;

use super::file::{self, OnDisk};

/// The settings file at one path. Clones and other stores on the same path share its lock.
#[derive(Clone, Debug)]
pub struct ConfigStore {
    path: PathBuf,
    lock: Arc<Mutex<u64>>,
}

impl ConfigStore {
    /// The file at `path`; nothing is read until the first call.
    pub fn new(path: impl Into<PathBuf>) -> ConfigStore {
        let path = path.into();
        let lock = file::lock_for(&path);
        ConfigStore { path, lock }
    }

    /// The file this store reads and writes.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The settings, migrated and clamped. A missing file is created with defaults (best effort: a config dir that
    /// can't be written still answers defaults). A malformed or unreadable file answers defaults and is left untouched
    /// for the user to fix.
    pub fn load(&self) -> Config {
        let _held = file::hold(&self.lock);
        match file::read_doc::<serde_json::Value>(&self.path) {
            Ok(OnDisk::Doc(value)) => from_value(value).unwrap_or_default(),
            Ok(OnDisk::Missing) => {
                let config = Config::default();
                if let Err(e) = file::write_json(&self.path, &config) {
                    eprintln!("[config] could not create {}: {e}", self.path.display());
                }
                config
            }
            Ok(OnDisk::Malformed) | Err(_) => Config::default(),
        }
    }

    /// The settings as `load` reads them, but a missing file is left missing: a reader that is not the app (the
    /// `ccm session` daemon) never creates the user's settings.
    pub fn peek(&self) -> Config {
        let _held = file::hold(&self.lock);
        match file::read_doc::<serde_json::Value>(&self.path) {
            Ok(OnDisk::Doc(value)) => from_value(value).unwrap_or_default(),
            Ok(OnDisk::Missing | OnDisk::Malformed) | Err(_) => Config::default(),
        }
    }

    pub fn machines(&self) -> io::Result<Vec<ccm_domain::MachineConfig>> {
        let _held = file::hold(&self.lock);
        read_machines(&self.read_object()?)
    }

    fn read_object(&self) -> io::Result<serde_json::Map<String, serde_json::Value>> {
        match file::read_doc(&self.path)? {
            OnDisk::Missing => Ok(Default::default()),
            OnDisk::Doc(object) => Ok(object),
            OnDisk::Malformed => Err(io::Error::other("malformed config.json")),
        }
    }

    pub fn update_machines(&self, edit: impl FnOnce(&mut Vec<ccm_domain::MachineConfig>) -> io::Result<()>) -> io::Result<()> {
        let _held = file::hold(&self.lock);
        let _across = file::hold_across(&self.path);
        let mut object = self.read_object()?;
        let mut machines = read_machines(&object)?;
        edit(&mut machines)?;
        object.insert("machines".into(), serde_json::to_value(machines)?);
        file::write_json(&self.path, &object)
    }

    pub fn update(&self, edit: impl FnOnce(&mut Config) -> io::Result<()>) -> io::Result<Config> {
        let _held = file::hold(&self.lock);
        let _across = file::hold_across(&self.path);
        let mut config = match file::read_doc::<serde_json::Value>(&self.path)? {
            OnDisk::Missing => Config::default(),
            OnDisk::Doc(v) => from_value(v).ok_or_else(|| io::Error::other("invalid settings"))?,
            OnDisk::Malformed => return Err(io::Error::other("malformed settings")),
        };
        edit(&mut config)?;
        let saved = config.clamped();
        file::write_json(&self.path, &saved)?;
        Ok(saved)
    }

    /// Replaces the whole document with `config`, clamped, and returns what is stored.
    pub fn save(&self, config: Config) -> io::Result<Config> {
        let config = config.clamped();
        let _held = file::hold(&self.lock);
        file::write_json(&self.path, &config)?;
        Ok(config)
    }
}

fn read_machines(object: &serde_json::Map<String, serde_json::Value>) -> io::Result<Vec<ccm_domain::MachineConfig>> {
    object.get("machines").map_or_else(|| Ok(vec![]), |v| serde_json::from_value(v.clone()).map_err(io::Error::other))
}

/// A parsed document as `Config`: legacy `ui.compact: true` moves a still-default `appearance.defaultMode` to
/// `conversation` (Compact's closest successor) and is never written back; numbers out of range are clamped.
fn from_value(value: serde_json::Value) -> Option<Config> {
    let compact = value.pointer("/ui/compact").and_then(serde_json::Value::as_bool) == Some(true);
    let mut config: Config = serde_json::from_value(value).ok()?;
    if compact && config.appearance.default_mode == "default" {
        "conversation".clone_into(&mut config.appearance.default_mode);
    }
    Some(config.clamped())
}
