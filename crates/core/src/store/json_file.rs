use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};

use anyhow::{anyhow, Context, Result};

pub(crate) fn locked<T>(path: &Path, operation: impl FnOnce() -> Result<T>) -> Result<T> {
    let dir = path.parent().context("missing store directory")?;
    fs::create_dir_all(dir)?;
    let lock = dir
        .canonicalize()?
        .join(path.file_name().context("missing filename")?)
        .with_added_extension("lock");
    let mutex = path_mutex(&lock)?;
    let _guard = mutex
        .lock()
        .map_err(|_| anyhow!("{} lock poisoned", path.display()))?;
    let _file = exclusive(&lock).with_context(|| format!("locking {}", lock.display()))?;
    operation()
}

pub(crate) fn save(path: &Path, data: &impl serde::Serialize) -> Result<()> {
    write_atomic(path, &serde_json::to_vec_pretty(data)?)
        .with_context(|| format!("writing {}", path.display()))
}

fn path_mutex(path: &Path) -> Result<Arc<Mutex<()>>> {
    static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> =
        LazyLock::new(Mutex::default);
    let mut locks = LOCKS.lock().map_err(|_| anyhow!("store locks poisoned"))?;
    if let Some(lock) = locks.get(path).and_then(Weak::upgrade) {
        return Ok(lock);
    }
    locks.retain(|_, entry| entry.strong_count() > 0);
    let lock = Arc::new(Mutex::new(()));
    locks.insert(path.to_owned(), Arc::downgrade(&lock));
    Ok(lock)
}

fn exclusive(path: &Path) -> io::Result<File> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    // File::lock uses exclusive flock on Unix. Closing the descriptor releases it.
    loop {
        match file.lock() {
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            result => return result.map(|()| file),
        }
    }
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_added_extension(format!("{}.{seq}.tmp", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_data()?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
