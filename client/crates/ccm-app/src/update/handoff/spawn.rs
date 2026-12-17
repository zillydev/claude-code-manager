use crate::update::ready;
use std::{
    cell::Cell,
    ffi::{CString, OsStr},
    io,
    os::{fd::RawFd, unix::ffi::OsStrExt},
    path::Path,
    ptr,
};

const POSIX_SPAWN_SETSID: i32 = 0x0400;
const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;

unsafe extern "C" {
    fn qos_class_self() -> u32;
    fn pthread_set_qos_class_self_np(class: u32, priority: i32) -> i32;
}

pub(in crate::update) fn interactive(on: bool) {
    // Darwin's spawn QoS attribute only accepts background and utility. Boost the launching and launched threads directly.
    thread_local! { static PREVIOUS: Cell<u32> = const { Cell::new(0) }; }
    const QOS_CLASS_DEFAULT: u32 = 0x15;
    let class = if on {
        PREVIOUS.set(unsafe { qos_class_self() });
        QOS_CLASS_USER_INTERACTIVE
    } else {
        match PREVIOUS.take() {
            0 => QOS_CLASS_DEFAULT,
            class => class,
        }
    };
    unsafe { pthread_set_qos_class_self_np(class, 0) };
}

fn check(rc: i32) -> io::Result<()> {
    if rc == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(rc)) }
}

struct Setup {
    attr: libc::posix_spawnattr_t,
    actions: libc::posix_spawn_file_actions_t,
}

impl Drop for Setup {
    fn drop(&mut self) {
        unsafe {
            if !self.attr.is_null() {
                libc::posix_spawnattr_destroy(&mut self.attr);
            }
            if !self.actions.is_null() {
                libc::posix_spawn_file_actions_destroy(&mut self.actions);
            }
        }
    }
}

impl Setup {
    fn new(write: Option<RawFd>) -> io::Result<Self> {
        let mut setup = Self { attr: ptr::null_mut(), actions: ptr::null_mut() };
        let flags = POSIX_SPAWN_SETSID | libc::POSIX_SPAWN_CLOEXEC_DEFAULT | libc::POSIX_SPAWN_SETSIGDEF | libc::POSIX_SPAWN_SETSIGMASK;
        unsafe {
            check(libc::posix_spawnattr_init(&mut setup.attr))?;
            check(libc::posix_spawn_file_actions_init(&mut setup.actions))?;
            check(libc::posix_spawnattr_setflags(&mut setup.attr, flags as i16))?;
            let mut defaults = 0;
            libc::sigfillset(&mut defaults);
            check(libc::posix_spawnattr_setsigdefault(&mut setup.attr, &defaults))?;
            check(libc::posix_spawnattr_setsigmask(&mut setup.attr, &0))?;

            // Launch Services may otherwise attribute the replacement's lifetime to the exiting app.
            let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"responsibility_spawnattrs_setdisclaim".as_ptr());
            if !symbol.is_null() {
                let disclaim: unsafe extern "C" fn(*mut libc::posix_spawnattr_t, i32) -> i32 = std::mem::transmute(symbol);
                disclaim(&mut setup.attr, 1);
            }
            if let Some(fd) = write {
                check(libc::posix_spawn_file_actions_adddup2(&mut setup.actions, fd, 3))?;
            }
            for fd in 0..=2 {
                check(libc::posix_spawn_file_actions_addopen(&mut setup.actions, fd, c"/dev/null".as_ptr(), libc::O_RDWR, 0))?;
            }
        }
        Ok(setup)
    }
}

fn strings(values: impl Iterator<Item = impl AsRef<OsStr>>) -> io::Result<Vec<CString>> {
    values.map(|s| Ok(CString::new(s.as_ref().as_bytes())?)).collect()
}

fn pointers(strings: &[CString]) -> Vec<*mut libc::c_char> {
    strings.iter().map(|s| s.as_ptr().cast_mut()).chain([ptr::null_mut()]).collect()
}

pub(in crate::update) fn detached(exe: &Path, args: &[String], ready_pipe: Option<RawFd>) -> io::Result<i32> {
    let setup = Setup::new(ready_pipe)?;
    let argv = strings(std::iter::once(exe.as_os_str()).chain(args.iter().map(OsStr::new)))?;
    let mut env = strings(std::env::vars_os().filter(|(key, _)| key != ready::FD).map(|(mut key, value)| {
        key.push("=");
        key.push(value);
        key
    }))?;
    if ready_pipe.is_some() {
        env.push(CString::new(format!("{}=3", ready::FD))?);
    }
    let mut pid = 0;
    unsafe {
        check(libc::posix_spawn(
            &mut pid,
            argv[0].as_ptr(),
            &setup.actions,
            &setup.attr,
            pointers(&argv).as_ptr(),
            pointers(&env).as_ptr(),
        ))?;
    }
    Ok(pid)
}
