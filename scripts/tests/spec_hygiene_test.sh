#!/usr/bin/env bash
# docs/specs/ stays lean: no file over 150 lines unless grandfathered below, and no *-notes.md or *.patch.
# Runs the check on the real tree, then on scratch dirs to prove each violation fails.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TMPS=()
CAP=150

cleanup() {
  local d
  for d in "${TMPS[@]+"${TMPS[@]}"}"; do rm -rf "$d"; done
}

# T is the running subtest, so a failure inside a shared helper still names the test that broke.
fail() { printf 'FAIL %s: %s\n' "${T-?}" "$*" >&2; exit 1; }

# "<line count> <path under docs/specs>": each ceiling is the file's exact length, lowered whenever it shrinks and
# dropped once it is ≤150, so a grandfathered spec can never regrow.
GRANDFATHERED='239 2026-05-23-claude-code-manager-tui-design.md
203 2026-05-30-session-editor-design.md
204 2026-06-05-in-session-find-design.md
171 2026-06-06-pre-compaction-history-design.md
163 2026-06-17-compaction-lineage-design.md
171 2026-06-21-loading-indicators-design.md
161 2026-06-22-terminal-corruption-guard-design.md
187 2026-06-28-ui-customization-design.md
249 2026-11-10-appearance-modes-design.md
251 2026-11-11-fork-ticks-brief.md
746 2026-11-15-fork-ticks-design.md
211 2026-11-16-session-status-machine-design.md
177 2026-11-22-session-reader-design.md
490 2026-11-24-agy-cli-support-design.md
307 2026-11-24-cross-session-queries-design.md
170 2026-11-24-cross-session-workflows-drafts/sessions-retro.js
317 2026-11-25-agy-cross-session-design.md'

lines_of() { awk 'END { print NR }' "$1"; }

# ceiling_of <rel> <grandfather list>: the ceiling listed for <rel> (the path may contain spaces), empty if none.
ceiling_of() {
  local want="$1" ceil path
  while read -r ceil path; do
    if [[ "$path" == "$want" ]]; then echo "$ceil"; return 0; fi
  done <<<"$2"
}

# check_specs <dir> [<grandfather list>]: prints each violation and returns 1 if there is any.
check_specs() {
  local dir="$1" allow="${2-$GRANDFATHERED}" bad=0 files f rel n ceil path
  if [[ ! -d "$dir" ]]; then echo "$dir: no such directory" >&2; return 1; fi
  # Symlinks count too, so a link cannot smuggle in a notes file, a patch dir or an oversized target.
  files="$(find "$dir" \( -type f -o -type l \) -not -name .DS_Store | LC_ALL=C sort)" ||
    { echo "$dir: find failed, so some specs went unchecked" >&2; return 1; }
  # The cap covers every file, not only *.md: a drafts/ script dump is spec bloat just like prose.
  while IFS= read -r f; do
    if [[ -z "$f" ]]; then continue; fi
    rel="${f#"$dir"/}"
    if [[ -L "$f" ]]; then
      echo "$rel: is a symlink; docs/specs/ holds plain files, so commit the spec itself" >&2
      bad=1
      continue
    fi
    case "$rel" in
      *-notes.md) echo "$rel: keep research notes in chat, not in docs/specs/; fold what must last into the spec" >&2; bad=1 ;;
      *.patch) echo "$rel: patches belong in commits on a branch, not in docs/specs/" >&2; bad=1 ;;
    esac
    n="$(lines_of "$f")"
    if [[ "$n" -le "$CAP" ]]; then continue; fi
    ceil="$(ceiling_of "$rel" "$allow")"
    if [[ -z "$ceil" ]]; then
      echo "$rel: $n lines; split it or cut to ≤$CAP lines: Problem, Non-goals, State/Invariants, Verification" >&2
      bad=1
    elif [[ "$n" -gt "$ceil" ]]; then
      echo "$rel: grew to $n lines past its frozen $ceil; grandfathered specs only shrink, so cut it back" >&2
      bad=1
    elif [[ "$n" -lt "$ceil" ]]; then
      echo "$rel: shrank to $n lines; lower its ceiling to $n in GRANDFATHERED in scripts/tests/spec_hygiene_test.sh" >&2
      bad=1
    fi
  done <<<"$files"
  while read -r ceil path; do
    if [[ -z "$path" ]]; then continue; fi
    if [[ ! -f "$dir/$path" || "$(lines_of "$dir/$path")" -le "$CAP" ]]; then
      echo "$path: gone or ≤$CAP lines; drop it from GRANDFATHERED in scripts/tests/spec_hygiene_test.sh" >&2
      bad=1
    fi
  done <<<"$allow"
  while IFS= read -r path; do
    if [[ -z "$path" ]]; then continue; fi
    echo "$path: duplicate GRANDFATHERED entry; keep one line per spec" >&2
    bad=1
  done <<<"$(printf '%s\n' "$allow" | sed -n 's/^[0-9][0-9]*[[:space:]][[:space:]]*//p' | LC_ALL=C sort | uniq -d)"
  return "$bad"
}

# Writes a file of <n> lines at <path>, creating its directory.
lines() {
  mkdir -p "$(dirname "$2")"
  seq "$1" >"$2"
}

scratch() {
  D="$(mktemp -d)"
  TMPS+=("$D")
}

# expect_violation <what the message names> <dir> [<grandfather list>]
expect_violation() {
  local want="$1" rc=0 out
  shift
  out="$(check_specs "$@" 2>&1)" || rc=$?
  [[ "$rc" == 1 ]] || fail "passed, want a violation naming '$want'"
  [[ "$out" == *"$want"* ]] || fail "message lacks '$want': $out"
}

the_real_specs_pass() {
  local out
  out="$(check_specs "$ROOT/docs/specs" 2>&1)" || fail "docs/specs/: $out"
  echo "ok the_real_specs_pass"
}

a_150_line_spec_passes_and_151_fails() {
  scratch
  lines 150 "$D/2026-12-01-small-design.md"
  check_specs "$D" '' || fail "a 150-line spec failed"
  lines 151 "$D/2026-12-01-small-design.md"
  expect_violation "split it or cut to ≤150 lines" "$D" ''
  echo "ok a_150_line_spec_passes_and_151_fails"
}

a_last_line_with_no_newline_counts() {
  scratch
  { seq 150; printf 'tail'; } >"$D/no-newline-design.md"
  expect_violation "151 lines" "$D" ''
  echo "ok a_last_line_with_no_newline_counts"
}

notes_and_patches_fail_at_any_depth() {
  scratch
  lines 3 "$D/2026-12-01-thing-notes.md"
  expect_violation "keep research notes in chat" "$D" ''
  scratch
  lines 3 "$D/drafts/fix.patch"
  expect_violation "patches belong in commits" "$D" ''
  echo "ok notes_and_patches_fail_at_any_depth"
}

a_grandfathered_ceiling_ratchets_down() {
  scratch
  lines 200 "$D/old design.md"
  check_specs "$D" '200 old design.md' || fail "a grandfathered spec at its ceiling failed"
  lines 201 "$D/old design.md"
  expect_violation "past its frozen 200" "$D" '200 old design.md'
  lines 180 "$D/old design.md"
  expect_violation "lower its ceiling to 180" "$D" '200 old design.md'
  echo "ok a_grandfathered_ceiling_ratchets_down"
}

a_duplicate_grandfather_entry_fails() {
  scratch
  lines 200 "$D/old-design.md"
  expect_violation "duplicate GRANDFATHERED entry" "$D" '200 old-design.md
200 old-design.md'
  lines 900 "$D/old-design.md"
  expect_violation "past its frozen 200" "$D" '200 old-design.md
900 old-design.md'
  echo "ok a_duplicate_grandfather_entry_fails"
}

symlinks_fail_whatever_they_point_at() {
  scratch
  lines 300 "$D.target"
  TMPS+=("$D.target")
  ln -s "$D.target" "$D/linked-design.md"
  expect_violation "linked-design.md: is a symlink" "$D" ''
  scratch
  lines 3 "$D.dir/a.patch"
  TMPS+=("$D.dir")
  ln -s "$D.dir" "$D/drafts"
  expect_violation "drafts: is a symlink" "$D" ''
  echo "ok symlinks_fail_whatever_they_point_at"
}

an_unreadable_subdir_fails() {
  scratch
  lines 200 "$D/locked/big-design.md"
  chmod 000 "$D/locked"
  local rc=0 out
  out="$(check_specs "$D" '' 2>&1)" || rc=$?
  chmod 755 "$D/locked"
  [[ "$rc" == 1 && "$out" == *"find failed"* ]] || fail "rc=$rc, want a find failure: $out"
  echo "ok an_unreadable_subdir_fails"
}

a_stale_grandfather_entry_fails() {
  scratch
  expect_violation "drop it from GRANDFATHERED" "$D" '200 gone-design.md'
  lines 150 "$D/trimmed-design.md"
  expect_violation "drop it from GRANDFATHERED" "$D" '200 trimmed-design.md'
  echo "ok a_stale_grandfather_entry_fails"
}

for t in the_real_specs_pass a_150_line_spec_passes_and_151_fails a_last_line_with_no_newline_counts \
  notes_and_patches_fail_at_any_depth a_grandfathered_ceiling_ratchets_down a_duplicate_grandfather_entry_fails \
  symlinks_fail_whatever_they_point_at an_unreadable_subdir_fails a_stale_grandfather_entry_fails; do
  (T="$t"; trap 'rc=$?; cleanup; exit $rc' EXIT; "$t")
done
echo "all ok"
