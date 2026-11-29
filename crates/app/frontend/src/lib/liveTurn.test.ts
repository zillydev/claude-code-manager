import { describe, it, expect } from "vitest";
import { heldTable, joinLive, liveBlock, parsePartial } from "./liveTurn";
import type { PendingPrompt, StreamBlock } from "./chat";
import type { RenderedTurn } from "../types";

const block = (over: Partial<StreamBlock>): StreamBlock => ({
  messageId: "m1",
  index: 0,
  kind: "text",
  text: "",
  done: false,
  at: 100,
  effort: null,
  ...over,
});
const prompt = (uuid: string, state: PendingPrompt["state"], takenAt?: number): PendingPrompt => ({ uuid, text: uuid, state, takenAt });

const user = (uuid: string): RenderedTurn => ({
  type: "user",
  timestamp: null,
  text: uuid,
  uuid,
  edit_index: 0,
  fork_index: 0,
  edit_uuid: uuid,
  fork_uuid: uuid,
  uuids: [uuid],
  editable: true,
});
const assistant = (message_ids: string[], blocks: Extract<RenderedTurn, { type: "assistant" }>["blocks"] = []): RenderedTurn => ({
  type: "assistant",
  timestamp: "2026-11-26T09:00:00.000Z",
  model: "claude-opus-5-5",
  effort: "high",
  blocks,
  uuid: "a1",
  edit_index: 0,
  fork_index: 0,
  edit_uuid: "a1",
  fork_uuid: "a1",
  uuids: ["a1"],
  message_ids,
  editable: true,
});

const shape = (tail: RenderedTurn[]) =>
  tail.map((t) =>
    t.type === "assistant" ? `assistant:${t.blocks.map((b) => (b.type === "text" ? b.text : b.type)).join(",")}` : t.type === "user" ? `user:${t.text}` : t.type,
  );

describe("joinLive", () => {
  it("puts a prompt Claude answers next as its user turn, then the reply under one header", () => {
    const j = joinLive([user("u0"), assistant(["m0"])], {
      prompts: [prompt("p1", "started", 50)],
      blocks: [block({ text: "Hello", model: "claude-haiku-5-5", effort: "low" }), block({ index: 1, kind: "tool_use", toolName: "Read", toolId: "t1", inputJson: '{"file_path": "/w/a' })],
    });
    expect(j.continues).toBe(false);
    expect(shape(j.tail)).toEqual(["user:p1", "assistant:Hello,tool_call"]);
    const [u, a] = j.tail;
    expect(u).toMatchObject({ uuid: "p1", uuids: ["p1"], live: true, editable: false, timestamp: new Date(50).toISOString() });
    expect(a).toMatchObject({ model: "claude-haiku-5-5", effort: "low", timestamp: new Date(100).toISOString(), message_ids: ["m1"], live: true });
  });

  it("continues the file's last reply with blocks of a later message", () => {
    const last = assistant(["m0"], [{ type: "text", text: "Plan." }]);
    const j = joinLive([user("u0"), last], { prompts: [], blocks: [block({ messageId: "m1", text: "Done." })] });
    expect(j.continues).toBe(true);
    expect(shape(j.tail)).toEqual(["assistant:Plan.,Done."]);
    // Its actions wait for the reply to settle, as on a reply whose first line has not reached the file.
    expect(j.tail[0]).toMatchObject({ uuid: "a1", model: "claude-opus-5-5", effort: "high", live: true });
  });

  it("leaves out a block whose line the file already holds, whichever arrived first", () => {
    const last = assistant(["m1"], [{ type: "thinking", thinking: "" }]);
    const blocks = [block({ kind: "thinking", done: true }), block({ index: 1, text: "Answer" })];
    expect(shape(joinLive([user("u0"), last], { prompts: [], blocks }).tail)).toEqual(["assistant:thinking,Answer"]);
    const both = assistant(["m1", "m1"], [{ type: "thinking", thinking: "" }, { type: "text", text: "Answer" }]);
    expect(joinLive([user("u0"), both], { prompts: [], blocks }).tail).toEqual([]);
  });

  it("does not fold a prompt sent during a run, and puts one taken mid-reply after the blocks streamed before it", () => {
    const blocks = [block({ text: "first", at: 100 }), block({ messageId: "m2", text: "second", at: 300 })];
    const sending = joinLive([user("u0")], { prompts: [prompt("q", "sending"), prompt("r", "queued")], blocks });
    expect(shape(sending.tail)).toEqual(["assistant:first,second"]);
    const started = joinLive([user("u0")], { prompts: [prompt("q", "started", 200)], blocks });
    expect(shape(started.tail)).toEqual(["assistant:first", "user:q", "assistant:second"]);
  });

  it("joins prompts Claude took with no block between them as one turn under the last one's uuid", () => {
    const j = joinLive([user("u0")], { prompts: [prompt("a", "started", 10), prompt("b", "started", 10)], blocks: [] });
    expect(j.tail).toHaveLength(1);
    expect(j.tail[0]).toMatchObject({ type: "user", text: "a\nb", uuid: "b", uuids: ["b"], merged_uuids: ["a"] });
  });

  it("draws each prompt taken into a running reply as a turn of its own, as the file writes each its own line", () => {
    const mid = (uuid: string): PendingPrompt => ({ ...prompt(uuid, "started", 10), midTurn: true });
    const j = joinLive([user("u0")], { prompts: [mid("a"), mid("b")], blocks: [] });
    expect(shape(j.tail)).toEqual(["user:a", "user:b"]);
    expect(j.tail.some((t) => t.type === "user" && t.merged_uuids)).toBe(false);
  });

  it("keeps a waiting call in its turn, so every block keeps its index", () => {
    const blocks = [block({ kind: "tool_use", toolName: "AskUserQuestion", toolId: "t1", inputJson: "{}" }), block({ index: 1, text: "after" })];
    expect(shape(joinLive([user("u0")], { prompts: [], blocks }).tail)).toEqual(["assistant:tool_call,after"]);
  });

  it("reads only the file's last turn and reuses every block a delta did not touch", () => {
    for (const n of [10, 10_000]) {
      const turns = Array.from({ length: n }, (_, i) => (i % 2 ? assistant([`m${i}`]) : user(`u${i}`)));
      turns.push(user("last"));
      let reads = 0;
      const counted = new Proxy(turns, {
        get(t, k, r) {
          if (typeof k === "string" && /^\d+$/.test(k)) reads++;
          return Reflect.get(t, k, r);
        },
      });
      const first = block({ text: "one" });
      const second = block({ index: 1, text: "tw" });
      const before = joinLive(counted, { prompts: [], blocks: [first, second] });
      reads = 0;
      const after = joinLive(counted, { prompts: [], blocks: [first, { ...second, text: "two" }] });
      expect(reads).toBe(1);
      expect(shape(after.tail)).toEqual(["assistant:one,two"]);
      const [b, a] = [before.tail[0], after.tail[0]];
      if (b.type !== "assistant" || a.type !== "assistant") throw new Error("not a reply");
      expect(a.blocks[0]).toBe(b.blocks[0]);
      expect(joinLive(counted, { prompts: [], blocks: [first, { ...second, text: "two" }] }).tail[0]).not.toBe(a);
      const same = { prompts: [], blocks: [first, second] };
      expect(joinLive(counted, same).tail[0]).toBe(joinLive(counted, same).tail[0]);
    }
  });
});

describe("liveBlock", () => {
  it("draws a block as the block its line will hold", () => {
    expect(liveBlock(block({ kind: "thinking" }))).toEqual({ type: "thinking", thinking: "", live: true });
    expect(liveBlock(block({ kind: "thinking", text: " A plan. " }))).toEqual({ type: "thinking_summary", text: "A plan.", live: true });
    expect(liveBlock(block({ kind: "tool_use", toolName: "Edit", toolId: "t", inputJson: '{"file_path": "/w/notes.txt", "old_str' }))).toEqual({
      type: "tool_call",
      id: "t",
      name: "Edit",
      input_summary: "/w/notes.txt",
      input_full: { file_path: "/w/notes.txt" },
      result: null,
      streaming: true,
      live: true,
    });
  });

  it("is the same object for the same block", () => {
    const b = block({ text: "x" });
    expect(liveBlock(b)).toBe(liveBlock(b));
  });
});

describe("parsePartial", () => {
  it.each([
    ["", {}],
    ["{", {}],
    ['{"command": "echo', { command: "echo" }],
    ['{"command": "echo hi", "descr', { command: "echo hi" }],
    ['{"command": "echo hi", "description":', { command: "echo hi" }],
    ['{"command": "echo hi", "description": ', { command: "echo hi" }],
    ['{"command": "echo hi",', { command: "echo hi" }],
    ['{"a": "say \\"hi\\', { a: 'say "hi' }],
    ['{"a": "x\\u00', { a: "x" }],
    ['{"edits": [{"old": "a", "new": "b"}, {"old": "c', { edits: [{ old: "a", new: "b" }, { old: "c" }] }],
    ['{"n": 1', { n: 1 }],
    ['{"n": 1.', {}],
    ['{"n": -', {}],
    ['{"ok": tru', {}],
    ['{"ok": true', { ok: true }],
    ['{"v": null, "w": fal', { v: null }],
    ['{"lines": ["a", "b', { lines: ["a", "b"] }],
    ["[1, 2", {}],
    ["not json", {}],
  ])("%s", (json, want) => {
    expect(parsePartial(json)).toEqual(want);
  });
});

describe("heldTable", () => {
  it.each([
    ["Some text", "Some text"],
    ["Intro\n\n| Fruit | Co", "Intro\n\n"],
    ["Intro\n\n| Fruit | Colour |\n", "Intro\n\n"],
    ["Intro\n\n| Fruit | Colour |\n|---|-", "Intro\n\n"],
    ["Intro\n\n| Fruit | Colour |\n|---|---|\n", "Intro\n\n| Fruit | Colour |\n|---|---|\n"],
    ["Intro\n\n| Fruit | Colour |\n|:--|--:|\n| App", "Intro\n\n| Fruit | Colour |\n|:--|--:|\n| App"],
    ["| a |\n\nafter", "| a |\n\nafter"],
    ["Here:\n```\n| grep foo\n", "Here:\n```\n| grep foo\n"],
    ["Here:\n```sh\nls | wc\n| tee x", "Here:\n```sh\nls | wc\n| tee x"],
    ["Here:\n~~~~\n```\n| x", "Here:\n~~~~\n```\n| x"],
    ["```\ncode\n```\n\n| Fruit | Co", "```\ncode\n```\n\n"],
  ])("%j", (text, want) => {
    expect(heldTable(text)).toBe(want);
  });
});

describe("joinLive: a command", () => {
  const listed = (text: string) => /^\/(context|slash-cmd)\b/.test(text);
  const cmdPrompt = (uuid: string, text: string, takenAt = 5): PendingPrompt => ({ uuid, text, state: "started", takenAt });
  const command = (uuid: string, text: string): RenderedTurn => ({ type: "command", timestamp: null, command: text, uuids: [uuid] });

  it("joins a listed command prompt as a command turn holding its output", () => {
    const j = joinLive([user("u0")], {
      prompts: [cmdPrompt("p", "/context")],
      blocks: [],
      outputs: [{ uuid: "o", prompt: "p", text: "## Context" }],
      isCommand: listed,
    });
    expect(j.tail).toMatchObject([{ type: "command", command: "/context", output: "## Context", uuids: ["p", "o"] }]);
    expect(j.continues).toBe(false);
  });

  it("joins a prompt the list does not hold as the user's, drawing no output under it", () => {
    const j = joinLive([user("u0")], {
      prompts: [cmdPrompt("p", "/nope")],
      blocks: [],
      outputs: [{ uuid: "o", prompt: "p", text: "printed" }],
      isCommand: listed,
    });
    expect(j.tail).toMatchObject([{ type: "user", text: "/nope" }]);
    expect(JSON.stringify(j.tail)).not.toContain("printed");
  });

  it("keeps a command turn apart from the prompts around it, and the reply after it a reply", () => {
    const j = joinLive([user("u0")], {
      prompts: [cmdPrompt("p", "/slash-cmd hi", 5)],
      blocks: [block({ messageId: "m1", text: "commanded hi", at: 6 })],
      isCommand: listed,
    });
    expect(j.tail.map((t) => t.type)).toEqual(["command", "assistant"]);
  });

  it("puts an output under the file's command once the file has the command but not yet its output", () => {
    const j = joinLive([user("u0"), command("p", "/context")], { prompts: [], blocks: [], outputs: [{ uuid: "o", prompt: "p", text: "## Context" }], isCommand: listed });
    expect(j.continues).toBe(true);
    expect(j.tail).toMatchObject([{ type: "command", command: "/context", output: "## Context", uuids: ["p", "o"] }]);
  });

  it("builds the same command turn object while nothing it holds changed", () => {
    const input = { prompts: [cmdPrompt("p", "/context")], blocks: [], outputs: [{ uuid: "o", prompt: "p", text: "x" }], isCommand: listed };
    expect(joinLive([], input).tail[0]).toBe(joinLive([], { ...input }).tail[0]);
  });
});
