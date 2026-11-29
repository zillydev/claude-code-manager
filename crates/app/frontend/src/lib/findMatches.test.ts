import { describe, it, expect } from "vitest";
import {
  MODEL_FIELDS,
  compareMatches,
  modelMatches,
  parseSegId,
  revealKey,
  sameMatches,
  standInSegId,
  type FindMatch,
} from "./findMatches";
import { toolInputText, toolResultText } from "./toolKinds";
import { compileMatcher } from "./findMatcher";
import { makeSegId } from "./segments";
import { fileChangesText } from "./fileChanges";
import { markdownText } from "../components/markdown";
import type { RenderedTurn } from "../types";

function find(q: string) {
  const m = compileMatcher(q, { caseSensitive: false, wholeWord: false, regex: false });
  if (!m.ok) throw new Error();
  return m.find;
}

const turns: RenderedTurn[] = [
  {
    type: "user", timestamp: null, text: "needle in user text", uuid: "u1",
    edit_index: 0, fork_index: 0, edit_uuid: "u1", fork_uuid: "u1", uuids: ["u1"], editable: true,
  },
  {
    type: "assistant", timestamp: null, model: null, effort: null, uuid: "a1",
    edit_index: 1, fork_index: 1, edit_uuid: "a1", fork_uuid: "a1", uuids: ["a1"], editable: true,
    blocks: [
      { type: "text", text: "needle in markdown" },
      {
        type: "tool_call", id: "t1", name: "Grep", input_summary: "needle",
        input_full: { pattern: "ls needle" },
        result: { text: '{"k":"needle"}', is_error: false },
      },
    ],
  },
  { type: "task_notification", timestamp: null, uuid: "n1", status: "done", summary: "needle summary", result: "needle result" },
];

describe("modelMatches", () => {
  it("only searches collapsed-body fields, with the renderer's transforms", () => {
    const ms = modelMatches(turns, find("needle"));
    expect(ms.map((m) => m.field)).toEqual(["tool-input", "tool-result", "task-result"]);
    // tool-input is the pretty-printed JSON (Grep has no special view), so the
    // offset is inside it
    const input = ms[0];
    expect(toolInputText("Grep", { pattern: "ls needle" }).slice(input.start, input.end)).toBe(
      "needle",
    );
    // tool-result is prettyResultText'd (JSON gets pretty-printed)
    const result = ms[1];
    const pretty = toolResultText({ text: '{"k":"needle"}', is_error: false });
    expect(pretty).toContain("\n"); // it was prettified
    expect(pretty.slice(result.start, result.end)).toBe("needle");
    expect(ms[2]).toMatchObject({ segId: makeSegId(2, null, "task-result"), start: 0, end: 6 });
  });

  it("skips tool calls a mode hides but still searches task results", () => {
    const ms = modelMatches(turns, find("needle"), "hidden");
    expect(ms.map((m) => m.field)).toEqual(["task-result"]);
    expect(modelMatches(turns, find("needle"), "shown")).toEqual(modelMatches(turns, find("needle")));
  });

  it("always searches a peer message's body, as its markdown renders, even without tools", () => {
    const peer: RenderedTurn[] = [
      ...turns,
      {
        type: "peer_message", timestamp: null, uuid: "p1", kind: "subagent", from: "a7c", color: null, tag: null,
        body: "Heads-up: **3 links** moved.\n\n- the needle",
      },
    ];
    const body = markdownText("Heads-up: **3 links** moved.\n\n- the needle");
    const withTools = modelMatches(peer, find("needle"));
    expect(withTools.map((m) => m.field)).toEqual(["tool-input", "tool-result", "task-result", "peer-body"]);
    const [m] = modelMatches(peer, find("needle"), "shown", false);
    expect(m).toMatchObject({ segId: makeSegId(3, null, "peer-body") });
    expect(body.slice(m.start, m.end)).toBe("needle");
    expect(modelMatches(peer, find("3 links"), "shown", false)).toHaveLength(1);
  });

  it("leaves an answered question to the DOM, since its bubble is always on screen", () => {
    const ask: RenderedTurn[] = [
      {
        type: "assistant", timestamp: null, model: null, effort: null, uuid: "a2",
        edit_index: 0, fork_index: 0, edit_uuid: "a2", fork_uuid: "a2", uuids: ["a2"], editable: true,
        blocks: [
          {
            type: "tool_call", id: "t2", name: "AskUserQuestion", input_summary: "",
            input_full: { questions: [{ question: "Pick a needle?", header: "N", options: [{ label: "Yes" }] }] },
            result: { text: 'Your questions have been answered: "Pick a needle?"="Yes". You can now continue.', is_error: false },
          },
          { type: "tool_call", id: "t3", name: "AskUserQuestion", input_summary: "", input_full: { questions: [{ question: "A needle?", options: [{ label: "Y" }] }] }, result: null },
        ],
      },
    ];
    expect(modelMatches(ask, find("needle")).map((m) => [m.blockIndex, m.field])).toEqual([[1, "tool-input"]]);
  });

  it("MODEL_FIELDS names exactly the collapsible text find reads from the model", () => {
    expect([...MODEL_FIELDS].sort()).toEqual([
      "peer-body", "task-result", "tool-changes", "tool-input", "tool-result", "tool-summary",
    ]);
  });

  it("searches an Agent's description and a message's summary in the header, which their bodies leave out", () => {
    const call = (id: string, name: string, input_summary: string, input_full: Record<string, unknown>) =>
      ({ type: "tool_call", id, name, input_summary, input_full, result: null }) as const;
    const own: RenderedTurn[] = [{
      ...(turns[1] as Extract<RenderedTurn, { type: "assistant" }>),
      blocks: [
        call("a", "Agent", "needle task", { description: "needle task", prompt: "go" }),
        call("s", "SendMessage", "needle fixes", { to: "x", summary: "needle fixes", message: "do it" }),
        call("b", "Bash", "ls needle", { command: "ls needle" }),
      ],
    }];
    const ms = modelMatches(own, find("needle")).map((m) => `${m.blockIndex}:${m.field}`);
    expect(ms).toEqual(["0:tool-summary", "1:tool-summary", "2:tool-input"]);
  });

  it("searches the files a command changed, in the text the transcript draws", () => {
    const changes = {
      files: [{ path: "/repo/a.md", created: false, hunks: [{ old_start: 1, old_lines: 1, new_start: 1, new_lines: 1, lines: ["-old", "+needle"] }] }],
      more: 0,
    };
    const bash: RenderedTurn[] = [
      {
        type: "assistant", timestamp: null, model: null, effort: null, uuid: "a2",
        edit_index: 0, fork_index: 0, edit_uuid: "a2", fork_uuid: "a2", uuids: ["a2"], editable: true,
        blocks: [
          {
            type: "tool_call", id: "t2", name: "Bash", input_summary: "sed",
            input_full: { command: "sed -i s/old/new/ a.md" },
            result: { text: "", is_error: false, file_changes: changes },
          },
        ],
      },
    ];
    const ms = modelMatches(bash, find("needle"));
    expect(ms.map((m) => m.segId)).toEqual([makeSegId(0, 0, "tool-changes")]);
    expect(fileChangesText(changes).slice(ms[0].start, ms[0].end)).toBe("needle");
  });
});

describe("toolInputText", () => {
  it("renders file-editing tools as the diff the transcript shows", () => {
    const t = toolInputText("Edit", { old_string: "a\nb", new_string: "a\nB", file_path: "/x" });
    expect(t).toBe("  a\n- b\n+ B");
    // The offsets a match reports must land in THAT text, not in the JSON.
    expect(t.slice(t.indexOf("B"), t.indexOf("B") + 1)).toBe("B");
  });

  it("renders Bash as a shell snippet", () => {
    expect(toolInputText("Bash", { command: "ls -la", description: "list" })).toBe(
      "# list\nls -la",
    );
  });

  it("keeps JSON for tools with no special view", () => {
    expect(toolInputText("Grep", { pattern: "x" })).toBe(JSON.stringify({ pattern: "x" }, null, 2));
  });
});

describe("ordering + keys", () => {
  const mk = (turnIndex: number, blockIndex: number | null, field: FindMatch["field"], start: number): FindMatch => ({
    segId: makeSegId(turnIndex, blockIndex, field), turnIndex, blockIndex, field, start, end: start + 1,
  });

  it("compareMatches sorts by turn, block, field rank, then offset", () => {
    const list = [
      mk(1, 0, "tool-changes", 0),
      mk(1, 0, "tool-result", 0),
      mk(0, null, "user-text", 5),
      mk(1, 0, "tool-input", 9),
      mk(1, 0, "tool-name", 0),
      mk(0, null, "user-text", 1),
      mk(1, 1, "assistant-text", 0),
    ].sort(compareMatches);
    expect(list.map((m) => `${m.turnIndex}:${m.blockIndex}:${m.field}:${m.start}`)).toEqual([
      "0:null:user-text:1",
      "0:null:user-text:5",
      "1:0:tool-name:0",
      "1:0:tool-input:9",
      "1:0:tool-result:0",
      "1:0:tool-changes:0",
      "1:1:assistant-text:0",
    ]);
  });

  it("parseSegId round-trips makeSegId", () => {
    expect(parseSegId(makeSegId(3, 2, "tool-input"))).toEqual({ turnIndex: 3, blockIndex: 2, field: "tool-input" });
    expect(parseSegId(makeSegId(7, null, "user-text"))).toEqual({ turnIndex: 7, blockIndex: null, field: "user-text" });
  });

  it("revealKey addresses the collapsible that must open for a match", () => {
    expect(revealKey(mk(4, 2, "tool-input", 0))).toBe("4:2");
    expect(revealKey(mk(4, 2, "tool-result", 0))).toBe("4:2");
    expect(revealKey(mk(4, 2, "tool-changes", 0))).toBe("4:2");
    expect(revealKey(mk(9, null, "task-result", 0))).toBe("9:task");
    expect(revealKey(mk(6, null, "peer-body", 0))).toBe("6:peer");
    expect(revealKey(mk(3, null, "summary", 0))).toBe("3:summary");
    expect(revealKey(mk(5, 1, "thinking-summary", 0))).toBe("5:1");
    expect(revealKey(mk(9, null, "user-text", 0))).toBeNull();
    expect(revealKey(mk(4, 2, "tool-name", 0))).toBeNull();
  });

  it("standInSegId marks a collapsed body at the line that stays visible", () => {
    expect(standInSegId(mk(4, 2, "tool-input", 0))).toBe("4:2:tool-name");
    expect(standInSegId(mk(4, 2, "tool-result", 0))).toBe("4:2:tool-name");
    expect(standInSegId(mk(4, 2, "tool-changes", 0))).toBe("4:2:tool-name");
    expect(standInSegId(mk(9, null, "task-result", 0))).toBe("9:-:task-summary");
    expect(standInSegId(mk(6, null, "peer-body", 0))).toBe("6:-:peer-from");
    expect(standInSegId(mk(9, null, "user-text", 0))).toBeNull();
  });

  it("sameMatches compares by position, not identity", () => {
    const a = [mk(0, null, "user-text", 1)];
    expect(sameMatches(a, [mk(0, null, "user-text", 1)])).toBe(true);
    expect(sameMatches(a, [mk(0, null, "user-text", 2)])).toBe(false);
    expect(sameMatches(a, [])).toBe(false);
  });
});

describe("terminal output", () => {
  const raw = "\x1b[2m Test Files \x1b[22m \x1b[1m\x1b[32m9 passed\x1b[39m\x1b[22m\x1b[90m (9)\x1b[39m";
  const shown = " Test Files  9 passed (9)";

  it("is searched as the text the transcript shows, escapes stripped", () => {
    const ansiTurns: RenderedTurn[] = [
      {
        type: "assistant", timestamp: null, model: null, effort: null, uuid: "a1",
        edit_index: 0, fork_index: 0, edit_uuid: "a1", fork_uuid: "a1", uuids: ["a1"], editable: true,
        blocks: [
          {
            type: "tool_call", id: "t1", name: "Bash", input_summary: "npm test",
            input_full: { command: "npm test" },
            result: { text: raw, is_error: false },
          },
        ],
      },
      { type: "task_notification", timestamp: null, uuid: "n1", status: "done", summary: "s", result: raw },
    ];
    expect(toolResultText({ text: raw, is_error: false })).toBe(shown);
    const ms = modelMatches(ansiTurns, find("passed (9)"));
    expect(ms.map((m) => m.field)).toEqual(["tool-result", "task-result"]);
    for (const m of ms) expect(shown.slice(m.start, m.end)).toBe("passed (9)");
  });
});
