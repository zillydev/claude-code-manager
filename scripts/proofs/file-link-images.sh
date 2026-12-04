#!/usr/bin/env bash
# Proof: a reply naming local screenshots as `[name](file:///abs/path.png)` or as bare plain-text paths shows clickable thumbnails under each bullet when the file exists on disk, skips missing and non-image paths, and opens the lightbox on click.
# fixture: scripts/status-fixture.sh
set -euo pipefail

sid="$(scripts/status-fixture.sh "$PROOF_SANDBOX" id reply)"
file="$(find "$PROOF_SANDBOX/projects" -name "$sid.jsonl")"
shots="$PROOF_SANDBOX/shots"
mkdir -p "$shots"

# Write three real PNGs (one with a space for file://, one for a bare plain-text bullet) and append a reply naming them.
python3 -I - "$file" "$shots" "$sid" <<'PY'
import json, os, struct, sys, urllib.parse, uuid, zlib
from datetime import datetime, timezone

jsonl, shots, sid = sys.argv[1], sys.argv[2], sys.argv[3]

def write_png(path, w, h, rgb):
    row = b"\x00" + bytes(rgb) * w
    raw = row * h
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))

p1 = os.path.join(shots, "normal view.png")
p2 = os.path.join(shots, "narrow.png")
p3 = os.path.join(shots, "plain-bullet.png")
gone = os.path.join(shots, "gone.png")
plain_gone = os.path.join(shots, "plain-gone.png")
doc = os.path.join(shots, "notes.md")
write_png(p1, 96, 60, (46, 125, 210))
write_png(p2, 96, 60, (56, 161, 105))
write_png(p3, 96, 60, (214, 158, 46))

url = lambda p: "file://" + urllib.parse.quote(p, safe="/")
md = "\n".join([
    "### Screenshots",
    f"- Normal width (`link copied ✓`): [normal view.png]({url(p1)})",
    f"- Narrow width (`800x600`): [narrow.png]({url(p2)})",
    f"- {p3}",
    f"- {plain_gone}",
    f"- Deleted and non-image: [gone.png]({url(gone)}) and [notes.md]({url(doc)})",
])
with open(jsonl) as f:
    last = [json.loads(l) for l in f.read().splitlines() if '"uuid"' in l][-1]
entry = {
    "uuid": str(uuid.uuid4()),
    "parentUuid": last["uuid"],
    "sessionId": sid,
    "cwd": last["cwd"],
    "timestamp": datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z"),
    "isSidechain": False,
    "type": "assistant",
    "message": {"role": "assistant", "model": "claude-opus-4-8", "stop_reason": "end_turn", "content": [{"type": "text", "text": md}]},
}
with open(jsonl, "a") as f:
    f.write(json.dumps(entry) + "\n")
PY

scripts/ui focus
scripts/ui wait "[data-session-id=\"$sid\"]" --timeout 10
scripts/ui click "[data-session-id=\"$sid\"]"
scripts/ui wait 'text=Deleted and non-image:' --timeout 10

# Exactly the three existing screenshots (two file:// links + one bare plain-text path) render as thumbnails.
scripts/ui until '(() => {
  const imgs = [...document.querySelectorAll("[data-seg-id] img")];
  return imgs.length === 3 && imgs.every((i) => i.complete && i.naturalWidth === 96 && i.naturalHeight === 60);
})()' --timeout 10
[[ "$(scripts/ui js 'document.querySelectorAll("[data-seg-id] a").length')" == 0 ]]

# Clicking a thumbnail opens the lightbox and Escape closes it.
scripts/ui click '[data-seg-id] img'
scripts/ui wait '.cursor-zoom-out img' --timeout 5
scripts/ui key Escape
scripts/ui wait '.cursor-zoom-out' --gone --timeout 5

# Overwriting the same image path on disk and naming it again in the next turn shows the updated image, not the cached v1.
python3 -I - "$file" "$shots/plain-bullet.png" "$sid" <<'PY'
import json, struct, sys, uuid, zlib
from datetime import datetime, timedelta, timezone

jsonl, path, sid = sys.argv[1], sys.argv[2], sys.argv[3]
w, h, rgb = 120, 80, (168, 85, 247)
raw = (b"\x00" + bytes(rgb) * w) * h
def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
ihdr = struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)
with open(path, "wb") as f:
    f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))

with open(jsonl) as f:
    last = [json.loads(l) for l in f.read().splitlines() if '"uuid"' in l][-1]
t1 = datetime.now(timezone.utc) + timedelta(seconds=1)
t2 = t1 + timedelta(seconds=1)
u_id = str(uuid.uuid4())
a_id = str(uuid.uuid4())
user = {
    "uuid": u_id, "parentUuid": last["uuid"], "sessionId": sid, "cwd": last["cwd"],
    "timestamp": t1.isoformat(timespec="milliseconds").replace("+00:00", "Z"), "isSidechain": False,
    "type": "user", "message": {"role": "user", "content": "update the screenshot"},
}
reply = {
    "uuid": a_id, "parentUuid": u_id, "sessionId": sid, "cwd": last["cwd"],
    "timestamp": t2.isoformat(timespec="milliseconds").replace("+00:00", "Z"), "isSidechain": False,
    "type": "assistant", "message": {
        "role": "assistant", "model": "claude-opus-4-8", "stop_reason": "end_turn",
        "content": [{"type": "text", "text": f"Updated screenshot:\n- {path}"}],
    },
}
with open(jsonl, "a") as f:
    f.write(json.dumps(user) + "\n" + json.dumps(reply) + "\n")
PY

scripts/ui wait 'text=Updated screenshot:' --timeout 10
scripts/ui until '(() => {
  const imgs = [...document.querySelectorAll("[data-seg-id] img")];
  if (imgs.length !== 4) return false;
  const prev = imgs[2], next = imgs[3];
  return next.complete && next.naturalWidth === 120 && next.naturalHeight === 80 && next.src !== prev.src;
})()' --timeout 10
