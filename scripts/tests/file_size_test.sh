#!/usr/bin/env bash
# No .rs, .ts or .tsx file under crates/ grows past 600 prod lines unless grandfathered below, and those only shrink.
# Runs the check on the real tree, then on scratch dirs to prove each violation fails.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TMPS=()
CAP=600

cleanup() {
  local d
  for d in "${TMPS[@]+"${TMPS[@]}"}"; do rm -rf "$d"; done
}

# T is the running subtest, so a failure inside a shared helper still names the test that broke.
fail() { printf 'FAIL %s: %s\n' "${T-?}" "$*" >&2; exit 1; }

# "<prod line count> <path from the repo root>": each ceiling is the file's exact prod length, lowered whenever it
# shrinks and dropped once it is ≤600, so a grandfathered file can never regrow.
GRANDFATHERED='1208 crates/core/src/session/render.rs
1123 crates/app/src/chat/host.rs
954 crates/core/src/session/reader/view.rs
767 crates/app/src/chat/protocol.rs
758 crates/core/src/store/agy/mod.rs
665 crates/core/src/session/reader/mod.rs'

# Prod lines: a .rs file's lines before the #[cfg(test)] module that starts its tests, all lines of anything else. A
# #[cfg(test)] on any other item (a helper fn, a use) counts with it. awk counts a last line with no trailing newline.
prod_lines_of() {
  case "$1" in
    *.rs) awk '
      function opens_module(s) { return s ~ /^[[:space:]]*(pub(\([a-z]+\))? )?mod [a-z_0-9]+[[:space:]]*[;{]/ }
      held && /^[[:space:]]*#\[/ { held++; next }
      held { if (opens_module($0)) { held = 0; exit } n += held; held = 0 }
      index($0, "#[cfg(test)]") { if (opens_module(substr($0, index($0, "#[cfg(test)]") + 12))) exit; held = 1; next }
      { n++ }
      END { print n + held }' "$1" ;;
    *) awk 'END { print NR }' "$1" ;;
  esac
}

# Whether <dir>/tests.rs is the test module of its parent (<dir>/mod.rs, lib.rs, main.rs or <dir>.rs): declared
# `mod tests;` under #[cfg(test)]. Declared any other way it is built into the crate, and counts.
is_test_module() {
  local dir parent
  dir="$(dirname "$1")"
  for parent in "$dir/mod.rs" "$dir/lib.rs" "$dir/main.rs" "$dir.rs"; do
    if [[ -f "$parent" ]] && awk '
      /^[[:space:]]*#\[cfg\(test\)\][[:space:]]*mod tests;/ { found = 1 }
      /^[[:space:]]*mod tests;/ && prev ~ /^[[:space:]]*#\[cfg\(test\)\][[:space:]]*$/ { found = 1 }
      { prev = $0 }
      END { exit !found }' "$parent"; then
      return 0
    fi
  done
  return 1
}

# ceiling_of <rel> <grandfather list>: the ceiling listed for <rel> (the path may contain spaces), empty if none.
ceiling_of() {
  local want="$1" ceil path
  while read -r ceil path; do
    if [[ "$path" == "$want" ]]; then echo "$ceil"; return 0; fi
  done <<<"$2"
}

# check_sizes <root> [<grandfather list>]: checks <root>/crates, prints each violation and returns 1 if there is any.
check_sizes() {
  local root="$1" allow="${2-$GRANDFATHERED}" bad=0 files f rel n ceil path
  if [[ ! -d "$root/crates" ]]; then echo "$root/crates: no such directory" >&2; return 1; fi
  # find, not git ls-files, so a new file counts before it is staged; the prunes skip installs, build output and
  # integration-test dirs, and *.test.* skips the frontend's colocated tests.
  files="$(cd "$root" && find crates \( -name node_modules -o -name target -o -name dist -o -name tests \) -prune -o \
    -type f \( -name '*.rs' -o -name '*.ts' -o -name '*.tsx' \) -not -name '*.test.*' -print | LC_ALL=C sort)" ||
    { echo "$root/crates: find failed, so some files went unchecked" >&2; return 1; }
  while IFS= read -r rel; do
    if [[ -z "$rel" ]]; then continue; fi
    f="$root/$rel"
    if [[ "$rel" == */tests.rs ]] && is_test_module "$f"; then continue; fi
    n="$(prod_lines_of "$f")"
    if [[ "$n" -le "$CAP" ]]; then continue; fi
    ceil="$(ceiling_of "$rel" "$allow")"
    if [[ -z "$ceil" ]]; then
      echo "$rel: $n prod lines; split it into cohesive modules of ≤$CAP prod lines" >&2
      bad=1
    elif [[ "$n" -gt "$ceil" ]]; then
      echo "$rel: grew to $n prod lines past its frozen $ceil; grandfathered files only shrink, so move code out into its own module" >&2
      bad=1
    elif [[ "$n" -lt "$ceil" ]]; then
      echo "$rel: shrank to $n prod lines; lower its ceiling to $n in GRANDFATHERED in scripts/tests/file_size_test.sh" >&2
      bad=1
    fi
  done <<<"$files"
  while read -r ceil path; do
    if [[ -z "$path" ]]; then continue; fi
    if [[ ! -f "$root/$path" || "$(prod_lines_of "$root/$path")" -le "$CAP" ]]; then
      echo "$path: gone or ≤$CAP prod lines; drop it from GRANDFATHERED in scripts/tests/file_size_test.sh" >&2
      bad=1
    fi
  done <<<"$allow"
  while IFS= read -r path; do
    if [[ -z "$path" ]]; then continue; fi
    echo "$path: duplicate GRANDFATHERED entry; keep one line per file" >&2
    bad=1
  done <<<"$(printf '%s\n' "$allow" | sed -n 's/^[0-9][0-9]*[[:space:]][[:space:]]*//p' | LC_ALL=C sort | uniq -d)"
  return "$bad"
}

# Writes a file of <n> lines at <path>, creating its directory.
lines() {
  mkdir -p "$(dirname "$2")"
  seq "$1" >"$2"
}

# Writes a .rs file of <n> prod lines followed by a test module of <m> lines.
rust_with_tests() {
  mkdir -p "$(dirname "$3")"
  { seq "$1"; echo '#[cfg(test)]'; echo 'mod tests {'; seq "$2"; echo '}'; } >"$3"
}

scratch() {
  D="$(mktemp -d)"
  TMPS+=("$D")
}

# expect_violation <what the message names> <root> [<grandfather list>]
expect_violation() {
  local want="$1" rc=0 out
  shift
  out="$(check_sizes "$@" 2>&1)" || rc=$?
  [[ "$rc" == 1 ]] || fail "passed, want a violation naming '$want'"
  [[ "$out" == *"$want"* ]] || fail "message lacks '$want': $out"
}

the_real_tree_passes() {
  local out
  out="$(check_sizes "$ROOT" 2>&1)" || fail "crates/: $out"
  echo "ok the_real_tree_passes"
}

a_600_line_ts_passes_and_601_fails() {
  scratch
  lines 600 "$D/crates/app/frontend/src/lib/big.ts"
  lines 600 "$D/crates/app/frontend/src/components/Big.tsx"
  check_sizes "$D" '' || fail "600-line .ts and .tsx files failed"
  lines 601 "$D/crates/app/frontend/src/lib/big.ts"
  expect_violation "big.ts: 601 prod lines; split it into cohesive modules of ≤600 prod lines" "$D" ''
  scratch
  lines 601 "$D/crates/app/frontend/src/components/Big.tsx"
  expect_violation "Big.tsx: 601 prod lines" "$D" ''
  echo "ok a_600_line_ts_passes_and_601_fails"
}

rust_counts_only_lines_before_cfg_test() {
  scratch
  rust_with_tests 600 2000 "$D/crates/core/src/big.rs"
  check_sizes "$D" '' || fail "a .rs file with 600 prod lines and a big test module failed"
  rust_with_tests 601 2000 "$D/crates/core/src/big.rs"
  expect_violation "big.rs: 601 prod lines" "$D" ''
  scratch
  lines 601 "$D/crates/core/src/no_tests.rs"
  expect_violation "no_tests.rs: 601 prod lines" "$D" ''
  echo "ok rust_counts_only_lines_before_cfg_test"
}

tests_installs_and_build_output_are_ignored() {
  scratch
  lines 900 "$D/crates/app/frontend/src/components/Big.test.tsx"
  lines 900 "$D/crates/app/frontend/src/lib/big.test.ts"
  lines 900 "$D/crates/core/tests/big.rs"
  lines 900 "$D/crates/core/src/fixtures/tests/deep.rs"
  lines 900 "$D/crates/core/src/store/cache/tests.rs"
  printf 'fn f() {}\n#[cfg(test)]\nmod tests;\n' >"$D/crates/core/src/store/cache/mod.rs"
  lines 900 "$D/crates/core/src/store/flat/tests.rs"
  printf '#[cfg(test)] mod tests;\n' >"$D/crates/core/src/store/flat.rs"
  lines 900 "$D/crates/app/frontend/node_modules/pkg/index.ts"
  lines 900 "$D/crates/app/frontend/dist/assets/index.ts"
  lines 900 "$D/crates/target/debug/build/out.rs"
  lines 900 "$D/crates/app/frontend/src/data.json"
  check_sizes "$D" '' || fail "an ignored file failed the check"
  echo "ok tests_installs_and_build_output_are_ignored"
}

a_tests_rs_its_parent_builds_into_the_crate_counts() {
  local decl
  for decl in 'pub mod tests;' 'mod tests;' '#[cfg(any(test, feature = "x"))]\nmod tests;'; do
    scratch
    lines 601 "$D/crates/core/src/store/cache/tests.rs"
    printf "$decl\n" >"$D/crates/core/src/store/cache/mod.rs"
    expect_violation "cache/tests.rs: 601 prod lines" "$D" ''
  done
  scratch
  lines 601 "$D/crates/core/src/orphan/tests.rs"
  expect_violation "orphan/tests.rs: 601 prod lines" "$D" ''
  echo "ok a_tests_rs_its_parent_builds_into_the_crate_counts"
}

a_cfg_test_item_mid_file_counts_as_prod() {
  scratch
  mkdir -p "$D/crates/core/src"
  { seq 300; echo '    #[cfg(test)]'; echo '    helper();'; seq 298; echo '#[cfg(test)]'; echo '#[allow(dead_code)]'
    echo 'pub(crate) mod testkit {'; seq 900; echo '}'; } >"$D/crates/core/src/mid.rs"
  check_sizes "$D" '' || fail "600 prod lines around a mid-file #[cfg(test)] failed"
  { seq 300; echo '#[cfg(test)]'; echo 'use helper;'; seq 300; echo '#[cfg(test)] mod tests {'; seq 900; echo '}'; } \
    >"$D/crates/core/src/mid.rs"
  expect_violation "mid.rs: 602 prod lines" "$D" ''
  echo "ok a_cfg_test_item_mid_file_counts_as_prod"
}

a_last_line_with_no_newline_counts() {
  scratch
  mkdir -p "$D/crates/app/frontend/src"
  { seq 600; printf 'tail'; } >"$D/crates/app/frontend/src/no-newline.ts"
  expect_violation "601 prod lines" "$D" ''
  echo "ok a_last_line_with_no_newline_counts"
}

a_grandfathered_ceiling_ratchets_down() {
  scratch
  rust_with_tests 700 50 "$D/crates/core/src/old file.rs"
  check_sizes "$D" '700 crates/core/src/old file.rs' || fail "a grandfathered file at its ceiling failed"
  rust_with_tests 701 50 "$D/crates/core/src/old file.rs"
  expect_violation "grandfathered files only shrink" "$D" '700 crates/core/src/old file.rs'
  rust_with_tests 680 50 "$D/crates/core/src/old file.rs"
  expect_violation "lower its ceiling to 680 in GRANDFATHERED" "$D" '700 crates/core/src/old file.rs'
  echo "ok a_grandfathered_ceiling_ratchets_down"
}

a_duplicate_grandfather_entry_fails() {
  scratch
  lines 700 "$D/crates/core/src/old.rs"
  expect_violation "duplicate GRANDFATHERED entry" "$D" '700 crates/core/src/old.rs
700 crates/core/src/old.rs'
  lines 900 "$D/crates/core/src/old.rs"
  expect_violation "past its frozen 700" "$D" '700 crates/core/src/old.rs
900 crates/core/src/old.rs'
  echo "ok a_duplicate_grandfather_entry_fails"
}

a_stale_grandfather_entry_fails() {
  scratch
  mkdir -p "$D/crates"
  expect_violation "drop it from GRANDFATHERED" "$D" '700 crates/core/src/gone.rs'
  rust_with_tests 600 500 "$D/crates/core/src/trimmed.rs"
  expect_violation "drop it from GRANDFATHERED" "$D" '700 crates/core/src/trimmed.rs'
  echo "ok a_stale_grandfather_entry_fails"
}

an_unreadable_subdir_fails() {
  scratch
  lines 700 "$D/crates/locked/big.rs"
  chmod 000 "$D/crates/locked"
  local rc=0 out
  out="$(check_sizes "$D" '' 2>&1)" || rc=$?
  chmod 755 "$D/crates/locked"
  [[ "$rc" == 1 && "$out" == *"find failed"* ]] || fail "rc=$rc, want a find failure: $out"
  echo "ok an_unreadable_subdir_fails"
}

for t in the_real_tree_passes a_600_line_ts_passes_and_601_fails rust_counts_only_lines_before_cfg_test \
  tests_installs_and_build_output_are_ignored a_tests_rs_its_parent_builds_into_the_crate_counts \
  a_cfg_test_item_mid_file_counts_as_prod a_last_line_with_no_newline_counts a_grandfathered_ceiling_ratchets_down \
  a_duplicate_grandfather_entry_fails a_stale_grandfather_entry_fails an_unreadable_subdir_fails; do
  (T="$t"; trap 'rc=$?; cleanup; exit $rc' EXIT; "$t")
done
echo "all ok"
