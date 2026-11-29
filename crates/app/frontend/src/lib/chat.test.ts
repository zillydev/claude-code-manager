import { describe, it, expect } from "vitest";
import { chatReducer, initialChat, isBehind, liveView, type ChatAction, type ChatEvent, type ChatState, type PendingPrompt, type StreamBlock } from "./chat";

const ev = (event: ChatEvent): ChatAction => ({ type: "event", event });
const run = (actions: ChatAction[], from: ChatState = initialChat): ChatState => actions.reduce(chatReducer, from);
const live = (over: Partial<ChatState> = {}): ChatState => ({ ...initialChat, host: "live", ...over });

const block = (over: Partial<StreamBlock>): StreamBlock => ({ messageId: "m1", index: 0, kind: "text", text: "", done: true, at: 0, effort: null, ...over });
const question = ev({
  type: "question",
  request_id: "r1",
  tool_use_id: "t1",
  questions: [{ question: "Which?", header: "Pick", options: [{ label: "A", description: "" }], multiSelect: false }],
});

const permission = ev({ type: "permission", request_id: "r2", tool_use_id: "t2", tool_name: "Bash", input: { command: "rm" }, reason: "unsafe" });

describe("chatReducer: when Claude takes a prompt", () => {
  const send = (uuid: string, at: number): ChatAction => ({ type: "send", uuid, text: uuid, at });
  const queue = (uuid: string, state: "queued" | "started" | "completed"): Extract<ChatAction, { type: "event" }> => ({
    type: "event",
    event: { type: "queue", uuid, state },
  });
  const taken = (s: ChatState) => s.prompts.map((p) => [p.uuid, p.state, p.takenAt]);

  it("takes a prompt sent while idle with nothing ahead of it at its send, and keeps that time when it starts", () => {
    const s = run([send("p1", 10), ev({ type: "state", state: "running" }), queue("p1", "queued"), { ...queue("p1", "started"), at: 99 }]);
    expect(taken(s)).toEqual([["p1", "started", 10]]);
  });

  it("takes a prompt sent while a turn runs when it starts", () => {
    const s = run([send("p1", 10), ev({ type: "state", state: "running" }), send("p2", 20), queue("p2", "queued")]);
    expect(taken(s)).toEqual([["p1", "sending", 10], ["p2", "queued", undefined]]);
    expect(taken(chatReducer(s, { ...queue("p2", "started"), at: 30 }))[1]).toEqual(["p2", "started", 30]);
  });

  it("does not take a prompt sent while another is still being sent, even when idle", () => {
    expect(taken(run([send("p1", 10), send("p2", 11)]))[1]).toEqual(["p2", "sending", undefined]);
  });

  it("marks a prompt taken while a reply streams as taken mid-turn, and one taken at a turn's start or put back as not", () => {
    const streaming = [send("p1", 10), ev({ type: "state", state: "running" }), ev({ type: "stream_start", message_id: "m1" }), send("p2", 11), send("p3", 12)];
    const s = run([...streaming, queue("p2", "started"), queue("p3", "started")]);
    expect(s.prompts.map((p) => p.midTurn ?? false)).toEqual([false, true, true]);
    expect(run([queue("p3", "queued")], s).prompts[2].midTurn).toBeUndefined();
    const ended = run([...streaming, ev({ type: "result", ok: true, subtype: "success", text: null, local: false }), queue("p2", "started"), queue("p3", "started")]);
    expect(ended.prompts.map((p) => p.midTurn ?? false)).toEqual([false, false, false]);
  });

  it("clears the time of a prompt put back behind the turn", () => {
    const s = run([send("p1", 10), ev({ type: "state", state: "running" }), { ...queue("p1", "started"), at: 12 }, queue("p1", "queued")]);
    expect(taken(s)).toEqual([["p1", "queued", undefined]]);
  });

  it("isBehind: sending or queued and not taken", () => {
    const p = (state: PendingPrompt["state"], takenAt?: number): PendingPrompt => ({ uuid: "u", text: "t", state, takenAt });
    expect([p("sending"), p("queued"), p("sending", 1), p("started", 1), p("done")].map(isBehind)).toEqual([true, true, false, false, false]);
  });

  it("makes a prompt put back behind the turn a row again", () => {
    const s = run([send("p1", 10), ev({ type: "state", state: "running" }), send("p2", 11), queue("p2", "queued"), queue("p2", "started")]);
    expect(isBehind(s.prompts[1])).toBe(false);
    expect(isBehind(run([queue("p2", "queued")], s).prompts[1])).toBe(true);
  });

  it("restores a reloaded page's prompts: Claude's in the transcript from their time, the rest behind, leaving those the state already has", () => {
    const restore = (uuid: string, text: string, started = false, at?: number) => ({ uuid, text, started, ...(at === undefined ? {} : { at }) });
    const s = run([
      send("p1", 10),
      { type: "restore_prompts", prompts: [restore("p1", "kept"), { ...restore("t1", "taken", true, 20), mid_turn: true }, restore("n1", "next", false, 30), restore("q1", "one"), restore("q2", "two")] },
    ]);
    expect(taken(s)).toEqual([["p1", "sending", 10], ["t1", "started", 20], ["n1", "sending", 30], ["q1", "queued", undefined], ["q2", "queued", undefined]]);
    expect(s.prompts.map(isBehind)).toEqual([false, false, false, true, true]);
    expect(s.prompts.map((p) => p.midTurn ?? false)).toEqual([false, true, false, false, false]);
    expect(run([{ type: "restore_prompts", prompts: [] }], s)).toBe(s);
  });

  it("restores a host that has said nothing as starting, and leaves a live one live", () => {
    expect(run([{ type: "restore_starting" }]).host).toBe("starting");
    const up = live();
    expect(run([{ type: "restore_starting" }], up)).toBe(up);
  });
});

describe("chatReducer: a block's stamps", () => {
  it("carries its message's model, the time its block_start was stamped with and the effort the host stamped", () => {
    const s = run([
      ev({ type: "stream_start", message_id: "m1", model: "claude-haiku-5-5" }),
      { type: "event", event: { type: "block_start", index: 0, block: { kind: "text" }, effort: "high" }, at: 42 },
      ev({ type: "stream_start", message_id: "m2" }),
      ev({ type: "block_start", index: 0, block: { kind: "text" } }),
    ]);
    expect(s.stream[0]).toMatchObject({ model: "claude-haiku-5-5", at: 42, effort: "high" });
    expect(s.stream[1].model).toBeUndefined();
    expect(s.stream[1].effort).toBeNull();
  });
});

describe("chatReducer: sending", () => {
  it("adds a sending prompt, starts a host that has none, and clears the error and the last turn's unfinished blocks, not the outputs", () => {
    const outputs = [{ uuid: "o", prompt: "p0", text: "x" }];
    const s = chatReducer(
      { ...initialChat, outputs, error: { text: "e", detail: null }, stream: [block({ done: false })] },
      { type: "send", uuid: "p1", text: "hi", at: 1 },
    );
    expect(s.host).toBe("starting");
    expect(s.prompts).toEqual([{ uuid: "p1", text: "hi", state: "sending", takenAt: 1 }]);
    expect(s.outputs).toBe(outputs);
    expect(s.error).toBeNull();
    expect(s.stream).toEqual([]);
  });

  it("sends after an exit by starting again", () => {
    expect(chatReducer({ ...initialChat, host: "exited" }, { type: "send", uuid: "p", text: "x", at: 1 }).host).toBe("starting");
  });

  it("keeps a live host live, and keeps the running turn's stream when a prompt is queued mid-turn", () => {
    const s = chatReducer(live({ run: "running", stream: [block({})] }), { type: "send", uuid: "p", text: "x", at: 1 });
    expect(s.host).toBe("live");
    expect(s.stream).toHaveLength(1);
  });

  it("send_failed removes the prompt, sets error and returns a starting host to none", () => {
    const s = run([
      { type: "send", uuid: "p1", text: "hi", at: 1 },
      { type: "send_failed", uuid: "p1", error: "busy", detail: "raw" },
    ]);
    expect(s.prompts).toEqual([]);
    expect(s.error).toEqual({ text: "busy", detail: "raw" });
    expect(s.host).toBe("none");
  });

  it("start_failed removes the prompt and returns a starting host to none, leaving error to the failure", () => {
    const s = run([
      { type: "send", uuid: "p1", text: "hi", at: 1 },
      { type: "start_failed", uuid: "p1", detail: "No such file or directory (os error 2)" },
    ]);
    expect(s.prompts).toEqual([]);
    expect(s.host).toBe("none");
    expect(s.error).toBeNull();
    expect(s.failure).toMatchObject({ kind: "start", detail: "No such file or directory (os error 2)" });
  });

  it("send_failed leaves a live host live", () => {
    const s = run([{ type: "send", uuid: "p1", text: "hi", at: 1 }, { type: "send_failed", uuid: "p1", error: "no", detail: null }], live());
    expect(s.host).toBe("live");
  });
});

describe("chatReducer: events", () => {
  it("state sets run and makes the host live", () => {
    const s = run([{ type: "send", uuid: "p", text: "x", at: 1 }, ev({ type: "state", state: "running" })]);
    expect(s.host).toBe("live");
    expect(s.run).toBe("running");
  });

  it("queue updates the prompt on queued and started, keeps a completed one as done, and removes a cancelled one", () => {
    const sent = run([{ type: "send", uuid: "a", text: "1", at: 1 }, { type: "send", uuid: "b", text: "2", at: 1 }], live());
    const q = run([ev({ type: "queue", uuid: "a", state: "started" }), ev({ type: "queue", uuid: "b", state: "queued" })], sent);
    expect(q.prompts.map((p) => p.state)).toEqual(["started", "queued"]);
    const done = run([ev({ type: "queue", uuid: "a", state: "completed" }), ev({ type: "queue", uuid: "b", state: "cancelled" })], q);
    expect(done.prompts).toEqual([{ uuid: "a", text: "1", state: "done", takenAt: 1 }]);
    expect(liveView(done, new Set(["a"])).prompts).toEqual([]);
    const next = run([{ type: "send", uuid: "c", text: "3", at: 1 }], done);
    expect(next.prompts.map((p) => p.uuid)).toEqual(["c"]);
  });

  it("builds a full turn from events and hands every block over", () => {
    const s = run([
      { type: "send", uuid: "p", text: "hi", at: 1 },
      ev({ type: "state", state: "running" }),
      ev({ type: "queue", uuid: "p", state: "started" }),
      ev({ type: "stream_start", message_id: "m1" }),
      ev({ type: "block_start", index: 0, block: { kind: "thinking" } }),
      ev({ type: "thinking_delta", index: 0, text: "hm" }),
      ev({ type: "thinking_delta", index: 0, text: "m" }),
      ev({ type: "block_stop", index: 0 }),
      ev({ type: "message", uuid: "u0", message_id: "m1" }),
      ev({ type: "block_start", index: 1, block: { kind: "text" } }),
      ev({ type: "text_delta", index: 1, text: "Hel" }),
      ev({ type: "text_delta", index: 1, text: "lo" }),
      ev({ type: "block_stop", index: 1 }),
      ev({ type: "block_start", index: 2, block: { kind: "tool_use", id: "tu1", name: "Bash" } }),
      ev({ type: "tool_input_delta", index: 2, partial_json: '{"command":' }),
      ev({ type: "tool_input_delta", index: 2, partial_json: '"ls"}' }),
      ev({ type: "block_stop", index: 2 }),
      ev({ type: "message", uuid: "u1", message_id: "m1" }),
      ev({ type: "message", uuid: "u2", message_id: "m1" }),
      ev({ type: "stream_start", message_id: "m2" }),
      ev({ type: "block_start", index: 0, block: { kind: "text" } }),
      ev({ type: "text_delta", index: 0, text: "Done" }),
      ev({ type: "block_stop", index: 0 }),
      ev({ type: "message", uuid: "u3", message_id: "m2" }),
      ev({ type: "queue", uuid: "p", state: "completed" }),
      ev({ type: "result", ok: true, subtype: "success", text: null, local: false }),
      ev({ type: "state", state: "idle" }),
    ]);
    expect(s.run).toBe("idle");
    expect(s.prompts).toEqual([{ uuid: "p", text: "hi", state: "done", takenAt: 1 }]);
    expect(s.outputs).toEqual([]);
    expect(s.stream).toEqual([
      { messageId: "m1", index: 0, kind: "thinking", text: "hmm", done: true, uuid: "u0", at: 0, effort: null },
      { messageId: "m1", index: 1, kind: "text", text: "Hello", done: true, uuid: "u1", at: 0, effort: null },
      { messageId: "m1", index: 2, kind: "tool_use", text: "", toolName: "Bash", toolId: "tu1", inputJson: '{"command":"ls"}', done: true, uuid: "u2", at: 0, effort: null },
      { messageId: "m2", index: 0, kind: "text", text: "Done", done: true, uuid: "u3", at: 0, effort: null },
    ]);
  });

  it("message gives its uuid to the oldest stopped block of that message without one", () => {
    const s = run(
      [ev({ type: "message", uuid: "u", message_id: "m1" })],
      live({
        stream: [
          block({ messageId: "m0", index: 0 }),
          block({ index: 0, uuid: "had" }),
          block({ index: 1, done: false }),
          block({ index: 2 }),
          block({ index: 3 }),
        ],
      }),
    );
    expect(s.stream.map((b) => b.uuid)).toEqual([undefined, "had", undefined, "u", undefined]);
  });

  it("an interrupted turn drops the block that never got a uuid at result", () => {
    const s = run(
      [
        ev({ type: "stream_start", message_id: "m1" }),
        ev({ type: "block_start", index: 0, block: { kind: "text" } }),
        ev({ type: "text_delta", index: 0, text: "a" }),
        ev({ type: "block_stop", index: 0 }),
        ev({ type: "message", uuid: "u0", message_id: "m1" }),
        ev({ type: "block_start", index: 1, block: { kind: "text" } }),
        ev({ type: "text_delta", index: 1, text: "half" }),
        ev({ type: "result", ok: false, subtype: "error_during_execution", text: null, local: false }),
      ],
      live({ run: "running" }),
    );
    expect(s.stream.map((b) => b.uuid)).toEqual(["u0"]);
    expect(s.outputs).toEqual([]);
  });

  it("result sets nothing in the live area: a local command's text is its command_output's; a failure's is the failure's", () => {
    const s = run([ev({ type: "result", ok: true, subtype: "success", text: "Context: 12%", local: true })], live());
    expect(s.outputs).toEqual([]);
    const f = run([ev({ type: "result", ok: false, subtype: "error_max_turns", text: "boom", local: false })], live());
    expect(f.failure).toMatchObject({ kind: "turn", error: null, text: "boom" });
  });

  it("question and permission append requests, oldest first, ignoring a repeated id", () => {
    const s = run([question, permission, question], live({ run: "requires_action" }));
    expect(s.requests).toEqual([
      expect.objectContaining({ kind: "question", requestId: "r1", toolUseId: "t1" }),
      { kind: "permission", requestId: "r2", toolUseId: "t2", toolName: "Bash", input: { command: "rm" }, reason: "unsafe" },
    ]);
  });

  it("request_cancelled and answered remove only their own request", () => {
    const s = run([question, permission], live({ run: "requires_action" }));
    expect(run([ev({ type: "request_cancelled", request_id: "other" })], s)).toBe(s);
    expect(run([ev({ type: "request_cancelled", request_id: "r1" })], s).requests.map((r) => r.requestId)).toEqual(["r2"]);
    const answered = chatReducer(s, { type: "answered", requestId: "r1" });
    expect(answered.requests.map((r) => r.requestId)).toEqual(["r2"]);
    expect(chatReducer(answered, { type: "answered", requestId: "r1" })).toBe(answered);
  });

  it("leaving requires_action clears every request; staying in it keeps them", () => {
    const q = run([ev({ type: "state", state: "requires_action" }), question, permission], live({ run: "running" }));
    expect(run([ev({ type: "state", state: "requires_action" })], q).requests).toHaveLength(2);
    const back = run([ev({ type: "state", state: "running" })], q);
    expect(back.run).toBe("running");
    expect(back.requests).toEqual([]);
  });

  it("an exit by itself ends the host and is a crash, never a send's error", () => {
    const s = run(
      [{ type: "send", uuid: "p", text: "x", at: 1 }, question, ev({ type: "exit", code: 1, stderr: "fatal: bad\n", closed: false })],
      live({ run: "running" }),
    );
    expect(s.host).toBe("exited");
    expect(s.run).toBe("idle");
    expect(s.requests).toEqual([]);
    expect(s.prompts).toEqual([]);
    expect(s.error).toBeNull();
    expect(s.failure).toMatchObject({ kind: "crash", detail: "fatal: bad", during: true });
  });

  it("an exit ccm made ends the host and says nothing", () => {
    const s = run([ev({ type: "exit", code: null, stderr: "Killed\n", closed: true })], live());
    expect(s.host).toBe("exited");
    expect(s.failure).toBeNull();
  });

  it("an api_error makes the host live and is the failure; the next send clears it", () => {
    const failed = run(
      [
        { type: "send", uuid: "p", text: "x", at: 1 },
        ev({ type: "api_error", error: "server_error", status: 500, stop_reason: null, resets_at: null, limit: null, text: "API Error: 500", prompts: ["x"] }),
      ],
    );
    expect(failed.host).toBe("live");
    expect(failed.failure).toMatchObject({ kind: "turn", error: "server_error", prompts: ["x"] });
    expect(run([{ type: "send", uuid: "q", text: "continue", at: 2 }], failed).failure).toBeNull();
  });
});

describe("chatReducer: handed_over", () => {
  const turn = (): ChatState =>
    run(
      [
        { type: "send", uuid: "p", text: "hi", at: 1 },
        ev({ type: "state", state: "running" }),
        ev({ type: "stream_start", message_id: "m1" }),
        ev({ type: "block_start", index: 0, block: { kind: "text" } }),
        ev({ type: "text_delta", index: 0, text: "a" }),
        ev({ type: "block_stop", index: 0 }),
        ev({ type: "message", uuid: "u0", message_id: "m1" }),
        ev({ type: "block_start", index: 1, block: { kind: "text" } }),
        ev({ type: "text_delta", index: 1, text: "b" }),
        ev({ type: "block_stop", index: 1 }),
        ev({ type: "message", uuid: "u1", message_id: "m1" }),
        ev({ type: "queue", uuid: "p", state: "completed" }),
        ev({ type: "result", ok: true, subtype: "success", text: null, local: false }),
        ev({ type: "state", state: "idle" }),
      ],
      live(),
    );

  it("send right after result keeps the blocks with a uuid until handed_over retires them", () => {
    const sent = chatReducer(turn(), { type: "send", uuid: "p2", text: "next", at: 1 });
    expect(sent.stream.map((b) => b.uuid)).toEqual(["u0", "u1"]);
    expect(liveView(sent, new Set(["p", "u0"])).blocks.map((b) => b.uuid)).toEqual(["u1"]);
    const settled = chatReducer(sent, { type: "handed_over", shown: new Set(["p", "u0", "u1"]) });
    expect(settled.stream).toEqual([]);
    expect(settled.prompts.map((p) => p.uuid)).toEqual(["p2"]);
  });

  it("retires what liveView no longer draws, including an earlier block the transcript skipped", () => {
    const s = chatReducer(turn(), { type: "handed_over", shown: new Set(["u1"]) });
    expect(s.stream).toEqual([]);
    expect(s.prompts.map((p) => p.uuid)).toEqual(["p"]);
    expect(chatReducer(s, { type: "handed_over", shown: new Set(["p"]) }).prompts).toEqual([]);
  });

  it("returns the identical state when there is nothing to retire", () => {
    const s = turn();
    expect(chatReducer(s, { type: "handed_over", shown: new Set() })).toBe(s);
    expect(chatReducer(s, { type: "handed_over", shown: new Set(["unrelated"]) })).toBe(s);
  });
});

describe("liveView", () => {
  const state = live({
    prompts: [
      { uuid: "p1", text: "a", state: "started" },
      { uuid: "p2", text: "b", state: "queued" },
    ],
    stream: [block({ index: 0, uuid: "u0" }), block({ index: 1, uuid: "u1" }), block({ index: 2, uuid: "u2" }), block({ index: 3, done: false })],
  });

  it("draws everything while nothing is shown", () => {
    const v = liveView(state, new Set());
    expect(v.prompts.map((p) => p.uuid)).toEqual(["p1", "p2"]);
    expect(v.blocks.map((b) => b.index)).toEqual([0, 1, 2, 3]);
  });

  it("drops a prompt once its uuid is shown", () => {
    expect(liveView(state, new Set(["p1"])).prompts.map((p) => p.uuid)).toEqual(["p2"]);
  });

  it("drops a block once its own uuid is shown", () => {
    expect(liveView(state, new Set(["u0"])).blocks.map((b) => b.index)).toEqual([1, 2, 3]);
  });

  it("a later block shown hides an earlier one the transcript never drew", () => {
    expect(liveView(state, new Set(["u1"])).blocks.map((b) => b.index)).toEqual([2, 3]);
    expect(liveView(state, new Set(["u2"])).blocks.map((b) => b.index)).toEqual([3]);
  });
});

describe("chatReducer: a command's output", () => {
  const send = (uuid: string, text: string, at = 1): ChatAction => ({ type: "send", uuid, text, at });
  const started = (uuid: string): ChatAction => ev({ type: "queue", uuid, state: "started" });
  const out = (uuid: string, text = "printed"): ChatAction => ev({ type: "command_output", uuid, text });
  const result = ev({ type: "result", ok: true, subtype: "success", text: null, local: true });
  const outputs = (s: ChatState) => s.outputs.map((o) => [o.uuid, o.prompt, o.text]);

  it("goes under the command prompt last started, once per uuid", () => {
    const s = run([send("p", "/context"), started("p"), out("o1", "## Context"), out("o1", "## Context"), result]);
    expect(outputs(s)).toEqual([["o1", "p", "## Context"]]);
  });

  it("belongs only to a command prompt: a message's turn prints none", () => {
    expect(run([send("p", "hello /context"), started("p"), out("o1")]).outputs).toEqual([]);
    expect(run([send("p", "/usr/bin is that a folder?"), started("p"), out("o1")]).outputs).toEqual([]);
  });

  it("a menu switch's replay after a streamed block is dropped: the reply stays one (model's probe E)", () => {
    const s = run([
      send("p", "/slash-cmd go"),
      started("p"),
      ev({ type: "stream_start", message_id: "m1" }),
      ev({ type: "block_start", index: 0, block: { kind: "text" } }),
      out("set", "Set model to Sonnet 5.5"),
    ]);
    expect(s.outputs).toEqual([]);
  });

  it("an idle switch after a command's turn has ended is dropped, not put under that command", () => {
    const s = run([send("p", "/context"), started("p"), out("o1"), result, ev({ type: "state", state: "idle" }), out("set", "Set model to Sonnet 5.5")]);
    expect(outputs(s)).toEqual([["o1", "p", "printed"]]);
  });

  it("a queued command's output goes under it once it starts, not under the turn it waited behind", () => {
    const s = run([
      send("a", "/slash-cmd one"),
      started("a"),
      ev({ type: "stream_start", message_id: "m1" }),
      ev({ type: "block_start", index: 0, block: { kind: "text" } }),
      send("b", "/context", 2),
      ev({ type: "result", ok: true, subtype: "success", text: null, local: false }),
      started("b"),
      out("o1"),
    ]);
    expect(outputs(s)).toEqual([["o1", "b", "printed"]]);
  });

  it("leaves once the transcript shows its line, and all go with the host", () => {
    const s = run([send("p", "/context"), started("p"), out("o1"), out("o2")]);
    expect(outputs(run([{ type: "handed_over", shown: new Set(["o1"]) }], s))).toEqual([["o2", "p", "printed"]]);
    expect(run([ev({ type: "exit", code: 0, stderr: "", closed: false })], s).outputs).toEqual([]);
    expect(liveView(s, new Set(["o2"])).outputs.map((o) => o.uuid)).toEqual(["o1"]);
  });
});
