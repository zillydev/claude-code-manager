#!/usr/bin/env bash
# client/scripts/check-structure.sh: the client gates a line pattern can't express. The rune-free boundary of
# ccm-domain and ccm-core and the domain's dependency allowlist (with every optional feature on), crates/core reached
# only through ccm-core and only at ../crates/core, the root workspace reaching into client/ only from crates/orch and
# only to ccm-core and ccm-domain, both workspaces' unwrap/expect lint wiring, Rune's headless tooling staying
# compiled into dev and test builds, and the build profiles, build flags and Rune features staying exactly as reviewed.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# Crates that must build without any UI toolkit, so the state machines and backends survive a Rune bump or swap.
RUNE_FREE="ccm-domain ccm-core"
LINT_ATTR='#![deny(clippy::unwrap_used, clippy::expect_used)]'
# The only normal dependencies ccm-domain may have, both pure computation: serde (the Backend DTOs are serializable)
# and regex (in-session find's regex mode). Nothing that reads, writes, spawns or awaits.
DOMAIN_DEPS="serde regex"
# The shared session store (../crates/core), and the one client crate that may name it.
SHARED_CORE="claude-code-manager-core"
SHARED_CORE_OWNER="ccm-core"
FACTS="$CLIENT/scripts/cargo_facts.py"
# The one root-workspace crate that may reach into client/ (crates/orch, the `ccm session` daemon), and the only crates
# it may reach: both Rune-free, so `cargo install --path crates/cli` never resolves Rune.
ROOT_REACH_OWNER="claude-code-manager-orch"
ROOT_REACH="ccm-core ccm-domain"

failures=0
fail() {
  printf '✗ %s\n' "$1" >&2
  shift
  local line
  for line in "$@"; do printf '    %s\n' "$line" >&2; done
  failures=$((failures + 1))
}

# Normal, build and dev edges on every target with every feature on: a dev-dependency on rune would put UI tests in
# the core's suite, and an optional one behind a feature reaches any build that turns the feature on.
check_boundary() {
  local crate tree found
  for crate in $RUNE_FREE; do
    if ! tree="$(cd "$CLIENT" && cargo tree --color never -p "$crate" -e normal,build,dev --target all --all-features --prefix none --format '{p}' --locked)"; then
      fail "cargo tree -p $crate failed (its error is above), so the rune boundary is unchecked"
      continue
    fi
    found="$(awk '$1 ~ /^rune/ { print $1 }' <<<"$tree" | sort -u)"
    if [[ -n "$found" ]]; then
      fail "$crate depends on rune; move the UI-facing code to ccm-ui, which drives RealBackend" "$(tr '\n' ' ' <<<"$found")"
    fi
  done
}

check_domain_deps() {
  local tree name extra=()
  if ! tree="$(cd "$CLIENT" && cargo tree --color never -p ccm-domain -e normal --depth 1 --target all --all-features --prefix none --format '{p}' --locked)"; then
    fail "cargo tree -p ccm-domain failed (its error is above), so the domain's dependencies are unchecked"
    return
  fi
  while read -r name _; do
    [[ -z "$name" || "$name" == "ccm-domain" ]] && continue
    if [[ " $DOMAIN_DEPS " != *" $name "* ]]; then extra+=("$name"); fi
  done <<<"$tree"
  if [[ "${#extra[@]}" -gt 0 ]]; then
    fail "ccm-domain depends on more than std${DOMAIN_DEPS:+ and $DOMAIN_DEPS}; keep domain pure: do the I/O in ccm-core and pass DTOs" \
      "${extra[@]}"
  fi
}

# crates/core is the store the CLI and the app share; behind ccm-core's Backend the UI never sees its types, so a
# store change touches one adapter instead of every view. Any path out of client/ (crates/query too) reaches it, and
# ccm-core's edge must be this checkout's own crates/core (by canonical path), not a copy elsewhere.
check_shared_core() {
  local metadata edges owner dep kind path others=() strays=() owned=0 home
  home="$(cd "$CLIENT/../crates/core" 2>/dev/null && pwd -P || true)"
  metadata="$(cd "$CLIENT" && cargo metadata --color never --format-version 1 --no-deps --locked)" &&
    edges="$(python3 -I "$FACTS" "$CLIENT" path-deps <<<"$metadata")" || {
    fail "reading the workspace's path dependencies failed (the error is above), so the reach into $SHARED_CORE is unchecked"
    return
  }
  while read -r owner dep kind path; do
    [[ -n "$owner" ]] || continue
    if [[ "$owner" == "$SHARED_CORE_OWNER" && "$dep" == "$SHARED_CORE" ]]; then
      if [[ -z "$home" || "$path" != "$home" ]]; then
        strays+=("$kind: $path")
      elif [[ "$kind" == "normal" ]]; then
        owned=1
      fi
    else
      others+=("$owner -> $dep ($kind, $path)")
    fi
  done <<<"$edges"
  if [[ "${#strays[@]}" -gt 0 ]]; then
    fail "$SHARED_CORE_OWNER's $SHARED_CORE must be this checkout's ${home:-../crates/core (missing)}, the store the CLI shares" \
      "${strays[@]}"
  elif [[ "$owned" -eq 0 ]]; then
    fail "$SHARED_CORE_OWNER must depend on $SHARED_CORE (../crates/core): it is the client's one adapter over the shared store"
  fi
  if [[ "${#others[@]}" -gt 0 ]]; then
    fail "only $SHARED_CORE_OWNER may leave client/, and only for $SHARED_CORE; reach the store through ccm-core's Backend instead" \
      "${others[@]}"
  fi
}

# The root workspace (crates/) builds the `ccm` CLI from its own lockfile: an edge into client/ from anywhere but
# crates/orch, or to anything but ccm-core and ccm-domain (by a normal dependency on this checkout's own copy), would
# put the app's UI crates, or a second path to the live drivers, in the CLI.
check_root_edges() {
  local root metadata edges owner dep kind path strays=()
  root="$(cd "$CLIENT/.." && pwd -P)"
  if [[ ! -f "$root/Cargo.toml" ]]; then
    fail "no root workspace at $root/Cargo.toml, so its reach into client/ is unchecked"
    return
  fi
  metadata="$(cd "$root" && cargo metadata --color never --format-version 1 --no-deps --locked)" &&
    edges="$(python3 -I "$FACTS" "$CLIENT" root-edges <<<"$metadata")" || {
    fail "reading the root workspace's path dependencies failed (the error is above), so its reach into client/ is unchecked"
    return
  }
  while read -r owner dep kind path; do
    [[ -n "$owner" ]] || continue
    if [[ "$owner" == "$ROOT_REACH_OWNER" && " $ROOT_REACH " == *" $dep "* && "$kind" == "normal" && "$path" == "$CLIENT/crates/$dep" ]]; then
      continue
    fi
    strays+=("$owner -> $dep ($kind, $path)")
  done <<<"$edges"
  if [[ "${#strays[@]}" -gt 0 ]]; then
    fail "only $ROOT_REACH_OWNER (crates/orch) may reach into client/, and only $ROOT_REACH by a normal dependency; go through crates/orch" \
      "${strays[@]}"
  fi
}

# Workspace lints are what clippy enforces on every target, in client/ and the root workspace alike; client/'s
# crate-root attribute also keeps the deny in place if a crate drops `[lints] workspace = true`.
# Both read as TOML, so a dotted key counts and a `workspace = true` in another table does not.
check_lints() {
  local ws prefix facts kind what crate root roots
  for ws in "$CLIENT" "$(cd "$CLIENT/.." && pwd -P)"; do
    prefix=""
    [[ "$ws" == "$CLIENT" ]] && prefix="client/"
    if ! facts="$(python3 -I "$FACTS" "$ws" lints)"; then
      fail "reading ${prefix}Cargo.toml's lints failed (the error is above), so the unwrap/expect wiring is unchecked"
      facts=""
    fi
    while read -r kind what; do
      case "$kind" in
        workspace) fail "${prefix}Cargo.toml's [workspace.lints.clippy] must set $what to \"deny\"" ;;
        crate) fail "$prefix$what must inherit the workspace lints: add [lints] with workspace = true" ;;
      esac
    done <<<"$facts"
  done
  for crate in "$CLIENT"/crates/*/; do
    crate="${crate%/}"
    roots=0
    for root in "$crate/src/lib.rs" "$crate/src/main.rs"; do
      [[ -f "$root" ]] || continue
      roots=$((roots + 1))
      if ! grep -Fqx "$LINT_ATTR" "$root"; then
        fail "${root#"$CLIENT"/} must carry the crate-level deny on its own line" "$LINT_ATTR"
      fi
    done
    if [[ "$roots" -eq 0 ]]; then fail "${crate#"$CLIENT"/} has neither src/lib.rs nor src/main.rs"; fi
  done
}

# Rune parses `--snap`/`--tree`/`--script` only with debug assertions or its `tooling` feature (rune
# tooling/args.rs:108-110); without both, every headless test run of ccm-app opens a real window.
check_rune_tooling() {
  local offending
  if ! offending="$(python3 -I "$FACTS" "$CLIENT" rune-tooling)"; then
    fail "reading client/Cargo.toml failed (the error is above), so rune's debug assertions are unchecked"
  elif [[ -n "$offending" ]]; then
    fail "client/Cargo.toml turns off debug assertions for rune in dev/test builds without rune's \"tooling\" feature, so headless tests open windows; drop the setting or enable the feature" \
      "$offending"
  fi
}

# What decides whether a test build keeps Rune's headless tooling: the parsed profiles, every rune, rune-kit and
# rune-notify dependency and the features cargo resolves for them (a new dependency can turn one on).
profile_inputs() {
  python3 -I "$FACTS" "$CLIENT" profile-inputs
  local crate
  for crate in rune rune-kit rune-notify; do
    # Absolute paths and color (CI sets CARGO_TERM_COLOR=always) are dropped so every checkout and run hashes alike.
    (cd "$CLIENT" && cargo tree --color never -e features -i "$crate" --locked --offline --prefix none) | sed "s#$CLIENT#<client>#g"
  done
}

check_profiles_pinned() {
  local pinned="${PROFILES_SHA256_FILE:-$CLIENT/scripts/profiles.sha256}" inputs actual expected configs config
  local message="Cargo profiles, build flags and Rune features are fixed for headless safety: revert the edit, or get the user's sign-off and update profiles.sha256 in the same commit"
  if ! inputs="$(profile_inputs)"; then
    fail "reading the profiles and Rune's resolved features failed (the error is above), so they are unchecked"
    return
  fi
  actual="$(shasum -a 256 <<<"$inputs" | awk '{ print $1 }')"
  expected="$(awk 'NR == 1 { print $1 }' "$pinned" 2>/dev/null || true)"
  if [[ "$actual" != "$expected" ]]; then
    fail "$message" "${pinned#"$CLIENT"/}: ${expected:-missing}" "now: $actual"
  fi
  if ! configs="$(python3 -I "$FACTS" "$CLIENT" configs)"; then
    fail "reading the cargo configs failed (the error is above), so build flags are unchecked"
  elif [[ -n "$configs" ]]; then
    local lines=()
    while IFS= read -r config; do lines+=("$config"); done <<<"$configs"
    fail "$message" "${lines[@]}"
  fi
}

check_boundary
check_domain_deps
check_shared_core
check_root_edges
check_lints
check_rune_tooling
check_profiles_pinned

if [[ "$failures" -gt 0 ]]; then
  echo "check-structure: $failures check(s) failed" >&2
  exit 1
fi
echo "check-structure: ok"
