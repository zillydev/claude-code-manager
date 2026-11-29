import { describe, it, expect } from "vitest";
import { chatIdle, terminalFocus } from "./terminalFocus";
import type { Blocked } from "./terminalBlock";
import type { PendingPrompt, RunState } from "./chat";

const busy = (owner: string | null, host: "chat" | "terminal" | null = "chat"): Blocked => ({ kind: "busy", owner, host });
const base = { blocked: null, exited: false, chatHere: false, chatIdle: false };

describe("terminalFocus", () => {
  it("this window's idle chat holding the session: Open here instead, also while an exited run still shows", () => {
    expect(terminalFocus({ ...base, blocked: busy("main"), chatHere: true, chatIdle: true })).toBe("take-over");
    expect(terminalFocus({ ...base, blocked: busy("main"), chatHere: true, chatIdle: true, exited: true })).toBe("take-over");
  });

  it("this window's chat running or waiting on a request: the terminal, so Enter never ends it", () => {
    expect(terminalFocus({ ...base, blocked: busy("main"), chatHere: true, chatIdle: false })).toBe("terminal");
    expect(terminalFocus({ ...base, blocked: busy("main"), chatHere: true, chatIdle: false, exited: true })).toBe("terminal");
  });

  it("another window named as the owner: Switch to it", () => {
    expect(terminalFocus({ ...base, blocked: busy("other", "terminal") })).toBe("switch");
    expect(terminalFocus({ ...base, blocked: busy("other"), chatIdle: true })).toBe("switch");
  });

  it("busy with no owner named: the terminal", () => {
    expect(terminalFocus({ ...base, blocked: busy(null) })).toBe("terminal");
  });

  it("an exited terminal, not blocked: Restart", () => {
    expect(terminalFocus({ ...base, exited: true })).toBe("restart");
  });

  it("a running terminal, the outside-agy and closing views: the terminal", () => {
    expect(terminalFocus(base)).toBe("terminal");
    expect(terminalFocus({ ...base, blocked: { kind: "external" }, exited: true })).toBe("terminal");
    expect(terminalFocus({ ...base, blocked: { kind: "closing", host: "chat" }, chatHere: true, chatIdle: true })).toBe("terminal");
  });
});

describe("chatIdle", () => {
  const state = (run: RunState, states: PendingPrompt["state"][] = []) => ({
    run,
    prompts: states.map((s, i) => ({ uuid: `p${i}`, text: "t", state: s })),
  });

  it("idle with nothing sending or queued", () => {
    expect(chatIdle(state("idle"))).toBe(true);
    expect(chatIdle(state("idle", ["done", "started"]))).toBe(true);
  });

  it("not while running, waiting on a request, or with a prompt sending or queued", () => {
    expect(chatIdle(state("running"))).toBe(false);
    expect(chatIdle(state("requires_action"))).toBe(false);
    expect(chatIdle(state("idle", ["sending"]))).toBe(false);
    expect(chatIdle(state("idle", ["queued"]))).toBe(false);
  });
});
