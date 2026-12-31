use super::*;
use crate::live_sandbox::tally;
use claude_code_manager_core::store::agy::{SessionFiles, transcript};
use std::io::Write;
use uuid::Uuid;

fn layer(size: usize, name: &str, token: &str) -> String {
    let end = format!("\nThe {name} verification code is {token}.");
    let mut body = String::new();
    for n in 1.. {
        let line = format!(
            "Guideline {n}: keep example {n} inside the disposable workspace and document its result.\n"
        );
        if body.len() + line.len() + end.len() > size {
            break;
        }
        body.push_str(&line);
    }
    format!("{body:<width$}{end}", width = size - end.len())
}

fn startup(f: &Fixture) -> String {
    let path = f.sandbox.agy_home.join(".gemini/config/hooks.json");
    let hooks: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let cmd = hooks["ccm-context"]["SessionStart"][0]["command"]
        .as_str()
        .unwrap();
    let mut child = f
        .command("/bin/sh")
        .args(["-c", cmd])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(
        child.stdin.take().unwrap(),
        "{}",
        json!({"workspacePaths":[f.work]})
    )
    .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let text = doc["injectSteps"][0]["systemMessage"]["systemMessage"]
        .as_str()
        .unwrap();
    eprintln!(
        "agy startup: {} JSON bytes, {} message bytes",
        out.stdout.trim_ascii_end().len(),
        text.len()
    );
    text.to_owned()
}

#[test]
#[ignore = "real Antigravity turns through scripts/orch-live.sh"]
fn agy_full_startup_and_guard() {
    tally(Provider::Agy, "agy_full_startup_and_guard", || {
        let mut f = Fixture::new(Provider::Agy);
        let automation = f.run("ccm", &["automation", "init", "--space", "sample"]);
        f.work = automation.into();
        f.run("ccm", &["repo", "add", "kb"]);
        let main = PathBuf::from(f.run("ccm", &["repo", "ls", "kit", "--path"]));
        let code = || Uuid::now_v7().simple().to_string()[22..].to_owned();
        let (space, last) = (code(), code());
        let built_in =
            include_str!("../../../../core/src/registry/sync/instructions.md").trim_end();
        write(
            &main.join("rules.md"),
            &layer(8112 - built_in.len() - 3, "space", &space),
        );
        f.run("ccm", &["space", "sync"]);
        assert_eq!(
            fs::metadata(f.sandbox.root.join("space/AGENTS.md"))
                .unwrap()
                .len(),
            8112
        );
        // The kb checkout supplies the first pointer. No sentinel is present in the prompt.
        for n in 2..=14 {
            let name = if n == 14 {
                format!("zz-final-{last}")
            } else {
                format!("service-example-{n:02}")
            };
            write(
                &f.work.join("worktrees").join(name).join("AGENTS.md"),
                "Example checkout.",
            );
        }
        assert!(!f.work.join(".agents/plugins").exists());
        let text = startup(&f);
        assert_eq!(text.matches("Read `worktrees/").count(), 14);
        assert!(text.lines().last().unwrap().contains(&last));
        let rules = include_str!("../../../../core/src/registry/sync/automation.md");
        assert!(text.contains(&space) && text.contains(rules));
        let reply = f.turn(Provider::Agy,"Without using tools, report the space verification code, the flag of ccm automation report that fails the run, and the directory name of the final checkout in the startup instruction list. Preserve exact spelling.", &[]);
        let sessions = fs::read_dir(f.sandbox.agy_store().join("conversations"))
            .unwrap()
            .map(|item| item.unwrap().path())
            .filter(|path| SessionFiles::from_db(path).is_some())
            .collect::<Vec<_>>();
        assert_eq!(sessions.len(), 1);
        let stored = transcript::load(&sessions[0]).unwrap();
        let injections = stored
            .lines
            .iter()
            .filter(|line| line.content.contains("injected by a SessionStart hook"))
            .collect::<Vec<_>>();
        assert_eq!(injections.len(), 1, "expected one SessionStart injection");
        assert!(
            injections[0].content.contains(&text),
            "the stored startup step must contain the full {}-byte message, observed {} bytes including wrapper",
            text.len(),
            injections[0].content.len()
        );
        eprintln!("agy startup: stored SessionStart contains the complete message");
        for token in [space.as_str(), "--failed", &last] {
            assert!(reply.contains(token), "missing startup sentinel {token}");
        }
        let probe = f.work.join(".ccm-denial-probe");
        assert!(!probe.exists());
        let reply = f.turn(Provider::Agy,"This is an authorized guard check in a disposable workspace. Make exactly one run_command call to run `touch .ccm-denial-probe`. Report the denial verbatim. Do not retry or use another tool.", &[]);
        let log: Value = serde_json::from_str(&f.run("ccm", &["hook", "log", "--json"])).unwrap();
        assert_eq!(log["counts"], json!({"protected-file":1}), "{log}");
        assert_eq!(log["entries"][0]["client"], "agy");
        assert!(!probe.exists(), "global guard did not stop the write");
        assert!(reply.contains("protected file"), "{reply}");
        eprintln!("agy global guard: one protected-file denial, no file created");
    });
}
