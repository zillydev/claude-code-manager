import { describe, it, expect } from "vitest";
import { tabOnOpen, type SessionTab } from "./sessionTab";

const other = (remembered: SessionTab | undefined, current: SessionTab, terminalLive: boolean) =>
  tabOnOpen({ current, jump: false, sameSession: false, remembered, terminalLive });

describe("tabOnOpen", () => {
  it("returns to Terminal for a session left there whose claude still runs", () => {
    expect(other("terminal", "manager", true)).toBe("terminal");
  });

  it("falls back to Manager when that terminal has stopped, rather than resuming claude", () => {
    expect(other("terminal", "terminal", false)).toBe("manager");
  });

  it("returns to Manager for a session left there, even with its terminal running", () => {
    expect(other("manager", "terminal", true)).toBe("manager");
  });

  it("keeps the current tab for an unvisited session with a running terminal", () => {
    expect(other(undefined, "terminal", true)).toBe("terminal");
    expect(other(undefined, "manager", true)).toBe("manager");
  });

  it("opens an unvisited session without a running terminal in Manager", () => {
    expect(other(undefined, "terminal", false)).toBe("manager");
  });

  it("keeps the open session's tab when it is opened again without a jump", () => {
    expect(tabOnOpen({ current: "terminal", jump: false, sameSession: true, remembered: "terminal", terminalLive: true })).toBe("terminal");
  });

  it("shows Manager for a jump to a message, in the open session or another, whatever the terminal", () => {
    for (const sameSession of [true, false])
      for (const terminalLive of [true, false])
        expect(tabOnOpen({ current: "terminal", jump: true, sameSession, remembered: "terminal", terminalLive })).toBe("manager");
  });
});
