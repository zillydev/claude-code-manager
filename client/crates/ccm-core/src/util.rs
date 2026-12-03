//! Helpers every module shares: the wall clock in milliseconds, named detached threads, poison-tolerant locking (a
//! panicked holder must not take the whole backend down with it) and reading a JSON string field.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// Milliseconds since the Unix epoch, in the integer type the caller's API takes; 0 before the epoch.
pub(crate) fn now_ms<T: TryFrom<u128> + Default>() -> T {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or_else(|_| T::default(), |d| T::try_from(d.as_millis()).unwrap_or_default())
}

/// Starts a detached thread named `name`.
pub(crate) fn thread(name: &str, body: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    std::thread::Builder::new().name(name.to_owned()).spawn(body).map(drop)
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `changed.wait_timeout`, keeping the guard through a poisoned lock.
pub(crate) fn wait<'a, T>(changed: &Condvar, guard: MutexGuard<'a, T>, left: Duration) -> MutexGuard<'a, T> {
    changed.wait_timeout(guard, left).unwrap_or_else(PoisonError::into_inner).0
}

/// `v[key]` when it is a string.
pub(crate) fn str_at<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}
