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
"""

import json
import os
import sys
import tomllib
from pathlib import Path

RUNE = ("rune", "rune-kit", "rune-notify")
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


def profile_inputs(client):
    root = load(client / "Cargo.toml")
    print(f"Cargo.toml: profile = {json.dumps(root.get('profile', {}), sort_keys=True)}")
    for manifest, key, spec in rune_deps(client):
        print(f"{manifest}: {key} = {json.dumps(spec, sort_keys=True)}")


def merged(base, over):
    out = dict(base)
    for key, value in over.items():
        out[key] = merged(out[key], value) if isinstance(value, dict) and isinstance(out.get(key), dict) else value
    return out


def rune_tooling(client):
    if any(isinstance(spec, dict) and "tooling" in spec.get("features", []) for _, _, spec in rune_deps(client)):
        return
    profiles = load(client / "Cargo.toml").get("profile", {})
    # The test profile inherits dev; within one, a package's own table wins over "*", which wins over the profile.
    for name, profile in (("dev", profiles.get("dev", {})), ("test", merged(profiles.get("dev", {}), profiles.get("test", {})))):
        packages = profile.get("package", {})
        for source, table in ((f"profile.{name}.package.rune", packages.get("rune", {})),
                              (f'profile.{name}.package."*"', packages.get("*", {})), (f"profile.{name}", profile)):
            if "debug-assertions" in table:
                if table["debug-assertions"] is False:
                    print(f"{source}.debug-assertions = false")
                break


def has_key(value, key):
    if isinstance(value, dict):
        return any(k == key or has_key(v, key) for k, v in value.items())
    return False


def configs(client):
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
    for config in dict.fromkeys(found):
        if not config.is_file():
            continue
        try:
            doc = load(config)
        except (OSError, tomllib.TOMLDecodeError) as err:
            print(f"{config} is unreadable as TOML ({err})")
            continue
        if "profile" in doc or has_key(doc, "rustflags"):
            print(f"{config} sets a profile or rustflags")


def path_deps(client):
    metadata = json.load(sys.stdin)
    members = set(metadata["workspace_members"])
    for package in sorted(metadata["packages"], key=lambda p: p["name"]):
        if package["id"] not in members:
            continue
        for dep in package["dependencies"]:
            path = dep.get("path")
            if path and not Path(path).resolve().is_relative_to(client):
                print(f"{package['name']} {dep['name']} {dep.get('kind') or 'normal'} {Path(path).resolve()}")


def root_edges(client):
    metadata = json.load(sys.stdin)
    members = set(metadata["workspace_members"])
    for package in sorted(metadata["packages"], key=lambda p: p["name"]):
        if package["id"] not in members:
            continue
        for dep in package["dependencies"]:
            path = dep.get("path")
            if path and Path(path).resolve().is_relative_to(client):
                print(f"{package['name']} {dep['name']} {dep.get('kind') or 'normal'} {Path(path).resolve()}")


def lints(client):
    clippy = load(client / "Cargo.toml").get("workspace", {}).get("lints", {}).get("clippy", {})
    for lint in ("unwrap_used", "expect_used"):
        level = clippy.get(lint)
        if isinstance(level, dict):
            level = level.get("level")
        if level not in ("deny", "forbid"):
            print(f"workspace {lint}")
    for manifest in manifests(client)[1:]:
        if load(manifest).get("lints", {}).get("workspace") is not True:
            print(f"crate {manifest.relative_to(client)}")


def main():
    client = Path(sys.argv[1]).resolve()
    commands = {
        "profile-inputs": profile_inputs,
        "rune-tooling": rune_tooling,
        "configs": configs,
        "path-deps": path_deps,
        "root-edges": root_edges,
        "lints": lints,
    }
    commands[sys.argv[2]](client)


if __name__ == "__main__":
    main()
