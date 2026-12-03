#!/usr/bin/env bash
# client/scripts/check-structure.sh: the client gates a line pattern can't express. File sizes, the rune-free
# boundary of ccm-domain and ccm-core, the domain's dependency allowlist, crates/core reached only through
# ccm-core, the unwrap/expect lint wiring, Rune's headless tooling staying compiled into dev and test builds,
# and the build profiles, build flags and Rune features staying exactly as reviewed.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
MAX_LINES=400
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

failures=0
fail() {
  printf '✗ %s\n' "$1" >&2
  shift
  local line
  for line in "$@"; do printf '    %s\n' "$line" >&2; done
  failures=$((failures + 1))
}

check_sizes() {
  local over=() file lines
  while IFS= read -r file; do
    lines="$(wc -l <"$file" | tr -d ' ')"
    if [[ "$lines" -gt "$MAX_LINES" ]]; then over+=("${file#"$CLIENT"/}: $lines lines"); fi
  done < <(find "$CLIENT" \( -path "$CLIENT/target" -o -path "$CLIENT/build" \) -prune -o -name '*.rs' -type f -print | sort)
  if [[ "${#over[@]}" -gt 0 ]]; then
    fail "files over $MAX_LINES lines; split by responsibility (a submodule per state machine, view or adapter)" "${over[@]}"
  fi
}

# Normal, build and dev edges on every target: a dev-dependency on rune would put UI tests in the core's suite,
# and those belong in ccm-ui.
check_boundary() {
  local crate tree found
  for crate in $RUNE_FREE; do
    if ! tree="$(cd "$CLIENT" && cargo tree -p "$crate" -e normal,build,dev --target all --prefix none --format '{p}' --locked)"; then
      fail "cargo tree -p $crate failed (its error is above), so the rune boundary is unchecked"
      continue
    fi
    found="$(awk '$1 ~ /^rune/ { print $1 }' <<<"$tree" | sort -u)"
    if [[ -n "$found" ]]; then
      fail "$crate depends on rune; move the UI-facing code to ccm-ui, behind the Backend trait" "$(tr '\n' ' ' <<<"$found")"
    fi
  done
}

check_domain_deps() {
  local tree name extra=()
  if ! tree="$(cd "$CLIENT" && cargo tree -p ccm-domain -e normal --depth 1 --target all --prefix none --format '{p}' --locked)"; then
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

# crates/core is the store the CLI and the Tauri app share; behind ccm-core's Backend the UI never sees its types,
# so a store change touches one adapter instead of every view. Any path out of client/ (crates/query too) reaches it.
check_shared_core() {
  local metadata edges owner dep kind path others=() owned=0
  if ! metadata="$(cd "$CLIENT" && cargo metadata --format-version 1 --no-deps --locked)" ||
    ! edges="$(python3 -I "$FACTS" "$CLIENT" path-deps <<<"$metadata")"; then
    fail "reading the workspace's path dependencies failed (the error is above), so the reach into $SHARED_CORE is unchecked"
    return
  fi
  while read -r owner dep kind path; do
    [[ -n "$owner" ]] || continue
    if [[ "$owner" == "$SHARED_CORE_OWNER" && "$dep" == "$SHARED_CORE" ]]; then
      [[ "$kind" == "normal" ]] && owned=1
    else
      others+=("$owner -> $dep ($kind, $path)")
    fi
  done <<<"$edges"
  if [[ "$owned" -eq 0 ]]; then
    fail "$SHARED_CORE_OWNER must depend on $SHARED_CORE (../crates/core): it is the client's one adapter over the shared store"
  fi
  if [[ "${#others[@]}" -gt 0 ]]; then
    fail "only $SHARED_CORE_OWNER may leave client/, and only for $SHARED_CORE; reach the store through ccm-core's Backend instead" \
      "${others[@]}"
  fi
}

# Workspace lints are what clippy enforces on every target; the crate-root attribute keeps the deny in place if a
# crate drops `[lints] workspace = true`.
check_lints() {
  local manifest="$CLIENT/Cargo.toml" crate root roots
  if ! grep -Eq '^unwrap_used *= *"(deny|forbid)"' "$manifest" || ! grep -Eq '^expect_used *= *"(deny|forbid)"' "$manifest"; then
    fail "client/Cargo.toml's [workspace.lints.clippy] must set unwrap_used and expect_used to \"deny\""
  fi
  for crate in "$CLIENT"/crates/*/; do
    crate="${crate%/}"
    if ! grep -Eq '^\[lints\]' "$crate/Cargo.toml" || ! grep -Eq '^workspace *= *true' "$crate/Cargo.toml"; then
      fail "${crate#"$CLIENT"/}/Cargo.toml must inherit the workspace lints: add [lints] with workspace = true"
    fi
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
    # Absolute paths are dropped so every checkout hashes alike.
    (cd "$CLIENT" && cargo tree -e features -i "$crate" --locked --offline --prefix none) | sed "s#$CLIENT#<client>#g"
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

check_sizes
check_boundary
check_domain_deps
check_shared_core
check_lints
check_rune_tooling
check_profiles_pinned

if [[ "$failures" -gt 0 ]]; then
  echo "check-structure: $failures check(s) failed" >&2
  exit 1
fi
echo "check-structure: ok"
