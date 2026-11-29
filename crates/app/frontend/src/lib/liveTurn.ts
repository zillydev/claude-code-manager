// The chat stream folded onto the end of the file's turns, as the turns the file will hold, so the transcript draws a
// reply one way while it streams, once it settles and after a reload.

import type { CommandOutput, PendingPrompt, StreamBlock } from "./chat";
import type { RenderedBlock, RenderedTurn } from "../types";
import { toolSummary } from "./toolSummary";

type UserTurn = Extract<RenderedTurn, { type: "user" }>;
type AssistantTurn = Extract<RenderedTurn, { type: "assistant" }>;
type CommandTurn = Extract<RenderedTurn, { type: "command" }>;

export interface LiveTurnInput {
  /** liveView's, unfiltered; only those with `takenAt` are folded (the rest are `queue`'s rows). */
  prompts: PendingPrompt[];
  /** liveView's. */
  blocks: StreamBlock[];
  /** liveView's: each drawn under its prompt's command turn. */
  outputs?: CommandOutput[];
  /** Whether a prompt's text is a command Claude lists here, which the file holds as a command turn, not a user's. */
  isCommand?: (text: string) => boolean;
}

export interface Joined {
  /** The file's last turn is `tail[0]`, continued by live blocks. */
  continues: boolean;
  tail: RenderedTurn[];
}

const iso = (ms: number) => new Date(ms).toISOString();

/** A tool's input as far as it has streamed: strings closed, a dangling key dropped, brackets closed. Never throws. */
export function parsePartial(json: string): Record<string, unknown> {
  try {
    const v: unknown = JSON.parse(closePartial(json));
    return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
  } catch {
    return {};
  }
}

/** Where the string opening at `quote` (an index of `"`) is a key: right after `{` or `,` inside an object. */
function isKey(s: string, quote: number, stack: string[]): boolean {
  if (stack[stack.length - 1] !== "{") return false;
  const before = s.slice(0, quote).trimEnd();
  return before.endsWith("{") || before.endsWith(",");
}

/** The index of the `"` opening the string that ends at `end` (a closing `"`). */
function stringStart(s: string, end: number): number {
  for (let i = end - 1; i >= 0; i--) {
    if (s[i] !== '"') continue;
    let slashes = 0;
    for (let j = i - 1; j >= 0 && s[j] === "\\"; j--) slashes++;
    if (slashes % 2 === 0) return i;
  }
  return 0;
}

function closePartial(json: string): string {
  const stack: string[] = [];
  let inString = false;
  let escaped = false;
  let opened = -1;
  for (let i = 0; i < json.length; i++) {
    const c = json[i];
    if (inString) {
      if (escaped) escaped = false;
      else if (c === "\\") escaped = true;
      else if (c === '"') inString = false;
      continue;
    }
    if (c === '"') {
      inString = true;
      opened = i;
    } else if (c === "{" || c === "[") stack.push(c);
    else if (c === "}" || c === "]") stack.pop();
  }
  let s = json;
  if (inString) {
    if (isKey(s, opened, stack)) s = s.slice(0, opened);
    else {
      // An escape cut in half has nothing to stand for yet.
      s = s.replace(/\\(u[0-9a-fA-F]{0,3})?$/, (m) => (escaped || m.length > 1 ? "" : m));
      s += '"';
    }
  }
  for (let was = ""; s !== was; ) {
    was = s;
    const t = s.trimEnd();
    if (t.endsWith(",")) s = t.slice(0, -1);
    else if (t.endsWith(":")) s = t.slice(0, stringStart(t, t.slice(0, -1).trimEnd().length - 1));
    else if (t.endsWith('"') && isKey(t, stringStart(t, t.length - 1), stack)) s = t.slice(0, stringStart(t, t.length - 1));
    else if (/(?:-|\.|[eE][+-]?|\b(?:t|tr|tru|f|fa|fal|fals|n|nu|nul))$/.test(t) && !/(?:true|false|null)$/.test(t)) {
      s = t.replace(/(?:-?\d*\.?\d*(?:[eE][+-]?)?|[a-z]+)$/, "");
    } else s = t;
  }
  return s + stack.reverse().map((c) => (c === "{" ? "}" : "]")).join("");
}

const DELIMITER = /^\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;
const FENCE = /^ {0,3}(`{3,}|~{3,})/;

/** Whether the code block opened in `lines` is still open: its pipes are code, not a table. */
function inOpenFence(lines: string[]): boolean {
  let open: string | null = null;
  for (const line of lines) {
    const fence = FENCE.exec(line)?.[1];
    if (!fence) continue;
    if (open === null) open = fence;
    else if (fence[0] === open[0] && fence.length >= open.length && line.trim() === fence) open = null;
  }
  return open !== null;
}

/** A reply's text as far as it can be drawn: a table whose header has no delimiter row under it yet is held back, so
 *  it never draws first as a line of pipes. */
export function heldTable(text: string): string {
  const lines = text.split("\n");
  const partial = lines.length - 1;
  let from = partial;
  if (lines[partial] === "" && partial > 0) from--;
  if (!lines[from]?.startsWith("|")) return text;
  while (from > 0 && lines[from - 1].startsWith("|")) from--;
  if (inOpenFence(lines.slice(0, from))) return text;
  const delimiter = from + 1 < partial && DELIMITER.test(lines[from + 1]);
  return delimiter ? text : lines.slice(0, from).map((l) => l + "\n").join("");
}

const blocks = new WeakMap<StreamBlock, RenderedBlock | null>();

/** One live block as the block the file will hold; memoized per `StreamBlock` object. */
export function liveBlock(b: StreamBlock): RenderedBlock | null {
  const known = blocks.get(b);
  if (known !== undefined) return known;
  let out: RenderedBlock | null;
  switch (b.kind) {
    case "text":
      out = { type: "text", text: heldTable(b.text), live: true };
      break;
    case "thinking":
      out = b.text.trim() ? { type: "thinking_summary", text: b.text.trim(), live: true } : { type: "thinking", thinking: "", live: true };
      break;
    case "tool_use": {
      const name = b.toolName ?? "";
      const input = parsePartial(b.inputJson ?? "");
      const summary = toolSummary(name, input);
      out = { type: "tool_call", id: b.toolId ?? "", name, input_summary: summary, input_full: input, result: null, streaming: !b.done, live: true };
      break;
    }
    default:
      out = null;
  }
  blocks.set(b, out);
  return out;
}

/** Turns built from the same parts as before are the same objects, so the memoized ones do not draw again. */
const built = new WeakMap<object, RenderedTurn>();
function same(at: object, make: () => RenderedTurn, parts: readonly unknown[], prev: (t: RenderedTurn) => readonly unknown[]) {
  const was = built.get(at);
  if (was) {
    const had = prev(was);
    if (had.length === parts.length && had.every((p, i) => p === parts[i])) return was;
  }
  const t = make();
  built.set(at, t);
  return t;
}

const assistantParts = (t: RenderedTurn) => (t.type === "assistant" ? [...t.blocks, t.timestamp] : []);
const userParts = (t: RenderedTurn) => (t.type === "user" ? [t.text, t.uuid, ...(t.merged_uuids ?? [])] : []);
const commandParts = (t: RenderedTurn) => (t.type === "command" ? [t.command, ...t.uuids, t.output] : []);

/** `turn`'s parts once `out`, if any, is under it: what `same` compares. */
const withOutput = (turn: CommandTurn, out: CommandOutput | undefined): readonly unknown[] =>
  out ? [turn.command, ...turn.uuids, out.uuid, out.text] : [turn.command, ...turn.uuids, undefined];

type Item = { kind: "block"; at: number; block: StreamBlock } | { kind: "prompt"; at: number; prompt: PendingPrompt };

/** The live prompts and blocks folded onto the end of the file's turns, where the file will put them. Reads only the last turn. */
export function joinLive(turns: RenderedTurn[], live: LiveTurnInput): Joined {
  const last = turns.length > 0 ? turns[turns.length - 1] : undefined;
  // A message's n-th line in the file is its n-th block: those lines have reached the transcript.
  const inFile = new Map<string, number>();
  if (last?.type === "assistant") for (const id of last.message_ids ?? []) inFile.set(id, (inFile.get(id) ?? 0) + 1);
  const items: Item[] = [
    ...live.blocks.filter((b) => b.index >= (inFile.get(b.messageId) ?? 0)).map((block): Item => ({ kind: "block", at: block.at, block })),
    ...live.prompts.filter((p) => p.takenAt !== undefined).map((prompt): Item => ({ kind: "prompt", at: prompt.takenAt!, prompt })),
  ];
  // Stable: blocks keep their order, and a prompt goes after the blocks streamed before Claude took it.
  items.sort((a, b) => a.at - b.at);

  const tail: RenderedTurn[] = [];
  let continues = false;
  const outputOf = (prompt: string) => live.outputs?.find((o) => o.prompt === prompt);
  // The file has the command but not yet its output line.
  const lastOut = last?.type === "command" && last.output === undefined ? outputOf(last.uuids[0]) : undefined;
  if (last?.type === "command" && lastOut) {
    const cmd = last;
    tail.push(same(cmd, () => ({ ...cmd, output: lastOut.text, uuids: [...cmd.uuids, lastOut.uuid] }), withOutput(cmd, lastOut), commandParts));
    continues = true;
  }
  let group: { kind: "assistant"; head: StreamBlock; blocks: RenderedBlock[] } | { kind: "user"; prompts: PendingPrompt[] } | null = null;
  const flush = () => {
    if (!group) return;
    if (group.kind === "assistant") {
      const g = group;
      if (continues && tail.length === 0 && last?.type === "assistant") {
        const parts = [...last.blocks, ...g.blocks];
        tail.push(same(last, () => ({ ...last, blocks: parts, live: true }), [...parts, last.timestamp], assistantParts));
      } else {
        const b = g.head;
        const timestamp = iso(b.at);
        tail.push(
          same(
            b,
            (): AssistantTurn => ({
              type: "assistant",
              timestamp,
              model: b.model ?? null,
              effort: b.effort,
              blocks: g.blocks,
              uuid: "",
              edit_index: 0,
              fork_index: 0,
              edit_uuid: "",
              fork_uuid: "",
              uuids: [],
              message_ids: [b.messageId],
              editable: false,
              live: true,
            }),
            [...g.blocks, timestamp],
            assistantParts,
          ),
        );
      }
    } else {
      const ps = group.prompts;
      const p = ps[ps.length - 1];
      const text = ps.map((q) => q.text).join("\n");
      const merged = ps.slice(0, -1).map((q) => q.uuid);
      tail.push(
        same(
          p,
          (): UserTurn => ({
            type: "user",
            timestamp: iso(ps[0].takenAt!),
            text,
            uuid: p.uuid,
            edit_index: 0,
            fork_index: 0,
            edit_uuid: p.uuid,
            fork_uuid: p.uuid,
            uuids: [p.uuid],
            ...(merged.length > 0 ? { merged_uuids: merged } : {}),
            editable: false,
            live: true,
          }),
          [text, p.uuid, ...merged],
          userParts,
        ),
      );
    }
    group = null;
  };
  for (const item of items) {
    if (item.kind === "block") {
      const block = liveBlock(item.block);
      if (!block) continue;
      if (group?.kind === "assistant") {
        group.blocks.push(block);
        continue;
      }
      flush();
      if (tail.length === 0 && last?.type === "assistant") continues = true;
      group = { kind: "assistant", head: item.block, blocks: [block] };
    } else {
      const p = item.prompt;
      if (live.isCommand?.(p.text)) {
        flush();
        const out = outputOf(p.uuid);
        const head: CommandTurn = { type: "command", timestamp: iso(p.takenAt!), command: p.text.trim(), uuids: [p.uuid] };
        const turn = (): RenderedTurn => (out ? { ...head, output: out.text, uuids: [p.uuid, out.uuid] } : head);
        tail.push(same(p, turn, withOutput(head, out), commandParts));
        continue;
      }
      // Prompts Claude took together at a turn's start are one line in the file; each taken mid-turn is its own.
      if (group?.kind === "user" && !p.midTurn && !group.prompts[group.prompts.length - 1].midTurn) {
        group.prompts.push(p);
        continue;
      }
      flush();
      group = { kind: "user", prompts: [p] };
    }
  }
  flush();
  return { continues, tail };
}
