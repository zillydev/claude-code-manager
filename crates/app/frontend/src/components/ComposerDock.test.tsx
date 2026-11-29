import { describe, it, expect, vi } from "vitest";
import { onKeyFirst, pendingKey, queueStep, runCard, type CardDeps, type KeyStep } from "./ComposerDock";
import { initialChat, type ChatRequest, type ChatState, type Question } from "../lib/chat";
import { requestKey } from "../lib/requestKeys";
import type { QueueKeyAction } from "../lib/queueKeys";
import { ARRIVAL_DWELL_MS, earlyDraftLine, initialCard, type CardState } from "../lib/requestCard";
import type { BoxKey } from "../lib/requestKeys";

const key = (k: string, m: Partial<BoxKey> = {}) => ({
  key: k,
  metaKey: false,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  isComposing: false,
  keyCode: 0,
  timeStamp: 10_000,
  repeat: false,
  preventDefault: vi.fn(),
  stopPropagation: vi.fn(),
  ...m,
});

const color: Question = { question: "Which colour?", header: "", multiSelect: false, options: ["Red", "Green"].map((label) => ({ label, description: "" })) };
const size: Question = { question: "Which size?", header: "", multiSelect: false, options: ["S", "M"].map((label) => ({ label, description: "" })) };
const ask = (...questions: Question[]): ChatRequest => ({ kind: "question", requestId: "r1", toolUseId: "t", questions });
const perm: ChatRequest = { kind: "permission", requestId: "p1", toolUseId: "t", toolName: "Bash", input: {}, reason: null };

const AT = 10_000;

/** A dock around one card: the box, the refusal and what was sent. */
function world(request: ChatRequest, box = "", reply: true | string = true, state?: Partial<CardState>) {
  let card: CardState | undefined = { ...initialCard(request, box, 0), ...state };
  let text = box;
  let refused: { text: string; title?: string } | null = null;
  let settle: (r: true | string) => void = () => {};
  const sent: unknown[] = [];
  const reply$ = () => new Promise<true | string>((r) => (settle = r));
  const d: CardDeps = {
    request,
    card: () => card,
    setCard: (s) => void (card = s),
    boxText: () => text,
    setBox: (t) => void (text = t),
    refuse: (r) => void (refused = r),
    answer: (a) => (sent.push(["answer", a]), reply === true ? Promise.resolve(true) : reply$()),
    dismiss: (r) => (sent.push(["dismiss", r]), reply === true ? Promise.resolve(true) : reply$()),
  };
  return {
    d,
    sent,
    get card() {
      return card!;
    },
    /** The request left: its card is gone. */
    drop: () => void (card = undefined),
    get up() {
      return card !== undefined;
    },
    get text() {
      return text;
    },
    set text(t: string) {
      text = t;
    },
    get refused() {
      return refused;
    },
    set refused(r) {
      refused = r;
    },
    settle: (r: true | string) => settle(r),
  };
}

const flush = () => new Promise<void>((r) => setTimeout(r, 0));

describe("onKeyFirst", () => {
  it("runs its steps in order, stopping the key at the first that takes it, so the box's own keys never see it", () => {
    const seen: string[] = [];
    const steps: KeyStep[] = [() => (seen.push("menu"), false), () => (seen.push("request"), true), () => (seen.push("queue"), true)];
    const e = key("Enter");
    expect(onKeyFirst(e, steps)).toBe(true);
    expect(seen).toEqual(["menu", "request"]);
    expect(e.preventDefault).toHaveBeenCalled();
    expect(e.stopPropagation).toHaveBeenCalled();
  });

  it("passes on a key every step declines, and takes nothing mid-IME", () => {
    const e = key("a");
    expect(onKeyFirst(e, [() => false, () => false])).toBe(false);
    expect(e.preventDefault).not.toHaveBeenCalled();
    const step = vi.fn(() => true);
    expect(onKeyFirst(key("Enter", { isComposing: true }), [step])).toBe(false);
    expect(onKeyFirst(key("Enter", { keyCode: 229 }), [step])).toBe(false);
    expect(step).not.toHaveBeenCalled();
  });
});

describe("the queue's step", () => {
  const two: ChatState = {
    ...initialChat,
    host: "live",
    run: "running",
    prompts: [
      { uuid: "a", text: "one", state: "queued" },
      { uuid: "b", text: "two", state: "queued" },
    ],
  };
  const chain = (state: ChatState, text = "") => {
    const acts: QueueKeyAction[] = [];
    const request: KeyStep = (e) => requestKey(e, { text, menuOpen: false, confirming: false }, state.requests[0]) !== null;
    const menu: KeyStep = () => false;
    const queue = queueStep({ boxText: () => text, state: () => state, running: () => state.run !== "idle", act: (a) => void acts.push(a) });
    return { acts, steps: [menu, request, queue] };
  };

  it("takes ↑ in an empty box and ⌃Enter once the menu and the request declined", () => {
    const { acts, steps } = chain(two);
    expect(onKeyFirst(key("ArrowUp"), steps)).toBe(true);
    expect(onKeyFirst(key("Enter", { ctrlKey: true }), steps)).toBe(true);
    expect(acts).toEqual(["take-back", "send-now"]);
  });

  it("never sees a key the waiting request took", () => {
    const { acts, steps } = chain({ ...two, run: "requires_action", requests: [ask(color)] });
    expect(onKeyFirst(key("ArrowUp"), steps)).toBe(true);
    expect(acts).toEqual([]);
    expect(onKeyFirst(key("Enter", { ctrlKey: true }), steps)).toBe(true);
    expect(acts).toEqual(["swallow"]);
  });

  it("never sees a key an open menu took", () => {
    const { acts, steps } = chain(two);
    expect(onKeyFirst(key("ArrowUp"), [() => true, ...steps.slice(1)])).toBe(true);
    expect(acts).toEqual([]);
  });

  it("leaves ↑ to recall with nothing queued", () => {
    const { acts, steps } = chain({ ...two, prompts: [] });
    expect(onKeyFirst(key("ArrowUp"), steps)).toBe(false);
    expect(acts).toEqual([]);
  });
});

describe("runCard", () => {
  it("empties the box only once Claude has the answer, and only if it still holds what was sent", async () => {
    const w = world(ask(color), "", true, { shownAt: 0 });
    w.text = "teal";
    runCard(w.d, { kind: "box", text: "teal", confirming: false, at: AT });
    expect(w.sent).toEqual([["answer", { "Which colour?": "teal" }]]);
    await flush();
    expect(w.text).toBe("");

    const late = world(ask(color), "", "never", { shownAt: 0 });
    late.text = "teal";
    runCard(late.d, { kind: "box", text: "teal", confirming: false, at: AT });
    expect(late.text).toBe("teal");
    late.text = "teal, and more";
    late.settle(true);
    await flush();
    expect(late.text).toBe("teal, and more");
  });

  it("holds Enter while an answer is on its way, even once Claude has dropped the request", async () => {
    const w = world(ask(color), "", "never", { shownAt: 0 });
    const seen: boolean[] = [];
    w.d.pending = (on) => void seen.push(on);
    w.text = "teal";
    runCard(w.d, { kind: "box", text: "teal", confirming: false, at: AT });
    expect(seen).toEqual([true]);
    expect(pendingKey(key("Enter"), true)).toBe(true);
    expect(pendingKey(key("Enter"), false)).toBe(false);
    expect(pendingKey(key("Enter", { shiftKey: true }), true)).toBe(false);
    w.settle(true);
    await flush();
    expect(seen).toEqual([true, false]);
    expect(w.text).toBe("");
  });

  it("keeps the text and says why when the answer could not be sent, and takes input again", async () => {
    const w = world(perm, "", "never", { shownAt: 0 });
    w.text = "use a temp dir";
    runCard(w.d, { kind: "box", text: "use a temp dir", confirming: false, at: AT });
    expect(w.sent).toEqual([["dismiss", "use a temp dir"]]);
    expect(w.card.sending).toBe(true);
    w.settle("claude is not waiting on request p1");
    await flush();
    expect(w.text).toBe("use a temp dir");
    expect(w.card.sending).toBe(false);
    expect(w.refused).toEqual({ text: "Your answer wasn't sent: Claude is no longer waiting for it. It's still in the box." });
  });

  it("asks again after another refusal replaces the early-draft line", () => {
    const w = world(ask(color), "a draft", true, { shownAt: 0 });
    const enter = () => runCard(w.d, { kind: "box", text: "a draft", confirming: w.refused?.text === earlyDraftLine(w.d.request), at: AT });
    enter();
    expect(w.refused?.text).toBe(earlyDraftLine(w.d.request));
    expect(w.sent).toEqual([]);
    w.refused = { text: "Switched to Opus for this session." };
    enter();
    expect(w.refused?.text).toBe(earlyDraftLine(w.d.request));
    expect(w.sent).toEqual([]);
    enter();
    expect(w.sent).toEqual([["answer", { "Which colour?": "a draft" }]]);
  });

  it("empties the box when its text went into a part, and puts a part's words back when the box is empty there", () => {
    const w = world(ask(color, size), "", true, { shownAt: 0 });
    w.text = "teal";
    runCard(w.d, { kind: "box", text: "teal", confirming: false, at: AT });
    expect(w.text).toBe("");
    expect(w.card.part).toBe(1);
    runCard(w.d, { kind: "key", key: "ArrowLeft", at: AT });
    expect(w.text).toBe("teal");
    expect(w.card.hi).toBe(2);
  });

  it("puts no card back for a request gone before its answer failed", async () => {
    const w = world(ask(color), "", "pending", { shownAt: 0 });
    w.text = "teal";
    runCard(w.d, { kind: "box", text: "teal", confirming: false, at: AT });
    w.drop();
    w.settle("claude is not waiting on request r1");
    await flush();
    expect(w.up).toBe(false);
    expect(w.text).toBe("teal");
    expect(w.refused?.text).toBe("Your answer wasn't sent: Claude is no longer waiting for it. It's still in the box.");
  });

  it("takes a part's own-answer row, by a click or the focused card's Enter, and empties the box of the words it put back", () => {
    for (const input of [{ kind: "click", row: 2 }, { kind: "key", key: "Enter" }] as const) {
      const w = world(ask(color, size), "", true, { shownAt: 0, hi: 2, typed: { 0: "teal" } });
      w.text = "teal";
      runCard(w.d, { ...input, at: AT });
      expect(w.card.part).toBe(1);
      expect(w.card.answers).toEqual({ "Which colour?": "teal" });
      expect(w.text).toBe("");
    }
    const w = world(ask(color, size), "", true, { shownAt: 0, hi: 2, typed: { 0: "teal" } });
    w.text = "a new draft";
    runCard(w.d, { kind: "click", row: 2, at: AT });
    expect(w.text).toBe("a new draft");
  });

  it("sends what a focused card's digit picks, whatever the box holds, and takes one naming no option sending nothing", () => {
    const w = world(perm, "", true, { shownAt: 0 });
    w.text = "a draft";
    expect(runCard(w.d, { kind: "digit", n: 2, at: AT })).toBe(true);
    expect(w.sent).toEqual([["dismiss", null]]);
    expect(w.text).toBe("a draft");
    const own = world(ask(color), "", true, { shownAt: 0, hi: 2 });
    expect(runCard(own.d, { kind: "digit", n: 1, at: AT })).toBe(true);
    expect(own.sent).toEqual([["answer", { "Which colour?": "Red" }]]);
    const q = world(ask(color), "", true, { shownAt: 0 });
    expect(runCard(q.d, { kind: "digit", n: 7, at: AT })).toBe(true);
    expect(q.sent).toEqual([]);
    expect(q.text).toBe("");
    expect(q.refused).toBeNull();
  });

  it("does nothing with an Enter in the card's first half second", () => {
    const w = world(perm, "", true, { shownAt: AT });
    expect(runCard(w.d, { kind: "key", key: "Enter", at: AT + ARRIVAL_DWELL_MS - 1 })).toBe(true);
    expect(w.sent).toEqual([]);
    runCard(w.d, { kind: "key", key: "Enter", at: AT + ARRIVAL_DWELL_MS });
    expect(w.sent).toEqual([["answer", {}]]);
  });
});
