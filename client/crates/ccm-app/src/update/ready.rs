use std::{
    env,
    os::fd::RawFd,
    sync::atomic::{AtomicI32, Ordering},
};

static READY_FD: AtomicI32 = AtomicI32::new(-1);

pub(super) const FD: &str = "CCM_UPDATE_READY_FD";

pub fn signal_main_entered() {
    let Some(value) = env::var_os(FD) else { return };
    // Startup only, before Rune, the backend or the updater starts any threads.
    unsafe { env::remove_var(FD) };
    if let Some(fd) = value.to_str().and_then(|s| s.parse::<RawFd>().ok()).filter(|fd| *fd >= 3) {
        enter(fd);
    }
}

fn enter(fd: RawFd) {
    unsafe {
        if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0
            || libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) < 0
            || libc::fcntl(fd, libc::F_SETNOSIGPIPE, 1) < 0
            || libc::write(fd, b"M".as_ptr().cast(), 1) != 1
        {
            libc::close(fd);
            return;
        }
    }
    super::handoff::interactive(true);
    READY_FD.store(fd, Ordering::Release);
}

pub fn signal_first_frame_ready() {
    let fd = READY_FD.swap(-1, Ordering::AcqRel);
    if fd >= 0 {
        super::handoff::interactive(false);
        unsafe {
            libc::write(fd, b"R".as_ptr().cast(), 1);
            libc::close(fd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Read, os::fd::IntoRawFd};

    #[test]
    fn main_then_one_frame_closes_pipe() -> std::io::Result<()> {
        let (mut read, write) = std::io::pipe()?;
        let fd = write.into_raw_fd();
        enter(fd);
        assert_ne!(unsafe { libc::fcntl(fd, libc::F_GETFD) } & libc::FD_CLOEXEC, 0);
        assert_ne!(unsafe { libc::fcntl(fd, libc::F_GETFL) } & libc::O_NONBLOCK, 0);
        signal_first_frame_ready();
        signal_first_frame_ready();
        let mut bytes = vec![];
        read.read_to_end(&mut bytes)?;
        assert_eq!(bytes, b"MR");
        Ok(())
    }
}
