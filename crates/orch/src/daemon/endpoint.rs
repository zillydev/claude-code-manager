//! The daemon's socket file and the accept loop behind it. Neither stopping the loop nor the daemon's exit depends on
//! the file, which anyone may delete while the daemon runs.

use std::io;
use std::net::Shutdown;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

type FileId = (u64, u64);

/// What of the endpoint no longer leads a client here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// The runtime dir stands, so the next daemon finds this one's shims in it.
    Socket,
    RuntimeDir,
}

pub struct Endpoint {
    path: PathBuf,
    dir: PathBuf,
    socket_id: FileId,
    dir_id: FileId,
    stop: UnixStream,
}

/// The accepting half, which ends once its `Endpoint` stops or drops.
pub struct Acceptor {
    listener: UnixListener,
    stopped: UnixStream,
}

fn file_id(path: &Path) -> io::Result<FileId> {
    let meta = path.symlink_metadata()?;
    Ok((meta.dev(), meta.ino()))
}

/// Whether `path` is surely another file now. A failed look says nothing, unless it found nothing there.
fn moved(path: &Path, was: FileId) -> bool {
    match file_id(path) {
        Ok(id) => id != was,
        Err(e) => matches!(
            e.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
        ),
    }
}

impl Endpoint {
    pub fn bind(dir: &Path, path: PathBuf) -> io::Result<(Endpoint, Acceptor)> {
        let listener = UnixListener::bind(&path)?;
        // A client that hangs up between the poll and the accept must not block the loop there.
        listener.set_nonblocking(true)?;
        let (stop, stopped) = UnixStream::pair()?;
        let endpoint = Endpoint {
            socket_id: file_id(&path)?,
            dir_id: file_id(dir)?,
            dir: dir.to_path_buf(),
            path,
            stop,
        };
        Ok((endpoint, Acceptor { listener, stopped }))
    }

    pub fn lost(&self) -> Option<Lost> {
        if moved(&self.dir, self.dir_id) {
            Some(Lost::RuntimeDir)
        } else {
            moved(&self.path, self.socket_id).then_some(Lost::Socket)
        }
    }

    /// Ends the accept loop.
    pub fn stop(&self) {
        self.stop.shutdown(Shutdown::Both).ok();
    }

    /// Removes the socket file, unless another daemon's stands there by now.
    pub fn remove(&self) {
        if self.lost().is_none() {
            std::fs::remove_file(&self.path).ok();
        }
    }
}

impl Acceptor {
    /// The next connection; `None` once the endpoint stopped.
    pub fn accept(&self) -> Option<io::Result<UnixStream>> {
        loop {
            match readable([self.stopped.as_raw_fd(), self.listener.as_raw_fd()]) {
                Ok([true, _]) => return None,
                Ok([_, false]) => continue,
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Some(Err(e)),
            }
            return match self.listener.accept() {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                // macOS hands the listener's non-blocking mode on to what it accepts.
                accepted => Some(accepted.and_then(|(stream, _)| {
                    stream.set_nonblocking(false)?;
                    Ok(stream)
                })),
            };
        }
    }
}

/// Blocks until one of `fds` has something to read or was hung up; which have.
fn readable(fds: [RawFd; 2]) -> io::Result<[bool; 2]> {
    let mut polled = fds.map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    // SAFETY: poll(2) reads and writes only the two pollfds of `polled`, which outlives the call.
    let rc = unsafe { libc::poll(polled.as_mut_ptr(), 2, -1) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(polled.map(|p| p.revents != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_accept_loop_takes_clients_and_stops_whatever_became_of_its_socket_file() {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        std::fs::create_dir(&run).unwrap();
        let (endpoint, acceptor) = Endpoint::bind(&run, run.join("s")).unwrap();
        let client = UnixStream::connect(run.join("s")).unwrap();
        let served = acceptor.accept().unwrap().unwrap();
        drop(client);
        assert_eq!(io::Read::read(&mut &served, &mut [0]).unwrap(), 0);
        assert_eq!(endpoint.lost(), None);

        std::fs::remove_file(run.join("s")).unwrap();
        assert_eq!(endpoint.lost(), Some(Lost::Socket));
        let _other = UnixListener::bind(run.join("s")).unwrap();
        assert_eq!(endpoint.lost(), Some(Lost::Socket));
        endpoint.remove();
        assert!(run.join("s").exists(), "another daemon's socket stays");
        std::fs::remove_dir_all(&run).unwrap();
        assert_eq!(endpoint.lost(), Some(Lost::RuntimeDir));
        endpoint.stop();
        assert!(acceptor.accept().is_none());
    }
}
