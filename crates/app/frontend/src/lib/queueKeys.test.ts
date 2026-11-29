import { describe, expect, it } from "vitest";
import type { KeyLike } from "./chatKeys";
import { queueKey, type QueueKeyContext } from "./queueKeys";

const k = (key: string, m: Partial<KeyLike> = {}): KeyLike => ({
  key,
  metaKey: false,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  isComposing: false,
  keyCode: 0,
  ...m,
});
const ctrlEnter = k("Enter", { ctrlKey: true });
const up = k("ArrowUp");
const empty = { empty: true };
const text = { empty: false };
const ctx = (c: Partial<QueueKeyContext> = {}): QueueKeyContext => ({ running: true, queued: 0, request: false, ...c });

describe("queueKey: ↑", () => {
  it("takes back what is queued from an empty box", () => expect(queueKey(up, empty, ctx({ queued: 2 }))).toBe("take-back"));

  it("leaves ↑ to recall when nothing is queued", () => expect(queueKey(up, empty, ctx())).toBeNull());

  it("leaves ↑ to the textarea when the box has text", () => expect(queueKey(up, text, ctx({ queued: 2 }))).toBeNull());

  it("takes back after Claude has gone idle with something still queued", () =>
    expect(queueKey(up, empty, ctx({ running: false, queued: 1 }))).toBe("take-back"));

  it("leaves ↑ with a modifier alone", () => {
    for (const m of ["metaKey", "ctrlKey", "altKey", "shiftKey"] as const) {
      expect(queueKey(k("ArrowUp", { [m]: true }), empty, ctx({ queued: 1 }))).toBeNull();
    }
  });

  it("leaves ↓ alone", () => expect(queueKey(k("ArrowDown"), empty, ctx({ queued: 1 }))).toBeNull());

  it("leaves a digit, bare or with ⌥, to the box, where requestKey leaves every one", () => {
    for (const d of [k("1"), k("2"), k("9"), k("™", { code: "Digit2", altKey: true })]) {
      expect(queueKey(d, empty, ctx({ queued: 2, request: true }))).toBeNull();
      expect(queueKey(d, empty, ctx({ queued: 2 }))).toBeNull();
    }
  });

  it("does nothing mid-IME", () => {
    expect(queueKey(k("ArrowUp", { isComposing: true }), empty, ctx({ queued: 1 }))).toBeNull();
    expect(queueKey(k("ArrowUp", { keyCode: 229 }), empty, ctx({ queued: 1 }))).toBeNull();
  });
});

describe("queueKey: ⌃Enter while Claude works", () => {
  it("sends the box's text, then the queue now", () => expect(queueKey(ctrlEnter, text, ctx())).toBe("submit-send-now"));

  it("sends the queue now from an empty box", () => expect(queueKey(ctrlEnter, empty, ctx({ queued: 1 }))).toBe("send-now"));

  it("leaves an empty box with nothing queued alone", () => expect(queueKey(ctrlEnter, empty, ctx())).toBeNull());

  it("does nothing mid-IME", () => expect(queueKey(k("Enter", { ctrlKey: true, isComposing: true }), text, ctx())).toBeNull());

  it("is not ⌘Enter, ⌃⌥Enter or ⌃⇧Enter", () => {
    expect(queueKey(k("Enter", { metaKey: true }), text, ctx())).toBeNull();
    expect(queueKey(k("Enter", { ctrlKey: true, altKey: true }), text, ctx())).toBeNull();
    expect(queueKey(k("Enter", { ctrlKey: true, shiftKey: true }), text, ctx())).toBeNull();
  });

  it("leaves plain Enter to the composer", () => expect(queueKey(k("Enter"), text, ctx({ queued: 1 }))).toBeNull());
});

describe("queueKey: ⌃Enter while a request waits", () => {
  it("swallows it from an empty box, with or without a queue", () => {
    expect(queueKey(ctrlEnter, empty, ctx({ request: true, queued: 2 }))).toBe("swallow");
    expect(queueKey(ctrlEnter, empty, ctx({ request: true }))).toBe("swallow");
  });

  it("never sends now with text either", () => expect(queueKey(ctrlEnter, text, ctx({ request: true, queued: 1 }))).toBe("swallow"));
});

describe("queueKey: ⌃Enter while idle", () => {
  it("sends the box's text as Enter does", () => expect(queueKey(ctrlEnter, text, ctx({ running: false }))).toBe("submit"));

  it("leaves an empty box alone", () => expect(queueKey(ctrlEnter, empty, ctx({ running: false, queued: 1 }))).toBeNull());
});

describe("queueKey: other keys", () => {
  it("leaves them alone", () => {
    for (const key of ["a", "Escape", "Tab", " ", "Backspace"]) expect(queueKey(k(key), empty, ctx({ queued: 1 }))).toBeNull();
  });
});
