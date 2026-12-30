//! Bare git repos for fixtures: `git` runs once per distinct one rather than four times per repo, and each is written out
//! from memory, so no two tests share a file.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

type Files = Vec<(String, String)>;

/// A repo's folders (no contents) and files, parents first, each with its mode.
struct Repo(Vec<(PathBuf, u32, Option<Vec<u8>>)>);

static EMPTY: LazyLock<Repo> = LazyLock::new(|| {
    built(|repo| git(repo.parent().unwrap(), &["init", "-q", "--bare", "-b", "main", "repo"], b""))
});
static KNOWN: LazyLock<Mutex<HashMap<Files, Arc<OnceLock<Repo>>>>> = LazyLock::new(Default::default);

/// Makes `dest` a bare repo whose `main` is one commit of `files`, each executable. Files naming `root`, the test's own
/// folder, can match no other test's, so that repo is not kept.
pub fn create(dest: &Path, root: &Path, files: &[(&str, &str)]) {
    if files.iter().any(|(_, text)| text.contains(root.to_str().unwrap())) {
        EMPTY.write(dest);
        return import(dest, files);
    }
    let key = files.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect();
    let repo = KNOWN.lock().unwrap().entry(key).or_default().clone();
    repo.get_or_init(|| {
        built(|repo| {
            EMPTY.write(repo);
            import(repo, files);
        })
    })
    .write(dest);
}

fn built(make: impl FnOnce(&Path)) -> Repo {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    make(&repo);
    let mut entries = vec![];
    read(&repo, Path::new(""), &mut entries);
    Repo(entries)
}

fn read(repo: &Path, below: &Path, entries: &mut Vec<(PathBuf, u32, Option<Vec<u8>>)>) {
    let path = repo.join(below);
    let mode = fs::symlink_metadata(&path).unwrap().permissions().mode();
    if path.is_file() {
        entries.push((below.into(), mode, Some(fs::read(&path).unwrap())));
        return;
    }
    entries.push((below.into(), mode, None));
    for entry in fs::read_dir(&path).unwrap() {
        read(repo, &below.join(entry.unwrap().file_name()), entries);
    }
}

impl Repo {
    fn write(&self, dest: &Path) {
        for (below, mode, bytes) in &self.0 {
            // Joining an empty path would leave a trailing slash.
            let path = if below.as_os_str().is_empty() { dest.into() } else { dest.join(below) };
            match bytes {
                Some(bytes) => fs::write(&path, bytes).unwrap(),
                None => fs::create_dir(&path).unwrap(),
            }
            fs::set_permissions(&path, fs::Permissions::from_mode(*mode)).unwrap();
        }
    }
}

fn import(repo: &Path, files: &[(&str, &str)]) {
    let mut stream = String::from(
        "commit refs/heads/main\ncommitter test <test@example.org> now\ndata 8\nfixture\n\n",
    );
    for (name, text) in files {
        stream += &format!("M 100755 inline {name}\ndata {}\n{text}\n", text.len());
    }
    // unpackLimit keeps the one pack written here instead of starting git again to unpack it.
    let args = ["-c", "core.fsync=none", "-c", "fastimport.unpackLimit=1", "fast-import", "--quiet", "--date-format=now"];
    git(repo, &args, stream.as_bytes());
}

fn git(cwd: &Path, args: &[&str], stdin: &[u8]) {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
}
