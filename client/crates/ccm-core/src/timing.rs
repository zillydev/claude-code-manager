//! Every wall-clock delay the client requires (deadlines, poll intervals, backoffs). It is the one file
//! `checks.toml`'s rust-sleeps rule allows a sleep in; everything else awaits the change itself.

use std::time::Duration;

/// How long the process may take to end once the backend has stopped, before Rune ends it.
pub const EXIT_AFTER_FLUSH: Duration = Duration::from_secs(3);
