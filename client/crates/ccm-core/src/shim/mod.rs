//! A resolved CLI launch crosses stdin once. Only chat traffic crosses the reconnectable socket.

mod client;
mod server;
pub(crate) use client::{Client, Connection};
pub use server::serve;

use crate::driver::DriverSpec;
use crate::session_lock::LockDir;
use ccm_domain::Provider;
use serde::{Deserialize, Serialize};
use std::io;
use std::os::unix::{
    fs::symlink,
    net::{UnixListener, UnixStream},
};
use std::path::{Path, PathBuf};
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
    #[serde(default)]
    pub automation: Option<ccm_domain::backend::run::Attempt>,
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

const SUN_LEN: usize = 104;

fn alias(target: &Path, base: &Path) -> io::Result<tempfile::NamedTempFile<()>> {
    let target = std::path::absolute(target)?;
    tempfile::Builder::new().prefix("").rand_bytes(8).make_in(base, |p| symlink(&target, p))
}

pub(crate) fn connect_socket(path: &Path) -> io::Result<UnixStream> {
    connect_in(path, &std::env::temp_dir())
}

fn connect_in(path: &Path, base: &Path) -> io::Result<UnixStream> {
    if path.as_os_str().len() < SUN_LEN {
        return UnixStream::connect(path);
    }
    let link = alias(path, base)?;
    UnixStream::connect(link.path())
}

pub(crate) fn bind_socket(path: &Path) -> io::Result<UnixListener> {
    bind_in(path, &std::env::temp_dir())
}

fn bind_in(path: &Path, base: &Path) -> io::Result<UnixListener> {
    if path.as_os_str().len() < SUN_LEN {
        return UnixListener::bind(path);
    }
    // Bind a short name in the real directory, then atomically rename it without replacing another listener.
    let dir = path.parent().ok_or_else(|| io::Error::other("missing socket directory"))?;
    let link = alias(dir, base)?;
    let socket = tempfile::Builder::new().prefix(".").rand_bytes(8).make_in(link.path(), |p| UnixListener::bind(p))?;
    socket.persist_noclobber(path).map_err(|e| e.error)
}

#[cfg(test)]
mod tests {
    use std::io::{self, Read, Write};

    #[test]
    fn long_socket_names_round_trip_under_a_long_temp_base() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let base = temp.path().join("t".repeat(60usize.saturating_sub(temp.path().as_os_str().len()).max(1)));
        let dir = temp.path().join("sockets").join("d".repeat(64));
        std::fs::create_dir(&base)?;
        std::fs::create_dir_all(&dir)?;
        let name = "00000000-0000-4000-8000-000000000000.sock";
        let path = dir.join(name);
        assert!(base.as_os_str().len() >= 60 && name.len() == 41 && path.as_os_str().len() >= 104);
        let listener = super::bind_in(&path, &base)?;
        let mut client = super::connect_in(&path, &base)?;
        for addr in [listener.local_addr()?, client.peer_addr()?] {
            assert!(addr.as_pathname().is_some_and(|p| p.as_os_str().len() < 104), "{addr:?}");
        }
        assert!(std::fs::read_dir(&base)?.next().is_none(), "temporary aliases must be removed");
        let (mut server, _) = listener.accept()?;
        client.write_all(b"x")?;
        let mut byte = [0; 1];
        server.read_exact(&mut byte)?;
        server.write_all(&byte)?;
        client.read_exact(&mut byte)?;
        assert_eq!(&byte, b"x");
        Ok(())
    }
}
