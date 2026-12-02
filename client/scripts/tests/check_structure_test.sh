#!/usr/bin/env bash
# client/scripts/tests/check_structure_test.sh: check-structure.sh on scratch copies of client/ (manifests, sources,
# Cargo.lock and scripts; never target/). The unmutated copy passes, and each mutation fails with its own message
# and only the checks it touches: an oversized .rs file anywhere under client/, rune reaching ccm-core, the shared
# crates/core reached past ccm-core (directly or through crates/query), an extra domain dependency, a crate root
# without the lint attribute, rune's debug assertions turned off (as a table or a dotted key), a profile edit
# against the pin, and a profile or rustflags in a cargo config (client/'s own, a dotted key, or a crate's).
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
lines() { local i; for ((i = 1; i <= $1; i++)); do echo "// line $i"; done; }
check() { "$1/client/scripts/check-structure.sh" 2>&1; }

# The scratch client sits elsewhere, so ../crates/core becomes the repo's own copy by absolute path; path
# dependencies carry no source in Cargo.lock, so the lock still matches.
base="$TMP/base"
mkdir -p "$base/client"
rsync -a --exclude /target --exclude /build "$CLIENT/" "$base/client/"
for manifest in "$base/client/Cargo.toml" "$base"/client/crates/*/Cargo.toml; do
  sed -E "s#path *= *\"(\.\./)+crates/core\"#path = \"$REPO/crates/core\"#" "$manifest" >"$manifest.new"
  mv "$manifest.new" "$manifest"
done
# The pin is re-taken from the copy, so the cases measure their own mutation whatever client/'s pin says now.
if ! out="$(check "$base")"; then
  pin="$(sed -n 's/^ *now: \([0-9a-f]\{64\}\)$/\1/p' <<<"$out")"
  [[ -n "$pin" ]] || fail "the unmutated copy fails before any mutation; fix client/ first:"$'\n'"$out"
  echo "$pin  pinned by check_structure_test.sh" >"$base/client/scripts/profiles.sha256"
  out="$(check "$base")" || fail "the unmutated copy fails for more than its profile pin; fix client/ first:"$'\n'"$out"
fi

# NAME COUNT MUTATION WANT...: a fresh copy, mutated in its client/ by MUTATION, fails exactly COUNT checks, with
# every WANT in the output and no !WANT. Each case's own directory also proves the pin hashes no absolute path.
run_case() {
  local name="$1" count="$2" mutation="$3" dir="$TMP/$1" start=$SECONDS out got want
  shift 3
  cp -R "$base" "$dir"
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

oversized() {
  mkdir -p crates/ccm-domain/tests xtask
  lines 401 >crates/ccm-domain/tests/oversized.rs
  lines 402 >xtask/outside_crates.rs
  lines 400 >crates/ccm-domain/src/at_the_cap.rs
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
  add_line crates/ccm-domain/Cargo.toml '[dependencies]' 'regex = "1"'
  relock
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

# Each case only reads the shared cargo caches, so they run side by side.
cases=(
  "oversized 1 oversized|files over 400 lines|crates/ccm-domain/tests/oversized.rs: 401 lines|xtask/outside_crates.rs: 402 lines|!at_the_cap"
  "rune-in-core 2 rune_in_core|ccm-core depends on rune"
  "shared-core-in-domain 1 shared_core_in_domain|only ccm-core may leave client/|    ccm-domain -> claude-code-manager-core (dev,"
  "shared-core-in-ui 1 shared_core_in_ui|only ccm-core may leave client/|    ccm-ui -> claude-code-manager-core (normal,"
  "query-in-ui 1 query_in_ui|only ccm-core may leave client/|    ccm-ui -> claude-code-manager-query (normal,"
  "domain-dep 1 domain_dep|ccm-domain depends on more than std|    regex"
  "lint-attr 1 lint_attr|crates/ccm-ui/src/lib.rs must carry the crate-level deny"
  "rune-debug-assertions-off 2 rune_debug_assertions_off|turns off debug assertions for rune|profile.dev.package.rune.debug-assertions = false"
  "dotted-debug-assertions-off 2 dotted_debug_assertions_off|turns off debug assertions for rune|profile.test.package.rune.debug-assertions = false"
  "profile-edit 1 profile_edit|Cargo profiles, build flags and Rune features are fixed"
  "rustflags 1 rustflags|client/.cargo/config.toml sets a profile or rustflags"
  "dotted-profile-in-config 1 dotted_profile_in_config|client/.cargo/config.toml sets a profile or rustflags"
  "crate-config 1 crate_config|client/crates/ccm-app/.cargo/config.toml sets a profile or rustflags"
)
pids=()
names=()
for spec in "${cases[@]}"; do
  IFS='|' read -r -a wants <<<"$spec"
  read -r name count mutation <<<"${wants[0]}"
  run_case "$name" "$count" "$mutation" "${wants[@]:1}" >"$TMP/$name.log" 2>&1 </dev/null &
  pids+=("$!")
  names+=("$name")
done
failed=0
for i in "${!pids[@]}"; do
  wait "${pids[$i]}" || failed=$((failed + 1))
  cat "$TMP/${names[$i]}.log"
done
[[ "$failed" -eq 0 ]] || fail "$failed of ${#pids[@]} cases failed (above)"
echo "check_structure_test: ok"
