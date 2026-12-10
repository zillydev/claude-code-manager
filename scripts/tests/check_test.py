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
REPO_CHECKS = CHECK.parent.parent / "checks.toml"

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
        rule = next(r for r in tomllib.loads(REPO_CHECKS.read_text())["rule"] if r["id"] == rule_id)
        lines = ["[[rule]]"] + [f"{k} = {json.dumps(v)}" for k, v in rule.items()]
        self.write("checks.toml", "\n".join(lines) + "\n")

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

    def test_raw_z_index_refuses_a_bare_layer_anywhere_and_passes_tokens(self) -> None:
        self.use_repo_rule("raw-z-index")
        src = "crates/app/frontend/src"
        offenders = {
            f"{src}/index.css": ".x { z-index: 45; }\n",
            f"{src}/components/atoms/Pop.tsx": 'const c = "absolute z-40";\n',
            f"{src}/components/A.tsx": 'const c = "z-[45]";\n',
            f"{src}/components/B.tsx": 'el.style.zIndex = "99";\n',
            f"{src}/components/C.tsx": "const s = { zIndex: open ? 60 : 10 };\n",
        }
        for path, text in offenders.items():
            self.write(path, text)
        out = self.run_check()
        self.assertEqual(out.returncode, 1)
        for path in offenders:
            self.assertIn(f"{path}:1", out.stdout)

        for path in offenders:
            (self.root / path).unlink()
        self.write(f"{src}/index.css", ":root { --z-menu: 30; }\n.x { z-index: var(--z-menu); }\n")
        self.write(f"{src}/components/atoms/Pop.tsx", 'const c = "absolute z-[var(--z-menu)] size-4";\n')
        self.write(f"{src}/components/C.tsx", 'const s = { zIndex: "var(--z-menu)" };\n')
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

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
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_cache_dir_resolves_only_through_the_sandbox_aware_helpers(self) -> None:
        self.use_repo_rule("cache-dir")
        offenders = {
            "crates/app/src/lib.rs": "let c = DiscoverCache::in_dir(&dirs::cache_dir().unwrap());\n",
            "crates/app/src/shared.rs": "let d = paths::default_cache_dir();\n",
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
        self.write("crates/app/src/cache_dir.rs", "paths::default_cache_dir()\n")
        self.write("crates/app/src/lib.rs", "DiscoverCache::from_dir(cache_dir::discover_cache_dir())\n")
        self.write("crates/core/src/store/discover_cache/tests.rs", "dirs::cache_dir()\n")
        out = self.run_check()
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_packs_are_refused(self) -> None:
        self.write("checks.toml", 'packs = ["react"]\n' + CONFIG)
        out = self.run_check()
        self.assertEqual(out.returncode, 2)
        self.assertIn("packs are gone", out.stderr)


if __name__ == "__main__":
    unittest.main()
