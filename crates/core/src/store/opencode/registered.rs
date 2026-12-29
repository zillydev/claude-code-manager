//! The state file of OpenCode's background service, which names the process, its address and its password.

use std::io;
use std::time::UNIX_EPOCH;

use serde::Deserialize;

use super::Home;
use crate::process::started_ms;

/// The service as its state file names it. Not `Debug`, since it holds the password.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Registered {
    /// New with each start.
    #[serde(default)]
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub password: Option<String>,
    pub pid: i32,
    #[serde(default)]
    pub version: Option<String>,
}

/// The service that wrote the state file, while its process lives. A process younger than the file is another program
/// under a reused pid, and whatever listens at the address then would be handed the password.
pub fn registered(home: &Home) -> io::Result<Option<Registered>> {
    let path = home.state.join("service.json");
    let read = std::fs::read(&path).and_then(|text| Ok((text, std::fs::metadata(&path)?.modified()?)));
    let (text, written) = match read {
        Ok(read) => read,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let written = written.duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    // It may be half written: OpenCode replaces what can't be read.
    let service = serde_json::from_slice::<Registered>(&text).ok();
    Ok(service.filter(|s| started_ms(s.pid).is_some_and(|at| at <= written)))
}
