#!/usr/bin/env bash
# Sessions for the sidebar status dots: finished conversations from 2026-11-01 that a proof brings to
# life by appending lines, as a running claude would.
usage="usage: $0 CLAUDE_CONFIG_DIR             write the sessions, print KEY ID
       $0 CLAUDE_CONFIG_DIR id KEY      print KEY's session id
       $0 CLAUDE_CONFIG_DIR KEY KIND [S]  append a prompt|followup|tagged|reply|title line, stamped now or S seconds on
keys: working (never opened), reply (answered after you looked), rtl (Arabic prompts and title, too long
      for a sidebar row)"
set -euo pipefail
[[ $# -ge 1 && "$1" != -* ]] || { echo "$usage" >&2; exit 1; }

python3 -I - "$@" <<'PY'
import json, os, re, sys, uuid
from datetime import datetime, timedelta, timezone

root, args = sys.argv[1], sys.argv[2:]
cwd = "/tmp/status-fixture"
proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
NS = uuid.UUID("3c1f5d8e-2b7a-4c6e-9d0f-5a5a5a5a5a5a")
KEYS = ("working", "reply", "rtl")
# rtl's text opens with Arabic, so its direction comes from the text itself and the row has to cut its logical end.
RTL = {"prompt": "مرحبا بالعالم هذا نص عربي طويل من اليمين إلى اليسار في الشريط الجانبي", "followup": "شغّل سكربت النشر على سيرفر الشركة بعد مسح سجلات الشبكة المشتركة",
       "title": "فحص البناء والاختبارات في مشروع طويل الاسم جدا قبل الإصدار"}
sid = {k: str(uuid.uuid5(NS, "session-" + k)) for k in KEYS}
path = lambda k: os.path.join(proj, sid[k] + ".jsonl")

def last_uuid(k):
    with open(path(k)) as f:
        return [json.loads(l) for l in f.read().splitlines() if '"uuid"' in l][-1]["uuid"]

def line(k, kind, at, parent):
    base = {"uuid": str(uuid.uuid4()), "parentUuid": parent, "sessionId": sid[k], "cwd": cwd,
            "timestamp": at.isoformat(timespec="milliseconds").replace("+00:00", "Z"), "isSidechain": False}
    assistant = lambda stop, content: {"type": "assistant", "message": {
        "role": "assistant", "model": "claude-opus-4-8", "stop_reason": stop, "content": content}}
    if kind in ("prompt", "followup", "tagged"):
        text = RTL[kind] if k == "rtl" else {"prompt": f"{k}: run the build", "followup": f"{k}: now ship it", "tagged": f"<div> {k}: why is this misaligned?"}[kind]
        base |= {"type": "user", "message": {"role": "user", "content": text}}
    elif kind == "title":
        base = {"type": "ai-title", "aiTitle": RTL[kind] if k == "rtl" else f"Build check ({k})", "sessionId": sid[k]}
    elif kind == "reply":
        base |= assistant("end_turn", [{"type": "text", "text": "The build passes."}])
    else:
        sys.exit(f"unknown kind {kind!r}: prompt|followup|tagged|reply|title")
    with open(path(k), "a") as f:
        f.write(json.dumps(base) + "\n")

if not args:
    os.makedirs(proj, exist_ok=True)
    at = datetime(2026, 11, 1, 9, 0, tzinfo=timezone.utc)
    for i, k in enumerate(KEYS):
        open(path(k), "w").close()
        line(k, "prompt", at + timedelta(minutes=i), None)
        line(k, "reply", at + timedelta(minutes=i, seconds=30), last_uuid(k))
        print(k, sid[k])
elif args[0] == "id":
    print(sid[args[1]])
else:
    k, kind, later = (args + ["0"])[:3]
    line(k, kind, datetime.now(timezone.utc) + timedelta(seconds=int(later)), last_uuid(k))
PY
