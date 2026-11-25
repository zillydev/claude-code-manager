import { describe, it, expect } from "vitest";
import { keptTerminals, rekeyViews, withView } from "./terminalViews";

const view = (sessionId: string) => ({ sessionId, filePath: `/f/${sessionId}` });
const views = { kc: view("current"), kr: view("running"), ke: view("exited"), ko: view("other"), kb: view("browsed") };

describe("keptTerminals", () => {
  it("keeps the current session's view and running terminals, dropping the rest", () => {
    const kept = keptTerminals(views, "current", { kr: "live", ke: "exited", ko: "busy" });
    expect(Object.keys(kept).sort()).toEqual(["kc", "kr"]);
  });

  it("keeps the current session's view even when its terminal has exited", () => {
    const kept = keptTerminals(views, "exited", { ke: "exited" });
    expect(Object.keys(kept)).toContain("ke");
  });

  it("drops sessions only browsed in Manager, whose terminal never started", () => {
    expect(Object.keys(keptTerminals(views, "current", {}))).toEqual(["kc"]);
  });

  it("returns the same object when nothing is dropped, so React skips the update", () => {
    const two = { kc: view("current"), kr: view("running") };
    expect(keptTerminals(two, "current", { kr: "live" })).toBe(two);
  });
});

describe("binding a pending view", () => {
  it("keeps the view's key, so its terminal is never remounted", () => {
    const opened = withView({}, "k1", { sessionId: "pending:n", filePath: "" });
    const bound = rekeyViews(opened, "pending:n", "conv", "/agy/conversations/conv.db");
    expect(bound).toEqual({ k1: { sessionId: "conv", filePath: "/agy/conversations/conv.db" } });
    expect(withView(bound, "k2", view("conv")), "the bound session already has its view").toBe(bound);
    expect(rekeyViews(bound, "pending:other", "x", "")).toBe(bound);
  });
});
