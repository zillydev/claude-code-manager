use super::{Client, Refusal, RegistryStore};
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
    pub(super) fn record(&self, client: Client, block: &Refusal) {
        // A log failure cannot turn a refusal into an approval. Never store tool input or edit content.
        let append = || -> Result<()> {
            let entry = Entry {
                at: Utc::now(),
                client: client.name().into(),
                rule: block.rule.into(),
                reason: if block.rule == "guard-error" {
                    "Could not verify the tool call".into()
                } else {
                    block.reason.clone()
                },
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
