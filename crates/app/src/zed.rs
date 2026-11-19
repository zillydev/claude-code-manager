//! Opening a project folder in a new Zed window.

use std::path::{Path, PathBuf};

/// Opens `dir` in a new Zed window (`zed -n`), even when Zed already has it open.
#[tauri::command]
pub async fn open_in_zed(dir: String) -> Result<(), String> {
    if !Path::new(&dir).is_dir() {
        return Err(format!("{dir} no longer exists"));
    }
    if !crate::agent_bridge::outside_effect("zed", &dir) {
        return Ok(());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let path = crate::terminal::login_path();
    let cli = zed_cli(home.as_deref(), path.as_deref(), |p| p.is_file())
        .ok_or("Zed isn't installed: no Zed.app in /Applications or ~/Applications, and no zed on PATH")?;
    tauri::async_runtime::spawn_blocking(move || {
        let out = std::process::Command::new(&cli)
            .arg("-n")
            .arg(&dir)
            .output()
            .map_err(|e| format!("couldn't run {}: {e}", cli.display()))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!("Zed couldn't open {dir}: {}", String::from_utf8_lossy(&out.stderr).trim()))
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The CLI inside Zed's app bundle comes first: a Dock launch's PATH has no Homebrew `zed`.
fn zed_cli(home: Option<&Path>, path_var: Option<&str>, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let bundle = |root: &Path| root.join("Applications/Zed.app/Contents/MacOS/cli");
    let mut candidates = vec![bundle(Path::new("/"))];
    candidates.extend(home.map(bundle));
    candidates.extend(path_var.into_iter().flat_map(|p| p.split(':')).filter(|d| !d.is_empty()).map(|d| Path::new(d).join("zed")));
    candidates.into_iter().find(|p| exists(p))
}

#[cfg(test)]
mod tests {
    use super::zed_cli;
    use std::path::{Path, PathBuf};

    fn found(present: &[&str]) -> Option<PathBuf> {
        zed_cli(Some(Path::new("/Users/me")), Some("/usr/bin::/opt/homebrew/bin"), |p| {
            present.iter().any(|q| Path::new(q) == p)
        })
    }

    #[test]
    fn prefers_the_app_bundle_over_path() {
        let sys = "/Applications/Zed.app/Contents/MacOS/cli";
        let user = "/Users/me/Applications/Zed.app/Contents/MacOS/cli";
        let brew = "/opt/homebrew/bin/zed";
        assert_eq!(found(&[sys, user, brew]), Some(sys.into()));
        assert_eq!(found(&[user, brew]), Some(user.into()));
        assert_eq!(found(&[brew]), Some(brew.into()));
        assert_eq!(found(&[]), None);
    }

    #[test]
    fn empty_path_entries_are_not_the_working_directory() {
        assert_eq!(zed_cli(None, Some(":"), |p| p == Path::new("zed")), None);
    }
}
