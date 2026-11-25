# Sourced by proofs. set -e ignores a negated command, so `! cmd` checks nothing: `expect_exit CODE CMD…` runs CMD
# and fails, naming it, unless it exits CODE.
expect_exit() {
  local want="$1" got=0
  shift
  "$@" || got=$?
  if [[ "$got" != "$want" ]]; then
    printf 'expected exit %s, got %s: %s\n' "$want" "$got" "$*" >&2
    return 1
  fi
}
