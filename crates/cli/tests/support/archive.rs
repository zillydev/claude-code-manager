//! Registry and todo sandboxes borrow the CLI's cleared environment for their archive daemon.
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct Daemon(Child);

impl Daemon {
    pub fn start(mut ccm: Command, root: &Path) -> Self {
        let mut daemon = Self(
            ccm.current_dir(root)
                .args(["_daemon", "--persist"])
                .stdin(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(root.join("run/daemon.sock")).is_err() {
            assert!(
                daemon.0.try_wait().unwrap().is_none() && Instant::now() < deadline,
                "sandbox daemon failed to start"
            );
            std::thread::park_timeout(Duration::from_millis(10));
        }
        daemon
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().unwrap();
    }
}
