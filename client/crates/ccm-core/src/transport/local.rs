//! Both ends authenticate before exchanging a single byte, including one-shot CLI connections.
use std::fs::{DirBuilder, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::{
    fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    net::UnixStream,
};
use std::path::Path;

pub fn effective_uid() -> libc::uid_t {
    // SAFETY: geteuid has no arguments or error case.
    unsafe { libc::geteuid() }
}

pub fn prepare_runtime(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    verify_runtime(dir)
}

pub fn verify_runtime(dir: &Path) -> io::Result<()> {
    let meta = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY).open(dir)?.metadata()?;
    if meta.uid() != effective_uid() || meta.mode() & 0o7777 != 0o700 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} must be owned by uid {} with mode 0700", dir.display(), effective_uid()),
        ));
    }
    Ok(())
}

pub fn connect_socket(path: &Path) -> io::Result<UnixStream> {
    verify_runtime(path.parent().ok_or_else(|| io::Error::other("missing socket directory"))?)?;
    let stream = UnixStream::connect(path)?;
    verify_peer(&stream)?;
    Ok(stream)
}

pub fn verify_peer(stream: &UnixStream) -> io::Result<()> {
    same_user(peer_uid(stream)?)
}

fn same_user(uid: libc::uid_t) -> io::Result<()> {
    if uid != effective_uid() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "CCM socket peer has a different effective uid"));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn peer_uid(stream: &UnixStream) -> io::Result<libc::uid_t> {
    Ok(credentials(stream)?.uid)
}

#[cfg(target_os = "linux")]
pub fn peer_pid(stream: &UnixStream) -> io::Result<u32> {
    let pid = credentials(stream)?.pid;
    if pid <= 0 {
        return Err(io::Error::other("missing socket peer PID"));
    }
    Ok(pid as u32)
}

#[cfg(target_os = "linux")]
fn credentials(stream: &UnixStream) -> io::Result<libc::ucred> {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of_val(&cred) as libc::socklen_t;
    // SAFETY: the descriptor is borrowed and the output buffer has exactly len bytes.
    let rc = unsafe {
        libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, std::ptr::from_mut(&mut cred).cast(), &mut len)
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if len as usize != std::mem::size_of_val(&cred) {
        return Err(io::Error::other("incomplete socket credentials"));
    }
    Ok(cred)
}

#[cfg(not(target_os = "linux"))]
fn peer_uid(stream: &UnixStream) -> io::Result<libc::uid_t> {
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: both pointers refer to valid output slots for the duration of the call.
    if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(uid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    #[test]
    fn both_peers_and_the_directory_must_belong_to_this_user() -> io::Result<()> {
        let (a, b) = UnixStream::pair()?;
        verify_peer(&a)?;
        #[cfg(target_os = "linux")]
        assert_eq!(peer_pid(&a)?, std::process::id());
        verify_peer(&b)?;
        assert!(same_user(effective_uid() ^ 1).is_err());
        let dir = tempfile::tempdir()?;
        let run = dir.path().join("run");
        prepare_runtime(&run)?;
        let alias = dir.path().join("alias");
        symlink(&run, &alias)?;
        assert!(prepare_runtime(&alias).is_err());
        std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755))?;
        assert!(prepare_runtime(&run).is_err());
        assert_eq!(std::fs::metadata(run)?.mode() & 0o777, 0o755);
        Ok(())
    }
}
