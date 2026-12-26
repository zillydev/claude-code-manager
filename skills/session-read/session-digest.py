# Read a long Claude Code, Antigravity CLI, or Codex CLI session in chunks via `run_workflow` and merge cited notes.
# Args: {plan: <`ccm session chunks <s> --json`>, dir: <scratch dir>, question?, bin?, read_model?, answer_model?}

import json
import os
import shlex

plan = args.get("plan")
out_dir = args.get("dir")
question = (args.get("question") or "").strip()
bin_cmd = args.get("bin") or "ccm"
read_model = args.get("read_model") or "flash"
answer_model = args.get("answer_model") or "pro"

if not isinstance(plan, dict) or not plan.get("chunks"):
    raise ValueError("args['plan'] must be the JSON from `ccm session chunks <s> --json`")
if not out_dir:
    raise ValueError("args['dir'] must be a scratch directory")

os.makedirs(out_dir, exist_ok=True)
q = shlex.quote
session = plan["session"]
detail = plan.get("detail") or "calls"
chunks = plan["chunks"]
answer_file = os.path.join(out_dir, "answer.md")
ask = question or "No specific question: record the goal, work done, decisions and rationale, and ending state."
cli = {"claude": "Claude Code", "agy": "the Antigravity CLI", "codex": "Codex CLI"}.get(plan.get("provider"), "a coding-agent CLI")

NOTES = {
    "type": "object",
    "properties": {
        "evidence": {
            "type": "array",
            "description": "Items bearing on the question (empty if none)",
            "items": {
                "type": "object",
                "properties": {
                    "claim": {"type": "string", "description": "Fact, decision, action, or outcome; distinguish assistant claims from tool output/user replies"},
                    "where": {"type": "string", "description": "Turn number without # (e.g. 412), turn id, or call (<turn>.<k>)"},
                    "quote": {"type": "string", "description": "Exact supporting words, command, path, or error"},
                },
                "required": ["claim", "where"],
            },
        },
        "artifacts": {"type": "array", "description": "Verbatim paths, commands, errors, hashes, ids, config keys/values, URLs", "items": {"type": "string"}},
        "digest": {"type": "string", "description": "Chronological summary of this chunk (<200 words)"},
        "open": {"type": "array", "description": "Unresolved items at chunk end", "items": {"type": "string"}},
    },
    "required": ["evidence", "artifacts", "digest", "open"],
}

ANSWER = {
    "type": "object",
    "properties": {
        "file": {"type": "string", "description": "Path of the markdown answer file written"},
        "summary": {"type": "string", "description": "Answer in <120 words for someone reading the file next"},
        "gaps": {"type": "array", "description": "Unsettled items (<30 words each): contradictions, missing chunks, open questions", "items": {"type": "string"}},
    },
    "required": ["file", "summary", "gaps"],
}


def read_prompt(c):
    chunk_file = os.path.join(out_dir, f"chunk-{c['i']}.txt")
    cmd = f"{q(bin_cmd)} session read {q(session)} --from {q(c['from'])} --to {q(c['to'])} --detail {q(detail)} -o {q(chunk_file)}"
    show = f"{q(bin_cmd)} session show {q(session)} <turn>.<k>"
    return f"""Read chunk {c['i']}/{c['of']} (turns #{c['first_turn']}–#{c['last_turn']}, ~{c['tokens']} tok) of a {cli} session; report only what your chunk contains.

Question: {ask}

1. Export: {cmd}
2. Read {chunk_file} start to end with your file-reading tool (page until EOF; do not skim).
3. Turns start "── #13 assistant 8fa93966 …"; calls are "▸k Tool: input → result". Fetch a call's full output only when relevant: {show} (no '#' on turn numbers; --grep '<regex>' -C 2 or --lines a-b for long results).

Prefer user turns for intent/decisions and tool output for outcomes. Never guess outside your chunk."""


async def read_chunk(c):
    # Catch per-chunk failures so one bad chunk becomes `missing` instead of cancelling peers.
    try:
        return await agent(read_prompt(c), schema=NOTES, role=f"Chunk {c['i']}/{c['of']} #{c['first_turn']}-#{c['last_turn']}", model=read_model)
    except Exception as exc:
        log(f"chunk {c['i']} failed: {exc}")
        return None


phase("Read")
log(f"{len(chunks)} chunks of {session} ({read_model} -> {answer_model})")
notes = await parallel(chunks, read_chunk)

missing = [f"chunk {c['i']} (#{c['first_turn']}–#{c['last_turn']}, {c['from']} → {c['to']})" for c, n in zip(chunks, notes) if not n]
if missing:
    log(f"no notes from: {'; '.join(missing)}")
if len(missing) == len(chunks):
    raise RuntimeError("no reader returned notes")

sections = []
for c, n in zip(chunks, notes):
    head = f"## Chunk {c['i']}/{c['of']}: turns #{c['first_turn']}–#{c['last_turn']}"
    if not n:
        sections.append(f"{head}\n(no notes: reader failed)")
        continue
    ev = "\n".join(f"- {e['claim']} [{e['where']}]" + (f"\n  > {e['quote']}" if e.get("quote") else "") for e in n["evidence"]) or "(none)"
    art = "\n".join(f"- {a}" for a in n["artifacts"]) or "(none)"
    op = "\n".join(f"- {o}" for o in n["open"]) or "(none)"
    sections.append(f"{head}\nDigest: {n['digest']}\n\nEvidence:\n{ev}\n\nArtifacts:\n{art}\n\nOpen:\n{op}")

packed = "\n\n".join(sections)
title_part = f' ("{plan["title"]}")' if plan.get("title") else ""

phase("Answer")
result = await agent(
    f"""Merge these chronological chunk notes from a {cli} session{title_part} to answer the question.

Question: {ask}

Write {answer_file} with your file-writing tool using "## Answer" (complete, citing turns like [412] or [8fa93966.4]), "## Evidence" (key claims first, with addresses), and "## Gaps". Return file, summary, and gaps.

Rules: use only the notes; keep paths/commands/errors/ids verbatim; later chunks supersede earlier ones (note reversals and resolved "open" items); list contradictions, failed chunks, and unanswered parts under Gaps. Resolve material conflicts or delegated "[→ <addr>]" items directly with {q(bin_cmd)} session show {q(session)} <turn or turn.k>, {q(bin_cmd)} session find {q(session)} '<regex>' (add --tree to include children), or {q(bin_cmd)} session read <addr> (no '#' on turn numbers).

{packed}""",
    schema=ANSWER,
    role="Merge answer",
    model=answer_model,
)

print(json.dumps({**result, "missing": missing}, indent=2))
