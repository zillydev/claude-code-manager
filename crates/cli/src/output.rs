use std::process::ExitCode;

use anyhow::{anyhow, Result};
use claude_code_manager_core::{registry::RegistryStore, store::paths};
use serde_json::json;

pub fn folder_error(error: anyhow::Error) -> anyhow::Error {
    if !error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        || !std::env::current_dir().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return error;
    }
    // Shells retain the logical PWD even after a worktree disappears.
    let workspace = std::env::var_os("PWD").and_then(|pwd| {
        let reg = RegistryStore::new(paths::default_config_dir())
            .load()
            .ok()?;
        let path = std::path::Path::new(&pwd)
            .ancestors()
            .find_map(|dir| dir.canonicalize().ok())?;
        let (_, w) = reg.containing(&path)?;
        Some(w.path.clone())
    });
    let remedy = workspace.map_or_else(
        || "Change to an existing folder.".to_owned(),
        |path| format!("Return to the workspace root at {}.", path.display()),
    );
    anyhow!("The current folder no longer exists. {remedy}")
}

pub fn print(result: Result<String>, json: bool) -> Result<ExitCode> {
    match result.map_err(folder_error) {
        Ok(output) => {
            if !output.is_empty() {
                println!("{output}");
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(error) if json => {
            println!(
                "{}",
                json!({"type":"error","message":format!("{error:#}"),"code":1})
            );
            Ok(ExitCode::FAILURE)
        }
        Err(error) => Err(error),
    }
}
