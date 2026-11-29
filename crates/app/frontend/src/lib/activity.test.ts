import { describe, it, expect } from "vitest";
import { endLine, formatDuration, rowLine, toolList, type Activity, type RetryCause, type Step } from "./activity";

const at = (step: Step | null, extra: Partial<Activity> = {}): Activity => ({
  step,
  turnSince: 1_000,
  stepSince: 5_000,
  end: null,
  background: 0,
  ...extra,
});

describe("formatDuration", () => {
  it("rounds up to whole seconds, at least 1s", () => {
    expect(formatDuration(0)).toBe("1s");
    expect(formatDuration(703)).toBe("1s");
    expect(formatDuration(1_000)).toBe("1s");
    expect(formatDuration(1_001)).toBe("2s");
    expect(formatDuration(12_000)).toBe("12s");
    expect(formatDuration(-50)).toBe("1s");
  });

  it("writes minutes with padded seconds and hours with minutes", () => {
    expect(formatDuration(60_000)).toBe("1m 00s");
    expect(formatDuration(64_000)).toBe("1m 04s");
    expect(formatDuration(59_001)).toBe("1m 00s");
    expect(formatDuration(3_599_000)).toBe("59m 59s");
    expect(formatDuration(3_600_000)).toBe("1h 0m");
    expect(formatDuration((2 * 3600 + 3 * 60 + 20) * 1000)).toBe("2h 3m");
  });
});

describe("toolList", () => {
  it("names one call, counts the same call and lists different ones", () => {
    expect(toolList(["Bash"])).toBe("Bash");
    expect(toolList(["Read", "Read", "Read"])).toBe("Read ×3");
    expect(toolList(["Bash", "Read"])).toBe("Bash, Read");
    expect(toolList(["WebFetch", "Bash", "WebFetch"])).toBe("WebFetch ×2, Bash");
  });

  it("names MCP tools as the transcript does", () => {
    expect(toolList(["mcp__deployer-prod-mcp__fetch_app_logs"])).toBe("deployer-prod-mcp · fetch_app_logs");
  });
});

describe("endLine", () => {
  it("says the outcome and the duration alone", () => {
    expect(endLine({ outcome: "done", durationMs: 64_000 })).toBe("Done in 1m 04s");
    expect(endLine({ outcome: "stopped", durationMs: 12_000 })).toBe("Stopped after 12s");
    expect(endLine({ outcome: "failed", durationMs: 2_100 })).toBe("Failed after 3s");
    expect(endLine({ outcome: "done", durationMs: 703 })).toBe("Done in 1s");
  });
});

describe("rowLine", () => {
  const now = 17_000;

  it("draws nothing without a host or an activity", () => {
    expect(rowLine(at({ kind: "working" }), "none", "idle", now)).toBeNull();
    expect(rowLine(at({ kind: "working" }), "exited", "idle", now)).toBeNull();
    expect(rowLine(null, "live", "idle", now)).toBeNull();
    expect(rowLine(at(null, { turnSince: null, stepSince: null }), "live", "idle", now)).toBeNull();
  });

  it("says Claude is starting, with no clocks", () => {
    expect(rowLine(null, "starting", "idle", now)).toEqual({
      icon: "spinner",
      phrase: "Starting Claude…",
      countdown: null,
      tokens: null,
      cause: null,
      stepTime: null,
      turnTime: null,
      background: null,
      step: "starting",
    });
  });

  it("names each step with its time and the turn's", () => {
    const line = (step: Step) => rowLine(at(step), "live", "running", now);
    expect(line({ kind: "working" })).toMatchObject({ icon: "spinner", phrase: "Working", stepTime: "12s", turnTime: "16s", step: "working" });
    expect(line({ kind: "writing" })).toMatchObject({ phrase: "Writing", step: "writing" });
    expect(line({ kind: "preparing", tool: "Bash" })).toMatchObject({ phrase: "Writing Bash", step: "preparing" });
    expect(line({ kind: "running", tools: ["WebFetch", "WebFetch"] })).toMatchObject({ phrase: "Running WebFetch ×2", step: "running" });
    expect(line({ kind: "compacting" })).toMatchObject({ phrase: "Compacting the conversation", step: "compacting" });
    expect(line({ kind: "working" })).toMatchObject({ tokens: null, cause: null, countdown: null, background: null });
  });

  it("gives thinking its token estimate once there is one", () => {
    expect(rowLine(at({ kind: "thinking", tokens: null }), "live", "running", now)).toMatchObject({ phrase: "Thinking", tokens: null });
    expect(rowLine(at({ kind: "thinking", tokens: 294 }), "live", "running", now)).toMatchObject({ phrase: "Thinking", tokens: "294 tokens", stepTime: "12s" });
    expect(rowLine(at({ kind: "thinking", tokens: 12_345 }), "live", "running", now)?.tokens).toBe("12,345 tokens");
  });

  it("holds a still dot while an answer is awaited", () => {
    expect(rowLine(at({ kind: "waiting" }), "live", "requires_action", now)).toMatchObject({
      icon: "still",
      phrase: "Waiting for your answer",
      stepTime: null,
      turnTime: "16s",
      step: "waiting",
    });
  });

  it("counts a retry down, then says it is out", () => {
    const retry = (cause: RetryCause): Step => ({ kind: "retrying", attempt: 2, max: 10, delay_ms: 3_000, cause });
    const a = at(retry("server"), { stepSince: 16_000 });
    expect(rowLine(a, "live", "running", 16_000)).toMatchObject({
      icon: "spinner",
      phrase: "Retrying in 3s (attempt 2 of 10)",
      countdown: "3s",
      cause: "Claude's servers had a problem",
      stepTime: null,
      step: "retrying",
    });
    expect(rowLine(a, "live", "running", 17_500)).toMatchObject({ phrase: "Retrying in 2s (attempt 2 of 10)", countdown: "2s" });
    expect(rowLine(a, "live", "running", 19_000)).toMatchObject({ phrase: "Retrying (attempt 2 of 10)", countdown: null, stepTime: "1s" });
    expect(rowLine(a, "live", "running", 24_000)).toMatchObject({ phrase: "Retrying (attempt 2 of 10)", stepTime: "5s", turnTime: "23s" });
    const cause = (c: RetryCause) => rowLine(at(retry(c)), "live", "running", now)?.cause;
    expect(cause("rate_limited")).toBe("Claude asked to slow down");
    expect(cause("unreachable")).toBe("Couldn't reach Claude's servers");
    expect(cause("other")).toBe("The last try failed");
  });

  it("says how a turn ended, until the next begins", () => {
    const ended = (outcome: "done" | "stopped" | "failed") =>
      rowLine(at(null, { turnSince: null, stepSince: null, end: { outcome, durationMs: 64_000 } }), "live", "idle", now);
    expect(ended("done")).toEqual({
      icon: "done",
      phrase: "Done in 1m 04s",
      countdown: null,
      tokens: null,
      cause: null,
      stepTime: null,
      turnTime: null,
      background: null,
      step: "done",
    });
    expect(ended("stopped")).toMatchObject({ icon: "none", phrase: "Stopped after 1m 04s", step: "stopped" });
    expect(ended("failed")).toMatchObject({ icon: "none", phrase: "Failed after 1m 04s", step: "failed" });
  });

  it("adds the background tasks to the end, with the icon by the run state", () => {
    const end = { outcome: "done" as const, durationMs: 18_000 };
    const one = at(null, { turnSince: null, stepSince: null, end, background: 1 });
    expect(rowLine(one, "live", "running", now)).toMatchObject({
      icon: "spinner",
      phrase: "Done in 18s",
      background: "1 task running in the background",
    });
    expect(rowLine(one, "live", "idle", now)).toMatchObject({ icon: "still", background: "1 task running in the background" });
    expect(rowLine({ ...one, background: 2 }, "live", "idle", now)?.background).toBe("2 tasks running in the background");
  });

  it("leaves the background count to the end line while a turn runs", () => {
    expect(rowLine(at({ kind: "working" }, { background: 1 }), "live", "running", now)?.background).toBeNull();
  });
});
