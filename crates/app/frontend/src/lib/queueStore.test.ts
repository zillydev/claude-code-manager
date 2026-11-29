import { describe, expect, it } from "vitest";
import type { ComposerHandle } from "../hooks/useDock";
import type { PendingPrompt } from "./chat";
import { createQueueStore } from "./queueStore";

const queued = (uuid: string, text = uuid): PendingPrompt => ({ uuid, text, state: "queued" });

function harness(answer: (uuid: string) => Promise<{ cancelled: boolean }>, prompts: PendingPrompt[] = [], kept: string[][] = []) {
  const calls: [string, Record<string, unknown>][] = [];
  const returned: [string, string[]][] = [];
  const store = createQueueStore({
    invoke: async (cmd, args = {}) => {
      calls.push([cmd, args]);
      return (cmd === "chat_take_returned" ? (kept.shift() ?? []) : undefined) as never;
    },
    ask: (_sessionId, request) => answer(request.message_uuid),
    prompts: () => prompts,
    returnToBox: (sessionId, texts) => void returned.push([sessionId, texts]),
    now: () => 42,
  });
  return { store, calls, returned };
}

/** A box holding `text`, recording each replace as the dock's handle would make it. */
function box(text = "") {
  const edits: [number, number, string][] = [];
  const handle: ComposerHandle = {
    text: () => text,
    selection: () => ({ start: 0, end: 0 }),
    replace: (start, end, t) => {
      edits.push([start, end, t]);
      text = text.slice(0, start) + t + text.slice(end);
    },
    insert: () => {},
    focus: () => {},
    submit: () => {},
  };
  return { handle, edits, value: () => text };
}

describe("queueStore: take back", () => {
  it("puts the texts Claude gives back in the drawn box, oldest first, before what it holds", async () => {
    const { store } = harness(async () => ({ cancelled: true }));
    const b = box("draft");
    store.showBox("s", b.handle);
    await store.takeBack("s", [queued("a", "one"), queued("b", "two")], { toBox: true });
    expect(b.value()).toBe("one\n\ntwo\n\ndraft");
    expect(b.edits).toEqual([[0, 0, "\n\n"], [0, 0, "one\n\ntwo"]]);
    expect(store.get("s").taking).toEqual([]);
  });

  it("returns them through the draft store when the session's box is not drawn", async () => {
    const { store, returned } = harness(async () => ({ cancelled: true }));
    const unshow = store.showBox("s", box().handle);
    unshow();
    await store.takeBack("s", [queued("a", "one")], { toBox: true });
    expect(returned).toEqual([["s", ["one"]]]);
  });

  it("puts nothing back for a prompt Claude had already started", async () => {
    const { store, returned } = harness(async (u) => ({ cancelled: u !== "a" }));
    const b = box();
    store.showBox("s", b.handle);
    await store.takeBack("s", [queued("a", "one"), queued("b", "two")], { toBox: true });
    expect(b.value()).toBe("two");
    expect(returned).toEqual([]);
  });

  it.each(["timeout", "elsewhere", "no_host", "failed"])("leaves the row as it was when the take-back is rejected (%s)", async (kind) => {
    const { store, returned } = harness(() => Promise.reject({ kind, message: kind, code: null }));
    const b = box();
    store.showBox("s", b.handle);
    await store.takeBack("s", [queued("a")], { toBox: true });
    expect(store.get("s").taking).toEqual([]);
    expect(b.edits).toEqual([]);
    expect(returned).toEqual([]);
  });

  it("marks prompts taking until Claude answers, and a second press asks nothing", async () => {
    let release: (v: { cancelled: boolean }) => void = () => {};
    let asked = 0;
    const { store } = harness(() => {
      asked++;
      return new Promise((r) => (release = r));
    });
    const first = store.takeBack("s", [queued("a")], { toBox: false });
    expect(store.get("s").taking).toEqual(["a"]);
    await store.takeBack("s", [queued("a")], { toBox: false });
    expect(asked).toBe(1);
    release({ cancelled: true });
    await first;
    expect(store.get("s").taking).toEqual([]);
    expect(store.get("s").withdrawn).toEqual([{ text: "a", at: 42 }]);
  });
});

describe("queueStore: texts a closed window kept", () => {
  const flush = () => new Promise<void>((r) => queueMicrotask(() => queueMicrotask(r)));

  it("puts them in the box each time the session is shown, a second showing too", async () => {
    const { store, calls } = harness(async () => ({ cancelled: true }), [], [[], ["kept A", "kept B"]]);
    const first = box();
    store.showBox("s", first.handle)();
    await flush();
    expect(first.value()).toBe("");
    const again = box("draft");
    store.showBox("s", again.handle);
    await flush();
    expect(again.value()).toBe("kept A\n\nkept B\n\ndraft");
    expect(calls.filter(([c]) => c === "chat_take_returned")).toEqual([
      ["chat_take_returned", { sessionId: "s" }],
      ["chat_take_returned", { sessionId: "s" }],
    ]);
  });

  it("returns them through the draft store when the box went before they came", async () => {
    const { store, returned } = harness(async () => ({ cancelled: true }), [], [["kept"]]);
    store.showBox("s", box().handle)();
    await flush();
    expect(returned).toEqual([["s", ["kept"]]]);
  });
});

describe("queueStore: Stop and Send now", () => {
  it("names the turn on screen, or sends a bare interrupt when it knows none", async () => {
    const { store, calls } = harness(async () => ({ cancelled: true }));
    await store.stop("s");
    store.event("s", { type: "queue", uuid: "p1", state: "started" });
    await store.stop("s");
    expect(calls).toEqual([
      ["chat_interrupt", { sessionId: "s", options: {} }],
      ["chat_interrupt", { sessionId: "s", options: { forPrompts: ["p1"] } }],
    ]);
  });

  it("sends now only with something queued", async () => {
    const empty = harness(async () => ({ cancelled: true }));
    await empty.store.sendNow("s");
    expect(empty.calls).toEqual([]);
    const one = harness(async () => ({ cancelled: true }), [queued("q")]);
    await one.store.sendNow("s");
    expect(one.calls).toEqual([["chat_interrupt", { sessionId: "s", options: { sendNow: true } }]]);
  });

  it("sends now when the armed prompt is queued, once", async () => {
    const { store, calls } = harness(async () => ({ cancelled: true }), [queued("q")]);
    store.arm("s", "q");
    store.event("s", { type: "queue", uuid: "other", state: "queued" });
    expect(calls).toEqual([]);
    store.event("s", { type: "queue", uuid: "q", state: "queued" });
    store.event("s", { type: "queue", uuid: "q", state: "queued" });
    await Promise.resolve();
    expect(calls).toEqual([["chat_interrupt", { sessionId: "s", options: { sendNow: true } }]]);
  });
});
