//! This Mac's GPU slots, shared by every checkout's tests: whatever draws on the GPU (a `ccm-app` run, an offscreen
//! picture, a Copy as image) holds one, so sibling worktrees' suites together stay at a few GPU clients: many starve the
//! desktop, and past that macOS resets the GPU ("victim of GPU error/recovery"). A slot is an flock on `<dir>/slot-<i>`,
//! freed with its process.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::time::Duration;

const DIR: &str = "/tmp/ccm-gpu-slots";

/// How often a waiter tries every slot again: a blocking flock on one would sleep through another freeing.
const RETRY: Duration = Duration::from_millis(25);

/// Held while drawing; dropping it closes the file, which releases the lock.
pub struct GpuSlot {
    _file: File,
}

/// The most GPU clients at once on this Mac, unless `CCM_GPU_SLOTS` holds another positive count.
const SLOTS: usize = 4;

pub fn count_from(set: Option<&str>) -> usize {
    set.and_then(|v| v.trim().parse().ok()).filter(|n| *n > 0).unwrap_or(SLOTS)
}

fn count() -> usize {
    count_from(std::env::var("CCM_GPU_SLOTS").ok().as_deref())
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

/// Waits for whichever of `dir`'s `n` slots frees first.
pub fn take_in(dir: &Path, n: usize) -> GpuSlot {
    loop {
        if let Some(slot) = try_take_in(dir, n) {
            return slot;
        }
        ccm_core::timing::poll_interval(RETRY);
    }
}

/// One of this Mac's slots, waiting while other runs, of any checkout, hold them all.
pub fn take() -> GpuSlot {
    take_in(Path::new(DIR), count())
}
