#!/usr/bin/env bash
# client/scripts/pyramid.sh --budget S (--l4-budget L | --offline): times the Rust client's test pyramid. L1, L2
# offline and in-process L3 run in one sampled cargo run, the binary's L3 through app-tests.sh, L4 through
# live-tests.sh (real model turns; --offline skips it). Each layer is its targets' summed cargo `finished in`, L4 the
# largest one; the exit is 1 when a step failed, a target has no layer, or the total is at least S.
# --parse-only INPROC_LOG APP_LOG [L4_LOG] reports on logs from earlier runs instead; each named log must exist.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"

usage() {
  echo "usage: pyramid.sh --budget S (--l4-budget L | --offline)" >&2
  echo "       pyramid.sh --budget S --parse-only INPROC_LOG APP_LOG [L4_LOG]" >&2
  exit 2
}

budget="" l4_budget="" offline="" parse_only=""
while [[ "$#" -gt 0 ]]; do
  case "$1" in
    --budget) [[ -n "${2:-}" ]] || usage; budget="$2"; shift 2 ;;
    --l4-budget) [[ -n "${2:-}" ]] || usage; l4_budget="$2"; shift 2 ;;
    --offline) offline=1; shift ;;
    --parse-only) parse_only=1; shift; break ;;
    *) usage ;;
  esac
done
[[ "$budget" =~ ^[0-9]+(\.[0-9]+)?$ ]] || usage
if [[ -n "$parse_only" ]]; then
  [[ "$#" -ge 2 && "$#" -le 3 ]] || usage
  for log in "$@"; do
    [[ -f "$log" ]] || { echo "pyramid.sh: no log $log" >&2; exit 2; }
  done
elif [[ -z "$offline" ]]; then
  [[ "$l4_budget" =~ ^[0-9]+(\.[0-9]+)?$ ]] || usage
fi

# LOG: "L1 L2 L3" seconds of a `cargo test --workspace` log, each `test result:` line counted for the test target its
# last `Running (…/deps/<target>-<hash>)` or `Doc-tests <crate>` names. A target with no layer fails, so a new one is
# never left out of the budget.
layer_sums() {
  awk '
    /^ *Running .*\)$/ { t = $0; sub(/\)$/, "", t); sub(/.*\//, "", t); sub(/-[0-9a-f]+$/, "", t); next }
    /^ *Doc-tests / { t = $2; next }
    /^test result: .*finished in [0-9.]+s$/ {
      s = $0; sub(/.*finished in /, "", s); sub(/s$/, "", s)
      if (t == "ccm_domain") l1 += s
      else if (t == "ccm_core" || t == "offline" || t == "integration") l2 += s
      else if (t == "ccm_ui" || t == "l3" || t == "perf") l3 += s
      else { printf "pyramid: test target \"%s\" has no layer; map it in client/scripts/pyramid.sh: %s\n", t, $0 > "/dev/stderr"; bad = 1 }
    }
    END { if (bad) exit 1; printf "%.2f %.2f %.2f\n", l1, l2, l3 }' "$1"
}

# LOG sum|max: the sum or the largest of the log's `finished in` seconds; "none" when it has no such line.
finished() {
  awk -v how="$2" '
    /^test result: .*finished in [0-9.]+s$/ {
      s = $0; sub(/.*finished in /, "", s); sub(/s$/, "", s); s += 0
      n++; sum += s; if (s > max) max = s
    }
    END { if (!n) print "none"; else printf "%.2f\n", (how == "max" ? max : sum) }' "$1"
}

failed=() no_layer=""
# INPROC_LOG APP_LOG L4_LOG WALL: prints each layer, the total and every sampler line; fails when a step failed, a log
# has no layer for a target, or the total is at least the budget. A missing log is a step that did not run.
report() {
  local inproc="$1" app="$2" live="$3" wall="$4" l1=0.00 l2=0.00 l3in=0.00 l3bin=0.00 l4="not run" l4n=0 l3 sums total
  if [[ -f "$inproc" ]]; then
    if sums="$(layer_sums "$inproc")"; then
      read -r l1 l2 l3in <<<"$sums"
    elif [[ -z "$no_layer" ]]; then
      failed+=("a test target has no layer")
    fi
  fi
  if [[ -f "$app" ]]; then
    l3bin="$(finished "$app" sum)"
    [[ "$l3bin" != none ]] || { l3bin=0.00; failed+=("app-tests.sh printed no finished in"); }
  fi
  if [[ -n "$offline" ]]; then
    l4=skipped
  elif [[ -f "$live" ]]; then
    l4="$(finished "$live" max)"
    if [[ "$l4" == none ]]; then
      failed+=("live-tests.sh printed no finished in")
    else
      l4n="$l4"
      l4="${l4}s"
    fi
  fi
  read -r l3 total <<<"$(awk -v a="$l1" -v b="$l2" -v c="$l3in" -v d="$l3bin" -v e="$l4n" \
    'BEGIN { printf "%.2f %.2f\n", c + d, a + b + c + d + e }')"
  echo "pyramid: L1 ${l1}s, L2 offline ${l2}s, L3 ${l3}s (in-process ${l3in}s + binary ${l3bin}s), L4 $l4, total ${total}s (budget ${budget}s); wall $wall"
  grep -h '^window-sampler:' "$inproc" "$app" "$live" 2>/dev/null || true
  if awk -v t="$total" -v b="$budget" 'BEGIN { exit !(t >= b) }'; then
    failed+=("total ${total}s is at or over the ${budget}s budget")
  fi
  local f
  for f in ${failed[@]+"${failed[@]}"}; do echo "pyramid: FAILED: $f" >&2; done
  [[ "${#failed[@]}" -eq 0 ]]
}

if [[ -n "$parse_only" ]]; then
  report "$1" "$2" "${3:-}" n/a
  exit
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/pyramid.XXXXXX")"
trap 'rm -rf "$work"' EXIT
export CARGO_TERM_COLOR=never
started="$(date +%s)"

# NAME LOG COMMAND...: runs COMMAND from the client dir with its output also in LOG; a failure is recorded.
step() {
  local name="$1" log="$2" rc
  shift 2
  set +e
  (cd "$CLIENT" && "$@") 2>&1 | tee "$log"
  rc="${PIPESTATUS[0]}"
  set -e
  [[ "$rc" -eq 0 ]] || failed+=("$name exited $rc")
}

# A failed step stops the later ones: L4 spends real model turns on a tree that is already broken.
step "the prebuild" "$work/build.log" cargo test --workspace --locked --no-run
[[ "${#failed[@]}" -gt 0 ]] || step "L1, L2 offline and in-process L3" "$work/inproc.log" \
  scripts/window-sampler.sh --expect l3- cargo test --workspace --exclude ccm-app --locked
# An unmapped target is a failure too; report() names it.
if [[ "${#failed[@]}" -eq 0 ]] && ! layer_sums "$work/inproc.log" >/dev/null 2>&1; then
  no_layer=1
  failed+=("a test target has no layer")
fi
[[ "${#failed[@]}" -gt 0 ]] || step "app-tests.sh" "$work/app.log" scripts/app-tests.sh
if [[ -z "$offline" && "${#failed[@]}" -eq 0 ]]; then
  step "live-tests.sh" "$work/live.log" scripts/live-tests.sh --budget "$l4_budget"
fi
report "$work/inproc.log" "$work/app.log" "$work/live.log" "$(($(date +%s) - started))s"
