//! This Mac's GPU slots, shared by every checkout's tests: whatever draws on the GPU (a `ccm-app` run, an offscreen
//! picture, a Copy as image) holds one, so sibling worktrees' suites together stay at one suite's GPU load, past which
//! macOS resets the GPU ("victim of GPU error/recovery"). A slot is an flock on `<dir>/slot-<i>`, freed with its process.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const DIR: &str = "/tmp/ccm-gpu-slots";

/// Held while drawing; dropping it closes the file, which releases the lock.
pub struct GpuSlot {
    _file: File,
}

/// Twice the cores: the most GPU clients one suite runs at once.
fn count() -> usize {
    std::thread::available_parallelism().map_or(8, |n| n.get()) * 2
}

fn open(dir: &Path, i: usize) -> (File, PathBuf) {
    let path = dir.join(format!("slot-{i}"));
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path);
    (file.unwrap_or_else(|e| panic!("{}: {e}", path.display())), path)
}

/// The first free one of `dir`'s `n` slots, if any.
pub fn try_take_in(dir: &Path, n: usize) -> Option<GpuSlot> {
    std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    (0..n).find_map(|i| {
        let (file, path) = open(dir, i);
        match file.try_lock() {
            Ok(()) => Some(GpuSlot { _file: file }),
            Err(TryLockError::WouldBlock) => None,
            Err(TryLockError::Error(e)) => panic!("{}: {e}", path.display()),
        }
    })
}

/// Waits for one of this Mac's slots: a free one, or else blocks on one slot, a different one per waiter so waiters
/// spread out rather than queueing on slot 0.
pub fn take() -> GpuSlot {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let (dir, n) = (Path::new(DIR), count());
    if let Some(slot) = try_take_in(dir, n) {
        return slot;
    }
    let (file, path) = open(dir, (std::process::id() as usize + NEXT.fetch_add(1, Ordering::Relaxed)) % n);
    file.lock().unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    GpuSlot { _file: file }
}
