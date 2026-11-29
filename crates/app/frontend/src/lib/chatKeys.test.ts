import { describe, expect, it } from "vitest";
import { composerKey, imeKey, PANE_KEYS, paneKey, type KeyLike, type PaneContext } from "./chatKeys";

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
const ctx = (c: Partial<PaneContext> = {}): PaneContext => ({ target: "composer", running: false, request: false, control: false, ...c });

describe("composerKey", () => {
  it("sends on Enter", () => expect(composerKey(k("Enter"), "hi")).toBe("send"));

  it("leaves Shift+Enter to the textarea's own new line", () => expect(composerKey(k("Enter", { shiftKey: true }), "")).toBeNull());

  it("makes a new line on ⌥Enter and ⌃J", () => {
    expect(composerKey(k("Enter", { altKey: true }), "")).toBe("newline");
    expect(composerKey(k("j", { ctrlKey: true }), "")).toBe("newline");
  });

  it("turns a \\ before the caret and Enter into a new line", () => {
    expect(composerKey(k("Enter"), "line one\\")).toBe("backslash-newline");
  });

  it("ignores IME keys, the committing Enter included", () => {
    expect(imeKey({ isComposing: false, keyCode: 229 })).toBe(true);
    expect(composerKey(k("Enter", { keyCode: 229 }), "")).toBeNull();
    expect(composerKey(k("Enter", { isComposing: true }), "")).toBeNull();
  });

  it("leaves Esc to bubble to the pane", () => expect(composerKey(k("Escape"), "")).toBeNull());

  it("offers ↑ and ↓ to recall, but not Shift+↑, which selects", () => {
    expect(composerKey(k("ArrowUp"), "")).toBe("up");
    expect(composerKey(k("ArrowDown"), "")).toBe("down");
    expect(composerKey(k("ArrowUp", { shiftKey: true }), "")).toBeNull();
  });
});

describe("paneKey", () => {
  it("takes ⌥P, ⌥T and ⌥O by code from the box, the transcript, the dock and the body, before the printable rule", () => {
    const opt = (code: string, key: string, m: Partial<KeyLike> = {}) => k(key, { code, altKey: true, ...m });
    for (const target of ["composer", "transcript", "dock", "body"] as const) {
      expect(paneKey(opt("KeyP", "π"), ctx({ target })), target).toBe("model-menu");
      expect(paneKey(opt("KeyT", "†"), ctx({ target })), target).toBe("thinking");
      expect(paneKey(opt("KeyO", "ø"), ctx({ target })), target).toBe("fast");
      expect(paneKey(opt("KeyP", "π", { repeat: true }), ctx({ target })), `${target}: a held ⌥P is one open`).toBe("swallow");
    }
    expect(paneKey(opt("KeyP", "π", { isComposing: true }), ctx({ target: "transcript" }))).toBeNull();
    expect(paneKey(opt("KeyP", "π", { keyCode: 229 }), ctx())).toBeNull();
    expect(paneKey(opt("KeyP", "Π", { shiftKey: true }), ctx({ target: "transcript" })), "⇧⌥P is a character").toBe("focus-composer");
    expect(paneKey(opt("KeyP", "π", { metaKey: true }), ctx())).toBeNull();
    expect(paneKey(opt("KeyP", "π"), ctx({ target: "other" }))).toBeNull();
    expect(paneKey(opt("KeyK", "˚"), ctx({ target: "transcript" })), "another ⌥ letter from the transcript is still printable").toBe("focus-composer");
  });

  it("stops a running turn on Esc and ⌘., never otherwise", () => {
    expect(paneKey(k("Escape"), ctx({ running: true }))).toBe("stop");
    expect(paneKey(k(".", { metaKey: true }), ctx({ running: true, target: "other" }))).toBe("stop");
    expect(paneKey(k("Escape"), ctx())).toBeNull();
  });

  it("leaves an Esc an overlay took", () => {
    expect(paneKey(k("Escape", { defaultPrevented: true }), ctx({ running: true }))).toBeNull();
  });

  it("stops on ⌃C only from the box or the transcript, and only while running", () => {
    expect(paneKey(k("c", { ctrlKey: true }), ctx({ running: true }))).toBe("stop");
    expect(paneKey(k("c", { ctrlKey: true }), ctx({ running: true, target: "transcript" }))).toBe("stop");
    expect(paneKey(k("c", { ctrlKey: true }), ctx({ running: true, target: "other" }))).toBeNull();
    expect(paneKey(k("c", { ctrlKey: true }), ctx({ running: true, target: "dock" }))).toBe("stop");
    expect(paneKey(k("c", { ctrlKey: true }), ctx({ target: "dock" }))).toBeNull();
    expect(paneKey(k("c", { ctrlKey: true }), ctx())).toBeNull();
  });

  it("opens the keys list on ⌘/", () => expect(paneKey(k("/", { metaKey: true }), ctx({ target: "body" }))).toBe("keys-list"));

  it("pages the transcript from the box", () => {
    expect(paneKey(k("PageUp"), ctx())).toBe("page-up");
    expect(paneKey(k("PageDown"), ctx())).toBe("page-down");
    expect(paneKey(k("PageDown"), ctx({ target: "transcript" }))).toBeNull();
  });

  it("reaches a request card with Shift+Tab, and leaves Tab alone", () => {
    expect(paneKey(k("Tab", { shiftKey: true }), ctx({ request: true }))).toBe("focus-request");
    expect(paneKey(k("Tab", { shiftKey: true }), ctx())).toBeNull();
    expect(paneKey(k("Tab"), ctx({ request: true }))).toBeNull();
  });

  it("sends a typed character from the transcript to the box", () => {
    expect(paneKey(k("a"), ctx({ target: "transcript" }))).toBe("focus-composer");
    expect(paneKey(k("A", { shiftKey: true }), ctx({ target: "body" }))).toBe("focus-composer");
  });

  it("leaves Space, shortcuts, IME and other fields their keys", () => {
    expect(paneKey(k(" "), ctx({ target: "transcript" }))).toBeNull();
    expect(paneKey(k("a", { metaKey: true }), ctx({ target: "transcript" }))).toBeNull();
    expect(paneKey(k("a", { keyCode: 229 }), ctx({ target: "transcript" }))).toBeNull();
    expect(paneKey(k("a"), ctx({ target: "other" }))).toBeNull();
    expect(paneKey(k("a"), ctx())).toBeNull();
  });

  it("sends Enter to the box from the transcript or nothing while a card is up, but leaves a control its own Enter", () => {
    const up = { request: true, running: true };
    expect(paneKey(k("Enter"), ctx({ ...up, target: "body" }))).toBe("focus-composer");
    expect(paneKey(k("Enter"), ctx({ ...up, target: "transcript" }))).toBe("focus-composer");
    expect(paneKey(k("Enter"), ctx({ ...up, target: "transcript", control: true }))).toBeNull();
    expect(paneKey(k("Enter"), ctx({ target: "transcript" }))).toBeNull();
    expect(paneKey(k("Enter", { shiftKey: true }), ctx({ ...up, target: "body" }))).toBeNull();
    expect(paneKey(k("x"), ctx({ ...up, target: "transcript", control: true }))).toBe("focus-composer");
  });
});

describe("PANE_KEYS", () => {
  it("lists a number on the focused card as the one-key pick, and no ⌥ and a number", () => {
    const rows = Object.fromEntries(PANE_KEYS.map((r) => [r.keys, r.does]));
    expect(rows["A number on the card (Shift+Tab)"]).toBe("Choose that option at once");
    expect(rows["Enter with a permission up"]).toBe("Take the highlighted choice: Allow, or Deny on a card Claude marks to start there");
    expect(PANE_KEYS.some((r) => /⌥[0-9]/.test(r.keys + r.does))).toBe(false);
  });
});
