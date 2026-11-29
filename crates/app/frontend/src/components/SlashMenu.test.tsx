// @vitest-environment jsdom
import { describe, it, expect, vi, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import ComposerDock from "./ComposerDock";
import { activeRow, stepRow } from "./SlashMenu";
import { initialChat, type ChatState } from "../lib/chat";
import { drafts } from "../lib/drafts";
import { closeMenu } from "../lib/dockMenu";
import { rank, type CommandRow } from "../lib/slash";
import type { ChatInfo, CommandInfo, InfoReply } from "../lib/control";
import type { ChatHandle } from "../hooks/useChat";

const cmd = (name: string, over: Partial<CommandInfo> = {}): CommandInfo => ({ name, description: `${name} it`, argumentHint: "", aliases: [], builtin: true, ...over });
const commands = [
  cmd("clear"),
  cmd("compact"),
  cmd("context"),
  cmd("usage", { description: "Show plan usage", aliases: ["cost"] }),
  cmd("__remote-workflow"),
  cmd("slash-cmd", { builtin: false, description: "A project command (project)", argumentHint: "<word>" }),
  cmd("chrome-browser", { builtin: false, description: "Drive Chrome (claude.ai sync)", aliases: ["anthropic-skills:chrome-browser"] }),
];
const info = (cs: CommandInfo[]): ChatInfo => ({
  version: "2.1.332",
  models: [],
  outputStyle: "default",
  outputStyles: [],
  plan: null,
  provider: null,
  fastMode: { state: "off", disabledReason: null },
  folder: { commands: cs, agents: [] },
});
const reply: { current: InfoReply | null } = { current: { info: info(commands), live: false, at: 1, folderFrom: null } };

vi.mock("../lib/control", async (orig) => ({
  ...(await orig<typeof import("../lib/control")>()),
  control: { info: async () => reply.current, onInfo: () => () => {}, ask: async () => ({}) },
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// jsdom has no editing commands or layout.
document.execCommand = () => false;
Element.prototype.scrollIntoView = () => {};
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

let root: Root | null = null;
let n = 0;
afterEach(() => {
  act(() => root?.unmount());
  root = null;
  closeMenu();
  document.body.innerHTML = "";
});

const setValue = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;

async function dock(state: Partial<ChatState> = {}) {
  const sessionId = `s${++n}`;
  const chat: ChatHandle = {
    state: { ...initialChat, host: "live", ...state },
    send: vi.fn(),
    interrupt: vi.fn(),
    answer: vi.fn(async () => true as const),
    dismiss: vi.fn(async () => true as const),
    settle: vi.fn(),
  };
  const onShowTerminal = vi.fn();
  const host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  const info0 = { contextTokens: 0 };
  await act(async () =>
    root!.render(<ComposerDock chat={chat} sessionId={sessionId} cwd="/work" info={info0} history={["/context"]} blocked={null} onShowTerminal={onShowTerminal} />),
  );
  const ta = host.querySelector<HTMLTextAreaElement>("textarea")!;
  ta.focus();
  const q = <T extends Element = HTMLElement>(sel: string) => host.querySelector<T>(sel);
  return {
    chat,
    ta,
    q,
    onShowTerminal,
    menu: () => q("[data-chat-menu=slash]"),
    rows: () => [...host.querySelectorAll("[data-chat-command]")].map((e) => e.getAttribute("data-chat-command")),
    active: () => q("[data-chat-command][data-active]")?.getAttribute("data-chat-command") ?? null,
    type: (text: string, caret = text.length) =>
      act(() => {
        setValue.call(ta, text);
        ta.setSelectionRange(caret, caret);
        ta.dispatchEvent(new Event("input", { bubbles: true }));
      }),
    key: (key: string, m: KeyboardEventInit = {}) => act(() => void ta.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...m }))),
    box: () => drafts.text(sessionId),
  };
}

describe("the / menu in the dock", () => {
  it("opens on a typed /, listing what Claude runs here alphabetically, less what is refused and Claude's own", async () => {
    const d = await dock();
    d.type("/");
    expect(d.menu()).not.toBeNull();
    expect(d.rows()).toEqual(["chrome-browser", "compact", "context", "slash-cmd", "usage"]);
    expect(d.q('[data-chat-command="slash-cmd"]')!.textContent).toContain("project");
    expect(d.q('[data-chat-command="chrome-browser"]')!.textContent).toContain("claude.ai");
    expect(d.q('[data-chat-command="usage"]')!.title).toBe("/usage: Enter runs it, Tab completes it");
    // Nothing inside the row has a tooltip of its own, which would win over the row's under the pointer.
    expect(d.q('[data-chat-command="usage"] [title]')).toBeNull();
  });

  it("on a bare /, highlights the first row and Enter runs it, as the TUI does", async () => {
    const d = await dock();
    d.type("/");
    expect(d.active()).toBe("chrome-browser");
    d.key("Enter");
    expect(d.chat.send).toHaveBeenCalledWith("/chrome-browser", undefined);
  });

  it("never opens on a text set from outside, such as ↑'s recall", async () => {
    const d = await dock();
    d.key("ArrowUp");
    expect(d.box()).toBe("/context");
    expect(d.menu()).toBeNull();
  });

  it("highlights the first prefix match; ↓ moves it; Enter runs that row as if typed, keeping the rest", async () => {
    const d = await dock();
    d.type("/co");
    expect(d.active()).toBe("compact");
    d.key("ArrowDown");
    expect(d.active()).toBe("context");
    d.key("Enter");
    expect(d.chat.send).toHaveBeenCalledWith("/context", undefined);
    expect(d.menu()).toBeNull();

    d.type("/slash-cdm hello", 10);
    d.type("/slash-c hello", 8);
    expect(d.active()).toBe("slash-cmd");
    d.key("Enter");
    expect(d.chat.send).toHaveBeenLastCalledWith("/slash-cmd hello", undefined);
  });

  it("with nothing highlighted, Enter closes the menu and sends the text as typed, which the verdict refuses", async () => {
    const d = await dock();
    d.type("/plan");
    expect(d.rows()).toEqual(["usage"]);
    expect(d.active()).toBeNull();
    d.key("Enter");
    expect(d.menu()).toBeNull();
    expect(d.chat.send).not.toHaveBeenCalled();
    expect(d.q("[data-chat-refusal]")!.textContent).toContain("/plan works only in the Terminal tab.");
    expect(d.box()).toBe("/plan");
    d.q<HTMLButtonElement>('[data-chat-refusal-action="terminal"]')!.click();
    expect(d.onShowTerminal).toHaveBeenCalled();
  });

  it("refuses an unlisted name with both ways on; Send anyway sends it and empties the box", async () => {
    const d = await dock();
    d.type("/nope");
    d.key("Enter");
    expect(d.q("[data-chat-refusal]")!.textContent).toContain("Claude doesn't list /nope here. It may work in the Terminal tab.");
    const actions = [...d.q("[data-chat-refusal]")!.querySelectorAll("button")].map((b) => b.textContent);
    expect(actions).toEqual(["Send anyway", "Go to Terminal"]);
    act(() => d.q<HTMLButtonElement>('[data-chat-refusal-action="send-anyway"]')!.click());
    expect(d.chat.send).toHaveBeenCalledWith("/nope", {});
    expect(d.box()).toBe("");
  });

  it("leaves a bare digit to the next step, so it types into the box with the menu open", async () => {
    const d = await dock();
    d.type("/co");
    const ev = new KeyboardEvent("keydown", { key: "2", code: "Digit2", bubbles: true, cancelable: true });
    act(() => void d.ta.dispatchEvent(ev));
    expect(ev.defaultPrevented).toBe(false);
    expect(d.menu()).not.toBeNull();
    expect(d.active()).toBe("compact");
  });

  it("takes ⌃Enter as its Enter before the queue sees it: while Claude works, the picked row stops the reply", async () => {
    const d = await dock({ run: "running" });
    d.type("/conte");
    d.key("Enter", { ctrlKey: true });
    expect(d.chat.send).toHaveBeenCalledWith("/context", { sendNow: true });
  });

  it("Tab completes the row and leaves its argument hint as ghost text until something is typed", async () => {
    const d = await dock();
    d.type("/slash");
    d.key("Tab");
    expect(d.box()).toBe("/slash-cmd ");
    expect(d.menu()).toBeNull();
    expect(d.q("[data-chat-ghost]")?.textContent).toBe("<word>");
    d.type("/slash-cmd x");
    expect(d.q("[data-chat-ghost]")).toBeNull();
    expect(d.menu()).toBeNull();
  });

  it("closes on a space, on Esc without stopping Claude, and does not open while a request waits", async () => {
    const d = await dock({ run: "running" });
    d.type("/co");
    d.type("/co ");
    expect(d.menu()).toBeNull();
    d.type("/co");
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true })));
    expect(d.menu()).toBeNull();
    expect(d.chat.interrupt).not.toHaveBeenCalled();

    const w = await dock({ requests: [{ kind: "question", requestId: "r", toolUseId: "t", questions: [{ question: "Which?", header: "", options: [{ label: "A", description: "" }], multiSelect: false }] }] });
    w.type("/co");
    expect(w.menu()).toBeNull();
  });

  it("says what it can with no list, or another folder's", async () => {
    reply.current = { info: info(commands), live: false, at: 1, folderFrom: "/elsewhere" };
    const d = await dock();
    d.type("/");
    expect(d.rows()).toEqual(["chrome-browser", "compact", "context", "usage"]);
    expect(d.menu()!.textContent).toContain("This folder's own commands show once Claude has started here.");
    reply.current = null;
    const e = await dock();
    e.type("/");
    expect(e.menu()!.textContent).toContain("Claude lists its commands once it has started in this folder. Send a message, then type / again.");
    reply.current = { info: info(commands), live: false, at: 1, folderFrom: null };
  });
});

describe("the highlight", () => {
  const row = (name: string): CommandRow => ({ name, description: "", argumentHint: "", aliases: [], builtin: true, source: null });
  const rows = ["compact", "context", "usage"].map(row);

  it("keeps a moved row for its query while listed; a new query drops it", () => {
    const ranked = rank(rows, "co");
    expect(activeRow(ranked, "co", null)).toBe("compact");
    expect(activeRow(ranked, "co", { query: "co", name: "context" })).toBe("context");
    expect(activeRow(rank(rows, "con"), "con", { query: "co", name: "compact" })).toBe("context");
  });

  it("steps wrapping, from none ↓ to the first and ↑ to the last", () => {
    const names = ["a", "b", "c"];
    expect([stepRow(names, null, true), stepRow(names, null, false), stepRow(names, "c", true), stepRow(names, "a", false)]).toEqual(["a", "c", "a", "c"]);
    expect(stepRow([], null, true)).toBeNull();
  });
});
