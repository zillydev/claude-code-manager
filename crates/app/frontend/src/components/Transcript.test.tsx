import { describe, it, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { Turn } from "./Transcript";
import { DEFAULT_MODE, modeById } from "../lib/appearance";
import type { RenderedBlock, RenderedTurn } from "../types";

const noop = () => {};
const none: ReadonlySet<string> = new Set();

const reply = (blocks: RenderedBlock[]): RenderedTurn => ({
  type: "assistant",
  timestamp: "2026-11-26T09:00:00.000Z",
  model: "claude-opus-5-5",
  effort: null,
  blocks,
  uuid: "a1",
  edit_index: 0,
  fork_index: 0,
  edit_uuid: "a1",
  fork_uuid: "a1",
  uuids: ["a1"],
  editable: true,
});
const call = (id: string, name = "Bash"): RenderedBlock => ({
  type: "tool_call",
  id,
  name,
  input_summary: "ls",
  input_full: { command: "ls" },
  result: null,
});

const draw = (turn: RenderedTurn, over: Partial<Parameters<typeof Turn>[0]> = {}) =>
  renderToStaticMarkup(
    <Turn
      turn={turn}
      turnIndex={3}
      onFork={noop}
      bookmarked={false}
      onToggleBookmark={noop}
      forkPending={false}
      imageCopy={null}
      onCopyImage={noop}
      revealedKeys={none}
      mode={DEFAULT_MODE}
      modeSeq={0}
      {...over}
    />,
  );

describe("Turn", () => {
  it("draws no header over a reply that draws nothing", () => {
    expect(draw(reply([{ type: "thinking", thinking: "" }]))).toBe("");
    expect(draw(reply([call("t1", "AskUserQuestion")]), { waiting: new Set(["t1"]) })).toBe("");
    expect(draw(reply([{ type: "thinking", thinking: "" }, { type: "text", text: "hi" }]))).toContain("data-turn-head");
  });

  it("draws nothing for a call a request waits on, and the block after it keeps its place", () => {
    const html = draw(reply([call("t1"), { type: "text", text: "after" }]), { waiting: new Set(["t1"]) });
    expect(html).not.toContain("tool-name");
    expect(html).toContain('data-seg-id="3:1:assistant-text"');
    expect(draw(reply([call("t1")]), { waiting: new Set(["t1"]) })).toBe("");
  });

  it("draws a question nothing waits on as its row, whatever turn it is in", () => {
    expect(draw(reply([call("t1", "AskUserQuestion")]))).toContain("tool-name");
    expect(draw(reply([call("t1", "AskUserQuestion")]), { running: true }), "the last reply, with nothing in the dock").toContain("tool-name");
    expect(draw(reply([call("t1", "AskUserQuestion")]), { waiting: new Set(["t2"]) }), "another call waits").toContain("tool-name");
  });

  it("shows nothing where a running call's result goes, and (no result) once its reply has ended", () => {
    const everything = modeById("everything");
    expect(draw(reply([call("t1")]), { mode: everything, running: true })).not.toContain("no result");
    expect(draw(reply([call("t1")]), { mode: everything })).toContain("(no result)");
    expect(draw(reply([call("t1")]), { mode: modeById("inputs") })).toContain("output · no result");
    expect(draw(reply([call("t1")]), { mode: modeById("inputs"), running: true })).not.toContain("no result");
  });

  it("draws an interrupt as an outcome row in Claude's column, tucked under a reply", () => {
    const stop: RenderedTurn = { type: "interrupted", timestamp: "2026-11-26T09:01:00.000Z", uuids: ["i1"] };
    const html = draw(stop);
    expect(html).toContain("data-turn-interrupted");
    expect(html).toContain('data-msg-uuids="i1"');
    expect(html).toContain("⎿");
    expect(html).toContain("Stopped by you");
    expect(html).not.toContain("-mt-2");
    expect(html).not.toContain("data-seg-id");
    expect(draw(stop, { tucked: true })).toContain("-mt-2");
  });

  it("marks a live turn's blocks and keeps its actions' box with nothing in it to reach", () => {
    const live = reply([{ type: "text", text: "so far", live: true }]) as Extract<RenderedTurn, { type: "assistant" }>;
    const html = draw({ ...live, live: true, uuid: "", uuids: [] });
    expect(html).toContain('data-chat-live="true" data-chat-block="text"');
    expect(html).toContain("inert");
    expect(html).not.toContain("data-msg-uuids");
  });

  it("names the compaction in a sentence", () => {
    expect(draw({ type: "compaction", messages_before: 12 })).toContain("Conversation compacted · 12 messages above");
  });
});
