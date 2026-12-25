use anyhow::{bail, ensure, Context, Result};
use std::fs;
use std::os::unix::{fs::PermissionsExt, process::CommandExt};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const DEFAULT_LIMIT: Duration = Duration::from_secs(120);
/// For commands that download or build. A dead connection ends sooner (`downloading`, and ssh's own checks).
pub(super) const LONG_LIMIT: Duration = Duration::from_secs(1800);

pub(super) fn run(cmd: &mut Command, what: &str) -> Result<Output> {
    timed(cmd, what, DEFAULT_LIMIT)
}

pub(super) fn timed(cmd: &mut Command, what: &str, limit: Duration) -> Result<Output> {
    execute(cmd, what, limit, Stdio::null())
}

pub(super) fn cat_blobs(main: &Path, oids: &[&str], local_only: bool) -> Result<Vec<u8>> {
    use std::io::{Seek, Write};
    let mut input = tempfile::tempfile()?;
    input.write_all(oids.join("\n").as_bytes())?;
    input.write_all(b"\n")?;
    input.rewind()?;
    let mut cmd = Command::new("git");
    if local_only {
        cmd.arg("--no-lazy-fetch");
    }
    let output = execute(
        cmd.current_dir(main).args(["cat-file", "--batch"]),
        "git cat-file",
        Duration::from_secs(120),
        input.into(),
    )?;
    ensure!(
        output.status.success(),
        "git cat-file failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

fn execute(cmd: &mut Command, what: &str, limit: Duration, input: Stdio) -> Result<Output> {
    if !cmd.get_envs().any(|(name, _)| name == "GIT_INDEX_FILE") {
        cmd.env_remove("GIT_INDEX_FILE");
    }
    let child = cmd
        .process_group(0)
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "/usr/bin/false")
        .env("SSH_ASKPASS", "/usr/bin/false")
        .env(
            "GIT_SSH_COMMAND",
            "ssh -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=15 -o ServerAliveCountMax=4",
        )
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_WORK_TREE")
        .spawn()
        .with_context(|| format!("starting {what}"))?;
    let pid = child.id() as i32;
    let (tx, rx) = mpsc::channel();
    let waiter = std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(limit) {
        Ok(result) => Ok(result?),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            // A transport or credential helper can hold the pipes open after its parent exits.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("{what} timed out after {limit:?}"),
            )
            .into())
        }
        Err(_) => {
            let _ = waiter.join();
            bail!("lost {what} subprocess")
        }
    }
}

pub(super) fn command(path: &Path, args: &[&str]) -> Result<Output> {
    command_with_timeout(path, args, DEFAULT_LIMIT)
}

/// `git`, for a command that may download objects or write a whole checkout.
pub(super) fn transfer(path: &Path, args: &[&str]) -> Result<String> {
    let what = format!("git {} in {}", args.join(" "), path.display());
    let mut cmd = Command::new("git");
    downloading(cmd.current_dir(path).args(args));
    checked(timed(&mut cmd, &what, LONG_LIMIT)?, &what)
}

/// Ends an HTTP transfer that stays silent. A server still packing sends a few bytes every five seconds.
fn downloading(cmd: &mut Command) -> &mut Command {
    cmd.env("GIT_HTTP_LOW_SPEED_LIMIT", "1")
        .env("GIT_HTTP_LOW_SPEED_TIME", "120")
}

pub(super) fn command_with_timeout(path: &Path, args: &[&str], limit: Duration) -> Result<Output> {
    timed(
        Command::new("git").current_dir(path).args(args),
        &format!(
            "git {} in {}",
            args.first().copied().unwrap_or_default(),
            path.display()
        ),
        limit,
    )
}

pub(super) fn checked(out: Output, what: &str) -> Result<String> {
    ensure!(
        out.status.success(),
        "{what} failed ({}): {} {}",
        out.status,
        String::from_utf8_lossy(&out.stderr).trim(),
        String::from_utf8_lossy(&out.stdout).trim()
    );
    Ok(String::from_utf8(out.stdout)?.trim_end_matches('\n').into())
}

pub(super) fn git(path: &Path, args: &[&str]) -> Result<String> {
    checked(
        command(path, args)?,
        &format!(
            "git {} in {}",
            args.first().copied().unwrap_or_default(),
            path.display()
        ),
    )
}

pub(super) fn predicate(path: &Path, args: &[&str]) -> Result<bool> {
    let out = command(path, args)?;
    if out.status.code() == Some(1) {
        return Ok(false);
    }
    checked(out, "git")?;
    Ok(true)
}

/// One word of a command a message tells the user to run.
pub(super) fn quoted(word: impl std::fmt::Display) -> String {
    format!("'{}'", word.to_string().replace('\'', "'\\''"))
}

pub(super) fn text(p: &Path) -> Result<&str> {
    p.to_str().context("git path is not UTF-8")
}

pub(super) fn branch(p: &Path) -> Result<Option<String>> {
    let out = command(p, &["symbolic-ref", "-q", "HEAD"])?;
    if out.status.code() == Some(1) {
        return Ok(None);
    }
    let value = checked(out, "reading HEAD")?;
    Ok(Some(
        value
            .strip_prefix("refs/heads/")
            .context("unexpected HEAD")?
            .into(),
    ))
}

pub(super) fn clean(p: &Path) -> Result<()> {
    ensure!(
        git(
            p,
            &[
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--ignore-submodules=none"
            ]
        )?
        .is_empty(),
        "uncommitted changes in {}",
        p.display()
    );
    Ok(())
}

pub(super) fn clone(url: &str, path: &Path, final_path: &Path, harness: bool) -> Result<()> {
    checked(
        timed(
            downloading(&mut Command::new("git"))
                // SSH can select the account from the working directory.
                .current_dir(final_path.parent().context("missing repos directory")?)
                .args(["clone", "--quiet", "--filter=blob:none", "--", url])
                .arg(path),
            "git clone",
            LONG_LIMIT,
        )?,
        "git clone",
    )?;
    install_guard(path, final_path, harness)
}

pub(super) const GUARD: &str = r#"if [ "$(git rev-parse --absolute-git-dir)" = "$(git rev-parse --path-format=absolute --git-common-dir)" ] && ! git rev-parse -q --verify MERGE_HEAD >/dev/null; then
    echo 'Main copy accepts merges only. Use ccm repo add to work in a workspace.' >&2
    exit 1
fi
"#;
pub(super) const CHECK_SPACE: &str = r#"git show :space.toml | ccm hook check-space || exit 1
"#;

fn hook_script(hook: &str, body: &str, original: &str, suffix: &str) -> String {
    format!("#!/bin/sh\n{body}hook={original}/{hook}{suffix}\nif [ -x \"$hook\" ]; then exec \"$hook\" \"$@\"; fi\n")
}

fn guard_body(harness: bool) -> String {
    if harness {
        format!("{GUARD}{CHECK_SPACE}")
    } else {
        GUARD.into()
    }
}

pub(super) fn verify_guard(main: &Path, harness: bool, repair: bool) -> Result<()> {
    let dir = main.join(".git");
    let marker = dir.join("ccm-hooks-source");
    let custom = marker.is_file();
    let original = if custom {
        fs::read_to_string(marker)?
    } else {
        "\"$(git rev-parse --git-common-dir)/hooks\"".into()
    };
    let suffix = if custom { "" } else { ".original" };
    let path = dir
        .join(if custom { "ccm-hooks" } else { "hooks" })
        .join("pre-commit");
    let active = git(
        main,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "hooks/pre-commit",
        ],
    )?;
    ensure!(
        Path::new(&active) == path && !path.is_symlink(),
        "unexpected hook path {active}, inspect git config core.hooksPath"
    );
    let expected = hook_script("pre-commit", &guard_body(harness), &original, suffix);
    let current = if path.try_exists()? {
        Some(fs::read_to_string(&path)?)
    } else {
        None
    };
    if current.as_ref() == Some(&expected) && path.metadata()?.permissions().mode() & 0o111 != 0 {
        return Ok(());
    }
    ensure!(repair, "missing or modified {}", path.display());
    if let Some(text) = current {
        ensure!(
            text == expected || text == hook_script("pre-commit", GUARD, &original, suffix),
            "preserving modified {}",
            path.display()
        );
    }
    fs::create_dir_all(path.parent().context("missing hooks folder")?)?;
    crate::store::json_file::write_atomic(&path, expected.as_bytes())?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

fn install_guard(main: &Path, final_path: &Path, harness: bool) -> Result<()> {
    let configured = command(main, &["config", "--path", "--get", "core.hooksPath"])?;
    let custom = configured.status.code() != Some(1);
    let hooks = main
        .join(".git")
        .join(if custom { "ccm-hooks" } else { "hooks" });
    fs::create_dir_all(&hooks)?;
    let original = if custom {
        let path = checked(configured, "reading core.hooksPath")?;
        // Relative hook paths are resolved in the checkout where Git runs the hook.
        format!("'{}'", path.replace('\'', "'\"'\"'"))
    } else {
        let old = hooks.join("pre-commit");
        if old.symlink_metadata().is_ok() {
            fs::rename(old, hooks.join("pre-commit.original"))?;
        }
        "\"$(git rev-parse --git-common-dir)/hooks\"".into()
    };
    let write = |hook: &str, body: &str, suffix: &str| -> Result<()> {
        let file = hooks.join(hook);
        let script = hook_script(hook, body, &original, suffix);
        fs::write(&file, script)?;
        fs::set_permissions(file, fs::Permissions::from_mode(0o755))?;
        Ok(())
    };
    if custom {
        fs::write(main.join(".git/ccm-hooks-source"), &original)?;
    }
    write(
        "pre-commit",
        &guard_body(harness),
        if custom { "" } else { ".original" },
    )?;
    if custom {
        let configured = git(main, &["config", "--path", "--get", "core.hooksPath"])?;
        let previous = main.join(configured);
        if previous.is_dir() {
            for entry in fs::read_dir(previous)? {
                let entry = entry?;
                let hook = entry.file_name();
                let hook = hook.to_str().context("non-UTF8 hook")?;
                if hook != "pre-commit"
                    && hook.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                {
                    write(hook, "", "")?;
                }
            }
        }
        git(
            main,
            &[
                "config",
                "--local",
                "core.hooksPath",
                text(&final_path.join(".git/ccm-hooks"))?,
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kills_a_blocked_transport() {
        let err = timed(
            Command::new("sh").args(["-c", "sleep 30"]),
            "git fetch",
            Duration::from_millis(100),
        )
        .unwrap_err();
        assert!(err.to_string().contains("git fetch timed out"));
    }
}
