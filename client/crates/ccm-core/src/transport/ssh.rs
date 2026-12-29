//! SSH only carries the stream. The connection supervisor owns retries and the protocol handshake.
use super::{Connection, framing::BRIDGE_READY};
use crate::{
    multi::{ConnectError, TransportConnector},
    process::{ChildGroup, Spawned},
    util::{lock, thread},
};
use ccm_domain::{MachineConfig, MachineErrorKind};
use std::{
    io::{self, BufReader, Read},
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

#[derive(Clone)]
pub struct SshBridgeTransport {
    program: PathBuf,
    deadline: Duration,
}

impl Default for SshBridgeTransport {
    fn default() -> Self {
        Self::new("ssh")
    }
}

impl SshBridgeTransport {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self { program: program.into(), deadline: Duration::from_secs(15) }
    }
    pub fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }
}

pub fn valid_target(target: &str) -> bool {
    !target.is_empty() && !target.starts_with('-') && !target.contains(|c: char| c.is_control() || c.is_whitespace())
}

pub(crate) fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn remote_command(path: Option<&str>) -> String {
    let explicit = match path.filter(|s| !s.is_empty()) {
        Some(p) => match p.strip_prefix("~/") {
            Some(tail) => format!(r#""$HOME/"{}"#, quote(tail)),
            None => quote(p),
        },
        None => String::new(),
    };
    let script = format!(
        r#"export CCM_BRIDGE_READY=1
for bin in {explicit} "$HOME/.cargo/bin/ccm" "$HOME/.local/bin/ccm"; do
    if [ -f "$bin" ] && [ -x "$bin" ]; then exec "$bin" _bridge; fi
done
if bin=$(command -v ccm); then exec "$bin" _bridge; fi
echo CCM_NO_CCM >&2
exit 127"#
    );
    format!("sh -c {}", quote(&script))
}

fn failure(code: Option<i32>, tail: &[u8]) -> ConnectError {
    let message = String::from_utf8_lossy(tail).trim().to_owned();
    let lower = message.to_ascii_lowercase();
    let has = |snippets: &[&str]| snippets.iter().any(|s| lower.contains(s));
    let kind = if code == Some(127) || has(&["ccm_no_ccm", "ccm: command not found"]) {
        MachineErrorKind::NoCcm
    } else if has(&[
        "permission denied",
        "authentication failed",
        "host key verification failed",
        "remote host identification has changed",
        "too many authentication failures",
    ]) {
        MachineErrorKind::Auth
    } else if has(&[
        "incompatible",
        "unrecognized subcommand",
        "does not support desktop",
        "older ccm daemon",
        "cannot verify session roots",
    ]) {
        MachineErrorKind::Incompatible
    } else {
        MachineErrorKind::Unreachable
    };
    let message = if kind == MachineErrorKind::NoCcm {
        "ccm was not found on the remote machine".into()
    } else if message.is_empty() {
        format!("SSH exited before the bridge was ready (status {code:?})")
    } else {
        message
    };
    ConnectError { kind, message }
}

fn stderr_tail(mut stderr: impl Read) -> Vec<u8> {
    const CAP: usize = 8192;
    let mut tail = Vec::new();
    let mut buf = [0; 4096];
    loop {
        match stderr.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                tail.extend_from_slice(&buf[..n]);
                if tail.len() > CAP {
                    tail.drain(..tail.len() - CAP);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    tail
}

fn ready<R: Read>(stdout: R) -> io::Result<BufReader<R>> {
    let mut reader = BufReader::new(stdout);
    let mut prefix = 0;
    for byte in reader.by_ref().bytes().take(64 * 1024) {
        let b = byte?;
        prefix = if b == BRIDGE_READY[prefix] { prefix + 1 } else { usize::from(b == BRIDGE_READY[0]) };
        if prefix == BRIDGE_READY.len() {
            return Ok(reader);
        }
    }
    Err(io::Error::other("no CCM bridge marker"))
}

impl TransportConnector for SshBridgeTransport {
    fn connect(&self, config: &MachineConfig) -> Result<Connection, ConnectError> {
        if !valid_target(&config.ssh_target) {
            return Err("invalid SSH target".to_owned().into());
        }
        let mut command = Command::new(&self.program);
        command
            .args([
                "-o",
                "BatchMode=yes",
                "-T",
                "-o",
                "ServerAliveInterval=10",
                "-o",
                "ServerAliveCountMax=2",
                "-o",
                "ConnectTimeout=10",
                "--",
            ])
            .arg(&config.ssh_target)
            .arg(remote_command(config.ccm_path.as_deref()));
        let Spawned { group, stdin, stdout, stderr } = ChildGroup::spawn(command, |_| {}).map_err(|e| e.to_string())?;
        let (err_tx, err_rx) = mpsc::channel();
        thread("ccm-ssh-stderr", move || {
            err_tx.send(stderr_tail(stderr)).ok();
        })
        .map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::channel();
        thread("ccm-ssh-ready", move || {
            tx.send(ready(stdout)).ok();
        })
        .map_err(|e| e.to_string())?;
        let reader = match rx.recv_timeout(self.deadline) {
            Ok(Ok(reader)) => reader,
            Ok(Err(_)) => {
                let grace = Duration::from_millis(300);
                let code = group.wait_timeout(grace).and_then(|s| s.code());
                return Err(failure(code, &err_rx.recv_timeout(grace).unwrap_or_default()));
            }
            Err(_) => return Err("SSH bridge startup timed out".to_owned().into()),
        };
        let child = Mutex::new(Some(group));
        Ok(Connection {
            reader: Box::new(reader),
            writer: Box::new(stdin),
            close: Arc::new(move || {
                lock(&child).take();
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};
    fn target() -> MachineConfig {
        MachineConfig { id: None, label: "desk".into(), ssh_target: "box".into(), enabled: true, ccm_path: None }
    }

    #[test]
    fn failures_and_silent_peers_have_distinct_bounded_outcomes() -> io::Result<()> {
        use MachineErrorKind::*;
        let root = tempfile::tempdir()?;
        let binary = root.path().join("ssh");
        for (body, expected) in [
            ("echo 'Permission denied (publickey).' >&2; exit 255", Auth),
            ("echo 'CCM_NO_CCM' >&2; exit 127", NoCcm),
            ("echo 'incompatible CCM protocol' >&2; exit 1", Incompatible),
            ("echo 'Connection refused' >&2; exit 255", Unreachable),
            ("exec /bin/sleep 30", Unreachable),
        ] {
            fs::write(&binary, format!("#!/bin/sh\n{body}\n"))?;
            fs::set_permissions(&binary, fs::Permissions::from_mode(0o700))?;
            let timeout = if body.starts_with("exec") { Duration::from_millis(50) } else { Duration::from_secs(3) };
            let err = SshBridgeTransport::new(&binary)
                .with_deadline(timeout)
                .connect(&target())
                .err()
                .ok_or_else(|| io::Error::other("unexpected success"))?;
            assert_eq!(err.kind, expected, "{err:?}");
            if body.starts_with("exec") {
                assert!(err.message.contains("timed out"))
            }
        }
        Ok(())
    }

    #[test]
    fn the_remote_shell_resolves_the_first_executable_and_quotes_user_paths() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let bin = root.path().join("bin");
        fs::create_dir(&bin)?;
        std::os::unix::fs::symlink("/bin/sh", bin.join("sh"))?;
        let explicit = "chosen ' $x; one";
        let try_path = |path: Option<&str>| {
            Command::new("/bin/sh").env_clear().env("HOME", root.path()).env("PATH", &bin).arg("-c").arg(remote_command(path)).output()
        };
        let missing = try_path(None)?;
        assert_eq!(missing.status.code(), Some(127));
        assert_eq!(missing.stderr, b"CCM_NO_CCM\n");
        for (n, name) in ["bin/ccm", ".local/bin/ccm", ".cargo/bin/ccm", explicit].iter().enumerate() {
            let exe = root.path().join(name);
            fs::create_dir_all(exe.parent().ok_or_else(|| io::Error::other("path"))?)?;
            fs::write(&exe, format!("#!/bin/sh\necho {n} \"$1\""))?;
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o700))?;
            let result = try_path(Some(&format!("~/{explicit}")))?;
            assert_eq!(String::from_utf8_lossy(&result.stdout), format!("{n} _bridge\n"), "{result:?}");
        }
        Ok(())
    }
}
