#!/usr/bin/env bash
# scripts/own-target.sh WORKSPACE_DIR: cleans this repo's crates from a target dir another checkout built, since cargo judges
# them by mtime and would run that branch's tests here. A copy into a target dir this one already owns is not seen.
set -euo pipefail

[[ $# -eq 1 && -f "$1/Cargo.toml" ]] || { echo "usage: $0 WORKSPACE_DIR" >&2; exit 2; }
cd "$1"
here="$(pwd -P)"
target="$(cargo metadata --no-deps --format-version 1 --locked | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')"
# Two workspaces can share one target dir (CARGO_TARGET_DIR), so each has a mark of its own: .checkout, .checkout-client.
below="$(git rev-parse --show-prefix 2>/dev/null || true)"
below="${below%/}"
owner="$target/.checkout${below:+-${below//\//-}}"
[[ "$(cat "$owner" 2>/dev/null)" != "$here" ]] || exit 0

if [[ -n "$(ls -A "$target" 2>/dev/null)" ]]; then
  echo "own-target: $target was built for $(cat "$owner" 2>/dev/null || echo "an unknown checkout"); cleaning this repo's crates" >&2
  rm -f "$owner"
  # Every path crate, not the members alone: the root workspace also builds crates of client/'s.
  local_crates="$(cargo metadata --format-version 1 --locked | python3 -I -c 'import json, sys; print(*(p["name"] for p in json.load(sys.stdin)["packages"] if p["source"] is None), sep="\n")')"
  crates=()
  while IFS= read -r crate; do crates+=(-p "$crate"); done <<<"$local_crates"
  cargo clean --locked "${crates[@]}"
  cargo clean --locked --release "${crates[@]}"
fi
mkdir -p "$target"
echo "$here" >"$owner"
