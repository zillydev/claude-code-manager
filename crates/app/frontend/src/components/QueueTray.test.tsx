import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import QueueTray, { rowKey } from "./QueueTray";
import { DockContext, composerHandle, type DockContextValue } from "../hooks/useDock";
import { initialChat, type ChatRequest, type ChatState } from "../lib/chat";
import type { ChatHandle } from "../hooks/useChat";

const key = (k: string, m: Partial<Parameters<typeof rowKey>[0]> = {}) => ({
  key: k,
  code: "",
  metaKey: false,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  keyCode: 0,
  isComposing: false,
  ...m,
});
const idle = { request: false };

describe("rowKey", () => {
  it("moves, edits, withdraws and opens from a focused row", () => {
    expect(["ArrowUp", "ArrowDown", "Enter", "Backspace", "Delete", " "].map((k) => rowKey(key(k), idle))).toEqual([
      "prev",
      "next",
      "edit",
      "withdraw",
      "withdraw",
      "toggle",
    ]);
  });

  it("sends now on ⌃Enter, and does nothing while a request waits", () => {
    expect(rowKey(key("Enter", { ctrlKey: true }), idle)).toBe("send-now");
    expect(rowKey(key("Enter", { ctrlKey: true }), { request: true })).toBe("swallow");
  });

  it("moves a typed letter to the box, and leaves ⌥P, shortcuts, Tab, Esc and IME to the page", () => {
    expect(rowKey(key("a"), idle)).toBe("box");
    expect(rowKey(key("A", { shiftKey: true }), idle)).toBe("box");
    expect(rowKey(key("π", { altKey: true, code: "KeyP" }), idle)).toBeNull();
    expect(rowKey(key("c", { ctrlKey: true }), idle)).toBeNull();
    expect(rowKey(key("k", { metaKey: true }), idle)).toBeNull();
    expect(rowKey(key("Tab"), idle)).toBeNull();
    expect(rowKey(key("Escape"), idle)).toBeNull();
    expect(rowKey(key("Enter", { keyCode: 229 }), idle)).toBeNull();
  });
});

const question: ChatRequest = {
  kind: "question",
  requestId: "r1",
  toolUseId: "t1",
  questions: [{ question: "Which?", header: "", multiSelect: false, options: [{ label: "A", description: "" }] }],
};

function draw(over: Partial<ChatState>): string {
  const state: ChatState = { ...initialChat, host: "live", run: "running", ...over };
  const chat = { state } as ChatHandle;
  const ctx: DockContextValue = { sessionId: "s", chat, info: {} as DockContextValue["info"], composer: composerHandle(() => null), showTerminal: () => {} };
  return renderToStaticMarkup(
    <DockContext.Provider value={ctx}>
      <QueueTray />
    </DockContext.Provider>,
  );
}

describe("QueueTray", () => {
  const prompts: ChatState["prompts"] = [
    { uuid: "a", text: "first", state: "queued" },
    { uuid: "b", text: "second", state: "queued" },
    { uuid: "c", text: "typed just now", state: "sending" },
    { uuid: "d", text: "taken", state: "started", takenAt: 1 },
  ];

  it("draws one row per prompt behind, Send now on the first, none on one still sending", () => {
    const html = draw({ prompts });
    expect(html.match(/data-chat-queued=/g)).toHaveLength(3);
    expect(html).not.toContain("taken");
    expect(html.match(/data-chat-queue-send-now/g)).toHaveLength(1);
    expect(html.match(/data-chat-queue-edit/g)).toHaveLength(2);
    expect(html).toContain("Sending…");
    expect(html).toContain('aria-label="Queued message: first"');
    expect(html).not.toContain("data-chat-prompt");
  });

  it("offers no Send now while a request waits", () => {
    expect(draw({ prompts, requests: [question] })).not.toContain("data-chat-queue-send-now");
  });

  it("draws nothing with nothing behind", () => {
    expect(draw({ prompts: prompts.slice(3) })).toBe("");
  });
});
