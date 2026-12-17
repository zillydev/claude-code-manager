use ccm_ui::BuildIdentity;
use std::{
    ffi::c_void,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    ptr,
};

pub(super) const ID: &str = "dev.zilly.claude-code-manager";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Bundle {
    pub identity: BuildIdentity,
    pub executable: PathBuf,
    pub dev: u64,
    pub ino: u64,
}

pub(super) fn root(exe: &Path, override_path: Option<PathBuf>) -> Option<PathBuf> {
    if override_path.is_some() {
        return override_path;
    }
    let root = exe.ancestors().nth(3)?;
    (root.extension()? == "app" && exe.parent()? == root.join("Contents/MacOS")).then(|| root.to_owned())
}

pub(super) fn read(root: &Path) -> io::Result<Bundle> {
    let bytes = fs::read(root.join("Contents/Info.plist"))?;
    let (identity, name) = parse(&bytes).ok_or_else(|| io::Error::other("Invalid Claude Code Manager bundle metadata"))?;
    let executable = root.join("Contents/MacOS").join(name);
    let meta = fs::symlink_metadata(&executable)?;
    if !meta.is_file() || meta.mode() & 0o111 == 0 {
        return Err(io::Error::other("Missing bundle executable"));
    }
    Ok(Bundle { identity, executable, dev: meta.dev(), ino: meta.ino() })
}

type Ref = *const c_void;
const UTF8: u32 = 0x08000100;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataCreate(allocator: Ref, bytes: *const u8, len: isize) -> Ref;
    fn CFPropertyListCreateWithData(allocator: Ref, data: Ref, options: usize, format: *mut isize, error: *mut Ref) -> Ref;
    fn CFGetTypeID(obj: Ref) -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFDictionaryGetValue(dict: Ref, key: Ref) -> Ref;
    fn CFStringGetTypeID() -> usize;
    fn CFStringCreateWithBytes(allocator: Ref, bytes: *const u8, len: isize, encoding: u32, external: u8) -> Ref;
    fn CFStringGetCString(string: Ref, buf: *mut u8, size: isize, encoding: u32) -> u8;
    pub(super) fn CFRelease(obj: Ref);
}

struct Owned(Ref);
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) }
        }
    }
}

fn parse(bytes: &[u8]) -> Option<(BuildIdentity, String)> {
    // Use the immutable top-level dictionary so comments, URL dictionaries and XML entities obey plist semantics.
    unsafe {
        let data = Owned(CFDataCreate(ptr::null(), bytes.as_ptr(), bytes.len() as isize));
        if data.0.is_null() {
            return None;
        }
        let dict = Owned(CFPropertyListCreateWithData(ptr::null(), data.0, 0, ptr::null_mut(), ptr::null_mut()));
        if dict.0.is_null() || CFGetTypeID(dict.0) != CFDictionaryGetTypeID() {
            return None;
        }
        let get = |name: &str| {
            let key = Owned(CFStringCreateWithBytes(ptr::null(), name.as_ptr(), name.len() as isize, UTF8, 0));
            if key.0.is_null() {
                return None;
            }
            let val = CFDictionaryGetValue(dict.0, key.0);
            let mut buf = [0; 1024];
            if val.is_null()
                || CFGetTypeID(val) != CFStringGetTypeID()
                || CFStringGetCString(val, buf.as_mut_ptr(), buf.len() as isize, UTF8) == 0
            {
                return None;
            }
            let s = std::ffi::CStr::from_bytes_until_nul(&buf).ok()?.to_str().ok()?;
            (!s.is_empty()).then(|| s.to_owned())
        };
        let name = get("CFBundleExecutable")?;
        if get("CFBundleIdentifier")? != ID || Path::new(&name).file_name()? != name.as_str() {
            return None;
        }
        Some((
            BuildIdentity { version: get("CFBundleShortVersionString")?, build: get("CFBundleVersion")?, commit: get("CCMCommit")? },
            name,
        ))
    }
}
