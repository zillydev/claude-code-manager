//! A resolved CLI launch crosses stdin once. Only chat traffic crosses the reconnectable socket.

mod client;
mod server;
pub(crate) use client::{Client, Connection};
pub use server::serve;

use crate::driver::DriverSpec;
use crate::session_lock::LockDir;
use ccm_domain::Provider;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;

const READY: &str = "ccm-shim: ready";
const FAILED: &str = "ccm-shim: error: ";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShimConfig {
    pub exe: PathBuf,
    pub dir: PathBuf,
    pub idle_ttl: Duration,
}

#[derive(Serialize, Deserialize)]
pub struct ShimLaunch {
    pub provider: Provider,
    pub spec: DriverSpec,
    pub dir: PathBuf,
    pub locks: LockDir,
    pub idle_ttl_ms: u64,
    pub minted: bool,
    pub returned: PathBuf,
    pub pending: Option<PathBuf>,
}

impl ShimLaunch {
    fn socket(&self) -> PathBuf {
        self.dir.join(format!("{}.sock", self.spec.session))
    }
}

// macOS's default runtime directory plus a UUID can fill sun_path. Only bind/connect need the short alias.
fn socket_path<T>(path: &std::path::Path, open: impl FnOnce(&std::path::Path) -> std::io::Result<T>) -> std::io::Result<T> {
    if path.as_os_str().len() < 104 {
        return open(path);
    }
    let dir = path.parent().ok_or_else(|| std::io::Error::other("missing shim directory"))?;
    let file = path.file_name().ok_or_else(|| std::io::Error::other("missing socket name"))?;
    let short = tempfile::Builder::new().prefix("").rand_bytes(8).tempdir()?;
    let alias = short.path().join("s");
    std::os::unix::fs::symlink(std::path::absolute(dir)?, &alias)?;
    open(&alias.join(file))
}
