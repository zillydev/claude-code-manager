import { describe, expect, it } from "vitest";
import type { CardRequest } from "./requestCard";
import { waitingLine } from "./requestCard";
import { requestKey, type BoxKey } from "./requestKeys";

const k = (key: string, m: Partial<BoxKey> = {}): BoxKey => ({
  key,
  metaKey: false,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  isComposing: false,
  keyCode: 0,
  timeStamp: 1234,
  repeat: false,
  ...m,
});
const box = (text = "", m: { menuOpen?: boolean; confirming?: boolean } = {}) => ({ text, menuOpen: false, confirming: false, ...m });
const question: CardRequest = {
  kind: "question",
  requestId: "r1",
  questions: [{ question: "Which?", header: "", options: [{ label: "A", description: "" }], multiSelect: false }],
};
const permission: CardRequest = { kind: "permission", requestId: "p1" };

describe("requestKey", () => {
  it("leaves every key alone with no request", () => {
    expect(requestKey(k("Enter"), box(), undefined)).toBeNull();
    expect(requestKey(k("ArrowDown"), box(), undefined)).toBeNull();
  });

  it("takes Enter in an empty or whitespace-only box as the card's Enter, at the event's time", () => {
    expect(requestKey(k("Enter"), box(), question)).toEqual({ kind: "key", key: "Enter", at: 1234 });
    expect(requestKey(k("Enter"), box("  \n "), question)).toEqual({ kind: "key", key: "Enter", at: 1234 });
  });

  it("takes Enter with text as the box's answer, a bare number and /model included", () => {
    expect(requestKey(k("Enter"), box("2"), question)).toEqual({ kind: "box", text: "2", confirming: false, at: 1234 });
    expect(requestKey(k("Enter"), box("/model opus"), permission)).toEqual({ kind: "box", text: "/model opus", confirming: false, at: 1234 });
    expect(requestKey(k("Enter"), box("draft", { confirming: true }), question)).toEqual({ kind: "box", text: "draft", confirming: true, at: 1234 });
  });

  it("swallows a held Enter", () => {
    expect(requestKey(k("Enter", { repeat: true }), box(), question)).toBe("swallow");
    expect(requestKey(k("Enter", { repeat: true }), box("text"), permission)).toBe("swallow");
  });

  it("leaves Enter with a modifier to the box", () => {
    for (const m of [{ shiftKey: true }, { altKey: true }, { metaKey: true }]) {
      expect(requestKey(k("Enter", m), box("text"), question)).toBeNull();
    }
  });

  it("refuses ⌃Enter with text with the waiting line, and leaves it with the box empty", () => {
    expect(requestKey(k("Enter", { ctrlKey: true }), box("text"), question)).toEqual({ refusal: waitingLine(question) });
    expect(requestKey(k("Enter", { ctrlKey: true }), box("text"), permission)).toEqual({ refusal: waitingLine(permission) });
    expect(requestKey(k("Enter", { ctrlKey: true }), box(" "), question)).toBeNull();
  });

  it("gives the arrows and Space to the card only while the box is empty", () => {
    for (const key of ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", " "] as const) {
      expect(requestKey(k(key), box(), question)).toEqual({ kind: "key", key, at: 1234 });
      expect(requestKey(k(key), box("text"), question)).toBeNull();
      expect(requestKey(k(key, { shiftKey: true }), box(), question)).toBeNull();
      expect(requestKey(k(key, { metaKey: true }), box(), question)).toBeNull();
    }
  });

  it("types a number key, the box empty or not: it never picks", () => {
    expect(requestKey(k("2", { code: "Digit2" }), box(), question)).toBeNull();
    expect(requestKey(k("3", { code: "Digit3" }), box(" \n"), question)).toBeNull();
    expect(requestKey(k("1", { code: "Digit1" }), box(), permission)).toBeNull();
    expect(requestKey(k("2", { code: "Digit2" }), box("take "), question)).toBeNull();
  });

  it("leaves ⌥ and a number to the box, which types its symbol: it picks nothing, so the highlight stays", () => {
    const alt = (n: number, sym: string, m: Partial<BoxKey> = {}) => k(sym, { code: `Digit${n}`, altKey: true, ...m });
    for (const r of [question, permission]) {
      for (const text of ["", "a draft"]) {
        expect(requestKey(alt(2, "™"), box(text), r)).toBeNull();
        expect(requestKey(alt(1, "¡"), box(text), r)).toBeNull();
        expect(requestKey(alt(9, "ª"), box(text), r)).toBeNull();
      }
      expect(requestKey(alt(2, "™", { repeat: true }), box(), r)).toBeNull();
    }
    expect(requestKey(k("2", { code: "Digit2", metaKey: true }), box(), question)).toBeNull();
  });

  it("types every other key into the box", () => {
    expect(requestKey(k("a"), box(), permission)).toBeNull();
    expect(requestKey(k("Escape"), box(), permission)).toBeNull();
    expect(requestKey(k("Tab", { shiftKey: true }), box(), question)).toBeNull();
  });

  it("takes nothing mid-IME, the committing Enter included", () => {
    expect(requestKey(k("Enter", { isComposing: true }), box("かな"), question)).toBeNull();
    expect(requestKey(k("Enter", { keyCode: 229 }), box("かな"), question)).toBeNull();
    expect(requestKey(k("ArrowDown", { isComposing: true }), box(), question)).toBeNull();
  });

  it("leaves every key to an open menu", () => {
    expect(requestKey(k("Enter"), box("", { menuOpen: true }), question)).toBeNull();
    expect(requestKey(k("ArrowDown"), box("", { menuOpen: true }), question)).toBeNull();
    expect(requestKey(k("2"), box("", { menuOpen: true }), question)).toBeNull();
    expect(requestKey(k("Enter", { ctrlKey: true }), box("x", { menuOpen: true }), question)).toBeNull();
  });
});
