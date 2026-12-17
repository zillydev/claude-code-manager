//! macOS Space lookup and window placement via SkyLight and yabai's scripting addition socket.

use std::{
    ffi::c_void,
    io::Write,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    ptr,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::Duration,
};

const K_CF_NUMBER_SINT32_TYPE: isize = 3;
const K_CF_NUMBER_SINT64_TYPE: isize = 4;
const CGS_ALL_SPACES_MASK: i32 = 0x7;
const CGS_USER_SPACE_TYPE: i32 = 0;
const SA_OPCODE_WINDOW_TO_SPACE: u8 = 0x13;
const SA_TIMEOUT: Duration = Duration::from_millis(150);
const MOVE_CONFIRM: Duration = Duration::from_millis(300);

type MainConnectionFn = unsafe extern "C" fn() -> i32;
type SpaceGetTypeFn = unsafe extern "C" fn(i32, u64) -> i32;
type CopySpacesForWindowsFn = unsafe extern "C" fn(i32, i32, *const c_void) -> *const c_void;
type MoveWindowsToSpaceFn = unsafe extern "C" fn(i32, *const c_void, u64);

struct SkyLight {
    main_connection: MainConnectionFn,
    space_get_type: SpaceGetTypeFn,
    copy_spaces_for_windows: CopySpacesForWindowsFn,
    move_windows_to_space: Option<MoveWindowsToSpaceFn>,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeArrayCallBacks: c_void;
    fn CFArrayCreate(allocator: *const c_void, values: *const *const c_void, num_values: isize, call_backs: *const c_void)
    -> *const c_void;
    fn CFArrayGetCount(array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const c_void, idx: isize) -> *const c_void;
    fn CFNumberCreate(allocator: *const c_void, number_type: isize, value_ptr: *const c_void) -> *const c_void;
    fn CFNumberGetValue(number: *const c_void, number_type: isize, value_ptr: *mut c_void) -> bool;
    fn CFRelease(cf: *const c_void);
}

fn skylight() -> Option<&'static SkyLight> {
    static SYMBOLS: OnceLock<Option<SkyLight>> = OnceLock::new();
    SYMBOLS
        .get_or_init(|| {
            let handle = unsafe {
                libc::dlopen(c"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL)
            };
            if handle.is_null() {
                return None;
            }
            let sym = |name: &'static std::ffi::CStr| unsafe { libc::dlsym(handle, name.as_ptr()) };
            let main_connection = sym(c"SLSMainConnectionID");
            let space_get_type = sym(c"SLSSpaceGetType");
            let copy_spaces_for_windows = sym(c"SLSCopySpacesForWindows");
            if main_connection.is_null() || space_get_type.is_null() || copy_spaces_for_windows.is_null() {
                return None;
            }
            let move_windows_to_space = sym(c"SLSMoveWindowsToManagedSpace");
            Some(SkyLight {
                main_connection: unsafe { std::mem::transmute::<*mut c_void, MainConnectionFn>(main_connection) },
                space_get_type: unsafe { std::mem::transmute::<*mut c_void, SpaceGetTypeFn>(space_get_type) },
                copy_spaces_for_windows: unsafe { std::mem::transmute::<*mut c_void, CopySpacesForWindowsFn>(copy_spaces_for_windows) },
                move_windows_to_space: (!move_windows_to_space.is_null())
                    .then(|| unsafe { std::mem::transmute::<*mut c_void, MoveWindowsToSpaceFn>(move_windows_to_space) }),
            })
        })
        .as_ref()
}

struct CfGuard(*const c_void);

impl Drop for CfGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

fn wid_array(wid: u32) -> Option<CfGuard> {
    let raw_wid = wid as i32;
    let num = unsafe { CFNumberCreate(ptr::null(), K_CF_NUMBER_SINT32_TYPE, (&raw const raw_wid).cast()) };
    if num.is_null() {
        return None;
    }
    let _num = CfGuard(num);
    let items = [num];
    let array = unsafe { CFArrayCreate(ptr::null(), items.as_ptr(), 1, &raw const kCFTypeArrayCallBacks) };
    if array.is_null() {
        return None;
    }
    Some(CfGuard(array))
}

/// The managed desktop Space id currently holding `wid`, if any.
pub(super) fn window_space(wid: u32) -> Option<u64> {
    if wid == 0 {
        return None;
    }
    let sl = skylight()?;
    let cid = unsafe { (sl.main_connection)() };
    let array = wid_array(wid)?;
    let spaces = unsafe { (sl.copy_spaces_for_windows)(cid, CGS_ALL_SPACES_MASK, array.0) };
    if spaces.is_null() {
        return None;
    }
    let spaces = CfGuard(spaces);
    let count = unsafe { CFArrayGetCount(spaces.0) };
    for idx in 0..count {
        let item = unsafe { CFArrayGetValueAtIndex(spaces.0, idx) };
        if item.is_null() {
            continue;
        }
        let mut sid = 0u64;
        if unsafe { CFNumberGetValue(item, K_CF_NUMBER_SINT64_TYPE, (&raw mut sid).cast()) }
            && sid > 0
            && unsafe { (sl.space_get_type)(cid, sid) } == CGS_USER_SPACE_TYPE
        {
            return Some(sid);
        }
    }
    None
}

fn is_user_space(sid: u64) -> bool {
    let Some(sl) = skylight() else { return false };
    if sid == 0 {
        return false;
    }
    let cid = unsafe { (sl.main_connection)() };
    unsafe { (sl.space_get_type)(cid, sid) == CGS_USER_SPACE_TYPE }
}

fn sa_window_to_space_packet(sid: u64, wid: u32) -> [u8; 15] {
    let mut buf = [0u8; 15];
    buf[0..2].copy_from_slice(&13i16.to_le_bytes());
    buf[2] = SA_OPCODE_WINDOW_TO_SPACE;
    buf[3..11].copy_from_slice(&sid.to_le_bytes());
    buf[11..15].copy_from_slice(&wid.to_le_bytes());
    buf
}

fn yabai_sa_socket_path() -> Option<PathBuf> {
    let user = std::env::var("USER").ok().filter(|u| !u.is_empty())?;
    Some(PathBuf::from(format!("/tmp/yabai-sa_{user}.socket")))
}

fn send_sa_window_to_space(path: &Path, sid: u64, wid: u32) -> bool {
    let Ok(mut stream) = UnixStream::connect(path) else { return false };
    let _ = stream.set_write_timeout(Some(SA_TIMEOUT));
    let _ = stream.set_read_timeout(Some(SA_TIMEOUT));
    stream.write_all(&sa_window_to_space_packet(sid, wid)).is_ok()
}

fn move_via_skylight(wid: u32, sid: u64) -> bool {
    let Some(sl) = skylight() else { return false };
    let Some(move_fn) = sl.move_windows_to_space else { return false };
    let Some(array) = wid_array(wid) else { return false };
    let cid = unsafe { (sl.main_connection)() };
    unsafe { move_fn(cid, array.0, sid) };
    true
}

/// Moves `wid` to `sid` (via yabai's scripting addition socket, falling back to SkyLight) and calls `on_done` once
/// SkyLight confirms the move or a short timeout expires, so status window numbers publish only after the move lands.
pub(super) fn move_window_to_space(wid: u32, sid: u64, on_done: Box<dyn FnOnce() + Send>) {
    if wid == 0 || !is_user_space(sid) || window_space(wid) == Some(sid) {
        on_done();
        return;
    }
    let sent = yabai_sa_socket_path().is_some_and(|p| send_sa_window_to_space(&p, sid, wid)) || move_via_skylight(wid, sid);
    if !sent {
        on_done();
        return;
    }
    let done = Arc::new(Mutex::new(Some(on_done)));
    let thread_done = Arc::clone(&done);
    if std::thread::Builder::new()
        .name("space-restore".into())
        .spawn(move || {
            let _ = ccm_core::timing::poll_until(MOVE_CONFIRM, || window_space(wid) == Some(sid));
            if let Some(cb) = thread_done.lock().unwrap_or_else(PoisonError::into_inner).take() {
                cb();
            }
        })
        .is_err()
        && let Some(cb) = done.lock().unwrap_or_else(PoisonError::into_inner).take()
    {
        cb();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixListener;

    #[test]
    fn sa_packet_matches_yabai_window_to_space_wire_format() {
        let packet = sa_window_to_space_packet(626, 39490);
        assert_eq!(&packet[0..2], &13i16.to_le_bytes());
        assert_eq!(packet[2], 0x13);
        assert_eq!(&packet[3..11], &626u64.to_le_bytes());
        assert_eq!(&packet[11..15], &39490u32.to_le_bytes());
    }

    #[test]
    fn send_sa_window_to_space_writes_exact_packet_to_unix_socket() -> std::io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let sock = tmp.path().join("sa.sock");
        let listener = UnixListener::bind(&sock)?;
        let handle = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap_or_else(|e| panic!("{e}"));
            let mut got = [0u8; 15];
            conn.read_exact(&mut got).unwrap_or_else(|e| panic!("{e}"));
            got
        });
        assert!(send_sa_window_to_space(&sock, 482, 12345));
        assert_eq!(handle.join().unwrap_or_else(|_| panic!("reader panicked")), sa_window_to_space_packet(482, 12345));
        assert!(!send_sa_window_to_space(&tmp.path().join("missing.sock"), 482, 12345));
        Ok(())
    }

    #[test]
    fn non_existent_space_and_zero_wid_return_cleanly() {
        assert_eq!(window_space(0), None);
        assert!(!is_user_space(0));
        assert!(!is_user_space(99_999_999));
    }
}
