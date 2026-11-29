import { describe, it, expect } from "vitest";
import { workingSessions } from "./closeGuard";
import type { LiveActivity } from "../hooks/useActivity";
import type { SessionSummary } from "../types";

const NOW = 1_000_000;
const session = (id: string): SessionSummary => ({ id, title: id }) as SessionSummary;
const act = (over: Partial<LiveActivity>): LiveActivity => ({
  at: NOW - 5, hosted: true, host: "terminal", owner: "main", pending: null, indicator: "idle", seenAt: NOW - 5, ...over,
});

describe("workingSessions", () => {
  const sessions = [session("working"), session("idle"), session("done"), session("unhosted")];
  const activity = new Map<string, LiveActivity>([
    ["working", act({ indicator: "running" })],
    ["idle", act({ indicator: "idle" })],
    ["done", act({ indicator: "unread" })],
  ]);

  it("returns the given sessions Claude is working in, as the sidebar's running dot says", () => {
    expect(workingSessions(["working", "idle", "done"], sessions, activity).map((s) => s.id)).toEqual(["working"]);
  });

  it("ignores ids outside the given set, ids with no session, and sessions with no row", () => {
    expect(workingSessions(["idle"], sessions, activity)).toEqual([]);
    expect(workingSessions(["gone"], sessions, activity)).toEqual([]);
    expect(workingSessions(["unhosted"], sessions, activity)).toEqual([]);
  });

  it("stands in a pending row for a session mid-way through its first turn", () => {
    const pending = { cwd: "/w/app", filePath: "", projectLabel: "app", provider: "agy" as const };
    const live = new Map([["pending:n", act({ indicator: "running", pending })]]);
    const [s] = workingSessions(["pending:n"], sessions, live);
    expect([s.id, s.provider, s.project_label]).toEqual(["pending:n", "agy", "app"]);
  });
});
