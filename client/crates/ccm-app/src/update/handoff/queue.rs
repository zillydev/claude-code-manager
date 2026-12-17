use std::{
    io::{self, PipeReader, Read},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    ptr,
    time::{Duration, Instant},
};

struct Queue(OwnedFd);

impl Queue {
    fn new() -> io::Result<Self> {
        let fd = unsafe { libc::kqueue() };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    fn add(&self, ident: i32, filter: i16, fflags: u32) -> io::Result<()> {
        let change = libc::kevent { ident: ident as usize, filter, flags: libc::EV_ADD, fflags, data: 0, udata: ptr::null_mut() };
        if unsafe { libc::kevent(self.0.as_raw_fd(), &change, 1, ptr::null_mut(), 0, ptr::null()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn exited(&self, pid: i32) -> io::Result<bool> {
        match self.add(pid, libc::EVFILT_PROC, libc::NOTE_EXIT) {
            Ok(()) => Ok(false),
            Err(err) if err.raw_os_error() == Some(libc::ESRCH) => Ok(true),
            Err(err) => Err(err),
        }
    }

    fn next(&self, deadline: Instant) -> io::Result<i16> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let timeout = libc::timespec { tv_sec: left.as_secs() as _, tv_nsec: left.subsec_nanos() as _ };
            let mut event = std::mem::MaybeUninit::<libc::kevent>::uninit();
            let n = unsafe { libc::kevent(self.0.as_raw_fd(), ptr::null(), 0, event.as_mut_ptr(), 1, &timeout) };
            match n {
                1 => return Ok(unsafe { event.assume_init() }.filter),
                0 => return Err(io::ErrorKind::TimedOut.into()),
                _ => {
                    let err = io::Error::last_os_error();
                    if err.kind() != io::ErrorKind::Interrupted {
                        return Err(err);
                    }
                }
            }
        }
    }
}

pub(in crate::update) fn wait_exit(pid: i32, timeout: Duration) -> io::Result<()> {
    let queue = Queue::new()?;
    if !queue.exited(pid)? {
        queue.next(Instant::now() + timeout)?;
    }
    Ok(())
}

pub(super) fn watch(pid: i32, mut pipe: PipeReader, timeout: Duration, mut mark: impl FnMut(&str)) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    let queue = Queue::new()?;
    let fd = pipe.as_raw_fd();
    if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    queue.add(fd, libc::EVFILT_READ, 0)?;
    let mut exited = queue.exited(pid)?;
    let mut entered = false;
    loop {
        if !exited {
            exited = match queue.next(deadline) {
                Ok(filter) => filter == libc::EVFILT_PROC,
                // A covered window may never present a frame while the relaunched app is alive.
                Err(err) if entered && err.kind() == io::ErrorKind::TimedOut => return Ok(()),
                Err(err) => return Err(err),
            };
        }
        // NOTE_EXIT can arrive first even when both bytes are already in the pipe.
        let mut buf = [0; 2];
        let count = match pipe.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && exited => 0,
            Err(e) => return Err(e),
        };
        if count == 0 {
            let phase = if entered { "the first frame" } else { "main" };
            return Err(io::Error::other(format!("App closed the readiness pipe before {phase}")));
        }
        for byte in &buf[..count] {
            match (*byte, entered) {
                (b'M', false) => {
                    entered = true;
                    mark("main_us");
                }
                (b'R', true) => {
                    mark("frame_us");
                    return Ok(());
                }
                _ => return Err(io::Error::other("Invalid app readiness signal")),
            }
        }
    }
}
