//! One idle-sleep assertion per unparked attempt, independent of the daemon's lifetime.
#[cfg(target_os = "macos")]
pub use mac::{Assertion, full_wake, listen};
#[cfg(not(target_os = "macos"))]
pub struct Assertion;
#[cfg(not(target_os = "macos"))]
impl Assertion {
    pub fn acquire() -> Option<Self> {
        None
    }
}
#[cfg(not(target_os = "macos"))]
pub fn full_wake() -> Option<bool> {
    Some(true)
}
#[cfg(not(target_os = "macos"))]
pub fn listen(_: crate::Waker) -> Option<Listener> {
    None
}

pub struct Listener {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        if let Some(worker) = self.thread.take() {
            worker.join().ok();
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::{
        ffi::{CStr, c_void},
        ptr::{null, null_mut},
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };
    type Ref = *const c_void;
    type Port = *mut c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(allocator: Ref, s: *const i8, encoding: u32) -> Ref;
        fn CFNumberGetValue(number: Ref, kind: isize, value: Port) -> u8;
        fn CFNumberGetTypeID() -> usize;
        fn CFGetTypeID(obj: Ref) -> usize;
        fn CFRelease(obj: Ref);
        fn CFRunLoopGetCurrent() -> Ref;
        fn CFRunLoopAddSource(rl: Ref, source: Ref, mode: Ref);
        fn CFRunLoopRemoveSource(rl: Ref, source: Ref, mode: Ref);
        fn CFRunLoopRunInMode(mode: Ref, seconds: f64, once: u8) -> i32;
        static kCFRunLoopDefaultMode: Ref;
    }
    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(kind: Ref, level: u32, name: Ref, id: *mut u32) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
        fn IOServiceMatching(name: *const i8) -> Port;
        fn IOServiceGetMatchingService(port: u32, matching: Port) -> u32;
        fn IORegistryEntryCreateCFProperty(entry: u32, key: Ref, allocator: Ref, opts: u32) -> Ref;
        fn IOObjectRelease(obj: u32) -> i32;
        fn IORegisterForSystemPower(ctx: Port, port: *mut Port, cb: extern "C" fn(Port, u32, u32, Port), notifier: *mut u32) -> u32;
        fn IOAllowPowerChange(conn: u32, id: isize) -> i32;
        fn IODeregisterForSystemPower(notifier: *mut u32) -> i32;
        fn IOServiceClose(conn: u32) -> i32;
        fn IONotificationPortGetRunLoopSource(port: Port) -> Ref;
        fn IONotificationPortDestroy(port: Port);
    }

    struct Owned(Ref);
    impl Owned {
        fn string(s: &CStr) -> Option<Self> {
            // SAFETY: the input is NUL-terminated UTF-8 and the create rule transfers ownership.
            let raw = unsafe { CFStringCreateWithCString(null(), s.as_ptr(), 0x08000100) };
            (!raw.is_null()).then(|| Self(raw))
        }
    }
    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe { CFRelease(self.0) }
        }
    }

    pub struct Assertion(u32);
    impl Assertion {
        pub fn acquire() -> Option<Self> {
            let kind = Owned::string(c"PreventUserIdleSystemSleep")?;
            let name = Owned::string(c"CCM automation")?;
            let mut id = 0;
            // SAFETY: both strings and the writable assertion ID live through this call.
            let rc = unsafe { IOPMAssertionCreateWithName(kind.0, 255, name.0, &mut id) };
            if rc != 0 {
                eprintln!("ccm: sleep assertion failed ({rc})");
                return None;
            }
            Some(Self(id))
        }
    }
    impl Drop for Assertion {
        fn drop(&mut self) {
            unsafe {
                IOPMAssertionRelease(self.0);
            }
        }
    }

    pub fn full_wake() -> Option<bool> {
        let key = Owned::string(c"System Capabilities")?;
        // SAFETY: the registry entry and the retained property each have one matching release.
        unsafe {
            let matching = IOServiceMatching(c"IOPMrootDomain".as_ptr());
            if matching.is_null() {
                return None;
            }
            let entry = IOServiceGetMatchingService(0, matching);
            if entry == 0 {
                return None;
            }
            let raw = IORegistryEntryCreateCFProperty(entry, key.0, null(), 0);
            IOObjectRelease(entry);
            if raw.is_null() {
                return None;
            }
            let number = Owned(raw);
            if CFGetTypeID(number.0) != CFNumberGetTypeID() {
                return None;
            }
            let mut bits = 0i64;
            (CFNumberGetValue(number.0, 4, (&mut bits as *mut i64).cast()) != 0).then_some(bits & 2 != 0)
        }
    }

    struct Context {
        connection: u32,
        wake: crate::Waker,
    }
    extern "C" fn notify(data: Port, _: u32, kind: u32, arg: Port) {
        // SAFETY: only the registering thread's run loop invokes this callback while context is live.
        let context = unsafe { &*data.cast::<Context>() };
        match kind {
            0xe0000270 | 0xe0000280 => unsafe {
                IOAllowPowerChange(context.connection, arg as isize);
            },
            0xe0000300 => (context.wake)(),
            _ => {}
        }
    }

    pub fn listen(wake: crate::Waker) -> Option<super::Listener> {
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let thread = std::thread::Builder::new()
            .name("ccm-power".into())
            .spawn(move || {
                let mut context = Context { connection: 0, wake };
                let mut port = null_mut();
                let mut notifier = 0;
                // SAFETY: registration, callbacks and removal all run here. The context outlives the notification port.
                unsafe {
                    context.connection = IORegisterForSystemPower((&mut context as *mut Context).cast(), &mut port, notify, &mut notifier);
                    if context.connection == 0 {
                        return;
                    }
                    let source = IONotificationPortGetRunLoopSource(port);
                    let mode = kCFRunLoopDefaultMode;
                    let rl = CFRunLoopGetCurrent();
                    if !source.is_null() {
                        CFRunLoopAddSource(rl, source, mode);
                        while !done.load(Ordering::Acquire) {
                            CFRunLoopRunInMode(mode, 0.25, 0);
                        }
                        CFRunLoopRemoveSource(rl, source, mode);
                    }
                    IODeregisterForSystemPower(&mut notifier);
                    IOServiceClose(context.connection);
                    IONotificationPortDestroy(port);
                }
            })
            .ok()?;
        Some(super::Listener { thread: Some(thread), stop })
    }
}
