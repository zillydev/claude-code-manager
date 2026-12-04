//! Something the window shows for a moment (a jump's flash, `copied ✓`, `image copied ✓`): what it is, and when it
//! ends, set by the first poll after it starts so the moment is measured on the window's clock.

use std::time::Duration;

use rune::Tx;

#[derive(Clone, Debug, PartialEq)]
pub struct Moment<T> {
    pub what: T,
    until: Option<f64>,
}

impl<T> Moment<T> {
    pub fn new(what: T) -> Moment<T> {
        Moment { what, until: None }
    }
}

/// Ends the moment in `slot` once `lasts` has passed since the first poll that saw it, waking the window for then; true
/// when it ended.
pub fn flush<T>(slot: &mut Option<Moment<T>>, lasts: Duration, now: f64, tx: &mut Tx) -> bool {
    let Some(m) = slot else { return false };
    let deadline = *m.until.get_or_insert(now + lasts.as_secs_f64());
    if now >= deadline {
        *slot = None;
        return true;
    }
    tx.wake_after(Duration::from_secs_f64(deadline - now));
    false
}
