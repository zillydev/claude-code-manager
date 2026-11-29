import { describe, it, expect, vi } from "vitest";
import { createChatStore, type ChatStoreDeps } from "./chatStore";
import { createQueueStore } from "./queueStore";
import { createActivityStore } from "./activityStore";
import type { Activity, ActivityEvent } from "./activity";
import { isBehind, type ChatEvent, type ChatEventEnvelope } from "./chat";

function harness(replies: Record<string, (args: Record<string, unknown>) => unknown> = {}, withQueue = false, model?: ChatStoreDeps["model"]) {
  let handler: ((e: { payload: ChatEventEnvelope }) => void) | null = null;
  const subscribe = vi.fn((_event: string, h: (e: { payload: ChatEventEnvelope }) => void, _scope: "window") => {
    handler = h;
    return { ready: Promise.resolve(), off: () => {} };
  });
  const calls: [string, Record<string, unknown>][] = [];
  const invoke = vi.fn(async (cmd: string, args: Record<string, unknown> = {}) => {
    calls.push([cmd, args]);
    const reply = replies[cmd];
    return (reply ? reply(args) : null) as never;
  });
  let n = 0;
  const returned: [string, string[]][] = [];
  const returnToBox = (sessionId: string, texts: string[]) => void returned.push([sessionId, texts]);
  let clock = 1000;
  const left: [string, string, boolean][] = [];
  const requestLeft = (sessionId: string, requestId: string, answered: boolean) => void left.push([sessionId, requestId, answered]);
  const settled: [string, string[]][] = [];
  const requestsSettled = (sessionId: string, live: ReadonlySet<string>) => void settled.push([sessionId, [...live]]);
  const queue = withQueue
    ? createQueueStore({
        invoke,
        ask: async () => ({ cancelled: true }),
        prompts: (id) => store.getState(id).prompts,
        returnToBox,
        now: () => clock,
      })
    : undefined;
  const activity = createActivityStore();
  const store = createChatStore({ invoke, subscribe, uuid: () => `uuid-${++n}`, returnToBox, requestLeft, requestsSettled, now: () => clock, queue, activity, model });
  const seqs = new Map<string, number>();
  /** An event of `host`, numbered after that host's last one unless `seq` says otherwise. */
  const emit = (sessionId: string, event: ChatEvent | ActivityEvent, host = "h1", seq?: number) => {
    const at = seq ?? (seqs.get(host) ?? 0) + 1;
    seqs.set(host, at);
    handler?.({ payload: { sessionId, host, seq: at, event } });
  };
  const tick = (ms: number) => void (clock += ms);
  return { store, queue, activity, subscribe, invoke, calls, emit, returned, left, settled, tick };
}

const flush = () => new Promise<void>((r) => queueMicrotask(() => queueMicrotask(r)));

describe("chatStore", () => {
  it("uses one window-scoped subscription for many sessions and routes events by sessionId", async () => {
    const { store, subscribe, emit } = harness();
    const a = vi.fn();
    const b = vi.fn();
    store.subscribeTo("a", a);
    store.subscribeTo("b", b);
    store.subscribeTo("a", vi.fn());
    expect(subscribe).toHaveBeenCalledTimes(1);
    expect(subscribe.mock.calls[0][0]).toBe("chat-event");
    expect(subscribe.mock.calls[0][2]).toBe("window");
    await flush();

    emit("a", { type: "state", state: "running" });
    expect(store.getState("a").run).toBe("running");
    expect(store.getState("b").run).toBe("idle");
    expect(a).toHaveBeenCalledTimes(1);
    expect(b).not.toHaveBeenCalled();
  });

  it("keeps a stable state reference between changes", () => {
    const { store } = harness();
    expect(store.getState("x")).toBe(store.getState("x"));
  });

  it("sends with the prompt's uuid and the target's cwd", async () => {
    const { store, calls } = harness({ chat_send: () => ({ status: "sent", owner: "main", host: "chat" }) });
    await store.send({ sessionId: "s", filePath: "/f.jsonl", cwd: "/w" }, "hi");
    expect(calls).toContainEqual(["chat_send", { sessionId: "s", filePath: "/f.jsonl", newCwd: "/w", uuid: "uuid-1", text: "hi", start: null }]);
    expect(store.getState("s").prompts).toEqual([{ uuid: "uuid-1", text: "hi", state: "sending", takenAt: 1000 }]);
    expect(store.getState("s").host).toBe("starting");
  });

  const unsent = async (reply: unknown) => {
    const { store, returned } = harness({ chat_send: () => reply });
    await store.send({ sessionId: "s", filePath: "/f" }, "hi");
    return { s: store.getState("s"), returned };
  };

  it("says in one sentence why a send went nowhere, and that it is back in the box", async () => {
    const terminal = await unsent({ status: "busy", owner: "main", host: "terminal" });
    expect(terminal.s.prompts).toEqual([]);
    expect(terminal.s.host).toBe("none");
    expect(terminal.s.error).toEqual({ text: "Your message wasn't sent: this session is running in the Terminal tab. It's back in the box.", detail: null });
    expect((await unsent({ status: "busy", owner: "other", host: "chat" })).s.error?.text).toBe(
      "Your message wasn't sent: this session is open in another window. It's back in the box.",
    );
    expect((await unsent({ status: "closing", owner: null, host: "terminal" })).s.error?.text).toBe(
      "Your message wasn't sent: this session is still closing. It's back in the box; send it again in a moment.",
    );
    const gone = await unsent({ status: "not_started", owner: null, host: null, setup: [], reason: "folder_gone", detail: "/w/proj" });
    expect(gone.s.error).toEqual({ text: "Your message wasn't sent: this session's folder no longer exists (/w/proj). It's back in the box.", detail: null });
    expect(gone.returned).toEqual([["s", ["hi"]]]);
  });

  it("keeps a backend's raw error out of the sentence, as the detail line", async () => {
    const { store } = harness({
      chat_send: () => {
        throw new Error("CM_CLAUDE_BIN is not set");
      },
    });
    await store.send({ sessionId: "s", filePath: "/f" }, "hi");
    expect(store.getState("s").error).toEqual({ text: "Your message wasn't sent. It's back in the box.", detail: "CM_CLAUDE_BIN is not set" });
  });

  it("turns a spawn that failed into the start failure, the prompt back in the box", async () => {
    const r = await unsent({ status: "not_started", owner: null, host: null, setup: [], reason: "spawn", detail: "No such file or directory (os error 2)" });
    expect(r.s.error).toBeNull();
    expect(r.s.host).toBe("none");
    expect(r.s.prompts).toEqual([]);
    expect(r.s.failure).toEqual({ kind: "start", detail: "No such file or directory (os error 2)", tail: "No such file or directory (os error 2)", returned: 1 });
    expect(r.returned).toEqual([["s", ["hi"]]]);
  });

  const server = {
    error: "server_error",
    status: 500,
    stop_reason: "stop_sequence",
    resets_at: null,
    limit: null,
    text: "API Error: 500 Internal server error.",
    prompts: ["hi"],
  };

  it("restores a snapshot's failure after its run state, so the notice comes back on a reload", async () => {
    const { store } = harness({
      chat_snapshot: () => ({ host: "h1", seq: 5, run: "idle", requests: [], stream: [], prompts: [], failure: server }),
      chat_last_exit: () => ({ owner: "main", code: 1, stderr: "old", during: false, heard: true, at: 1 }),
    });
    store.subscribeTo("s", () => {});
    await flush();
    await flush();
    const s = store.getState("s");
    expect(s.host).toBe("live");
    expect(s.failure).toMatchObject({ kind: "turn", error: "server_error", prompts: ["hi"] });
  });

  it("restores the kept exit of a session with no host, and drops it once a send went out", async () => {
    const exit = { owner: "main", code: 1, stderr: "fake-claude: crashed mid-turn on purpose", during: true, heard: true, at: 1 };
    const kept = harness({ chat_last_exit: () => exit });
    kept.store.subscribeTo("s", () => {});
    await flush();
    await flush();
    expect(kept.store.getState("s").failure).toEqual({ kind: "crash", detail: exit.stderr, tail: exit.stderr, during: true, returned: 0 });

    let answer: (e: unknown) => void = () => {};
    const raced = harness({ chat_last_exit: () => new Promise((r) => (answer = r)), chat_send: () => ({ status: "sent" }) });
    const sent = raced.store.send({ sessionId: "s", filePath: "/f" }, "hi");
    answer(exit);
    await sent;
    await flush();
    expect(raced.store.getState("s").failure).toBeNull();
  });

  it("clears other sessions' sign-in failures when a turn is answered, but not for a local command", async () => {
    const { store, emit } = harness();
    for (const id of ["a", "b", "c"]) store.subscribeTo(id, () => {});
    await flush();
    const login = { ...server, error: "authentication_failed", status: null, text: "Not logged in · Please run /login" };
    emit("a", { type: "api_error", ...login });
    emit("b", { type: "api_error", ...server });
    emit("c", { type: "result", ok: true, subtype: "success", text: "Context: 12%", local: true });
    expect(store.getState("a").failure).toMatchObject({ error: "authentication_failed" });
    emit("c", { type: "result", ok: true, subtype: "success", text: null, local: false });
    expect(store.getState("a").failure).toBeNull();
    expect(store.getState("b").failure).toMatchObject({ error: "server_error" });
  });

  it("puts a prompt the backend did not take back in the box", async () => {
    const { store, returned } = harness({ chat_send: () => ({ status: "busy", owner: "main", host: "terminal" }) });
    await store.send({ sessionId: "s", filePath: "/f" }, "keep me");
    expect(returned).toEqual([["s", ["keep me"]]]);
  });

  it("returns the prompts a crash left unstarted, once, and keeps the started one with Claude", async () => {
    const pending: (() => void)[] = [];
    const release = () => pending.forEach((r) => r());
    const { store, emit, returned } = harness({
      chat_send: () => new Promise((r) => void pending.push(() => r({ status: "busy", owner: null, host: null }))),
    });
    store.subscribeTo("s", () => {});
    const first = store.send({ sessionId: "s", filePath: "/f" }, "started");
    await flush();
    emit("s", { type: "queue", uuid: "uuid-1", state: "started" });
    const second = store.send({ sessionId: "s", filePath: "/f" }, "queued");
    await flush();
    emit("s", { type: "queue", uuid: "uuid-2", state: "queued" });
    emit("s", { type: "exit", code: 1, stderr: "crashed", closed: false });
    expect(returned).toEqual([["s", ["queued"]]]);
    release();
    await Promise.all([first, second]);
    expect(returned).toEqual([["s", ["queued"]]]);
  });

  it("folds the snapshot in once, picking up every pending request", async () => {
    const question: ChatEvent = {
      type: "question",
      request_id: "r1",
      tool_use_id: "t1",
      questions: [{ question: "Q?", header: "H", options: [], multiSelect: false }],
    };
    const permission: ChatEvent = { type: "permission", request_id: "r2", tool_use_id: "t2", tool_name: "Bash", input: {}, reason: null };
    const { store, calls } = harness({
      chat_snapshot: () => ({ host: "h1", seq: 3, run: "requires_action", requests: [question, permission], stream: [] }),
    });
    store.subscribeTo("s", vi.fn());
    store.subscribeTo("s", vi.fn());
    await flush();
    expect(calls.filter(([c]) => c === "chat_snapshot")).toEqual([["chat_snapshot", { sessionId: "s" }]]);
    const s = store.getState("s");
    expect(s.host).toBe("live");
    expect(s.run).toBe("requires_action");
    expect(s.requests.map((r) => r.requestId)).toEqual(["r1", "r2"]);
  });

  it("applies an event the snapshot already holds once, and the held events after it in order", async () => {
    let resolve: (v: unknown) => void = () => {};
    const { store, emit } = harness({ chat_snapshot: () => new Promise((r) => (resolve = r)) });
    store.subscribeTo("s", vi.fn());
    emit("s", { type: "stream_start", message_id: "m" }, "h1", 1);
    emit("s", { type: "block_start", index: 0, block: { kind: "text" } }, "h1", 2);
    emit("s", { type: "text_delta", index: 0, text: "Hel" }, "h1", 3);
    emit("s", { type: "text_delta", index: 0, text: "lo" }, "h1", 4);
    emit("s", { type: "text_delta", index: 0, text: " there" }, "h1", 5);
    expect(store.getState("s").stream).toEqual([]);
    resolve({
      host: "h1",
      seq: 4,
      run: "running",
      requests: [],
      stream: [
        { type: "stream_start", message_id: "m" },
        { type: "block_start", index: 0, block: { kind: "text" }, at: 400 },
        { type: "text_delta", index: 0, text: "Hello" },
      ],
    });
    await flush();
    expect(store.getState("s").run).toBe("running");
    expect(store.getState("s").stream.map((b) => b.text)).toEqual(["Hello there"]);
    // Its header keeps the time the block started, not the time the window reloaded.
    expect(store.getState("s").stream.map((b) => b.at)).toEqual([400]);
    // Delivered again after the snapshot: not applied twice.
    emit("s", { type: "text_delta", index: 0, text: "lo" }, "h1", 4);
    expect(store.getState("s").stream.map((b) => b.text)).toEqual(["Hello there"]);
  });

  describe("the activity", () => {
    const running = (turnSince: number): Activity => ({
      step: { kind: "running", tools: ["Bash"] },
      turnSince,
      stepSince: turnSince + 100,
      end: null,
      background: 0,
    });
    const snapshotWith = (activity: Activity, seq: number) => ({ host: "h1", seq, run: "running", requests: [], stream: [], prompts: [], activity });

    it("keeps the snapshot's over an activity event it already holds, delivered while it was pending", async () => {
      let resolve: (v: unknown) => void = () => {};
      const { store, emit, activity } = harness({ chat_snapshot: () => new Promise((r) => (resolve = r)) });
      store.subscribeTo("s", vi.fn());
      emit("s", { type: "activity", activity: running(999) }, "h1", 4);
      emit("s", { type: "text_delta", index: 0, text: "x" }, "h1", 5);
      expect(activity.get("s")).toBeNull();
      resolve(snapshotWith(running(10), 5));
      await flush();
      expect(activity.get("s")).toEqual(running(10));
      expect(store.getState("s").run).toBe("running");
    });

    it("takes an activity event above the snapshot's seq, and applies it after the snapshot", async () => {
      let resolve: (v: unknown) => void = () => {};
      const { store, emit, activity } = harness({ chat_snapshot: () => new Promise((r) => (resolve = r)) });
      store.subscribeTo("s", vi.fn());
      const later: Activity = { ...running(10), step: { kind: "working" }, stepSince: 900 };
      emit("s", { type: "activity", activity: later }, "h1", 6);
      resolve(snapshotWith(running(10), 5));
      await flush();
      expect(activity.get("s")).toEqual(later);
    });

    it("feeds an activity event to its store, not the chat state, and an exit clears it", async () => {
      const { store, emit, activity } = harness();
      store.subscribeTo("s", vi.fn());
      await flush();
      const before = store.getState("s");
      emit("s", { type: "activity", activity: running(10) });
      expect(store.getState("s")).toBe(before);
      expect(activity.get("s")).toEqual(running(10));
      emit("s", { type: "exit", code: 1, stderr: "", closed: false });
      expect(activity.get("s")).toBeNull();
      expect(store.getState("s").host).toBe("exited");
    });
  });

  it("applies a new host's events from its first, and the held ones when there is no snapshot", async () => {
    const { store, emit } = harness();
    store.subscribeTo("s", vi.fn());
    emit("s", { type: "state", state: "running" }, "h1", 7);
    await flush();
    expect(store.getState("s").run).toBe("running");
    emit("s", { type: "state", state: "idle" }, "h1", 7);
    expect(store.getState("s").run).toBe("running");
    emit("s", { type: "state", state: "idle" }, "h2", 1);
    expect(store.getState("s").run).toBe("idle");
  });

  it("asks for no snapshot of a host the window already hears", async () => {
    const { store, emit } = harness({
      chat_snapshot: () => ({ host: "h1", seq: 9, run: "requires_action", requests: [], stream: [{ type: "stream_start", message_id: "m" }] }),
    });
    store.subscribeTo("other", vi.fn());
    await flush();
    emit("s", { type: "state", state: "running" }, "h1", 1);
    store.subscribeTo("s", vi.fn());
    await flush();
    expect(store.getState("s").run).toBe("running");
  });

  it("stamps a block with the time it started and a prompt sent while idle with the time it was taken", async () => {
    const { store, emit, tick } = harness({ chat_send: () => ({ status: "sent", owner: "main", host: "chat" }) });
    store.subscribeTo("s", vi.fn());
    await flush();
    await store.send({ sessionId: "s", filePath: "/f" }, "hi");
    expect(store.getState("s").prompts[0].takenAt).toBe(1000);
    tick(250);
    emit("s", { type: "stream_start", message_id: "m", model: "claude-haiku-5-5" });
    emit("s", { type: "block_start", index: 0, block: { kind: "text" } });
    expect(store.getState("s").stream[0]).toMatchObject({ at: 1250, effort: null, model: "claude-haiku-5-5" });
  });

  it("answers the oldest of two pending requests, leaving the second as the head, then dismisses that", async () => {
    const { store, emit, calls } = harness();
    store.subscribeTo("s", vi.fn());
    await flush();
    const q: ChatEvent = { type: "question", request_id: "r1", tool_use_id: "t", questions: [] };
    emit("s", q);
    emit("s", { ...q, request_id: "r2" });
    await store.answer("s", { "Q?": "A" });
    expect(calls).toContainEqual(["chat_answer", { sessionId: "s", requestId: "r1", answers: { "Q?": "A" } }]);
    expect(store.getState("s").requests.map((r) => r.requestId)).toEqual(["r2"]);

    expect(await store.dismiss("s", "use a temp dir")).toBe(true);
    expect(calls).toContainEqual(["chat_dismiss", { sessionId: "s", requestId: "r2", reason: "use a temp dir" }]);
    expect(store.getState("s").requests).toEqual([]);
  });

  it("reports a failed answer or dismiss with its error, keeping the card", async () => {
    const { store, emit } = harness({
      chat_answer: () => Promise.reject("claude is not waiting on request r1"),
      chat_dismiss: () => Promise.reject(new Error("broken pipe")),
    });
    store.subscribeTo("s", vi.fn());
    await flush();
    emit("s", { type: "question", request_id: "r1", tool_use_id: "t", questions: [] });
    expect(await store.answer("s", {})).toBe("claude is not waiting on request r1");
    expect(await store.dismiss("s")).toBe("broken pipe");
    expect(store.getState("s").requests.map((r) => r.requestId)).toEqual(["r1"]);
    expect(await harness().store.answer("none", {})).toMatch(/not waiting on request/);
  });

  it("tells whether a request that left was answered", async () => {
    const { store, emit, left } = harness();
    store.subscribeTo("s", vi.fn());
    await flush();
    const q: ChatEvent = { type: "question", request_id: "r1", tool_use_id: "t", questions: [] };
    emit("s", q);
    await store.answer("s", {});
    emit("s", { ...q, request_id: "r2" });
    emit("s", { type: "request_cancelled", request_id: "r2" });
    emit("s", { ...q, request_id: "r3" });
    emit("s", { type: "exit", code: 1, stderr: "", closed: false });
    let resolve: (v: unknown) => void = () => {};
    const slow = harness({ chat_answer: () => new Promise((r) => (resolve = r)) });
    slow.store.subscribeTo("s", vi.fn());
    await flush();
    slow.emit("s", { type: "state", state: "requires_action" });
    slow.emit("s", q);
    const answering = slow.store.answer("s", {});
    slow.emit("s", { type: "state", state: "running" });
    expect(slow.store.getState("s").requests).toEqual([]);
    resolve(null);
    await answering;
    expect(slow.left).toEqual([["s", "r1", true]]);
    expect(left).toEqual([
      ["s", "r1", true],
      ["s", "r2", false],
      ["s", "r3", false],
    ]);
  });

  it("leaves a request Claude dropped mid-call unanswered when the call then fails", async () => {
    let reject: (e: unknown) => void = () => {};
    const { store, emit, left } = harness({ chat_answer: () => new Promise((_, r) => (reject = r)) });
    store.subscribeTo("s", vi.fn());
    await flush();
    emit("s", { type: "question", request_id: "r1", tool_use_id: "t", questions: [] });
    const answering = store.answer("s", {});
    emit("s", { type: "request_cancelled", request_id: "r1" });
    expect(left).toEqual([]);
    reject(new Error("claude is not waiting on request r1"));
    expect(await answering).toBe("claude is not waiting on request r1");
    expect(left).toEqual([["s", "r1", false]]);
  });

  it("names the requests up once the snapshot settles, with or without a host", async () => {
    const q: ChatEvent = { type: "question", request_id: "r1", tool_use_id: "t", questions: [] };
    const live = harness({ chat_snapshot: () => ({ host: "h1", seq: 1, run: "requires_action", requests: [q], stream: [] }) });
    live.store.subscribeTo("s", vi.fn());
    await flush();
    expect(live.settled).toEqual([["s", ["r1"]]]);
    const gone = harness();
    gone.store.subscribeTo("s", vi.fn());
    await flush();
    expect(gone.settled).toEqual([["s", []]]);
  });

  it("keeps a request that arrives while chat_answer is in flight", async () => {
    let resolve: (v: unknown) => void = () => {};
    const { store, emit } = harness({ chat_answer: () => new Promise((r) => (resolve = r)) });
    store.subscribeTo("s", vi.fn());
    await flush();
    const q: ChatEvent = { type: "question", request_id: "r1", tool_use_id: "t", questions: [] };
    emit("s", q);
    const answering = store.answer("s", {});
    emit("s", { ...q, request_id: "r2" });
    resolve(null);
    await answering;
    expect(store.getState("s").requests.map((r) => r.requestId)).toEqual(["r2"]);
  });

  it("settle retires what the transcript shows and does not notify when nothing changes", async () => {
    const { store, emit } = harness();
    const listener = vi.fn();
    store.subscribeTo("s", listener);
    await flush();
    emit("s", { type: "stream_start", message_id: "m" });
    emit("s", { type: "block_start", index: 0, block: { kind: "text" } });
    emit("s", { type: "block_stop", index: 0 });
    emit("s", { type: "message", uuid: "u0", message_id: "m" });
    const before = store.getState("s");
    const calls = listener.mock.calls.length;
    store.settle("s", new Set(["other"]));
    expect(store.getState("s")).toBe(before);
    expect(listener).toHaveBeenCalledTimes(calls);
    store.settle("s", new Set(["u0"]));
    expect(store.getState("s").stream).toEqual([]);
    expect(listener).toHaveBeenCalledTimes(calls + 1);
  });

  it("restores the snapshot's queue, and a start held while it was pending removes its row", async () => {
    let resolve: (v: unknown) => void = () => {};
    const { store, emit } = harness({ chat_snapshot: () => new Promise((r) => (resolve = r)) });
    store.subscribeTo("s", vi.fn());
    emit("s", { type: "queue", uuid: "q1", state: "started" }, "h1", 6);
    resolve({ host: "h1", seq: 5, run: "running", requests: [], stream: [], prompts: [{ uuid: "q1", text: "one", started: false }, { uuid: "q2", text: "two", started: false }] });
    await flush();
    expect(store.getState("s").prompts.map((p) => [p.uuid, p.state, p.takenAt === undefined])).toEqual([
      ["q1", "started", false],
      ["q2", "queued", true],
    ]);
  });

  it("restores a host still starting as starting, with the prompt it holds Claude's and not a row", async () => {
    const { store } = harness({
      chat_snapshot: () => ({ host: "h1", seq: 0, run: "idle", starting: true, requests: [], stream: [], prompts: [{ uuid: "p1", text: "start me", started: false, at: 7 }] }),
    });
    store.subscribeTo("s", vi.fn());
    await flush();
    const s = store.getState("s");
    expect(s.host).toBe("starting");
    expect(s.prompts.map((p) => [p.uuid, p.state, p.takenAt, isBehind(p)])).toEqual([["p1", "sending", 7, false]]);
  });

  it("arms Send now only for a prompt sent behind, and a failed send disarms it", async () => {
    const { store, queue, emit } = harness({ chat_send: () => ({ status: "busy", owner: "w2", host: "chat" }) }, true);
    await store.send({ sessionId: "idle", filePath: "/f" }, "hi", { sendNow: true });
    expect(queue!.get("idle").armed).toBeNull();
    store.subscribeTo("s", vi.fn());
    await flush();
    emit("s", { type: "state", state: "running" });
    const sending = store.send({ sessionId: "s", filePath: "/f" }, "more", { sendNow: true });
    expect(queue!.get("s").armed).toBe("uuid-2");
    await sending;
    expect(queue!.get("s").armed).toBeNull();
  });

  it("names the turn on screen when it stops", async () => {
    const { store, calls, emit } = harness({}, true);
    store.subscribeTo("s", vi.fn());
    await flush();
    emit("s", { type: "queue", uuid: "p1", state: "started" });
    await store.interrupt("s");
    expect(calls).toContainEqual(["chat_interrupt", { sessionId: "s", options: { forPrompts: ["p1"] } }]);
  });

  it("interrupts by session", async () => {
    const { store, calls } = harness();
    await store.interrupt("s");
    expect(calls).toContainEqual(["chat_interrupt", { sessionId: "s" }]);
  });

  describe("model", () => {
    const modelDeps = () => ({
      hostChanged: vi.fn(),
      turnEnded: vi.fn(),
      modelGone: vi.fn(),
    });

    it("passes the send's start flags to chat_send", async () => {
      const { store, calls } = harness({ chat_send: () => ({ status: "sent" }) });
      await store.send({ sessionId: "s", filePath: "/f.jsonl" }, "hi", { start: { model: "sonnet", effort: "high" } });
      expect(calls.find(([c]) => c === "chat_send")?.[1].start).toEqual({ model: "sonnet", effort: "high" });
    });

    it("keeps the effort the host stamped on each block, live and from a reloaded page's replay", async () => {
      const { store, emit } = harness({
        chat_snapshot: () => ({
          host: "h1",
          seq: 2,
          run: "running",
          requests: [],
          stream: [{ type: "stream_start", message_id: "m" }, { type: "block_start", index: 0, block: { kind: "text" }, effort: "high", at: 5 }],
        }),
      });
      store.subscribeTo("s", () => {});
      await flush();
      emit("s", { type: "block_start", index: 1, block: { kind: "text" }, effort: "low" }, "h1", 3);
      expect(store.getState("s").stream.map((b) => [b.at, b.effort])).toEqual([[5, "high"], [expect.any(Number), "low"]]);
    });

    it("tells the model store the host's state and each turn's end", async () => {
      const model = modelDeps();
      const { store, emit } = harness({}, false, model);
      store.subscribeTo("s", () => {});
      await flush();
      emit("s", { type: "state", state: "running" });
      expect(model.hostChanged).toHaveBeenCalledWith("s", "live");
      emit("s", { type: "state", state: "idle" });
      expect(model.turnEnded).toHaveBeenCalledTimes(1);
    });

    it("drops the pick's model on a live model_not_found above the floor, and never below it", async () => {
      const model = modelDeps();
      const gone = { error: "model_not_found", status: 404, stop_reason: "stop_sequence", resets_at: null, limit: null, text: "x", prompts: [] };
      const { store, emit } = harness({ chat_snapshot: () => ({ host: "h1", seq: 5, run: "idle", requests: [], stream: [], prompts: [] }) }, false, model);
      store.subscribeTo("s", () => {});
      await flush();
      await flush();
      emit("s", { type: "api_error", ...gone }, "h1", 4);
      expect(model.modelGone).not.toHaveBeenCalled();
      emit("s", { type: "api_error", ...gone, error: "server_error" }, "h1", 6);
      emit("s", { type: "api_error", ...gone }, "h1", 7);
      expect(model.modelGone).toHaveBeenCalledTimes(1);
      expect(model.modelGone).toHaveBeenCalledWith("s");
    });
  });
});
