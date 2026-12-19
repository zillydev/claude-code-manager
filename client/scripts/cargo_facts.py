"""cargo_facts.py WORKSPACE COMMAND: what check-structure.sh reads from client/'s manifests and cargo configs, parsed
as TOML so a dotted key (profile.dev.debug-assertions = false) or an inline table counts like a [table] header.

  profile-inputs  every input that decides a test build's Rune tooling, one line each, for the profile pin
  rune-tooling    each place dev or test builds turn rune's debug assertions off without its "tooling" feature
  configs         each cargo config that applies to a build in client/ and sets a profile or rustflags
  path-deps       each workspace member's path dependency outside client/, by its canonical path (cargo metadata JSON
                  on stdin)
  root-edges      each root workspace member's path dependency into client/, by its canonical path (the root
                  workspace's cargo metadata JSON on stdin)
  lints           each workspace lint below deny of unwrap_used and expect_used, and each crate not inheriting them
                  (client/ or the root workspace, whichever WORKSPACE is)
  check           run every check-structure.sh gate in one process (reusing one cargo metadata call for boundary,
                  domain deps and path deps)
"""

import hashlib
import json
import os
import subprocess
import sys
import tomllib
from pathlib import Path

RUNE = ("rune", "rune-kit", "rune-notify")
RUNE_FREE = ("ccm-domain", "ccm-core")
DOMAIN_DEPS = ("serde", "regex")
SHARED_CORE = "claude-code-manager-core"
SHARED_CORE_OWNER = "ccm-core"
ROOT_REACH_OWNER = "claude-code-manager-orch"
ROOT_REACH = ("ccm-core", "ccm-domain")
LINT_ATTR = "#![deny(clippy::unwrap_used, clippy::expect_used)]"
DEP_KINDS = ("dependencies", "dev-dependencies", "build-dependencies")


def load(path):
    with open(path, "rb") as f:
        return tomllib.load(f)


def manifests(client):
    return [client / "Cargo.toml", *sorted(client.glob("crates/*/Cargo.toml"))]


def dep_tables(doc):
    for kind in DEP_KINDS:
        yield kind, doc.get(kind, {})
    for target, table in doc.get("target", {}).items():
        for kind in DEP_KINDS:
            yield f"target.{target}.{kind}", table.get(kind, {})
    yield "workspace.dependencies", doc.get("workspace", {}).get("dependencies", {})


def rune_deps(client):
    for manifest in manifests(client):
        for where, table in dep_tables(load(manifest)):
            for name, spec in table.items():
                package = spec.get("package", name) if isinstance(spec, dict) else name
                if package in RUNE:
                    yield manifest.relative_to(client), f"{where}.{name}", spec


def profile_inputs_lines(client):
    root = load(client / "Cargo.toml")
    lines = [f"Cargo.toml: profile = {json.dumps(root.get('profile', {}), sort_keys=True)}"]
    for manifest, key, spec in rune_deps(client):
        lines.append(f"{manifest}: {key} = {json.dumps(spec, sort_keys=True)}")
    return lines


def profile_inputs(client):
    for line in profile_inputs_lines(client):
        print(line)


def merged(base, over):
    out = dict(base)
    for key, value in over.items():
        out[key] = merged(out[key], value) if isinstance(value, dict) and isinstance(out.get(key), dict) else value
    return out


def rune_tooling_lines(client):
    if any(isinstance(spec, dict) and "tooling" in spec.get("features", []) for _, _, spec in rune_deps(client)):
        return []
    profiles = load(client / "Cargo.toml").get("profile", {})
    out = []
    # The test profile inherits dev; within one, a package's own table wins over "*", which wins over the profile.
    for name, profile in (("dev", profiles.get("dev", {})), ("test", merged(profiles.get("dev", {}), profiles.get("test", {})))):
        packages = profile.get("package", {})
        for source, table in ((f"profile.{name}.package.rune", packages.get("rune", {})),
                              (f'profile.{name}.package."*"', packages.get("*", {})), (f"profile.{name}", profile)):
            if "debug-assertions" in table:
                if table["debug-assertions"] is False:
                    out.append(f"{source}.debug-assertions = false")
                break
    return out


def rune_tooling(client):
    for line in rune_tooling_lines(client):
        print(line)


def has_key(value, key):
    if isinstance(value, dict):
        return any(k == key or has_key(v, key) for k, v in value.items())
    return False


def configs_lines(client):
    found = []
    folder = client
    while True:
        found += [folder / ".cargo" / "config", folder / ".cargo" / "config.toml"]
        if folder.parent == folder:
            break
        folder = folder.parent
    # Cargo also reads the configs of the folder it runs in, so one inside a crate applies to a run from there.
    for top, dirs, files in os.walk(client):
        dirs[:] = sorted(d for d in dirs if Path(top, d) not in (client / "target", client / "build"))
        if Path(top).name == ".cargo":
            found += [Path(top, f) for f in sorted(files) if f in ("config", "config.toml")]
    home = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo")
    found += [home / "config", home / "config.toml"]
    out = []
    for config in dict.fromkeys(found):
        if not config.is_file():
            continue
        try:
            doc = load(config)
        except (OSError, tomllib.TOMLDecodeError) as err:
            out.append(f"{config} is unreadable as TOML ({err})")
            continue
        if "profile" in doc or has_key(doc, "rustflags"):
            out.append(f"{config} sets a profile or rustflags")
    return out


def configs(client):
    for line in configs_lines(client):
        print(line)


def path_dep_rows(client, metadata, inside):
    members = set(metadata["workspace_members"])
    rows = []
    for package in sorted(metadata["packages"], key=lambda p: p["name"]):
        if package["id"] not in members:
            continue
        for dep in package["dependencies"]:
            path = dep.get("path")
            if not path:
                continue
            resolved = Path(path).resolve()
            if resolved.is_relative_to(client) == inside:
                rows.append((package["name"], dep["name"], dep.get("kind") or "normal", resolved))
    return rows


def path_deps(client):
    for owner, dep, kind, path in path_dep_rows(client, json.load(sys.stdin), inside=False):
        print(f"{owner} {dep} {kind} {path}")


def root_edges(client):
    for owner, dep, kind, path in path_dep_rows(client, json.load(sys.stdin), inside=True):
        print(f"{owner} {dep} {kind} {path}")


def lint_rows(ws):
    clippy = load(ws / "Cargo.toml").get("workspace", {}).get("lints", {}).get("clippy", {})
    rows = []
    for lint in ("unwrap_used", "expect_used"):
        level = clippy.get(lint)
        if isinstance(level, dict):
            level = level.get("level")
        if level not in ("deny", "forbid"):
            rows.append(("workspace", lint))
    for manifest in manifests(ws)[1:]:
        if load(manifest).get("lints", {}).get("workspace") is not True:
            rows.append(("crate", str(manifest.relative_to(ws))))
    return rows


def lints(client):
    for kind, what in lint_rows(client):
        print(f"{kind} {what}")


def check(client):
    failures = 0

    def fail(msg, *details):
        nonlocal failures
        print(f"✗ {msg}", file=sys.stderr)
        for line in details:
            print(f"    {line}", file=sys.stderr)
        failures += 1

    root = client.parent
    # Run root --no-deps (lock-free) alongside client's cache-locking queries; serialize the cache-locking queries
    # within one run so cargo never spins on its own .package-cache lock.
    root_proc = None
    if (root / "Cargo.toml").is_file():
        root_proc = subprocess.Popen(
            ["cargo", "metadata", "--color", "never", "--format-version", "1", "--no-deps", "--locked"],
            cwd=root,
            stdout=subprocess.PIPE,
            text=True,
        )

    outputs = {}
    codes = {}
    client_res = subprocess.run(
        ["cargo", "metadata", "--color", "never", "--format-version", "1", "--all-features", "--locked"],
        cwd=client,
        stdout=subprocess.PIPE,
        text=True,
    )
    outputs["client_meta"] = client_res.stdout
    codes["client_meta"] = client_res.returncode

    for crate in RUNE:
        res = subprocess.run(
            ["cargo", "tree", "--color", "never", "-e", "features", "-i", crate, "--locked", "--offline", "--prefix", "none"],
            cwd=client,
            stdout=subprocess.PIPE,
            text=True,
        )
        outputs[f"tree:{crate}"] = res.stdout
        codes[f"tree:{crate}"] = res.returncode

    if root_proc is not None:
        outputs["root_meta"], _ = root_proc.communicate()
        codes["root_meta"] = root_proc.returncode

    client_meta = None
    if codes["client_meta"] == 0:
        try:
            client_meta = json.loads(outputs["client_meta"])
        except ValueError as err:
            print(f"cargo metadata JSON error: {err}", file=sys.stderr)

    # Boundary and domain deps: normal, build and dev edges on every target with every feature on.
    if client_meta is None:
        for crate in RUNE_FREE:
            fail(f"cargo metadata for {crate} failed (its error is above), so the rune boundary is unchecked")
        fail("cargo metadata for ccm-domain failed (its error is above), so the domain's dependencies are unchecked")
        fail(f"reading the workspace's path dependencies failed (the error is above), so the reach into {SHARED_CORE} is unchecked")
    else:
        by_id = {p["id"]: p for p in client_meta["packages"]}
        members = {p["name"]: p["id"] for p in client_meta["packages"] if p["id"] in set(client_meta["workspace_members"])}
        nodes = {n["id"]: n for n in client_meta["resolve"]["nodes"]}

        for crate in RUNE_FREE:
            root_id = members.get(crate)
            if root_id is None or root_id not in nodes:
                fail(f"cargo metadata has no workspace member {crate}, so the rune boundary is unchecked")
                continue
            seen = set()
            stack = [(root_id, True)]
            while stack:
                cur, is_root = stack.pop()
                if cur in seen:
                    continue
                seen.add(cur)
                for dep in nodes[cur]["deps"]:
                    kinds = {dk.get("kind") for dk in dep.get("dep_kinds", [])}
                    if is_root or not kinds or None in kinds or "build" in kinds:
                        stack.append((dep["pkg"], False))
            found = sorted({by_id[i]["name"] for i in seen if by_id[i]["name"].startswith("rune")})
            if found:
                fail(
                    f"{crate} depends on rune; move the UI-facing code to ccm-ui, which drives RealBackend",
                    " ".join(found),
                )

        domain_id = members.get("ccm-domain")
        if domain_id is None or domain_id not in nodes:
            fail("cargo metadata has no workspace member ccm-domain, so the domain's dependencies are unchecked")
        else:
            extra = []
            for dep in nodes[domain_id]["deps"]:
                kinds = [dk.get("kind") for dk in dep.get("dep_kinds", [])]
                if not kinds or None in kinds:
                    name = by_id[dep["pkg"]]["name"]
                    if name != "ccm-domain" and name not in DOMAIN_DEPS:
                        extra.append(name)
            extra = sorted(set(extra))
            if extra:
                deps_label = f" and {' '.join(DOMAIN_DEPS)}" if DOMAIN_DEPS else ""
                fail(
                    f"ccm-domain depends on more than std{deps_label}; keep domain pure: do the I/O in ccm-core and pass DTOs",
                    *extra,
                )

        home_dir = root / "crates" / "core"
        home = home_dir.resolve() if home_dir.is_dir() else None
        others, strays, owned = [], [], False
        for owner, dep, kind, path in path_dep_rows(client, client_meta, inside=False):
            if owner == SHARED_CORE_OWNER and dep == SHARED_CORE:
                if home is None or path != home:
                    strays.append(f"{kind}: {path}")
                elif kind == "normal":
                    owned = True
            else:
                others.append(f"{owner} -> {dep} ({kind}, {path})")
        if strays:
            fail(
                f"{SHARED_CORE_OWNER}'s {SHARED_CORE} must be this checkout's {home or '../crates/core (missing)'}, the store the CLI shares",
                *strays,
            )
        elif not owned:
            fail(f"{SHARED_CORE_OWNER} must depend on {SHARED_CORE} (../crates/core): it is the client's one adapter over the shared store")
        if others:
            fail(
                f"only {SHARED_CORE_OWNER} may leave client/, and only for {SHARED_CORE}; reach the store through ccm-core's Backend instead",
                *others,
            )

    # Root workspace reach into client/.
    if root_proc is None:
        fail(f"no root workspace at {root / 'Cargo.toml'}, so its reach into client/ is unchecked")
    elif codes["root_meta"] != 0:
        fail("reading the root workspace's path dependencies failed (the error is above), so its reach into client/ is unchecked")
    else:
        try:
            root_meta = json.loads(outputs["root_meta"])
        except ValueError as err:
            print(f"root cargo metadata JSON error: {err}", file=sys.stderr)
            fail("reading the root workspace's path dependencies failed (the error is above), so its reach into client/ is unchecked")
        else:
            strays = []
            for owner, dep, kind, path in path_dep_rows(client, root_meta, inside=True):
                if owner == ROOT_REACH_OWNER and dep in ROOT_REACH and kind == "normal" and path == client / "crates" / dep:
                    continue
                strays.append(f"{owner} -> {dep} ({kind}, {path})")
            if strays:
                fail(
                    f"only {ROOT_REACH_OWNER} (crates/orch) may reach into client/, and only {' '.join(ROOT_REACH)} by a normal dependency; go through crates/orch",
                    *strays,
                )

    # Workspace and crate-root lints.
    for ws, prefix in ((client, "client/"), (root, "")):
        try:
            rows = lint_rows(ws)
        except (OSError, tomllib.TOMLDecodeError) as err:
            print(err, file=sys.stderr)
            fail(f"reading {prefix}Cargo.toml's lints failed (the error is above), so the unwrap/expect wiring is unchecked")
            continue
        for kind, what in rows:
            if kind == "workspace":
                fail(f'{prefix}Cargo.toml\'s [workspace.lints.clippy] must set {what} to "deny"')
            elif kind == "crate":
                fail(f"{prefix}{what} must inherit the workspace lints: add [lints] with workspace = true")

    for crate_dir in sorted((client / "crates").iterdir()):
        if not crate_dir.is_dir():
            continue
        roots = 0
        for rel_src in ("src/lib.rs", "src/main.rs"):
            src = crate_dir / rel_src
            if not src.is_file():
                continue
            roots += 1
            if LINT_ATTR not in src.read_text(encoding="utf-8").splitlines():
                fail(f"{src.relative_to(client)} must carry the crate-level deny on its own line", LINT_ATTR)
        if roots == 0:
            fail(f"{crate_dir.relative_to(client)} has neither src/lib.rs nor src/main.rs")

    # Rune headless tooling debug assertions.
    try:
        offending = rune_tooling_lines(client)
    except (OSError, tomllib.TOMLDecodeError) as err:
        print(err, file=sys.stderr)
        fail("reading client/Cargo.toml failed (the error is above), so rune's debug assertions are unchecked")
    else:
        if offending:
            fail(
                'client/Cargo.toml turns off debug assertions for rune in dev/test builds without rune\'s "tooling" feature, so headless tests open windows; drop the setting or enable the feature',
                *offending,
            )

    # Pinned profiles, build flags and resolved Rune features.
    pinned = Path(os.environ.get("PROFILES_SHA256_FILE") or (client / "scripts" / "profiles.sha256"))
    pin_msg = (
        "Cargo profiles, build flags and Rune features are fixed for headless safety: "
        "revert the edit, or get the user's sign-off and update profiles.sha256 in the same commit"
    )
    if any(codes[f"tree:{c}"] != 0 for c in RUNE):
        fail("reading the profiles and Rune's resolved features failed (the error is above), so they are unchecked")
    else:
        try:
            parts = ["\n".join(profile_inputs_lines(client)) + "\n"]
        except (OSError, tomllib.TOMLDecodeError) as err:
            print(err, file=sys.stderr)
            fail("reading the profiles and Rune's resolved features failed (the error is above), so they are unchecked")
        else:
            client_str = str(client)
            for crate in RUNE:
                parts.append(outputs[f"tree:{crate}"].replace(client_str, "<client>"))
            # Match bash `inputs="$(profile_inputs)"; shasum -a 256 <<<"$inputs"`.
            payload = ("".join(parts).rstrip("\n") + "\n").encode("utf-8")
            actual = hashlib.sha256(payload).hexdigest()
            expected = ""
            if pinned.is_file():
                first = pinned.read_text(encoding="utf-8").splitlines()
                if first:
                    expected = first[0].split()[0] if first[0].split() else ""
            if actual != expected:
                try:
                    pin_label = str(pinned.relative_to(client))
                except ValueError:
                    pin_label = str(pinned)
                fail(pin_msg, f"{pin_label}: {expected or 'missing'}", f"now: {actual}")

    try:
        cfg_lines = configs_lines(client)
    except (OSError, tomllib.TOMLDecodeError) as err:
        print(err, file=sys.stderr)
        fail("reading the cargo configs failed (the error is above), so build flags are unchecked")
    else:
        if cfg_lines:
            fail(pin_msg, *cfg_lines)

    if failures > 0:
        print(f"check-structure: {failures} check(s) failed", file=sys.stderr)
        sys.exit(1)
    print("check-structure: ok")


def main():
    client = Path(sys.argv[1]).resolve()
    commands = {
        "profile-inputs": profile_inputs,
        "rune-tooling": rune_tooling,
        "configs": configs,
        "path-deps": path_deps,
        "root-edges": root_edges,
        "lints": lints,
        "check": check,
    }
    commands[sys.argv[2]](client)


if __name__ == "__main__":
    main()
