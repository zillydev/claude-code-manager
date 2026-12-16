//! What a live verb reads besides its flags: a prompt (an argument, `--file`, or stdin for `-`), a duration (`90s`,
//! `5m`, `1h`, `500ms`, bare seconds), the caller's own session (the parent of what it spawns) and an answer.

use std::io::Read;
use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use clap::Args;
use claude_code_manager_orch::protocol::AnswerSpec;

/// A prompt: the argument, `-` to read stdin, or `--file`.
#[derive(Args, Debug)]
pub struct PromptArgs {
    /// The prompt, or `-` to read it from stdin.
    #[arg(value_name = "PROMPT")]
    pub prompt: Option<String>,
    /// Read the prompt from this file.
    #[arg(long, value_name = "FILE", conflicts_with = "prompt")]
    pub file: Option<PathBuf>,
}

impl PromptArgs {
    pub fn read(&self) -> Result<String> {
        let text = match (&self.prompt, &self.file) {
            (Some(p), None) if p == "-" => {
                let mut text = String::new();
                std::io::stdin()
                    .read_to_string(&mut text)
                    .context("reading the prompt from stdin")?;
                text
            }
            (Some(p), None) => p.clone(),
            (None, Some(file)) => std::fs::read_to_string(file)
                .with_context(|| format!("reading the prompt from {}", file.display()))?,
            (None, None) => bail!("give a prompt: as an argument, `-` to read stdin, or --file"),
            (Some(_), Some(_)) => bail!("give the prompt once: an argument or --file"),
        };
        if text.trim().is_empty() {
            bail!("the prompt is empty");
        }
        Ok(text)
    }
}

/// `500ms`, `90s`, `5m`, `1h`, or bare seconds, as milliseconds.
pub fn duration_ms(s: &str) -> Result<u64> {
    let t = s.trim();
    let bad = || anyhow!("'{s}' is not a duration: write 500ms, 90s, 5m or 1h");
    let (digits, scale) = if let Some(d) = t.strip_suffix("ms") {
        (d, 1)
    } else if let Some(d) = t.strip_suffix('s') {
        (d, 1000)
    } else if let Some(d) = t.strip_suffix('m') {
        (d, 60_000)
    } else if let Some(d) = t.strip_suffix('h') {
        (d, 3_600_000)
    } else {
        (t, 1000)
    };
    let n: u64 = digits.trim().parse().map_err(|_| bad())?;
    n.checked_mul(scale).ok_or_else(bad)
}

const OWN_SESSION_VARS: [&str; 4] = [
    "CCM_SESSION_ID",
    "CLAUDE_CODE_SESSION_ID",
    "ANTIGRAVITY_CONVERSATION_ID",
    "CODEX_THREAD_ID",
];

/// What a spawn nests under: `--parent`, else the caller's own session from the first nonblank variable.
pub fn spawn_parent(
    explicit: Option<&str>,
    var: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    explicit.map(str::to_owned).or_else(|| {
        OWN_SESSION_VARS
            .iter()
            .filter_map(|k| var(k))
            .map(|v| v.trim().to_owned())
            .find(|v| !v.is_empty())
    })
}

/// How `ccm session answer` was told to answer.
pub struct AnswerFlags<'a> {
    pub picks: &'a [String],
    pub text: Option<&'a str>,
    pub answers: Option<&'a str>,
    pub allow: bool,
    pub deny: bool,
    pub reason: Option<&'a str>,
    pub dismiss: bool,
    pub stdin: bool,
}

impl AnswerFlags<'_> {
    pub fn spec(&self) -> Result<AnswerSpec> {
        let given = [
            !self.picks.is_empty(),
            self.text.is_some(),
            self.answers.is_some(),
            self.allow,
            self.deny,
            self.dismiss,
            self.stdin,
        ];
        if given.iter().filter(|g| **g).count() != 1 {
            bail!("answer one way: option picks, --text, --stdin, --answers, --allow, --deny or --dismiss");
        }
        if self.stdin {
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .context("reading the answer from stdin")?;
            return Ok(AnswerSpec::Text {
                text: text.trim_end_matches(['\n', '\r']).to_owned(),
            });
        }
        if let Some(text) = self.text {
            return Ok(AnswerSpec::Text {
                text: text.to_owned(),
            });
        }
        if let Some(json) = self.answers {
            let value = serde_json::from_str(json).context("--answers takes JSON")?;
            return Ok(AnswerSpec::Json { value });
        }
        if self.allow {
            return Ok(AnswerSpec::Allow);
        }
        if self.deny {
            return Ok(AnswerSpec::Deny {
                reason: self.reason.map(str::to_owned),
            });
        }
        if self.dismiss {
            return Ok(AnswerSpec::Dismiss);
        }
        Ok(AnswerSpec::Choose {
            picks: self.picks.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duration_takes_a_unit_or_is_seconds() {
        assert_eq!(duration_ms("500ms").unwrap(), 500);
        assert_eq!(duration_ms("90s").unwrap(), 90_000);
        assert_eq!(duration_ms("5m").unwrap(), 300_000);
        assert_eq!(duration_ms("2h").unwrap(), 7_200_000);
        assert_eq!(duration_ms("30").unwrap(), 30_000);
        assert!(duration_ms("soon").is_err());
        assert!(duration_ms("-5s").is_err());
    }

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn each_harness_names_the_callers_own_session() {
        for k in OWN_SESSION_VARS {
            let var = |n: &str| (n == k).then(|| format!("{k}-id"));
            assert_eq!(spawn_parent(None, var), Some(format!("{k}-id")), "{k}");
        }
    }

    #[test]
    fn the_callers_own_session_takes_the_first_set_in_order() {
        let all = env(&[
            ("CCM_SESSION_ID", "worker"),
            ("CLAUDE_CODE_SESSION_ID", "claude"),
            ("ANTIGRAVITY_CONVERSATION_ID", "agy"),
            ("CODEX_THREAD_ID", "codex"),
        ]);
        assert_eq!(spawn_parent(None, all).as_deref(), Some("worker"));
        let no_worker = env(&[
            ("CLAUDE_CODE_SESSION_ID", "claude"),
            ("ANTIGRAVITY_CONVERSATION_ID", "agy"),
            ("CODEX_THREAD_ID", "codex"),
        ]);
        assert_eq!(spawn_parent(None, no_worker).as_deref(), Some("claude"));
        let agy_and_codex = env(&[
            ("ANTIGRAVITY_CONVERSATION_ID", "agy"),
            ("CODEX_THREAD_ID", "codex"),
        ]);
        assert_eq!(spawn_parent(None, agy_and_codex).as_deref(), Some("agy"));
    }

    #[test]
    fn a_blank_variable_is_skipped_for_the_next() {
        let blanks = env(&[
            ("CCM_SESSION_ID", ""),
            ("CLAUDE_CODE_SESSION_ID", "  "),
            ("ANTIGRAVITY_CONVERSATION_ID", "\t\n"),
            ("CODEX_THREAD_ID", " codex "),
        ]);
        assert_eq!(spawn_parent(None, blanks).as_deref(), Some("codex"));
        assert_eq!(spawn_parent(None, |_| Some(" ".to_owned())), None);
        assert_eq!(spawn_parent(None, |_| None), None);
    }

    #[test]
    fn an_explicit_parent_wins_over_every_variable() {
        let all = env(&[("CCM_SESSION_ID", "worker"), ("CODEX_THREAD_ID", "codex")]);
        assert_eq!(spawn_parent(Some("mine"), all).as_deref(), Some("mine"));
    }
}
