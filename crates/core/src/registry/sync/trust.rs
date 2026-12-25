use super::super::RegistryStore;
use super::codex::{guard, COMMAND};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

pub(super) const APPROVE: &str = r#"Start codex, choose "Review hooks" or enter /hooks, then press t to trust the reviewed hooks."#;

fn list(home: &Path) -> Result<Option<Value>> {
    let child = Command::new("codex")
        .arg("app-server")
        .env("CODEX_HOME", home)
        .current_dir(home)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && home.is_dir() => return Ok(None),
        other => other?,
    };
    let mut input = child.stdin.take().context("missing Codex stdin")?;
    let output = child.stdout.take().context("missing Codex stdout")?;
    let (tx, rx) = mpsc::channel();
    let pid = child.id() as i32;
    let home = home.to_owned();
    let waiter = std::thread::spawn(move || {
        let query = || -> Result<Value> {
            let init = json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"ccm","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}});
            let ready = json!({"method":"initialized","params":{}});
            let query = json!({"id":2,"method":"hooks/list","params":{"cwds":[home]}});
            writeln!(input, "{init}\n{ready}\n{query}")?;
            for line in BufReader::new(output).lines() {
                let reply: Value = serde_json::from_str(&line?)?;
                if reply["id"] == 2 || reply.get("error").is_some() {
                    return Ok(reply);
                }
            }
            anyhow::bail!("Codex closed the connection before replying to hooks/list")
        };
        let reply = query();
        drop(input);
        let _ = child.wait();
        let _ = tx.send(reply);
    });
    let reply = rx.recv_timeout(Duration::from_secs(5)).map_err(|_| {
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
        anyhow::anyhow!("Codex hooks/list timed out")
    });
    let _ = waiter.join();
    let reply = reply??;
    ensure!(
        reply.get("error").is_none(),
        "hooks/list failed: {}",
        reply["error"]["message"]
    );
    Ok(Some(reply["result"]["data"][0].clone()))
}

pub(super) enum Status {
    Absent,
    Ready,
    Pending(String),
}

pub(super) fn status(home: &Path) -> Result<Status> {
    let Some(data) = list(home)? else {
        return Ok(Status::Absent);
    };
    let hooks = data["hooks"]
        .as_array()
        .context("invalid hooks/list response")?;
    let guard = guard();
    let mut issues = Vec::new();
    for (event, command) in [
        ("sessionStart", Value::from(COMMAND)),
        ("preToolUse", guard["command"].clone()),
    ] {
        let hook = hooks
            .iter()
            .find(|h| h["eventName"] == event && h["source"] == "user" && h["command"] == command);
        let problem = match hook {
            None => "missing or modified",
            Some(h) if h["enabled"] == false => "disabled",
            Some(h) => {
                ensure!(h["enabled"] == true, "unknown hook state");
                match h["trustStatus"].as_str().context("missing trust status")? {
                    "trusted" => continue,
                    other => other,
                }
            }
        };
        issues.push(format!("{event} {problem}"));
    }
    Ok(if issues.is_empty() {
        Status::Ready
    } else {
        Status::Pending(format!("Codex hooks need approval ({}). Run ccm space sync for missing hooks and enable disabled hooks. {APPROVE}",issues.join(", ")))
    })
}

impl RegistryStore {
    pub fn codex_notice(&self) -> Option<String> {
        let home = self.codex_home.as_ref()?;
        match status(home) {
            Ok(Status::Pending(msg)) => Some(msg),
            Ok(_) => None,
            Err(e) => Some(format!("Cannot read Codex hook status: {e:#}. {APPROVE}")),
        }
    }
}
