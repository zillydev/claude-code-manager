import type { ForkRef, RenderedTurn, SessionSummary } from "../types";
import { turnUuids } from "./jumpTarget";

/** Where the open session, a fork, left its parent. */
export type Origin = { parent: SessionSummary | null; parentId: string; parentMessage: string | null };

/** One marked message of the open session: forked from, bookmarked, or where this fork began. */
export type Mark = {
  /** Index, in the drawn list, of the message the tick is placed on. */
  at: number;
  /** An id the drawn message's element carries, to find it in the page. */
  uuid: string;
  /** The id to jump to: the marked message's own, even when the mode hides it. */
  target: string;
  forks: SessionSummary[];
  bookmarked: boolean;
  origin: Origin | null;
  hidden: boolean;
};

/** What the transcript draws under one drawn message. */
export type TurnRows = { refs: ForkRef[]; bookmarked: boolean; origin: Origin | null };

type Found = { refs: ForkRef[]; bookmarked: boolean; origin: Origin | null };

export function collectMarks(input: {
  all: RenderedTurn[];
  visible: RenderedTurn[];
  derived: ForkRef[];
  bookmarks: string[];
  summary: SessionSummary | null;
  parent: SessionSummary | null;
}): { marks: Mark[]; rows: Map<number, TurnRows> } {
  const { all, visible, derived, bookmarks, summary, parent } = input;
  const indexOf = new Map<string, number>();
  all.forEach((t, i) => {
    for (const id of ids(t)) if (!indexOf.has(id)) indexOf.set(id, i);
  });
  const found = new Map<number, Found>();
  const at = (id: string | null | undefined) => {
    const i = id ? indexOf.get(id) : undefined;
    if (i === undefined) return null;
    let f = found.get(i);
    if (!f) found.set(i, (f = { refs: [], bookmarked: false, origin: null }));
    return f;
  };
  for (const ref of derived) {
    at(ref.kind === "forked" ? ref.session.forked_from_message : ref.session.copied_from_message)?.refs.push(ref);
  }
  for (const b of bookmarks) {
    const f = at(b);
    if (f) f.bookmarked = true;
  }
  if (summary?.forked_from && summary.fork_boundary) {
    const f = at(summary.fork_boundary);
    if (f) f.origin = { parent, parentId: summary.forked_from, parentMessage: summary.forked_from_message };
  }

  const drawnAt = new Map<RenderedTurn, number>();
  visible.forEach((t, i) => drawnAt.set(t, i));
  const marks: Mark[] = [];
  const rows = new Map<number, TurnRows>();
  const rowAt = (i: number) => {
    let r = rows.get(i);
    if (!r) rows.set(i, (r = { refs: [], bookmarked: false, origin: null }));
    return r;
  };
  for (const i of [...found.keys()].sort((a, b) => a - b)) {
    const f = found.get(i)!;
    const forks = f.refs.filter((r) => r.kind === "forked").map((r) => r.session);
    const target = turnUuids(all[i])[0];
    const drawn = drawnAt.get(all[i]);
    if (drawn !== undefined) {
      const row = rowAt(drawn);
      row.refs.push(...f.refs);
      row.bookmarked ||= f.bookmarked;
      row.origin ??= f.origin;
      if (forks.length || f.bookmarked || f.origin) {
        marks.push({ at: drawn, uuid: turnUuids(visible[drawn])[0], target, forks, bookmarked: f.bookmarked, origin: f.origin, hidden: false });
      }
      continue;
    }
    if (!forks.length && !f.bookmarked && !f.origin) continue;
    let j = i - 1;
    while (j >= 0 && !drawnAt.has(all[j])) j--;
    if (j < 0) continue;
    const host = drawnAt.get(all[j])!;
    if (f.origin) rowAt(host).origin ??= f.origin;
    marks.push({ at: host, uuid: turnUuids(visible[host])[0], target, forks, bookmarked: f.bookmarked, origin: f.origin, hidden: true });
  }
  return { marks, rows };
}

function ids(t: RenderedTurn): string[] {
  const own = turnUuids(t);
  return (t.type === "user" || t.type === "assistant") && !own.includes(t.fork_uuid) ? [...own, t.fork_uuid] : own;
}

/** Groups of indexes into `tops` (sorted ascending) whose ticks sit closer than `minGap`. */
export function mergeTicks(tops: number[], minGap: number): number[][] {
  const groups: number[][] = [];
  tops.forEach((top, i) => {
    if (i > 0 && top - tops[i - 1] < minGap) groups[groups.length - 1].push(i);
    else groups.push([i]);
  });
  return groups;
}

/**
 * The mark a stepping key goes to: the nearest whose top is below (or above) the view's top, wrapping.
 * When the view has not moved since the last step (a mark near the end can't reach the top), it carries
 * on from that step instead, or it would return the same mark forever.
 */
export function stepTarget(
  tops: number[],
  scrollTop: number,
  dir: 1 | -1,
  last: { index: number; scrollTop: number } | null,
): number | null {
  const n = tops.length;
  if (n === 0) return null;
  if (last && last.index < n && Math.abs(scrollTop - last.scrollTop) <= 2) return (last.index + dir + n) % n;
  if (dir === 1) {
    const i = tops.findIndex((t) => t > scrollTop + 4);
    return i === -1 ? 0 : i;
  }
  for (let i = n - 1; i >= 0; i--) if (tops[i] < scrollTop - 4) return i;
  return n - 1;
}

export function tickFraction(elementTop: number, scrollHeight: number): number {
  if (scrollHeight <= 0) return 0;
  return Math.min(1, Math.max(0, elementTop / scrollHeight));
}

/** A tick's tooltip and accessible label. */
export function markTitle(mark: Mark, snippet: string, modeName: string): string {
  const kinds: string[] = [];
  if (mark.forks.length) kinds.push("Forked from");
  if (mark.bookmarked) kinds.push("Bookmark");
  if (mark.origin) kinds.push("This session was forked from its parent here");
  const n = mark.forks.length;
  const count = n ? ` · ${n} fork${n === 1 ? "" : "s"}` : "";
  const hidden = mark.hidden ? `Hidden in ${modeName} mode: ` : "";
  return `${hidden}${kinds.join(" · ")}: ${snippet}${count}`;
}

const SNIPPET_MAX = 60;

/** A short line of what a message says, for a tick's label. */
export function turnSnippet(turn: RenderedTurn): string {
  let s = "";
  switch (turn.type) {
    case "user":
      s = turn.text;
      break;
    case "assistant": {
      const text = turn.blocks.find((b) => b.type === "text");
      const call = turn.blocks.find((b) => b.type === "tool_call");
      s = text?.type === "text" ? text.text : call?.type === "tool_call" ? call.name : "";
      break;
    }
    case "command":
      s = turn.command;
      break;
    case "bash":
      s = turn.command ? `! ${turn.command}` : "";
      break;
  }
  s = s.replace(/\s+/g, " ").trim();
  return s.length > SNIPPET_MAX ? `${s.slice(0, SNIPPET_MAX - 1)}…` : s;
}

/** ⌘] steps to the next mark (1), ⌘[ to the previous (-1). By physical key, so layouts that put brackets
 *  behind a modifier still work. */
export function isMarkStepKey(e: {
  metaKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  code: string;
}): 1 | -1 | null {
  if (!e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return null;
  if (e.code === "BracketRight") return 1;
  if (e.code === "BracketLeft") return -1;
  return null;
}
