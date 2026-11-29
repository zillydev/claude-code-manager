// ↑ and ↓ through this session's prompts.

import type { RenderedTurn } from "../types";

/** Where stepping is: the entry shown and the text it put in the box. */
export interface Recall {
  index: number;
  text: string;
}

export interface Box {
  value: string;
  selectionStart: number;
  selectionEnd: number;
}

/** The prompts ↑ walks, oldest first, a prompt sent twice in a row once. */
export function historyEntries(prompts: readonly string[]): string[] {
  const out: string[] = [];
  for (const p of prompts) {
    const t = p.trim();
    if (t && out[out.length - 1] !== t) out.push(t);
  }
  return out;
}

/** A text with when it left the queue, in ms: a withdrawn prompt, never in the transcript. */
export interface Timed {
  text: string;
  at: number;
}

/** This session's prompts and slash commands, oldest first: the transcript's, then those sent and not yet in it. Each
 *  `timed` entry goes before the first transcript prompt written after it, else last. */
export function sessionPrompts(turns: readonly RenderedTurn[], pending: readonly string[], timed: readonly Timed[] = []): string[] {
  const out: string[] = [];
  const left = [...timed].sort((a, b) => a.at - b.at);
  for (const t of turns) {
    if (t.type !== "user" && t.type !== "command") continue;
    const text = t.type === "user" ? t.text : t.command;
    const at = t.timestamp ? Date.parse(t.timestamp) : NaN;
    while (left.length && at > left[0].at) out.push(left.shift()!.text);
    out.push(text);
  }
  return historyEntries([...out, ...pending, ...left.map((w) => w.text)]);
}

/** What ↑ or ↓ puts in the box, or null to leave the key to the textarea. */
export function recallStep(
  dir: "up" | "down",
  box: Box,
  entries: readonly string[],
  recall: Recall | null,
): { text: string; recall: Recall | null } | null {
  if (box.selectionStart !== box.selectionEnd) return null;
  // An edited recalled prompt is the user's draft: history never replaces it.
  const at = recall && recall.text === box.value ? recall : null;
  if (dir === "up") {
    if (box.value.slice(0, box.selectionStart).includes("\n")) return null;
    if (!at) {
      if (box.value !== "" || entries.length === 0) return null;
      const index = entries.length - 1;
      return { text: entries[index], recall: { index, text: entries[index] } };
    }
    if (at.index === 0) return null;
    const index = at.index - 1;
    return { text: entries[index], recall: { index, text: entries[index] } };
  }
  if (!at || box.value.slice(box.selectionEnd).includes("\n")) return null;
  const index = at.index + 1;
  if (index >= entries.length) return { text: "", recall: null };
  return { text: entries[index], recall: { index, text: entries[index] } };
}
