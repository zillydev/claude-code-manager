// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import type { ChatState } from "../lib/chat";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** xterm's stand-in: `open` puts its textarea in the host, `focus` focuses it. */
class FakeTerminal {
  rows = 24;
  cols = 80;
  options: Record<string, unknown> = {};
  textarea: HTMLTextAreaElement | null = null;
  loadAddon() {}
  attachCustomKeyEventHandler() {}
  onData() {
    return { dispose() {} };
  }
  open(host: HTMLElement) {
    this.textarea = document.createElement("textarea");
    host.append(this.textarea);
  }
  focus() {
    this.textarea?.focus();
  }
  write() {}
  clear() {}
  dispose() {}
}

const h = vi.hoisted(() => ({
  open: [] as Record<string, unknown>[],
  /** What `terminal_open` answers next, given the key the view proposed. */
  answer: (key: string): unknown => ({ status: "started", pty_key: key, owner: null, host: null }),
  handlers: new Map<string, (e: { payload: unknown }) => void>(),
  chat: { run: "idle", prompts: [] } as Pick<ChatState, "run" | "prompts">,
}));

vi.mock("@xterm/xterm", () => ({ Terminal: FakeTerminal }));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class { fit() {} } }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: Record<string, unknown> = {}) => {
    if (cmd !== "terminal_open") return null;
    h.open.push(args);
    return h.answer(args.ptyKey as string);
  }),
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({ getCurrentWebviewWindow: () => ({ label: "main" }) }));
vi.mock("../lib/unlisten", () => ({
  subscribe: (event: string, handler: (e: { payload: unknown }) => void) => {
    h.handlers.set(event, handler);
    return { ready: Promise.resolve(), off: () => {} };
  },
}));
vi.mock("../lib/chatStore", () => ({ chatStore: { getState: () => h.chat } }));
vi.mock("../hooks/useConfig", () => ({ useConfig: () => ({ config: { typography: { monoFont: "Menlo" } }, resolvedTheme: "dark" }) }));

const { default: TerminalView } = await import("./TerminalView");

const started = (key: string) => ({ status: "started", pty_key: key, owner: null, host: null });
const busy = (owner: string, host: "chat" | "terminal") => () => ({ status: "busy", pty_key: null, owner, host });

let root: Root | null = null;
let container: HTMLDivElement;
const onTakeOver = vi.fn();

const settle = async () => {
  for (let i = 0; i < 5; i++) await act(async () => {});
};

async function show(active = true) {
  await act(async () => root!.render(<TerminalView sessionId="s" filePath="/f" active={active} provider="claude" onTakeOver={onTakeOver} />));
  await settle();
}

const fire = async (event: string, payload: unknown) => {
  await act(async () => h.handlers.get(event)?.({ payload }));
  await settle();
};
const lastKey = () => h.open[h.open.length - 1].ptyKey as string;
const focused = () => document.activeElement;
const textarea = () => container.querySelector("textarea");
const button = (name: string) => container.querySelector(`[data-terminal-${name}]`);

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => (cb(0), 1));
  vi.stubGlobal("cancelAnimationFrame", () => {});
  h.open.length = 0;
  h.answer = started;
  h.chat = { run: "idle", prompts: [] };
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root?.unmount());
  root = null;
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

describe("TerminalView's focus", () => {
  it("is the terminal on the first show of a free session", async () => {
    await show();
    expect(focused()).toBe(textarea());
  });

  it("is Open here instead over this window's idle chat", async () => {
    h.answer = busy("main", "chat");
    await show();
    expect(focused()).toBe(button("take-over"));
  });

  it("stays the terminal over a chat that runs or waits on a request, so Enter ends nothing", async () => {
    for (const run of ["running", "requires_action"] as const) {
      h.chat = { run, prompts: [] };
      h.answer = busy("main", "chat");
      await show();
      expect(button("take-over")).not.toBeNull();
      expect(focused()).toBe(textarea());
      act(() => root?.unmount());
      root = createRoot(container);
    }
  });

  it("is Switch to it when another window has the session", async () => {
    h.answer = busy("other", "terminal");
    await show();
    expect(focused()).toBe(button("switch"));
  });

  it("is Restart when the tab is shown again after its terminal exited", async () => {
    await show();
    await fire("terminal-exit", { ptyKey: lastKey() });
    await show(false);
    await show(true);
    expect(focused()).toBe(button("restart"));
  });

  it("stays in the terminal when it exits while the tab shows", async () => {
    await show();
    await fire("terminal-exit", { ptyKey: lastKey() });
    expect(button("restart")).not.toBeNull();
    expect(focused()).toBe(textarea());
  });

  it("is Open here instead after Restart on a session the chat holds", async () => {
    await show();
    await fire("terminal-exit", { ptyKey: lastKey() });
    h.answer = busy("main", "chat");
    await act(async () => (button("restart") as HTMLButtonElement).click());
    await settle();
    expect(button("restart")).not.toBeNull();
    expect(focused()).toBe(button("take-over"));
  });

  it("is the terminal once the take-over's retake starts it", async () => {
    h.answer = busy("main", "chat");
    await show();
    await act(async () => (button("take-over") as HTMLButtonElement).click());
    expect(onTakeOver).toHaveBeenCalled();
    h.answer = started;
    await fire("terminal-released", { sessionId: "s" });
    expect(button("take-over")).toBeNull();
    expect(focused()).toBe(textarea());
  });
});
