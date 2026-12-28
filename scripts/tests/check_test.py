"""scripts/check against scratch repos: a rule fires, comments are skipped, the baseline ratchets."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

CHECK = Path(__file__).resolve().parent.parent / "check"
REPO = CHECK.parent.parent
REPO_CHECKS = REPO / "checks.toml"
CAPTURE = "client/crates/ccm-ui/tests/offline/transcript/capture.rs"

CONFIG = """
[allow]
timers = ["src/time.ts"]

[[rule]]
id = "timers"
pattern = '\\bsetTimeout\\s*\\('
include = ["src/**"]
message = "Use src/time.ts."
"""


class CheckTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        subprocess.run(["git", "init", "-q", str(self.root)], check=True)
        (self.root / "src").mkdir()
        (self.root / "checks.toml").write_text(CONFIG)

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def write(self, name: str, text: str) -> None:
        (self.root / name).parent.mkdir(parents=True, exist_ok=True)
        (self.root / name).write_text(text)

    def use_repo_rule(self, rule_id: str) -> None:
        """The repo's own rule and its [allow] entry, alone in the scratch checks.toml."""
        config = tomllib.loads(REPO_CHECKS.read_text())
        rule = next(r for r in config["rule"] if r["id"] == rule_id)
        lines = [f"[allow]\n{json.dumps(rule_id)} = {json.dumps(config['allow'][rule_id])}"] if rule_id in config["allow"] else []
        lines += ["[[rule]]"] + [f"{k} = {json.dumps(v)}" for k, v in rule.items()]
        self.write("checks.toml", "\n".join(lines) + "\n")

    def assert_hits(self, out: subprocess.CompletedProcess[str], *where: str) -> None:
        self.assertEqual(out.returncode, 1, out.stdout)
        for w in where:
            self.assertIn(w, out.stdout)

    def run_check(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, "-B", str(CHECK), str(self.root), *args], capture_output=True, text=True, check=False
        )

    def test_a_hit_fails_with_the_rule_message(self) -> None:
        self.write("src/a.ts", "setTimeout(f, 1);\n")
        out = self.run_check()
        self.assertEqual(out.returncode, 1)
        self.assertIn("src/a.ts:1", out.stdout)
        self.assertIn("Fix: Use src/time.ts.", out.stdout)

    def test_comments_and_allowed_files_pass(self) -> None:
        self.write("src/a.ts", "// setTimeout(f, 1)\n/* setTimeout(f, 1) */\nconst s = 'setTimeout';\n")
        self.write("src/time.ts", "setTimeout(f, 1);\n")
        self.assertEqual(self.run_check().returncode, 0, self.run_check().stdout)

    def test_the_baseline_allows_what_it_counts_and_update_only_lowers(self) -> None:
        self.write("src/a.ts", "setTimeout(f, 1);\nsetTimeout(g, 1);\n")
        self.write(".checks-baseline.json", json.dumps({"timers": {"src/a.ts": 2}}))
        self.assertEqual(self.run_check().returncode, 0)

        self.write("src/a.ts", "setTimeout(f, 1);\n")
        self.assertIn("--update", self.run_check().stdout)
        self.assertEqual(self.run_check("--update").returncode, 0)
        self.assertEqual(json.loads((self.root / ".checks-baseline.json").read_text()), {"timers": {"src/a.ts": 1}})

        self.write("src/b.ts", "setTimeout(f, 1);\n")
        self.assertEqual(self.run_check("--update").returncode, 1)
        self.assertEqual(self.run_check().returncode, 1)

    def test_update_refuses_a_hit_moved_to_another_file(self) -> None:
        self.write("src/a.ts", "setTimeout(f, 1);\n")
        self.write("src/b.ts", "setTimeout(f, 1);\n")
        self.write(".checks-baseline.json", json.dumps({"timers": {"src/a.ts": 2}}))
        out = self.run_check("--update")
        self.assertEqual(out.returncode, 1, out.stdout)
        self.assertIn("timers (src/b.ts)", out.stdout)
        self.assertEqual(json.loads((self.root / ".checks-baseline.json").read_text()), {"timers": {"src/a.ts": 2}})

    def test_rune_colour_module_is_refused_in_views_and_the_word_tok_in_copy_passes(self) -> None:
        self.use_repo_rule("rust-ui-color-literal")
        views = "client/crates/ccm-ui/src/views"
        offenders = {
            f"{views}/a.rs": "use rune::tok;\n",
            f"{views}/b.rs": "use rune::{El, tok as palette};\n",
            f"{views}/c.rs": "let s = tok::TextStyle::new(12.0, 400.0);\n",
        }
        for path, text in offenders.items():
            self.write(path, text)
        out = self.run_check()
        self.assertEqual(out.returncode, 1)
        for path in offenders:
            self.assertIn(f"{path}:1", out.stdout)

        for path in offenders:
            (self.root / path).unlink()
        self.write("client/crates/ccm-ui/src/state/names.rs", 'fn a(n: u64) -> String {\n    format!("{} tok", n)\n}\n')
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_markdown_streams_only_with_its_motion_off_on_the_same_line(self) -> None:
        self.use_repo_rule("rust-ui-motion")
        views = "client/crates/ccm-ui/src/views"
        offenders = {
            f"{views}/a.rs": "let md = md.streaming(true);\n",
            f"{views}/b.rs": "let md = md.streaming(live).streaming_motion(true);\n",
            f"{views}/c.rs": "let md = md.streaming_motion(on);\n",
        }
        for path, text in offenders.items():
            self.write(path, text)
        out = self.run_check()
        self.assertEqual(out.returncode, 1)
        for path in offenders:
            self.assertIn(f"{path}:1", out.stdout)

        for path in offenders:
            (self.root / path).unlink()
        self.write(f"{views}/d.rs", "let md = md.streaming(true).streaming_motion(false);\n")
        self.write(f"{views}/e.rs", "let md = md.streaming_motion(false).streaming(true);\n")
        self.write(f"{views}/f.rs", "let icon = icon.looping(REFRESH_SPIN);\n")
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

        self.write(f"{views}/g.rs", "let icon = icon.looping(LoopSpec::rotation(1.0));\n")
        out = self.run_check()
        self.assertEqual(out.returncode, 1)
        self.assertIn(f"{views}/g.rs:1", out.stdout)

    def test_cache_dir_resolves_only_through_the_cli_or_the_caller(self) -> None:
        self.use_repo_rule("cache-dir")
        offenders = {
            "crates/core/src/session/mod.rs": "let c = DiscoverCache::in_dir(&dirs::cache_dir().unwrap());\n",
            "crates/cli/src/main.rs": "let d = paths::default_cache_dir();\n",
            "crates/query/src/store.rs": "let d = dirs::cache_dir();\n",
        }
        for path, text in offenders.items():
            self.write(path, text)
        out = self.run_check()
        self.assertEqual(out.returncode, 1)
        for path in offenders:
            self.assertIn(f"{path}:1", out.stdout)

        for path in offenders:
            (self.root / path).unlink()
        self.write("crates/cli/src/sessions.rs", "named.or_else(paths::default_cache_dir)\n")
        self.write("crates/core/src/store/paths.rs", "pub fn default_cache_dir() { dirs::cache_dir() }\n")
        self.write("crates/core/src/store/discover_cache/tests.rs", "dirs::cache_dir()\n")
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_an_inline_python_program_starts_at_its_opening_quote(self) -> None:
        self.use_repo_rule("python-c-indent")
        offenders = ["python3 -I -c '", "python3 -c '  import x'", 'python3.13 -I -c "', "x | python3 -Ic '", 'python3 -c "\\']
        self.write("scripts/a.sh", "\n".join(offenders))
        self.assert_hits(self.run_check(), *(f"scripts/a.sh:{n}" for n in range(1, len(offenders) + 1)))
        passing = ["python3 -I -c 'import json'", "python3 -I -c 'import a, b", "bash -c '", "python3 x.py; bash -c '"]
        self.write("scripts/a.sh", "\n".join(passing))
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_session_scope_examples_use_current_flags(self) -> None:
        self.use_repo_rule("sessions-scope-flag")
        offenders = {
            "README.md": "ccm sessions list --project example",
            "crates/cli/README.md": "ccm sessions retro --project=example",
            "FEATURES.md": "Scope `ccm sessions` with `--project`.",
            "skills/example/SKILL.md": "# ccm sessions find sample --project example",
        }
        for path, line in offenders.items():
            self.write(path, line)
        self.assert_hits(self.run_check(), *(f"{path}:1" for path in offenders), "Use --repo")
        for path, line in offenders.items():
            self.write(path, line.replace("--project", "--repo") + "\ngcloud --project example\n")
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_a_git_install_names_the_cli_package(self) -> None:
        self.use_repo_rule("cargo-install-git-names-the-cli")
        url = "https://github.com/zillydev/claude-code-manager"
        offenders = {
            "README.md": f"cargo install --git {url} --locked\n",
            "crates/cli/README.md": f"cargo install --locked --git {url}\n",
            "skills/x/SKILL.md": f"cargo install --git {url} --locked claude-code-manager-cli-extra\n",
        }
        for path, text in offenders.items():
            self.write(path, text)
        out = self.run_check()
        self.assert_hits(out, *(f"{path}:1" for path in offenders), "--locked claude-code-manager-cli")

        for path in offenders:
            (self.root / path).unlink()
        self.write("README.md", f"cargo install --git {url} --locked claude-code-manager-cli\n")
        self.write(".github/workflows/ci.yml", f'run: cargo install --git "file://$W" --locked claude-code-manager-cli\n')
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_the_orchestrator_resolves_its_dirs_only_through_its_config(self) -> None:
        self.use_repo_rule("orch-runtime-dir")
        offenders = {
            "crates/orch/src/daemon/mod.rs": "let cfg = OrchConfig::from_env()?;\n",
            "crates/orch/src/client.rs": 'let dir = std::env::var("CCM_ORCH_RUNTIME_DIR");\n',
            "crates/orch/tests/offline/main.rs": "let d = std::env::temp_dir();\n",
            "crates/cli/src/live/render.rs": "let c = ConfigDir::from_process_env();\n",
            "crates/cli/tests/live/main.rs": 'let h = std::env::var_os("HOME");\n',
        }
        for path, text in offenders.items():
            self.write(path, text)
        out = self.run_check()
        self.assertEqual(out.returncode, 1, out.stdout)
        for path in offenders:
            self.assertIn(f"{path}:1", out.stdout)
        self.assertIn("OrchConfig::in_dir", out.stdout)

        for path in offenders:
            (self.root / path).unlink()
        self.write("crates/orch/src/config.rs", 'let d = std::env::var("CCM_ORCH_RUNTIME_DIR");\n')
        self.write("crates/cli/src/live/mod.rs", "let cfg = OrchConfig::from_env()?;\n")
        self.write("crates/orch/tests/offline/main.rs", "let cfg = OrchConfig::in_dir(tmp.path());\n")
        self.write("crates/cli/tests/live/main.rs", 'cmd.env("CCM_ORCH_RUNTIME_DIR", dir);\n')
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_the_orchestrators_machine_touches_no_file_socket_process_or_clock(self) -> None:
        self.use_repo_rule("orch-machine-pure")
        offenders = {
            "crates/core/src/automations/plan.rs": "let now = chrono::Utc::now();\n",
            "crates/orch/src/machine/a.rs": "let f = std::fs::read(p);\n",
            "crates/orch/src/machine/b.rs": "let t = Instant::now();\n",
            "crates/orch/src/machine/c.rs": "use ccm_core::process::group_footprint;\n",
            "crates/orch/src/machine/d.rs": "let s = UnixStream::connect(p);\n",
        }
        for path, text in offenders.items():
            self.write(path, text)
        out = self.run_check()
        self.assertEqual(out.returncode, 1, out.stdout)
        for path in offenders:
            self.assertIn(f"{path}:1", out.stdout)

        for path in offenders:
            (self.root / path).unlink()
        self.write("crates/orch/src/machine/a.rs", "use ccm_domain::session::Provider;\nlet now: Millis = clock_now;\n")
        self.write("crates/orch/src/daemon/run.rs", "let f = std::fs::read(p);\n")
        self.write("crates/orch/src/machine/tests/mod.rs", "use std::process::Command;\n")
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_a_gpu_draw_needs_its_slot_bound_above_it_in_the_same_fn(self) -> None:
        self.use_repo_rule("rust-test-gpu-slot")
        real = (REPO / CAPTURE).read_text()
        take = "    let _slot = gpu_slot::take();\n"
        self.assertGreaterEqual(real.count(take), 2, "capture.rs draws under its slot in two helpers")
        self.write(CAPTURE, real)
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

        self.write(CAPTURE, real.replace(take, ""))
        out = self.run_check()
        self.assert_hits(out, "capture::render(job)", "capture::render_within(job, TIGHT_PX)")
        self.assertIn(f"{CAPTURE}: 2 found", out.stdout)

        tests = "client/crates/ccm-ui/tests/offline"
        self.write(CAPTURE, real.replace(take, "    let _ = gpu_slot::take();\n"))
        self.write(f"{tests}/a.rs", "fn slot() {\n    let _slot = gpu_slot::take();\n}\n\nfn draw() {\n    Gpu::test_headless();\n}\n")
        self.write(f"{tests}/b.rs", "fn draw() {\n    // let _slot = gpu_slot::take();\n    renderer.render_runtime_to_offscreen(d, q, t, rt);\n}\n")
        out = self.run_check()
        self.assert_hits(out, f"{CAPTURE}: 2 found", f"{tests}/a.rs:6", f"{tests}/b.rs:3")

        self.write(CAPTURE, real)
        self.write(f"{tests}/a.rs", "fn draw() {\n    let slot = crate::support::gpu_slot::take();\n    let gpu = Gpu::try_new(i, None)?;\n}\n")
        self.write(f"{tests}/b.rs", "fn draw() { let _slot = gpu_slot::take(); capture::render(job) }\n")
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_a_guard_comes_with_the_line_it_looks_back_to(self) -> None:
        self.write("checks.toml", CONFIG + "guard = 'clearTimeout'\n")
        out = self.run_check()
        self.assertEqual(out.returncode, 2)
        self.assertIn("guard and guard_since go together", out.stderr)

    def test_a_test_appends_only_through_the_shared_helper(self) -> None:
        self.use_repo_rule("rust-test-held-append")
        helper = "client/crates/ccm-core/tests/shared/append.rs"
        self.write(helper, (REPO / helper).read_text())
        offenders = {
            "client/crates/ccm-ui/tests/support/mod.rs": "let mut f = std::fs::OpenOptions::new().append(true).open(p).unwrap();\n",
            "client/crates/ccm-core/tests/offline/store.rs": "let f = File::options().append(true).open(p);\n",
            "client/crates/ccm-ui/tests/offline/a.rs": "let f = std::fs::File::options().create(true).append(true).open(p);\n",
        }
        for path, text in offenders.items():
            self.write(path, text)
        out = self.run_check()
        self.assert_hits(out, *(f"{p}:1" for p in offenders))
        self.assertNotIn(helper, out.stdout)
        self.write("client/crates/ccm-ui/tests/offline/c.rs", "let f = File::options().read(true).open(p);\nappend(&path, text);\n")
        self.assertNotIn("c.rs", self.run_check().stdout)

    def test_a_negation_must_name_its_failure_in_either_scripts_folder(self) -> None:
        self.use_repo_rule("bare-negation")
        offenders = {
            "scripts/a.sh": '! grep -q x "$f"\n',
            "client/scripts/b.sh": "  ! cmp -s a b && echo same\n",
            "client/scripts/tests/c.sh": "! (a || b)\n",
        }
        for path, text in offenders.items():
            self.write(path, text)
        self.assert_hits(self.run_check(), *(f"{p}:1" for p in offenders))

        for path in offenders:
            (self.root / path).unlink()
        self.write("client/scripts/tests/d.sh", '! grep -q x "$f" || fail "x leaked"\n  ! cmp -s a b || { echo differ; exit 1; }\n')
        self.write("scripts/e.sh", '! kill -0 "$p" 2>/dev/null || exit 1\nif ! cmd; then fail; fi\n')
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_a_feeder_is_a_process_substitution_that_never_ends(self) -> None:
        self.use_repo_rule("background-stdin-feeder")
        # Split, so this file's own strings are no feeder to the rule.
        feed = "< " + "<("
        self.write("client/scripts/a.sh", f"done {feed}tail -f /dev/null)\n")
        self.write("client/scripts/b.sh", f"read -r x {feed}cat)\n")
        self.write("scripts/c.sh", f"read -r x {feed}cat -)\n")
        self.assert_hits(self.run_check(), "client/scripts/a.sh:1", "client/scripts/b.sh:1", "scripts/c.sh:1")
        for path in ("client/scripts/a.sh", "client/scripts/b.sh", "scripts/c.sh"):
            (self.root / path).unlink()
        self.write("client/scripts/d.sh", 'done < <(cat "$RUN"/groups/* 2>/dev/null)\n')
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_client_comments_cite_no_deleted_frontend_file(self) -> None:
        self.use_repo_rule("rust-deleted-frontend-citation")
        # Split, so this file's own strings cite nothing to a reader of it.
        tsx, tauri = "Composer" + ".tsx", "Tau" + "ri"
        offenders = {
            "client/crates/ccm-ui/src/a.rs": f"//! The box (`{tsx}`).\n",
            "client/crates/ccm-ui/src/b.rs": f"let x = 1; // as {tauri} did\n",
            "client/crates/ccm-ui/tests/c.rs": "/// `slash.test" + ".ts`'s table and `lib/model" + ".ts`.\n",
            "client/crates/ccm-core/src/d.rs": "// see crates/" + "app/src/chat\n",
        }
        for path, text in offenders.items():
            self.write(path, text)
        self.assert_hits(self.run_check(), *(f"{p}:1" for p in offenders))
        for path in offenders:
            (self.root / path).unlink()
        self.write("client/crates/ccm-ui/tests/offline/settings.rs", f'assert!(!t.contains("{tauri}"));\n')
        self.write("client/crates/ccm-core/src/claude/wire.rs", "// The Agent SDK's sdk.d" + ".ts types.\n")
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_the_client_resolves_no_cache_dir_but_through_its_config(self) -> None:
        self.use_repo_rule("cache-dir")
        offenders = {
            "client/crates/ccm-core/src/real/shared.rs": "let d = dirs::cache_dir();\n",
            "client/crates/ccm-ui/tests/support/mod.rs": "let c = DiscoverCache::in_dir(&cache_dir);\n",
            "client/crates/ccm-app/src/live.rs": "let d = claude_code_manager_core::store::paths::default_cache_dir();\n",
        }
        for path, text in offenders.items():
            self.write(path, text)
        self.assert_hits(self.run_check(), *(f"{p}:1" for p in offenders))
        for path in offenders:
            (self.root / path).unlink()
        self.write("client/crates/ccm-core/src/real/config.rs", "cache_dir: paths::default_cache_dir(),\n")
        self.write("client/crates/ccm-core/tests/offline/store/discover.rs", 'DiscoverCache::in_dir(&dir.join("cache"))\n')
        self.write("client/crates/ccm-ui/tests/support/mod.rs", "DiscoverCache::from_dir(Some(cache_dir.clone()))\n")
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_packs_are_refused(self) -> None:
        self.write("checks.toml", 'packs = ["react"]\n' + CONFIG)
        out = self.run_check()
        self.assertEqual(out.returncode, 2)
        self.assertIn("packs are gone", out.stderr)


if __name__ == "__main__":
    unittest.main()
