import { describe, it, expect } from "vitest";
import { appendTurns, patchToolResults, type ToolResultUpdate } from "./toolResults";
import seams from "../../../../core/src/session/testdata/turn-seams.json";
import type { RenderedTurn } from "../types";

const toolCall = (id: string, result: { text: string; is_error: boolean } | null) => ({
  type: "tool_call" as const,
  id,
  name: "Bash",
  input_summary: "cmd",
  input_full: {},
  result,
});

type AssistantTurn = Extract<RenderedTurn, { type: "assistant" }>;

const asstTurn = (blocks: AssistantTurn["blocks"]): RenderedTurn => ({
  type: "assistant",
  timestamp: null,
  model: "claude",
  effort: null,
  blocks,
  uuid: "u1",
  edit_index: 0,
  fork_index: 0,
  edit_uuid: "u1",
  fork_uuid: "u1",
  uuids: ["u1"],
  editable: true,
});

const up = (id: string, text = "out"): ToolResultUpdate => ({
  tool_use_id: id,
  text,
  is_error: false,
});

describe("patchToolResults", () => {
  it("fills a resultless tool_call matching by id", () => {
    const turns = [asstTurn([toolCall("toolu_slow", null)])];
    const next = patchToolResults(turns, [up("toolu_slow", "== output ==")]);
    const t = next[0];
    if (t.type !== "assistant" || t.blocks[0].type !== "tool_call") throw new Error("shape");
    expect(t.blocks[0].result).toEqual({ text: "== output ==", is_error: false });
  });

  it("carries the files a late command changed", () => {
    const file_changes = { files: [{ path: "/a", created: true, hunks: [] }], more: 0 };
    const turns = [asstTurn([toolCall("toolu_sed", null)])];
    const next = patchToolResults(turns, [{ ...up("toolu_sed"), file_changes }]);
    const t = next[0];
    if (t.type !== "assistant" || t.blocks[0].type !== "tool_call") throw new Error("shape");
    expect(t.blocks[0].result?.file_changes).toEqual(file_changes);
  });

  it("never overwrites an existing result (same-batch pairs already embedded)", () => {
    const turns = [asstTurn([toolCall("toolu_a", { text: "original", is_error: false })])];
    const next = patchToolResults(turns, [up("toolu_a", "late duplicate")]);
    const t = next[0];
    if (t.type !== "assistant" || t.blocks[0].type !== "tool_call") throw new Error("shape");
    expect(t.blocks[0].result?.text).toBe("original");
    expect(next).toBe(turns); // untouched → same reference, no re-render
  });

  it("returns the same array when nothing matches", () => {
    const turns = [asstTurn([toolCall("toolu_x", null)])];
    expect(patchToolResults(turns, [up("toolu_other")])).toBe(turns);
    expect(patchToolResults(turns, [])).toBe(turns);
  });

  it("leaves non-matching turns identical (memo-friendly) and patches only the hit", () => {
    const untouched = asstTurn([toolCall("toolu_done", { text: "ok", is_error: false })]);
    const target = asstTurn([toolCall("toolu_slow", null)]);
    const next = patchToolResults([untouched, target], [up("toolu_slow")]);
    expect(next[0]).toBe(untouched); // same reference → memoized Turn skips
    expect(next[1]).not.toBe(target);
  });
});

describe("replace", () => {
  it("overwrites a shown result only when the update says so", () => {
    const turns = [asstTurn([toolCall("t1", { text: "RUNNING", is_error: false })])];
    const done: ToolResultUpdate = { tool_use_id: "t1", text: "built", is_error: false };
    expect(patchToolResults(turns, [done])).toBe(turns);
    const [t] = patchToolResults(turns, [{ ...done, replace: true }]) as AssistantTurn[];
    expect(t.blocks[0]).toMatchObject({ result: { text: "built" } });
  });
});

describe("appendTurns", () => {
  const user: RenderedTurn = { type: "user", timestamp: null, text: "hi", uuid: "p", edit_index: 0, fork_index: 0, edit_uuid: "p", fork_uuid: "p", uuids: ["p"], editable: true };

  it("continues the last assistant turn in an agy session when the new one carries its uuid", () => {
    const shown = [user, asstTurn([toolCall("t1", null)])];
    const more = { ...(asstTurn([{ type: "text", text: "done" }]) as AssistantTurn), uuids: ["u1", "u2"], fork_uuid: "u2" };
    const out = appendTurns(shown, [more], "agy");
    expect(out).toHaveLength(2);
    const last = out[1] as AssistantTurn;
    expect(last.blocks.map((b) => b.type)).toEqual(["tool_call", "text"]);
    expect([last.uuids, last.fork_uuid]).toEqual([["u1", "u2"], "u2"]);
  });

  it("appends any other turn, and a compaction freezes what came before", () => {
    const out = appendTurns([user], [{ type: "compaction", messages_before: 1 }, { ...user, uuid: "q" }], "claude");
    expect(out.map((t) => t.type)).toEqual(["user", "compaction", "user"]);
    expect((out[0] as typeof user).editable).toBe(false);
    expect((out[2] as typeof user).editable).toBe(true);
  });

  it("keeps an agy reply whose head differs apart", () => {
    const a = asstTurn([toolCall("t1", null)]);
    const b = { ...(asstTurn([{ type: "text", text: "done" }]) as AssistantTurn), uuid: "u9", uuids: ["u9"] };
    expect(appendTurns([user, a], [b], "agy")).toHaveLength(3);
  });

  it("joins every recording split into two tail batches at every line into its whole render", () => {
    type Split = { first: RenderedTurn[]; second: RenderedTurn[]; results: ToolResultUpdate[] };
    const table = seams as unknown as Record<string, { whole: RenderedTurn[]; splits: Split[] }>;
    const shown = (turns: RenderedTurn[]) =>
      turns.map((t) => {
        const { edit_index, fork_index, fork_uuid, uuids, editable, ...rest } = t as Record<string, unknown>;
        void [edit_index, fork_index, fork_uuid, uuids, editable];
        return rest;
      });
    let merged = 0;
    for (const [name, { whole, splits }] of Object.entries(table)) {
      for (const [i, { first, second, results }] of splits.entries()) {
        const joined = patchToolResults(appendTurns(first, second, "claude"), results);
        expect([name, i, shown(joined)]).toEqual([name, i, shown(whole)]);
        if (first[first.length - 1]?.type === "assistant" && second[0]?.type === "assistant") merged++;
      }
    }
    expect(Object.keys(table).length).toBeGreaterThan(20);
    expect(merged).toBeGreaterThan(20);
  });
});
