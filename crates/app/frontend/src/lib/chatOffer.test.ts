import { describe, expect, it } from "vitest";
import { chatOffered, newSessionTab } from "./chatOffer";

describe("where chat is offered", () => {
  it("offers the composer on a Claude Code session, including one recorded before providers were", () => {
    expect(chatOffered({ provider: "claude", fileMissing: false }, true)).toBe(true);
    expect(chatOffered({ fileMissing: false }, true)).toBe(true);
  });

  it("never on an agy session, resumed or still pending", () => {
    expect(chatOffered({ provider: "agy", cwd: "/w", fileMissing: false }, true)).toBe(false);
    expect(chatOffered({ provider: "agy", cwd: "/w", fileMissing: true }, true)).toBe(false);
  });

  it("not on a branch view, nor on a session with no file and no folder", () => {
    expect(chatOffered({ provider: "claude", branchUuid: "b", fileMissing: false }, true)).toBe(false);
    expect(chatOffered({ provider: "claude", fileMissing: true }, true)).toBe(false);
    expect(chatOffered({ provider: "claude", cwd: "/w", fileMissing: true }, true)).toBe(true);
  });

  it("starts a new Claude Code session on the composer and a new agy one in the terminal", () => {
    expect(newSessionTab("claude", true)).toBe("manager");
    expect(newSessionTab("agy", true)).toBe("terminal");
  });

  it("offers nothing and starts every new session in the terminal while the chat pane is off", () => {
    expect(chatOffered({ provider: "claude", fileMissing: false }, false)).toBe(false);
    expect(chatOffered({ provider: "claude", cwd: "/w", fileMissing: true }, false)).toBe(false);
    expect(newSessionTab("claude", false)).toBe("terminal");
    expect(newSessionTab("agy", false)).toBe("terminal");
  });
});
