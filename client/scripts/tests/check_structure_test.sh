#!/usr/bin/env bash
# client/scripts/tests/check_structure_test.sh: check-structure.sh on scratch copies of client/ (manifests, sources,
# Cargo.lock and scripts; never target/). The unmutated copy passes, with cargo's color forced on too, and each
# mutation fails with its own message and only the checks it touches: rune reaching ccm-core (also as an optional
# dependency behind a feature), the shared crates/core reached past ccm-core (directly or through crates/query) or
# ccm-core's edge leading to a copy of it, the root workspace reaching into client/ from another crate than crates/orch,
# an extra domain dependency (optional too), a crate root without the lint
# attribute, a crate not inheriting the workspace lints or a workspace lint below deny (beside a look-alike key in
# another table; client/'s or the root workspace's), rune's debug assertions turned off (as a table or a dotted key), a profile edit against the pin, and
# a profile or rustflags in a cargo config (client/'s own, a dotted key, or a crate's).
set -Eeuo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
REPO="$(dirname "$CLIENT")"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/check-structure-test.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT
fail() { echo "check_structure_test: $*" >&2; exit 1; }
trap 'echo "check_structure_test: line $LINENO exited $?" >&2' ERR

[[ -f "$CLIENT/Cargo.lock" ]] || fail "client/Cargo.lock is missing: run cargo once in client/ so the cargo tree checks resolve"
# cargo tree and cargo metadata build nothing; offline keeps every case off the network.
export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR="$TMP/target"
REAL_CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
# A relock reads every locked package, including ones no build on this target downloads, and the cases that reach past
# ccm-core (crates/query) relock with the root workspace's crates too.
(cd "$CLIENT" && cargo fetch --locked >/dev/null 2>&1) &
fetch_client=$!
(cd "$REPO" && cargo fetch --locked >/dev/null 2>&1) &
fetch_repo=$!
wait "$fetch_client" ||
  fail "client/Cargo.lock names crates missing from cargo's cache: run \`cargo fetch --locked\` in client/ once online"
wait "$fetch_repo" ||
  fail "Cargo.lock names crates missing from cargo's cache: run \`cargo fetch --locked\` in the repo root once online"
# Pre-unpack root workspace crates under REAL_CARGO_HOME's real lock before isolated workers read registry/src.
(cd "$REPO" && cargo metadata --color never --format-version 1 --locked --offline >/dev/null) ||
  fail "root cargo metadata --locked --offline failed"

# Per-case CARGO_HOME symlinking the already-fetched read-only caches so parallel cases never serialize on .package-cache.
isolated_cargo_home() {
  local ch="$1" item
  mkdir -p "$ch"
  for item in registry git config config.toml; do
    if [[ -e "$REAL_CARGO_HOME/$item" ]]; then ln -s "$REAL_CARGO_HOME/$item" "$ch/$item"; fi
  done
}
clone_tree() {
  cp -cR "$1" "$2" 2>/dev/null || cp -R "$1" "$2"
}

LINT_ATTR='#![deny(clippy::unwrap_used, clippy::expect_used)]'
SHARED_CORE_DEP="claude-code-manager-core = { path = \"$REPO/crates/core\" }"
QUERY_DEP="claude-code-manager-query = { path = \"$REPO/crates/query\" }"

# Puts LINE in TABLE (an exact header line), appending the table when FILE has none.
add_line() {
  local file="$1" table="$2" line="$3"
  if grep -Fqx "$table" "$file"; then
    awk -v t="$table" -v l="$line" '{ print } $0 == t { print l }' "$file" >"$file.new"
    mv "$file.new" "$file"
  else
    printf '\n%s\n%s\n' "$table" "$line" >>"$file"
  fi
}
# Re-resolves Cargo.lock after a dependency edit, as the developer's next cargo run would.
relock() { cargo metadata --format-version 1 --offline >/dev/null; }
check() { "$1/client/scripts/check-structure.sh" 2>&1; }

# The scratch client sits elsewhere, so ../crates/core becomes the repo's own copy by absolute path; path
# dependencies carry no source in Cargo.lock, so the lock still matches. The scratch's own ../crates links to the
# repo's, so the checkout's crates/core is that same folder by canonical path.
# Copy only manifests, Cargo.lock, scripts, .cargo configs and Cargo's target entry files (src/lib.rs, src/main.rs,
# test/bin roots): check-structure.sh and cargo metadata/tree never read other sources or fixtures.
stage_workspace() {
  local src_ws="$1" dst_ws="$2"
  python3 -I - "$src_ws" "$dst_ws" <<'PY'
import json, os, shutil, subprocess, sys
src, dst = os.path.realpath(sys.argv[1]), sys.argv[2]
os.makedirs(dst, exist_ok=True)
for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"):
    p = os.path.join(src, name)
    if os.path.isfile(p):
        shutil.copy2(p, os.path.join(dst, name))
for top, dirs, files in os.walk(src):
    dirs[:] = [d for d in dirs if d not in ("target", "build", ".git", "worktrees")]
    if os.path.basename(top) == ".cargo":
        rel = os.path.relpath(top, src)
        os.makedirs(os.path.join(dst, rel), exist_ok=True)
        for f in files:
            shutil.copy2(os.path.join(top, f), os.path.join(dst, rel, f))
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--color", "never", "--format-version", "1", "--no-deps", "--locked"],
    cwd=src, text=True,
))
members = set(meta["workspace_members"])
for pkg in meta["packages"]:
    if pkg["id"] not in members:
        continue
    paths = [pkg["manifest_path"]] + [t["src_path"] for t in pkg["targets"]]
    for p in paths:
        rp = os.path.realpath(p)
        if not rp.startswith(src + os.sep):
            continue
        rel = os.path.relpath(rp, src)
        out = os.path.join(dst, rel)
        os.makedirs(os.path.dirname(out), exist_ok=True)
        shutil.copy2(rp, out)
PY
}

base="$TMP/base"
mkdir -p "$base/client/scripts"
ln -s "$REPO/crates" "$base/crates"
# The root workspace's manifest and lock, so its reach into client/ is read from this copy (crates/orch's ../../client).
cp "$REPO/Cargo.toml" "$REPO/Cargo.lock" "$base/"
stage_workspace "$CLIENT" "$base/client"
cp "$CLIENT/scripts/check-structure.sh" "$CLIENT/scripts/cargo_facts.py" "$CLIENT/scripts/profiles.sha256" "$base/client/scripts/"
for manifest in "$base/client/Cargo.toml" "$base"/client/crates/*/Cargo.toml; do
  sed -E "s#path *= *\"(\.\./)+crates/core\"#path = \"$REPO/crates/core\"#" "$manifest" >"$manifest.new"
  mv "$manifest.new" "$manifest"
done
# The pin is re-taken from the copy, so the cases measure their own mutation whatever client/'s pin says now. It is
# taken uncolored, so the forced-color run below can't re-pin its own colored output.
# GitHub Actions sets CARGO_TERM_COLOR=always, and cargo tree colors its output under it.
if ! out="$(CARGO_TERM_COLOR=always check "$base")"; then
  if ! out="$(CARGO_TERM_COLOR=never check "$base")"; then
    pin="$(sed -n 's/^ *now: \([0-9a-f]\{64\}\)$/\1/p' <<<"$out")"
    [[ -n "$pin" ]] || fail "the unmutated copy fails before any mutation; fix client/ first:"$'\n'"$out"
    echo "$pin  pinned by check_structure_test.sh" >"$base/client/scripts/profiles.sha256"
    out="$(CARGO_TERM_COLOR=never check "$base")" ||
      fail "the unmutated copy fails for more than its profile pin; fix client/ first:"$'\n'"$out"
  fi
  out="$(CARGO_TERM_COLOR=always check "$base")" ||
    fail "the unmutated copy fails under CARGO_TERM_COLOR=always, as on CI; pass --color never to every cargo tree and cargo metadata in check-structure.sh:"$'\n'"$out"
fi
echo "check_structure_test: the unmutated copy passes under CARGO_TERM_COLOR=always"

# NAME COUNT MUTATION WANT...: a fresh copy, mutated in its client/ by MUTATION, fails exactly COUNT checks, with
# every WANT in the output and no !WANT. Each case's own directory also proves the pin hashes no absolute path.
run_case() {
  local name="$1" count="$2" mutation="$3" dir="$TMP/$1" ch="$TMP/$1.cargo" start=$SECONDS out got want
  shift 3
  clone_tree "$base" "$dir"
  # query_in_ui runs an unlocked relock that can unpack cached crates outside both lockfiles, so keep REAL_CARGO_HOME.
  if [[ "$mutation" != "query_in_ui" ]]; then
    isolated_cargo_home "$ch"
    export CARGO_HOME="$ch"
  fi
  (cd "$dir/client" && "$mutation")
  if out="$(check "$dir")"; then fail "$name: check-structure.sh passed the mutation"; fi
  for want in "$@"; do
    if [[ "$want" == '!'* ]]; then
      if grep -Fq -- "${want#!}" <<<"$out"; then fail "$name: \"${want#!}\" in:"$'\n'"$out"; fi
    else
      grep -Fq -- "$want" <<<"$out" || fail "$name: no \"$want\" in:"$'\n'"$out"
    fi
  done
  got="$(sed -n 's/^check-structure: \([0-9]*\) check(s) failed$/\1/p' <<<"$out")"
  [[ "$got" == "$count" ]] || fail "$name: $got failed checks, not $count:"$'\n'"$out"
  echo "check_structure_test: $name fails as it should ($((SECONDS - start)) s)"
}

# A dev-dependency on another target: the boundary reads dev edges on every target. The new rune line is a
# hashed input too.
rune_in_core() {
  add_line crates/ccm-core/Cargo.toml "[target.'cfg(windows)'.dev-dependencies]" 'rune = { workspace = true }'
  relock
}
shared_core_in_domain() {
  add_line crates/ccm-domain/Cargo.toml '[dev-dependencies]' "$SHARED_CORE_DEP"
  relock
}
shared_core_in_ui() {
  add_line crates/ccm-ui/Cargo.toml '[dependencies]' "$SHARED_CORE_DEP"
  relock
}
query_in_ui() {
  add_line crates/ccm-ui/Cargo.toml '[dependencies]' "$QUERY_DEP"
  relock
}
domain_dep() {
  add_line crates/ccm-domain/Cargo.toml '[dependencies]' 'libc = "0.2"'
  relock
}
# Off in every default build: only a build that turns the feature on links them.
optional_rune_in_core() {
  add_line crates/ccm-core/Cargo.toml '[dependencies]' 'rune = { workspace = true, optional = true }'
  add_line crates/ccm-core/Cargo.toml '[features]' 'ui = ["dep:rune"]'
  relock
}
optional_domain_dep() {
  add_line crates/ccm-domain/Cargo.toml '[dependencies]' 'libc = { version = "0.2", optional = true }'
  relock
}
# The same package, a copy of it outside this checkout.
stray_shared_core() {
  stage_workspace "$REPO" "$TMP/stray-root"
  mv "$TMP/stray-root/crates/core" ../fork-core
  rm -rf "$TMP/stray-root"
  sed -E "s#^claude-code-manager-core = \{ path = \"[^\"]*\" \}#claude-code-manager-core = { path = \"$PWD/../fork-core\" }#" Cargo.toml >Cargo.toml.new
  mv Cargo.toml.new Cargo.toml
  grep -Fq fork-core Cargo.toml || fail "stray-shared-core: the workspace's claude-code-manager-core line moved; update the sed"
  relock
}
# Each keeps the old grep happy: a [lints] header and a `workspace = true` or `unwrap_used = "deny"` line, in another
# table. ccm-app's dotted `lints.workspace = true` still inherits.
lints_not_inherited() {
  sed 's/^workspace = true$//' crates/ccm-ui/Cargo.toml >crates/ccm-ui/Cargo.toml.new
  printf '\n[package.metadata.ccm]\nworkspace = true\n' >>crates/ccm-ui/Cargo.toml.new
  mv crates/ccm-ui/Cargo.toml.new crates/ccm-ui/Cargo.toml
  { echo 'lints.workspace = true'; sed '/^\[lints\]$/d; /^workspace = true$/d' crates/ccm-app/Cargo.toml; } >crates/ccm-app/Cargo.toml.new
  mv crates/ccm-app/Cargo.toml.new crates/ccm-app/Cargo.toml
}
workspace_lint_warn() {
  sed 's/^unwrap_used = "deny"$/unwrap_used = "warn"/' Cargo.toml >Cargo.toml.new
  printf '\n[workspace.metadata.ccm]\nunwrap_used = "deny"\n' >>Cargo.toml.new
  mv Cargo.toml.new Cargo.toml
}
lint_attr() {
  { grep -vFx -- "$LINT_ATTR" crates/ccm-ui/src/lib.rs || true; } >crates/ccm-ui/src/lib.rs.new
  mv crates/ccm-ui/src/lib.rs.new crates/ccm-ui/src/lib.rs
}
rune_debug_assertions_off() { add_line Cargo.toml '[profile.dev.package.rune]' 'debug-assertions = false'; }
# A top-level dotted key, above every table header.
dotted_debug_assertions_off() {
  { echo 'profile.test.package.rune.debug-assertions = false'; cat Cargo.toml; } >Cargo.toml.new
  mv Cargo.toml.new Cargo.toml
}
profile_edit() { add_line Cargo.toml '[profile.dev]' 'codegen-units = 1'; }
rustflags() {
  mkdir -p .cargo
  printf '[build]\nrustflags = ["-C", "debug-assertions=off"]\n' >.cargo/config.toml
}
dotted_profile_in_config() {
  mkdir -p .cargo
  printf 'profile.dev.package.rune.debug-assertions = false\n' >.cargo/config.toml
}
# Cargo reads the configs of the folder it runs in, so a crate's own applies to a run from that crate.
crate_config() {
  mkdir -p crates/ccm-app/.cargo
  printf '[build]\nrustflags = ["-C", "debug-assertions=off"]\n' >crates/ccm-app/.cargo/config.toml
}

# The case's own copy of crates/, so a root-crate mutation never edits the repo's (the base links to it).
own_crates() {
  rm ../crates
  stage_workspace "$REPO" "$PWD/../own-root"
  mv ../own-root/crates ../crates
  rm -rf ../own-root
  local manifest
  for manifest in Cargo.toml crates/*/Cargo.toml; do
    sed "s#$REPO/crates/core#$(cd .. && pwd -P)/crates/core#" "$manifest" >"$manifest.new"
    mv "$manifest.new" "$manifest"
  done
}
# The CLI's shared query crate reaching into client/: only crates/orch may.
root_reach() {
  own_crates
  add_line ../crates/query/Cargo.toml '[dependencies]' 'ccm-domain = { path = "../../client/crates/ccm-domain" }'
}
root_lints_not_inherited() {
  own_crates
  sed '/^\[lints\]$/d; /^workspace = true$/d' ../crates/query/Cargo.toml >../crates/query/Cargo.toml.new
  mv ../crates/query/Cargo.toml.new ../crates/query/Cargo.toml
}
root_workspace_lint_warn() {
  sed 's/^expect_used = "deny"$/expect_used = "warn"/' ../Cargo.toml >../Cargo.toml.new
  mv ../Cargo.toml.new ../Cargo.toml
}

# Each case only reads the shared cargo caches, so they run side by side.
cases=(
  "rune-in-core 2 rune_in_core|ccm-core depends on rune"
  "shared-core-in-domain 1 shared_core_in_domain|only ccm-core may leave client/|    ccm-domain -> claude-code-manager-core (dev,"
  "shared-core-in-ui 1 shared_core_in_ui|only ccm-core may leave client/|    ccm-ui -> claude-code-manager-core (normal,"
  "query-in-ui 1 query_in_ui|only ccm-core may leave client/|    ccm-ui -> claude-code-manager-query (normal,"
  "root-reach 1 root_reach|only claude-code-manager-orch (crates/orch) may reach into client/|    claude-code-manager-query -> ccm-domain (normal,|!claude-code-manager-orch -> ccm-core"
  "domain-dep 1 domain_dep|ccm-domain depends on more than std|    libc"
  "optional-rune-in-core 2 optional_rune_in_core|ccm-core depends on rune"
  "optional-domain-dep 1 optional_domain_dep|ccm-domain depends on more than std|    libc"
  "stray-shared-core 1 stray_shared_core|ccm-core's claude-code-manager-core must be this checkout's $REPO/crates/core|fork-core|!only ccm-core may leave client/"
  "lints-not-inherited 1 lints_not_inherited|crates/ccm-ui/Cargo.toml must inherit the workspace lints|!crates/ccm-app/Cargo.toml"
  "workspace-lint-warn 1 workspace_lint_warn|must set unwrap_used to \"deny\"|!must set expect_used"
  "root-lints-not-inherited 1 root_lints_not_inherited|crates/query/Cargo.toml must inherit the workspace lints|!client/crates/query"
  "root-workspace-lint-warn 1 root_workspace_lint_warn|Cargo.toml's [workspace.lints.clippy] must set expect_used to \"deny\"|!client/Cargo.toml's|!must set unwrap_used"
  "lint-attr 1 lint_attr|crates/ccm-ui/src/lib.rs must carry the crate-level deny"
  "rune-debug-assertions-off 2 rune_debug_assertions_off|turns off debug assertions for rune|profile.dev.package.rune.debug-assertions = false"
  "dotted-debug-assertions-off 2 dotted_debug_assertions_off|turns off debug assertions for rune|profile.test.package.rune.debug-assertions = false"
  "profile-edit 1 profile_edit|Cargo profiles, build flags and Rune features are fixed"
  "rustflags 1 rustflags|client/.cargo/config.toml sets a profile or rustflags"
  "dotted-profile-in-config 1 dotted_profile_in_config|client/.cargo/config.toml sets a profile or rustflags"
  "crate-config 1 crate_config|client/crates/ccm-app/.cargo/config.toml sets a profile or rustflags"
)
# Cap concurrent cases so parallel checkouts do not launch 20 cargo trees at once onto the utility cores.
max_jobs="${CHECK_STRUCTURE_JOBS:-4}"
pids=()
names=()
active=()
for spec in "${cases[@]}"; do
  while [[ "${#active[@]}" -ge "$max_jobs" ]]; do
    next=()
    for n in "${active[@]}"; do
      if [[ ! -e "$TMP/$n.done" ]]; then next+=("$n"); fi
    done
    active=("${next[@]+"${next[@]}"}")
    if [[ "${#active[@]}" -ge "$max_jobs" ]]; then sleep 0.05; fi
  done
  IFS='|' read -r -a wants <<<"$spec"
  read -r name count mutation <<<"${wants[0]}"
  (
    trap 'touch "$TMP/$name.done"' EXIT
    run_case "$name" "$count" "$mutation" "${wants[@]:1}"
  ) >"$TMP/$name.log" 2>&1 </dev/null &
  pids+=("$!")
  names+=("$name")
  active+=("$name")
done
failed=0
for i in "${!pids[@]}"; do
  wait "${pids[$i]}" || failed=$((failed + 1))
  cat "$TMP/${names[$i]}.log"
done
[[ "$failed" -eq 0 ]] || fail "$failed of ${#pids[@]} cases failed (above)"
echo "check_structure_test: ok"
