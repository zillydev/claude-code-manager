use anyhow::Result;
use clap::Subcommand;
use claude_code_manager_orch::machines::{self, MachineConfig};
use std::process::ExitCode;

#[derive(Debug, Subcommand)]
pub enum Op {
    /// Add an SSH destination. The first connection pins its machine ID.
    Add {
        ssh_target: String,
        #[arg(long, value_name = "NAME")]
        label: Option<String>,
        #[arg(long, value_name = "PATH")]
        ccm_path: Option<String>,
    },
    /// Forget a machine on this device. Its sessions continue running.
    Rm { label_or_target: String },
    /// List configured destinations and pinned machine IDs.
    Ls {
        #[arg(long)]
        json: bool,
    },
}

pub fn run(op: &Op) -> Result<ExitCode> {
    let cfg = crate::live::config()?;
    let dir = &cfg.config_dir;
    match op {
        Op::Add {
            ssh_target,
            label,
            ccm_path,
        } => {
            let label = label.as_deref().unwrap_or(ssh_target).trim();
            machines::add(
                dir,
                MachineConfig {
                    id: None,
                    enabled: true,
                    label: label.into(),
                    ssh_target: ssh_target.clone(),
                    ccm_path: ccm_path.clone(),
                },
            )?;
            println!("Added {label}. Reopen the app to connect.");
        }
        Op::Rm { label_or_target } => {
            machines::remove(dir, label_or_target)?;
            println!("Removed {label_or_target}. Reopen the app to refresh the machine list.");
        }
        Op::Ls { json } => {
            let list = machines::list(dir)?;
            if *json {
                let rows: Vec<_> = list
                    .iter()
                    .map(|m| {
                        serde_json::json!({
                            "label":m.label,
                            "ssh_target":m.ssh_target,
                            "enabled":m.enabled,
                            "machine_id":m.id,
                            "ccm_path":m.ccm_path
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string(&rows)?);
            } else if list.is_empty() {
                println!("No machines configured. Use ccm machine add <ssh_target>.");
                if let Some(home) = cfg.home {
                    let aliases = machines::hosts(&home);
                    if !aliases.is_empty() {
                        println!("SSH aliases  {}", aliases.join(", "));
                    }
                }
            } else {
                println!("LABEL\tSSH TARGET\tENABLED\tMACHINE ID\tCCM PATH");
                for m in list {
                    println!(
                        "{}\t{}\t{}\t{}\t{}",
                        m.label,
                        m.ssh_target,
                        m.enabled,
                        m.id.as_deref().unwrap_or("-"),
                        m.ccm_path.as_deref().unwrap_or("auto")
                    );
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
