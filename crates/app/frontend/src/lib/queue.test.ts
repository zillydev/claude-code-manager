import { describe, expect, it } from "vitest";
import {
  firesArmed,
  initialQueue,
  queueReducer,
  stopOptions,
  takeAll,
  type QueueAction,
  type QueueTracker,
} from "./queue";
import type { ChatEvent, PendingPrompt } from "./chat";

const ev = (event: ChatEvent): QueueAction => ({ type: "event", event });
const started = (uuid: string) => ev({ type: "queue", uuid, state: "started" });
const queued = (uuid: string) => ev({ type: "queue", uuid, state: "queued" });
const result = ev({ type: "result", ok: true, subtype: "success", text: null, local: false });
const idle = ev({ type: "state", state: "idle" });
const running = ev({ type: "state", state: "running" });
const exit = ev({ type: "exit", code: 0, stderr: "", closed: false });
const streamStart = (prompts?: string[]) => ev({ type: "stream_start", message_id: "m", ...(prompts ? { prompts } : {}) });

const run = (actions: QueueAction[], from: QueueTracker = initialQueue()) => actions.reduce(queueReducer, from);

describe("queueReducer: the turn on screen", () => {
  it("starts empty", () => expect(initialQueue()).toEqual({ turn: [], ended: false, taking: [], withdrawn: [], armed: null }));

  it("names the prompt that started the turn", () => {
    expect(run([running, started("a")]).turn).toEqual(["a"]);
  });

  it("adds a prompt taken into the running turn", () => {
    expect(run([started("a"), started("b")]).turn).toEqual(["a", "b"]);
  });

  it("does not name a prompt twice", () => {
    expect(run([started("a"), streamStart(["a"])]).turn).toEqual(["a"]);
  });

  it("keeps the ended turn after its result, so a late Stop names it and is spared", () => {
    const s = run([started("a"), result]);
    expect(s).toMatchObject({ turn: ["a"], ended: true });
    expect(stopOptions(s)).toEqual({ forPrompts: ["a"] });
  });

  it("replaces the ended turn with the next prompt's", () => {
    expect(run([started("a"), result, started("b")])).toMatchObject({ turn: ["b"], ended: false });
  });

  it("counts two prompts merged into one turn", () => {
    expect(run([started("a"), result, started("b"), started("c")]).turn).toEqual(["b", "c"]);
  });

  it("reads a turn's prompts from stream_start", () => {
    expect(run([started("a"), result, streamStart(["b", "c"])])).toMatchObject({ turn: ["b", "c"], ended: false });
    expect(run([started("a"), streamStart(["a", "b"])]).turn).toEqual(["a", "b"]);
  });

  it("knows no prompt for a turn that starts after an ended one without naming any", () => {
    expect(run([started("a"), result, streamStart()])).toMatchObject({ turn: [], ended: false });
  });

  it("leaves a running turn's prompts alone on a later message without prompts", () => {
    expect(run([started("a"), streamStart(["a"]), streamStart()]).turn).toEqual(["a"]);
  });

  it("forgets the turn on idle, so a follow-up Claude starts by itself is stopped bare", () => {
    const s = run([started("a"), result, idle, running]);
    expect(s).toMatchObject({ turn: [], ended: false });
    expect(stopOptions(s)).toEqual({});
  });

  it("keeps a prompt taken in at a tool's end, then put back and run as its own turn", () => {
    const s = run([started("a"), started("b"), queued("b"), result, started("b")]);
    expect(s).toMatchObject({ turn: ["b"], ended: false });
  });

  it("resets on exit but keeps what was withdrawn", () => {
    const s = run([
      started("a"),
      { type: "taking", uuids: ["b"] },
      { type: "arm", uuid: "c" },
      { type: "withdrawn", text: "later", at: 5 },
      exit,
    ]);
    expect(s).toEqual({ turn: [], ended: false, taking: [], withdrawn: [{ text: "later", at: 5 }], armed: null });
  });

  it("returns the same state for an event it does not read", () => {
    const s = run([started("a")]);
    expect(queueReducer(s, ev({ type: "text_delta", index: 0, text: "x" }))).toBe(s);
  });
});

describe("stopOptions", () => {
  it("is bare when the pane knows no prompt of the turn", () => expect(stopOptions(initialQueue())).toEqual({}));

  it("names the newest eight", () => {
    const uuids = Array.from({ length: 10 }, (_, i) => `p${i}`);
    expect(stopOptions(run(uuids.map(started)))).toEqual({ forPrompts: uuids.slice(2) });
  });
});

describe("taking back", () => {
  it("marks uuids taking once each", () => {
    expect(run([{ type: "taking", uuids: ["a", "b"] }, { type: "taking", uuids: ["b"] }]).taking).toEqual(["a", "b"]);
  });

  it("clears one taken back, whatever Claude answered", () => {
    const s = run([{ type: "taking", uuids: ["a", "b"] }, { type: "took", uuid: "a", cancelled: true }, { type: "took", uuid: "b", cancelled: false }]);
    expect(s.taking).toEqual([]);
  });

  it("clears one whose take-back did not go through", () => {
    expect(run([{ type: "taking", uuids: ["a"] }, { type: "take_failed", uuid: "a" }]).taking).toEqual([]);
  });

  it("records withdrawn texts with their send time, in order", () => {
    const s = run([
      { type: "withdrawn", text: "one", at: 1 },
      { type: "withdrawn", text: "two", at: 2 },
    ]);
    expect(s.withdrawn).toEqual([
      { text: "one", at: 1 },
      { text: "two", at: 2 },
    ]);
  });
});

describe("takeAll", () => {
  const p = (uuid: string, state: PendingPrompt["state"], takenAt?: number): PendingPrompt => ({ uuid, text: uuid, state, takenAt });

  it("takes every queued prompt, oldest first", () => {
    const prompts = [p("a", "started", 1), p("b", "queued"), p("c", "sending"), p("d", "queued")];
    expect(takeAll(prompts, initialQueue()).map((x) => x.uuid)).toEqual(["b", "d"]);
  });

  it("skips one already being taken back", () => {
    const s = run([{ type: "taking", uuids: ["b"] }]);
    expect(takeAll([p("b", "queued"), p("d", "queued")], s).map((x) => x.uuid)).toEqual(["d"]);
  });

  it("skips one Claude has taken", () => {
    expect(takeAll([p("b", "queued", 3)], initialQueue())).toEqual([]);
  });
});

describe("arming Send now", () => {
  const armed = run([{ type: "arm", uuid: "a" }]);

  it("fires on the armed prompt's queued only", () => {
    expect(firesArmed(armed, { type: "queue", uuid: "a", state: "queued" })).toBe(true);
    expect(firesArmed(armed, { type: "queue", uuid: "b", state: "queued" })).toBe(false);
    expect(firesArmed(armed, { type: "queue", uuid: "a", state: "started" })).toBe(false);
    expect(firesArmed(initialQueue(), { type: "queue", uuid: "a", state: "queued" })).toBe(false);
  });

  it("clears on its queued, started, completed or cancelled", () => {
    for (const state of ["queued", "started", "completed", "cancelled"] as const) {
      expect(queueReducer(armed, ev({ type: "queue", uuid: "a", state })).armed).toBeNull();
    }
  });

  it("stays armed through another prompt's lifecycle", () => {
    expect(run([started("b"), queued("c")], armed).armed).toBe("a");
  });

  it("clears on exit and on its own disarm only", () => {
    expect(queueReducer(armed, exit).armed).toBeNull();
    expect(queueReducer(armed, { type: "disarm", uuid: "b" }).armed).toBe("a");
    expect(queueReducer(armed, { type: "disarm", uuid: "a" }).armed).toBeNull();
  });
});
