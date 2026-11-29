// @vitest-environment jsdom
import { describe, it, expect, vi, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import ErrorNotice from "./ErrorNotice";
import ComposerDock from "./ComposerDock";
import { composerHandle, DockContext } from "../hooks/useDock";
import { initialChat, type ChatState } from "../lib/chat";
import type { Failure } from "../lib/chatErrors";
import type { ChatHandle } from "../hooks/useChat";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// jsdom has no editing commands: `typeInto` then edits through setRangeText, as a browser without them would.
document.execCommand = () => false;

const turn = (over: Partial<Extract<Failure, { kind: "turn" }>>): Failure => ({
  kind: "turn",
  error: "server_error",
  status: 500,
  stopReason: "stop_sequence",
  resetsAt: null,
  limit: null,
  text: "API Error: 500 Internal server error.",
  prompts: ["a 300-line paste"],
  ...over,
});

function handle(state: Partial<ChatState>): ChatHandle {
  return {
    state: { ...initialChat, host: "live", ...state },
    send: vi.fn(),
    interrupt: vi.fn(),
    answer: vi.fn(async () => true as const),
    dismiss: vi.fn(async () => true as const),
    settle: vi.fn(),
  };
}

let root: Root | null = null;
afterEach(() => {
  act(() => root?.unmount());
  root = null;
  document.body.innerHTML = "";
  vi.useRealTimers();
});

/** The notice in a dock context over a real textarea holding `draft`. */
function mount(chat: ChatHandle, draft = "") {
  const ta = document.createElement("textarea");
  ta.value = draft;
  const host = document.createElement("div");
  document.body.append(ta, host);
  const composer = composerHandle(() => ta);
  root = createRoot(host);
  act(() =>
    root!.render(
      <DockContext.Provider value={{ sessionId: "s", chat, info: { contextTokens: 0 }, composer, showTerminal: () => {} }}>
        <ErrorNotice />
      </DockContext.Provider>,
    ),
  );
  const button = (a: string) => host.querySelector<HTMLButtonElement>(`[data-chat-failure-action="${a}"]`);
  return { ta, host, button };
}

describe("ErrorNotice", () => {
  it("Retry sends “continue”, never the failed prompt, leaves the draft and focuses the box", () => {
    const chat = handle({ failure: turn({}) });
    const { ta, button } = mount(chat, "my draft");
    expect(button("retry")?.title).toBe("Send “continue”");
    act(() => button("retry")!.click());
    expect(chat.send).toHaveBeenCalledWith("continue");
    expect(ta.value).toBe("my draft");
    expect(document.activeElement).toBe(ta);
  });

  it("Edit puts the refused prompts before the draft, a blank line between, the caret after them", () => {
    const chat = handle({ failure: turn({ error: "invalid_request", status: 400, stopReason: "refusal", prompts: ["one", "two"] }) });
    const { ta, button } = mount(chat, "draft");
    expect(button("retry")).toBeNull();
    act(() => button("edit")!.click());
    expect(ta.value).toBe("one\n\ntwo\n\ndraft");
    expect(ta.selectionStart).toBe("one\n\ntwo\n\n".length);
    expect(chat.send).not.toHaveBeenCalled();
  });

  it("a second Edit leaves the message in the box once, the caret after it", () => {
    const chat = handle({ failure: turn({ error: "invalid_request", status: 400, stopReason: "refusal", prompts: ["one"] }) });
    const { ta, button } = mount(chat, "draft");
    act(() => button("edit")!.click());
    ta.setSelectionRange(0, 0);
    act(() => button("edit")!.click());
    expect(ta.value).toBe("one\n\ndraft");
    expect(ta.selectionStart).toBe("one".length);
    expect(document.activeElement).toBe(ta);
    ta.value = "draft";
    act(() => button("edit")!.click());
    expect(ta.value).toBe("one\n\ndraft");
  });

  it("a draft that only begins with the refused prompt still gets the prompt put back before it", () => {
    const chat = handle({ failure: turn({ error: "invalid_request", status: 400, stopReason: "refusal", prompts: ["one"] }) });
    const { ta, button } = mount(chat, "one more");
    act(() => button("edit")!.click());
    expect(ta.value).toBe("one\n\none more");
    expect(ta.selectionStart).toBe("one\n\n".length);
  });

  it("draws Claude's line dim under the sentence, and nothing while Claude runs", () => {
    const failed = mount(handle({ failure: turn({ error: null, status: null, text: "boom\nmore" }) }));
    expect(failed.host.querySelector("[data-chat-failure]")?.getAttribute("data-chat-failure")).toBe("other");
    expect(failed.host.querySelector("[data-chat-failure-detail]")?.textContent).toBe("boom");
    expect(failed.host.querySelector<HTMLElement>("[data-chat-failure-detail]")?.title).toBe("boom\nmore");
    act(() => root?.unmount());
    const running = mount(handle({ failure: turn({}), run: "running" }));
    expect(running.host.innerHTML).toBe("");
  });

  it("turns a limit to the past tense when its reset passes, while shown", () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 10, 26, 11, 29, 59));
    const resetsAt = new Date(2026, 10, 26, 11, 30).getTime() / 1000;
    const { host, button } = mount(handle({ failure: turn({ error: "rate_limit", status: 429, limit: "five_hour", resetsAt }) }));
    expect(host.textContent).toContain("You've used your 5-hour limit. It resets at 11:30 AM.");
    expect(host.querySelector("[data-chat-failure-reset]")?.getAttribute("data-chat-failure-reset")).toBe(String(resetsAt));
    expect(button("retry")?.className).not.toContain("bg-[var(--color-accent-emphasis)]");
    act(() => vi.advanceTimersByTime(1000));
    expect(host.textContent).toContain("Your 5-hour limit reset at 11:30 AM.");
    expect(button("retry")?.className).toContain("bg-[var(--color-accent-emphasis)]");
  });
});

describe("the notice slot", () => {
  it("holds the failure above the refusal and the failed send, and nothing while hosted elsewhere", () => {
    const info = { contextTokens: 0 };
    const dock = (chat: ChatHandle, blocked: Parameters<typeof ComposerDock>[0]["blocked"] = null) =>
      renderToStaticMarkup(<ComposerDock chat={chat} sessionId="s" info={info} history={[]} blocked={blocked} />);
    const html = dock(handle({ failure: turn({}), error: { text: "Your message wasn't sent. It's back in the box.", detail: "raw" } }));
    expect(html.indexOf("data-chat-failure=")).toBeGreaterThan(-1);
    expect(html.indexOf("data-chat-failure=")).toBeLessThan(html.indexOf("data-chat-error-detail"));
    expect(dock(handle({ failure: turn({}) }), { message: "This session is open in another window.", actions: [] })).not.toContain("data-chat-failure=");
  });
});
