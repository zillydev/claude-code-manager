import { afterEach, describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import ActivityRow from "./ActivityRow";
import { DockContext, composerHandle, type DockContextValue } from "../hooks/useDock";
import { activityStore } from "../lib/activityStore";
import { initialChat, type ChatState } from "../lib/chat";
import type { Activity } from "../lib/activity";
import type { ChatHandle } from "../hooks/useChat";

const NOW = 1_000_000;

function draw(activity: Activity | null, over: Partial<ChatState> = {}): string {
  vi.spyOn(Date, "now").mockReturnValue(NOW);
  if (activity) activityStore.set("row", activity);
  else activityStore.clear("row");
  const state: ChatState = { ...initialChat, host: "live", run: "running", ...over };
  const ctx: DockContextValue = { sessionId: "row", chat: { state } as ChatHandle, info: {} as DockContextValue["info"], composer: composerHandle(() => null), showTerminal: () => {} };
  return renderToStaticMarkup(
    <DockContext.Provider value={ctx}>
      <ActivityRow />
    </DockContext.Provider>,
  );
}

const base: Activity = { step: null, turnSince: null, stepSince: null, end: null, background: 0 };

describe("ActivityRow", () => {
  afterEach(() => void vi.restoreAllMocks());

  it("names a running tool with both clocks, each marked as a clock, and the host's times", () => {
    const html = draw({ ...base, step: { kind: "running", tools: ["Bash"] }, turnSince: NOW - 64_000, stepSince: NOW - 12_000 });
    expect(html).toContain('data-activity-step="running"');
    expect(html).toContain('data-activity-icon="spinner"');
    expect(html).toContain(`data-activity-turn-since="${NOW - 64_000}"`);
    expect(html).toContain(`data-activity-step-since="${NOW - 12_000}"`);
    expect(html).toMatch(/Running Bash<\/span>.*data-activity-step-time="true" data-clock="true" class="tabular-nums">12s</);
    expect(html).toMatch(/data-activity-turn-time="true" data-clock="true" class="ml-auto[^"]*">1m 04s</);
    expect(html).toContain('title="Running Bash · 12s · 1m 04s"');
  });

  it("drops thinking tokens and a retry's cause in a narrow pane, and draws the countdown as a clock", () => {
    const thinking = draw({ ...base, step: { kind: "thinking", tokens: 294 }, turnSince: NOW - 3000, stepSince: NOW - 3000 });
    expect(thinking).toMatch(/data-activity-tokens="" class="[^"]*@max-\[30rem\]:hidden"> · 294 tokens/);
    const retry = draw({
      ...base,
      step: { kind: "retrying", attempt: 2, max: 10, delay_ms: 3000, cause: "server" },
      turnSince: NOW - 5000,
      stepSince: NOW,
    });
    expect(retry).toMatch(/Retrying in <span data-activity-countdown="true" data-clock="true" class="tabular-nums">3s<\/span> \(attempt 2 of 10\)/);
    expect(retry).toMatch(/data-activity-cause="" class="[^"]*@max-\[30rem\]:hidden"> · Claude&#x27;s servers had a problem/);
  });

  it("draws a still dot while Claude waits, and the end line until the next turn", () => {
    const waiting = draw({ ...base, step: { kind: "waiting" }, turnSince: NOW - 1000, stepSince: NOW - 1000 }, { run: "requires_action" });
    expect(waiting).toContain('data-activity-icon="still"');
    expect(waiting).toContain("data-activity-still");
    expect(waiting).not.toContain('role="status"');
    const done = draw({ ...base, end: { outcome: "done", durationMs: 64_000 } }, { run: "idle" });
    expect(done).toContain('data-activity-step="done"');
    expect(done).toContain("✓");
    expect(done).toContain("Done in 1m 04s");
    expect(done).not.toContain("data-clock");
    const background = draw({ ...base, end: { outcome: "done", durationMs: 18_000 }, background: 1 }, { run: "idle" });
    expect(background).toContain('data-activity-icon="still"');
    expect(background).toContain("data-activity-background");
    expect(background).toContain(" · 1 task running in the background");
  });

  it("draws nothing with no activity or no host, and Starting Claude… while the host starts", () => {
    expect(draw(null)).toBe("");
    expect(draw({ ...base, end: { outcome: "done", durationMs: 1 } }, { host: "exited" })).toBe("");
    expect(draw(null, { host: "starting" })).toContain("Starting Claude…");
  });
});
