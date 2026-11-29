import { describe, it, expect, vi } from "vitest";
import { createRef } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import Composer, { buttonRole, isRunning, submit } from "./Composer";
import ComposerDock from "./ComposerDock";
import { initialChat, type ChatState } from "../lib/chat";
import { createDrafts, drafts } from "../lib/drafts";
import type { DockInfo } from "../lib/dock";
import type { ChatHandle } from "../hooks/useChat";

function handle(state: Partial<ChatState> = {}): ChatHandle {
  return {
    state: { ...initialChat, ...state },
    send: vi.fn(),
    interrupt: vi.fn(),
    answer: vi.fn(async () => true as const),
    dismiss: vi.fn(async () => true as const),
    settle: vi.fn(),
  };
}

const info: DockInfo = { contextTokens: 347_000 };

const card = (chat: ChatHandle, sessionId: string, extra: Partial<Parameters<typeof Composer>[0]> = {}) =>
  renderToStaticMarkup(
    <Composer chat={chat} sessionId={sessionId} info={info} history={[]} taRef={createRef()} onRefused={() => {}} {...extra} />,
  );

describe("Composer", () => {
  it("sends and empties the box", () => {
    const store = createDrafts(null);
    const chat = handle();
    store.set("s1", "hello");
    expect(submit(chat, "s1", " hello ", store)).toBeNull();
    expect(chat.send).toHaveBeenCalledWith("hello", undefined);
    expect(store.text("s1")).toBe("");
  });

  it("sends with ⌃Enter's options", () => {
    const chat = handle();
    expect(submit(chat, "s1", "now", createDrafts(null), { sendNow: true })).toBeNull();
    expect(chat.send).toHaveBeenCalledWith("now", { sendNow: true });
  });

  it("does not send a blank prompt", () => {
    const chat = handle();
    expect(submit(chat, "s1", "  \n ", createDrafts(null))).toBeNull();
    expect(chat.send).not.toHaveBeenCalled();
  });

  it("refuses /clear and keeps the text", () => {
    const store = createDrafts(null);
    const chat = handle();
    store.set("s2", "/clear");
    expect(submit(chat, "s2", "/clear", store)).toEqual({ text: "/clear isn't available here: use + Claude to start a new session.", actions: [] });
    expect(chat.send).not.toHaveBeenCalled();
    expect(store.text("s2")).toBe("/clear");
  });

  it("refuses by the verdict with its ways on, and Send anyway sends past it", () => {
    const store = createDrafts(null);
    const chat = handle();
    const own = { own: true, rows: [{ name: "context", description: "", argumentHint: "", aliases: [], builtin: true, source: null }] };
    expect(submit(chat, "s3", "/help", store, undefined, own)).toEqual({ text: "/help works only in the Terminal tab.", actions: ["terminal"] });
    expect(submit(chat, "s3", "/nope x", store, undefined, own)).toEqual({
      text: "Claude doesn't list /nope here. It may work in the Terminal tab.",
      actions: ["send-anyway", "terminal"],
    });
    expect(submit(chat, "s3", "/nope x", store, undefined, { ...own, own: false })).toBeNull();
    expect(chat.send).toHaveBeenLastCalledWith("/nope x", undefined);
    store.set("s3", "/nope again");
    expect(submit(chat, "s3", "/nope again", store, { anyway: true, sendNow: true }, own)).toBeNull();
    expect(chat.send).toHaveBeenLastCalledWith("/nope again", { sendNow: true });
    expect(store.text("s3")).toBe("");
  });

  it("gives the one button its role from Claude and the box", () => {
    expect(buttonRole(false, false)).toBe("send");
    expect(buttonRole(false, true)).toBe("send");
    expect(buttonRole(true, false)).toBe("stop");
    expect(buttonRole(true, true)).toBe("queue");
    expect(isRunning(handle({ host: "starting" }))).toBe(true);
    expect(isRunning(handle({ host: "live", run: "requires_action" }))).toBe(true);
    expect(isRunning(handle({ host: "live" }))).toBe(false);
  });

  it("draws Stop while Claude works with an empty box, and a dim Send when idle", () => {
    const running = card(handle({ host: "live", run: "running" }), "r1");
    expect(running).toContain('data-chat-role="stop"');
    expect(running).toContain('title="Stop (Esc)"');
    const idle = card(handle(), "r2");
    expect(idle).toContain('data-chat-role="send"');
    expect(idle).toMatch(/<button[^>]*disabled=""[^>]*data-chat-role="send"/);
  });

  it("draws Queue while Claude works and the box has text", () => {
    drafts.set("q1", "and also this");
    const html = card(handle({ host: "live", run: "running" }), "q1");
    expect(html).toContain('data-chat-role="queue"');
    expect(html).toContain("it will be queued");
    drafts.set("q1", "");
  });

  it("shows the draft the store keeps for this session only", () => {
    drafts.set("d1", "half a thought");
    expect(card(handle(), "d1")).toContain("half a thought");
    expect(card(handle(), "d2")).not.toContain("half a thought");
    drafts.set("d1", "");
  });

  it("names the context in tokens, never as a share of a window it does not know", () => {
    const html = card(handle(), "c1");
    expect(html).toContain("347k");
    expect(html).not.toContain("%");
  });

  it("mounts the chip it is given first in the toolbar", () => {
    const html = card(handle(), "m1", { chip: <span data-chat-model="">opus-5-5</span> });
    expect(html.indexOf("data-chat-model")).toBeLessThan(html.indexOf("Attaching files"));
  });

  it("holds the hosted-elsewhere notice in the card", () => {
    const blocked = { message: "This session is running in the Terminal tab.", actions: [{ label: "Go to Terminal", onClick: () => {}, primary: true }] };
    const html = card(handle(), "b1", { blocked });
    expect(html).toContain("data-chat-blocked");
    expect(html).toContain("Go to Terminal");
    expect(html).not.toContain("<textarea");
  });
});

describe("Composer, while Claude waits on a request", () => {
  const waiting = { host: "live" as const, run: "requires_action" as const };
  const answering = (label: string, ready: boolean, placeholder = "Type your own answer…") => ({ label, placeholder, ready, submit: vi.fn() });

  it("makes the button Answer with the given label and the box's placeholder", () => {
    drafts.set("a1", "teal");
    const html = card(handle(waiting), "a1", { answering: answering("Deny", true) });
    expect(html).toContain('data-chat-role="answer"');
    expect(html).toContain('title="Deny (Enter)"');
    expect(html).toContain("Deny");
    expect(html).toContain('placeholder="Type your own answer…"');
    expect(html).not.toContain("queued");
    drafts.set("a1", "");
  });

  it("is Stop while Enter would send nothing", () => {
    const html = card(handle(waiting), "a2", { answering: answering("Answer", false, "Or say what Claude should do instead…") });
    expect(html).toContain('data-chat-role="stop"');
    expect(html).toContain("Or say what Claude should do instead…");
    expect(buttonRole(true, true, { ready: false })).toBe("stop");
    expect(buttonRole(true, false, { ready: true })).toBe("answer");
  });
});

describe("ComposerDock", () => {
  const dock = (chat: ChatHandle, blocked: Parameters<typeof ComposerDock>[0]["blocked"] = null) =>
    renderToStaticMarkup(<ComposerDock chat={chat} sessionId="k1" info={info} history={[]} blocked={blocked} />);

  it("draws every slot, the activity row always", () => {
    const html = dock(handle());
    for (const slot of ["notice", "request", "tasks", "queue", "activity", "attachments", "toolbar-left", "toolbar-right", "menu"]) {
      expect(html).toContain(`data-chat-slot="${slot}"`);
    }
    expect(html).toContain("data-chat-dock");
  });

  it("says Claude is starting on the activity row", () => {
    expect(dock(handle({ host: "starting" }))).toMatch(/data-chat-slot="activity"[^]*Starting Claude…/);
  });

  it("leaves the activity row empty under the hosted-elsewhere notice", () => {
    const blocked = { message: "This session is open in another window.", actions: [] };
    const html = dock(handle({ host: "starting" }), blocked);
    expect(html).toContain("data-chat-blocked");
    expect(html).not.toContain("data-activity=");
  });

  it("shows why a send failed above the card", () => {
    const html = dock(handle({ error: { text: "Your message wasn't sent. It's back in the box.", detail: "boom: raw" } }));
    expect(html).toMatch(/data-chat-error[^]*sent\. It&#x27;s back in the box\.[^]*data-chat-error-detail[^]*boom: raw/);
  });
});
