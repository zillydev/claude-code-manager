import { describe, expect, it } from "vitest";
import { onHostClosing } from "./terminalBlock";

describe("a Terminal tab when its session's host starts stopping", () => {
  it("waits for the last process to exit instead of offering to take a session it is already taking", () => {
    expect(onHostClosing({ kind: "busy", owner: "main", host: "chat" }, "chat")).toEqual({ kind: "closing", host: "chat" });
    expect(onHostClosing({ kind: "busy", owner: "w2", host: "terminal" }, "terminal")).toEqual({
      kind: "closing",
      host: "terminal",
    });
  });

  it("leaves a tab running its own terminal, or held from outside the app, as it is", () => {
    expect(onHostClosing(null, "terminal")).toBeNull();
    expect(onHostClosing({ kind: "external" }, "terminal")).toEqual({ kind: "external" });
  });
});
