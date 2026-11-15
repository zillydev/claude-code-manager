import { describe, it, expect } from "vitest";
import {
  collectMarks,
  isMarkStepKey,
  markTitle,
  mergeTicks,
  stepTarget,
  tickFraction,
  turnSnippet,
  type Mark,
} from "./sessionMarks";
import type { ForkRef, RenderedTurn, SessionSummary } from "../types";

const user = (uuid: string, text = "hi", fork = uuid): RenderedTurn =>
  ({ type: "user", text, uuid, uuids: [uuid], fork_uuid: fork }) as unknown as RenderedTurn;
const asst = (uuids: string[], blocks: unknown[] = [{ type: "text", text: "ok" }]): RenderedTurn =>
  ({ type: "assistant", uuid: uuids[0], uuids, fork_uuid: uuids[uuids.length - 1], blocks }) as unknown as RenderedTurn;
const session = (over: Partial<SessionSummary>): SessionSummary =>
  ({ id: "s", title: "t", forked_from: null, forked_from_message: null, copied_from: null, copied_from_message: null, fork_boundary: null, fork_label: null, ...over }) as SessionSummary;
const fork = (id: string, at: string): ForkRef => ({ session: session({ id, forked_from: "open", forked_from_message: at }), kind: "forked" });
const copy = (id: string, at: string): ForkRef => ({ session: session({ id, copied_from: "open", copied_from_message: at }), kind: "copied" });

const marksOf = (over: Partial<Parameters<typeof collectMarks>[0]>) => {
  const all = over.all ?? [];
  return collectMarks({ all, visible: all, derived: [], bookmarks: [], summary: null, parent: null, ...over });
};

describe("collectMarks", () => {
  const turns = [user("u1"), asst(["a1", "a1b"]), user("u2"), asst(["a2"])];

  it("matches a fork point by the message's fork id", () => {
    const all = [user("u1", "hi", "u1-fork")];
    const { marks } = marksOf({ all, derived: [fork("f", "u1-fork")] });
    expect(marks).toHaveLength(1);
    expect(marks[0].at).toBe(0);
  });
  it("matches by a later id inside a merged assistant message", () => {
    const { marks } = marksOf({ all: turns, derived: [fork("f", "a1b")] });
    expect(marks.map((m) => m.at)).toEqual([1]);
    expect(marks[0].uuid).toBe("a1");
  });
  it("gives one mark to a message that is forked from, bookmarked and the boundary", () => {
    const parent = session({ id: "p" });
    const summary = session({ id: "open", forked_from: "p", forked_from_message: "pm", fork_boundary: "u2" });
    const { marks, rows } = marksOf({ all: turns, derived: [fork("f", "u2")], bookmarks: ["u2"], summary, parent });
    expect(marks).toHaveLength(1);
    expect(marks[0]).toMatchObject({ at: 2, bookmarked: true, hidden: false });
    expect(marks[0].forks.map((s) => s.id)).toEqual(["f"]);
    expect(marks[0].origin).toEqual({ parent, parentId: "p", parentMessage: "pm" });
    expect(rows.get(2)?.origin?.parentId).toBe("p");
  });
  it("puts two forks from one message on one mark", () => {
    const { marks } = marksOf({ all: turns, derived: [fork("f1", "u1"), fork("f2", "u1")] });
    expect(marks).toHaveLength(1);
    expect(marks[0].forks.map((s) => s.id)).toEqual(["f1", "f2"]);
  });
  it("lists copies on the inline marker but never marks them", () => {
    const { marks, rows } = marksOf({ all: turns, derived: [copy("c", "u1")] });
    expect(marks).toEqual([]);
    expect(rows.get(0)?.refs.map((r) => r.kind)).toEqual(["copied"]);
  });
  it("attaches a mark the mode hides to the nearest earlier drawn message", () => {
    const all = [user("u1"), asst(["tool"]), user("u2")];
    const { marks, rows } = marksOf({ all, visible: [all[0], all[2]], derived: [fork("f", "tool")] });
    expect(marks).toHaveLength(1);
    expect(marks[0]).toMatchObject({ at: 0, uuid: "u1", target: "tool", hidden: true });
    expect(rows.get(0)?.refs ?? []).toEqual([]);
  });
  it("places a hidden boundary's row on the message its mark is attached to", () => {
    const all = [user("u1"), asst(["tool"]), user("u2")];
    const summary = session({ id: "open", forked_from: "p", fork_boundary: "tool" });
    const { rows } = marksOf({ all, visible: [all[0], all[2]], summary });
    expect(rows.get(0)?.origin?.parentId).toBe("p");
    expect(rows.get(0)?.origin?.parent).toBeNull();
  });
  it("drops a hidden mark with nothing drawn before it", () => {
    const all = [asst(["tool"]), user("u2")];
    expect(marksOf({ all, visible: [all[1]], bookmarks: ["tool"] }).marks).toEqual([]);
  });
  it("drops an id that is not in the session's current path", () => {
    expect(marksOf({ all: turns, derived: [fork("f", "elsewhere")], bookmarks: ["gone"] }).marks).toEqual([]);
  });
  it("is empty for a session with no forks, bookmarks or parent", () => {
    const { marks, rows } = marksOf({ all: turns });
    expect(marks).toEqual([]);
    expect(rows.size).toBe(0);
  });
  it("returns marks in transcript order", () => {
    const { marks } = marksOf({ all: turns, derived: [fork("f", "a2")], bookmarks: ["u1"] });
    expect(marks.map((m) => m.at)).toEqual([0, 3]);
  });
});

describe("mergeTicks", () => {
  it("merges below the gap and splits at or above it", () => {
    expect(mergeTicks([0, 11], 12)).toEqual([[0, 1]]);
    expect(mergeTicks([0, 12], 12)).toEqual([[0], [1]]);
    expect(mergeTicks([0, 13], 12)).toEqual([[0], [1]]);
  });
  it("chains, keeps order, and handles nothing", () => {
    expect(mergeTicks([0, 10, 20, 50], 12)).toEqual([[0, 1, 2], [3]]);
    expect(mergeTicks([], 12)).toEqual([]);
  });
});

describe("stepTarget", () => {
  const tops = [100, 500, 900];
  it("goes to the nearest mark below or above the view's top", () => {
    expect(stepTarget(tops, 300, 1, null)).toBe(1);
    expect(stepTarget(tops, 300, -1, null)).toBe(0);
  });
  it("skips a mark the view is already on", () => {
    expect(stepTarget(tops, 500, 1, null)).toBe(2);
    expect(stepTarget(tops, 500, -1, null)).toBe(0);
  });
  it("wraps past either end", () => {
    expect(stepTarget(tops, 950, 1, null)).toBe(0);
    expect(stepTarget(tops, 50, -1, null)).toBe(2);
  });
  it("carries on from the last step when the view has not moved", () => {
    expect(stepTarget(tops, 700, 1, { index: 1, scrollTop: 701 })).toBe(2);
    expect(stepTarget(tops, 700, 1, { index: 2, scrollTop: 700 })).toBe(0);
    expect(stepTarget(tops, 300, 1, { index: 2, scrollTop: 700 })).toBe(1);
  });
  it("has nothing to step to in an empty list", () => {
    expect(stepTarget([], 0, 1, null)).toBeNull();
  });
});

describe("tickFraction", () => {
  it("is the top over the full height, clamped", () => {
    expect(tickFraction(250, 1000)).toBe(0.25);
    expect(tickFraction(2000, 1000)).toBe(1);
    expect(tickFraction(-5, 1000)).toBe(0);
    expect(tickFraction(10, 0)).toBe(0);
  });
});

describe("markTitle", () => {
  const base: Mark = { at: 0, uuid: "u", target: "u", forks: [], bookmarked: false, origin: null, hidden: false };
  it("names each kind", () => {
    expect(markTitle({ ...base, forks: [session({}), session({})] }, "snip", "Default")).toBe("Forked from: snip · 2 forks");
    expect(markTitle({ ...base, bookmarked: true }, "snip", "Default")).toBe("Bookmark: snip");
    expect(markTitle({ ...base, origin: { parent: null, parentId: "p", parentMessage: null } }, "snip", "Default")).toBe(
      "This session was forked from its parent here: snip",
    );
  });
  it("combines kinds and says when the mode hides the message", () => {
    expect(markTitle({ ...base, forks: [session({})], bookmarked: true, hidden: true }, "snip", "Conversation")).toBe(
      "Hidden in Conversation mode: Forked from · Bookmark: snip · 1 fork",
    );
  });
});

describe("turnSnippet", () => {
  it("takes a prompt's text, collapsed and cut to 60", () => {
    expect(turnSnippet(user("u", "line one\n\nline two"))).toBe("line one line two");
    const long = turnSnippet(user("u", "x".repeat(80)));
    expect(long).toHaveLength(60);
    expect(long.endsWith("…")).toBe(true);
  });
  it("takes an assistant's text, else its first tool's name", () => {
    expect(turnSnippet(asst(["a"], [{ type: "tool_call", name: "Bash" }, { type: "text", text: "said" }]))).toBe("said");
    expect(turnSnippet(asst(["a"], [{ type: "tool_call", name: "Bash" }]))).toBe("Bash");
  });
  it("takes a command's or shell entry's command", () => {
    expect(turnSnippet({ type: "command", command: "/clear" } as RenderedTurn)).toBe("/clear");
    expect(turnSnippet({ type: "bash", command: "ls" } as RenderedTurn)).toBe("! ls");
  });
});

describe("isMarkStepKey", () => {
  const key = (code: string, mods: Partial<Record<"metaKey" | "ctrlKey" | "shiftKey" | "altKey", boolean>> = {}) => ({
    metaKey: true,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    code,
    ...mods,
  });
  it("steps with ⌘] and ⌘[", () => {
    expect(isMarkStepKey(key("BracketRight"))).toBe(1);
    expect(isMarkStepKey(key("BracketLeft"))).toBe(-1);
  });
  it("ignores other keys and extra modifiers", () => {
    expect(isMarkStepKey(key("KeyF"))).toBeNull();
    expect(isMarkStepKey(key("BracketRight", { metaKey: false }))).toBeNull();
    expect(isMarkStepKey(key("BracketRight", { shiftKey: true }))).toBeNull();
    expect(isMarkStepKey(key("BracketLeft", { altKey: true }))).toBeNull();
  });
});
