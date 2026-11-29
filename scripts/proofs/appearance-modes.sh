#!/usr/bin/env bash
# Proof: the header's appearance-mode menu opens whole inside the pane at every size, the narrow window's sidebar beside it included, and a pick switches the mode; Details shows no context size before a reply's usage is read.
# fixture: scripts/proofs/lib/states-fixture.sh
set -euo pipefail
source scripts/chat-states.sh

trigger='button[title="Appearance mode (⌘⇧D)"]'
menu="$trigger + [role=menu]"
# Every item drawn whole: inside main's box, and the top element at each item's left and right edges is that item.
whole="(() => {
  const m = document.querySelector('$menu'), main = document.querySelector('main').getBoundingClientRect();
  if (!m) return false;
  return [...m.querySelectorAll('[role=menuitem]')].every((it) => {
    const r = it.getBoundingClientRect(), y = r.top + r.height / 2;
    if (r.left < main.left || r.right > main.right) return false;
    return [r.left + 2, r.right - 2].every((x) => it.contains(document.elementFromPoint(x, y)));
  });
})()"

scripts/ui focus
CS_SID="$(_cs_sid history)" _cs_open
for size in 700x600 1000x520 1400x900; do
  scripts/ui resize "${size%x*}" "${size#*x}"
  scripts/ui click "$trigger"
  scripts/ui wait "$menu" --timeout 5
  scripts/ui until "$whole" --timeout 5
  scripts/ui key Escape
  scripts/ui wait "$menu" --gone --timeout 5
done

scripts/ui resize 700 600
scripts/ui click "$trigger"
scripts/ui click "$menu [role=menuitem]:nth-child(2)"
scripts/ui until "document.querySelector('$trigger')?.innerText.trim() === 'Conversation'" --timeout 5
scripts/ui click "$trigger"
scripts/ui click "$menu [role=menuitem]:nth-child(1)"
scripts/ui until "document.querySelector('$trigger')?.innerText.trim() === 'Default'" --timeout 5

# Details names the context window's size once a reply's usage is read, and leaves it out before then, never "0 tokens".
details_says() { scripts/ui js "document.querySelector('[data-details-popover]')?.innerText.includes('current window size') ?? null"; }
scripts/ui resize 1400 900
# The fixture's sessions carry no usage.
scripts/ui click '[data-details-toggle]'
scripts/ui wait '[data-details-popover]' --timeout 5
[[ "$(details_says)" == false ]]
scripts/ui key Escape
used="$(_cs_uuid5 5c1a7e0d-2b4f-4c8e-9a3d-7e7e7e7e7e7e usage-read)"
python3 -I - "$PROOF_SANDBOX" "$(_cs_sid history)" "$used" <<'PY2'
import glob, json, os, sys, uuid
root, history, sid = sys.argv[1:]
path = glob.glob(os.path.join(root, "projects", "*", history + ".jsonl"))[0]
lines = list(map(json.loads, open(path).read().splitlines()))
ask = next(l for l in lines if l.get("type") == "user")
ask.update(sessionId=sid, uuid=str(uuid.uuid5(uuid.UUID(sid), "ask")), parentUuid=None, message={"role": "user", "content": "count my context"})
reply = next(l for l in lines if l.get("type") == "assistant")
reply.update(sessionId=sid, uuid=str(uuid.uuid5(uuid.UUID(sid), "reply")), parentUuid=ask["uuid"])
reply["message"] = {**reply["message"], "id": "msg_usage", "content": [{"type": "text", "text": "Counted."}],
                    "usage": {"input_tokens": 12, "output_tokens": 30, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 4000}}
open(os.path.join(os.path.dirname(path), sid + ".jsonl"), "w").write(json.dumps(ask) + "\n" + json.dumps(reply) + "\n")
PY2
CS_SID="$used" _cs_open
scripts/ui wait 'text=Counted.' --timeout 10
scripts/ui click '[data-details-toggle]'
scripts/ui wait '[data-details-popover]' --timeout 5
[[ "$(details_says)" == true ]]
