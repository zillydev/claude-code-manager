use super::{Client, RegistryStore};
use anyhow::{ensure, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::Write, os::unix::fs::OpenOptionsExt};

#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub at: DateTime<Utc>,
    pub client: String,
    pub rule: String,
    pub reason: String,
}

#[derive(Serialize, Default)]
pub struct Log {
    pub counts: BTreeMap<String, usize>,
    pub entries: Vec<Entry>,
}

impl RegistryStore {
    pub fn guard_error(&self, client: Client, error: anyhow::Error) -> anyhow::Error {
        // Only the outer diagnosis is safe to log. Parser errors can quote the input.
        let message = format!(
            "{} guard failed: {error}. Run ccm space doctor, then ccm space sync.",
            client.name()
        );
        self.record(client, "guard-error", &message);
        anyhow::Error::msg(message)
    }

    pub(super) fn record(&self, client: Client, rule: &str, reason: &str) {
        // A log failure cannot turn a refusal into an approval. Never store tool input or edit content.
        let append = || -> Result<()> {
            let entry = Entry {
                at: Utc::now(),
                client: client.name().into(),
                rule: rule.into(),
                reason: reason.into(),
            };
            let mut bytes = serde_json::to_vec(&entry)?;
            bytes.push(b'\n');
            fs::create_dir_all(&self.dir)?;
            let mut file = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(self.dir.join("hooks.jsonl"))?;
            file.write_all(&bytes)?;
            Ok(())
        };
        let _ = append();
    }

    pub fn hook_log(&self, days: u32) -> Result<Log> {
        ensure!(days > 0, "--days must be positive");
        let path = self.dir.join("hooks.jsonl");
        let mut log = Log::default();
        if path.try_exists()? {
            let now = Utc::now();
            for line in fs::read_to_string(path)?.lines() {
                let entry: Entry = serde_json::from_str(line)?;
                if (now - entry.at).num_days() < i64::from(days) {
                    *log.counts.entry(entry.rule.clone()).or_default() += 1;
                    log.entries.push(entry);
                }
            }
        }
        Ok(log)
    }
}
