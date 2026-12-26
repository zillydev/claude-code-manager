use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use claude_code_manager_core::registry::RegistryStore;

#[derive(Debug, Args)]
pub struct Kb {
    #[arg(long, global = true)]
    pub(super) json: bool,
    #[command(subcommand)]
    op: Op,
}

#[derive(Debug, Subcommand)]
enum Op {
    /// Match words or quoted phrases in committed notes.
    Search {
        #[arg(required = true)]
        query: Vec<String>,
        #[arg(long)]
        domain: Option<String>,
        #[arg(long)]
        env: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: u32,
    },
    /// Print a note by domain/slug or unique basename.
    Show { note: String },
    /// Check and rebase the workspace's kb copy, push and remove it.
    Land {
        #[arg(default_value = "kb")]
        dir: String,
        #[arg(short = 'm', long)]
        message: String,
    },
    /// Report stale, oversized or invalid notes and unlanded copies.
    Audit {
        #[arg(long, default_value_t = 90)]
        days: u32,
    },
}

impl Kb {
    pub(super) fn execute(&self, store: &RegistryStore) -> Result<String> {
        let cwd = std::env::current_dir()?.canonicalize()?;
        let reg = store.load()?;
        let key = reg.space_at(&cwd).context("run ccm kb inside a space")?;
        let warnings = |issues: &[String]| {
            for issue in issues {
                eprintln!("{issue}");
            }
        };
        match &self.op {
            Op::Search {
                query,
                domain,
                env,
                limit,
            } => {
                let result = store.kb_search(
                    key,
                    &query.join(" "),
                    domain.as_deref(),
                    env.as_deref(),
                    *limit,
                )?;
                if self.json {
                    return Ok(serde_json::to_string(&result)?);
                }
                warnings(&result.warnings);
                let mut lines = Vec::new();
                if result.data.partial {
                    lines.push("No note matched all terms. Showing partial matches.".to_string());
                }
                for hit in result.data.hits {
                    let env = if hit.env.is_empty() {
                        String::new()
                    } else {
                        format!(" [{}]", hit.env)
                    };
                    let verified = if hit.verified.is_empty() {
                        "unverified".into()
                    } else {
                        format!("verified {}", hit.verified)
                    };
                    lines.push(format!(
                        "{} ({verified}){env}\n  {}\n  {}",
                        hit.path, hit.summary, hit.snippet
                    ));
                }
                Ok(if lines.is_empty() {
                    "no matches".into()
                } else {
                    lines.join("\n")
                })
            }
            Op::Show { note } => {
                let result = store.kb_show(key, note)?;
                if self.json {
                    return Ok(serde_json::to_string(&result)?);
                }
                warnings(&result.warnings);
                Ok(result.data)
            }
            Op::Land { dir, message } => {
                let id = reg.resolve(&cwd, None)?;
                let landed = store.kb_land(id, dir, message)?;
                if self.json {
                    return Ok(serde_json::to_string(&landed)?);
                }
                warnings(&landed.warnings);
                Ok(landed.sha)
            }
            Op::Audit { days } => {
                let result = store.kb_audit(key, *days)?;
                let failed = !result.data.errors.is_empty();
                if self.json && !failed {
                    return Ok(serde_json::to_string(&result)?);
                }
                if !self.json {
                    warnings(&result.warnings);
                }
                let audit = result.data;
                let mut lines = vec![format!("{} notes", audit.notes)];
                for (title, items) in [
                    ("Check errors", audit.errors),
                    ("Stale notes", audit.stale),
                    ("Over 150 lines", audit.oversized),
                    ("Unlanded copies", audit.unlanded),
                ] {
                    if !items.is_empty() {
                        lines.push(title.into());
                        lines.extend(items);
                    }
                }
                if failed {
                    anyhow::bail!("kb check failed:\n{}", lines.join("\n"));
                }
                Ok(lines.join("\n"))
            }
        }
    }
}
