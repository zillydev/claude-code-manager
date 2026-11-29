// What Claude is doing, as the host's tracker (crates/app/src/chat/activity.rs) folds it, and the words the
// activity row draws for it.
import type { ChatState, RunState } from "./chat";
import { prettyToolName } from "./toolDisplay";

export type RetryCause = "server" | "rate_limited" | "unreachable" | "other";

/** Mirrors `Step` in activity.rs. */
export type Step =
  | { kind: "working" }
  | { kind: "thinking"; tokens: number | null }
  | { kind: "writing" }
  | { kind: "preparing"; tool: string }
  | { kind: "running"; tools: string[] }
  | { kind: "waiting" }
  | { kind: "compacting" }
  | { kind: "retrying"; attempt: number; max: number; delay_ms: number; cause: RetryCause };

export type Outcome = "done" | "stopped" | "failed";

export interface TurnEnd {
  outcome: Outcome;
  durationMs: number;
}

/** Mirrors `Activity` in activity.rs; times are the host's epoch milliseconds. */
export interface Activity {
  step: Step | null;
  turnSince: number | null;
  stepSince: number | null;
  end: TurnEnd | null;
  background: number;
}

export type ActivityEvent = { type: "activity"; activity: Activity };

type HostState = ChatState["host"];

export interface RowLine {
  icon: "spinner" | "still" | "done" | "none";
  /** "Running Bash", "Thinking", "Done in 1m 04s", "Retrying in 3s (attempt 2 of 10)". */
  phrase: string;
  /** The "3s" inside a retry's phrase, drawn as a clock. */
  countdown: string | null;
  /** "294 tokens", thinking only. */
  tokens: string | null;
  /** "Claude's servers had a problem", a retry only. */
  cause: string | null;
  stepTime: string | null;
  /** At the row's right edge. */
  turnTime: string | null;
  /** "1 task running in the background", after an end line. */
  background: string | null;
  /** `data-activity-step`. */
  step: string;
}

const CAUSES: Record<RetryCause, string> = {
  server: "Claude's servers had a problem",
  rate_limited: "Claude asked to slow down",
  unreachable: "Couldn't reach Claude's servers",
  other: "The last try failed",
};

/** Up to whole seconds, at least 1s: "1s", "12s", "1m 04s", "2h 3m". */
export function formatDuration(ms: number): string {
  const total = Math.max(1, Math.ceil(ms / 1000));
  if (total < 60) return `${total}s`;
  if (total < 3600) return `${Math.floor(total / 60)}m ${String(total % 60).padStart(2, "0")}s`;
  return `${Math.floor(total / 3600)}h ${Math.floor((total % 3600) / 60)}m`;
}

/** "Bash", "Read ×3", "Bash, Read": the calls running together, grouped by name in the order they started. */
export function toolList(tools: string[]): string {
  const counts = new Map<string, number>();
  for (const t of tools) counts.set(t, (counts.get(t) ?? 0) + 1);
  return [...counts].map(([name, n]) => (n > 1 ? `${prettyToolName(name)} ×${n}` : prettyToolName(name))).join(", ");
}

/** The duration alone: "Done in 1m 04s", "Stopped after 12s", "Failed after 3s". */
export function endLine(end: TurnEnd): string {
  const d = formatDuration(end.durationMs);
  if (end.outcome === "done") return `Done in ${d}`;
  return `${end.outcome === "stopped" ? "Stopped" : "Failed"} after ${d}`;
}

const blank = { countdown: null, tokens: null, cause: null, stepTime: null, turnTime: null, background: null };

/** What the activity row draws at `now`, or null for an empty row. */
export function rowLine(activity: Activity | null, host: HostState, run: RunState, now: number): RowLine | null {
  if (host === "starting") return { ...blank, icon: "spinner", phrase: "Starting Claude…", step: "starting" };
  if (host !== "live" || !activity) return null;
  const { step, end } = activity;
  if (!step) {
    if (!end) return null;
    const background =
      activity.background > 0
        ? `${activity.background} ${activity.background === 1 ? "task" : "tasks"} running in the background`
        : null;
    const icon = background ? (run === "running" ? "spinner" : "still") : end.outcome === "done" ? "done" : "none";
    return { ...blank, icon, phrase: endLine(end), background, step: end.outcome };
  }
  const since = (t: number | null) => (t === null ? null : formatDuration(now - t));
  const line: RowLine = {
    ...blank,
    icon: step.kind === "waiting" ? "still" : "spinner",
    phrase: "",
    stepTime: since(activity.stepSince),
    turnTime: since(activity.turnSince),
    step: step.kind,
  };
  switch (step.kind) {
    case "working":
      return { ...line, phrase: "Working" };
    case "thinking":
      return { ...line, phrase: "Thinking", tokens: step.tokens === null ? null : `${step.tokens.toLocaleString("en-US")} tokens` };
    case "writing":
      return { ...line, phrase: "Writing" };
    case "preparing":
      return { ...line, phrase: `Writing ${prettyToolName(step.tool)}` };
    case "running":
      return { ...line, phrase: `Running ${toolList(step.tools)}` };
    case "waiting":
      // Claude does nothing while it waits: only the turn's time counts.
      return { ...line, phrase: "Waiting for your answer", stepTime: null };
    case "compacting":
      return { ...line, phrase: "Compacting the conversation" };
    case "retrying": {
      const attempt = `(attempt ${step.attempt} of ${step.max})`;
      const out = (activity.stepSince ?? now) + step.delay_ms;
      const cause = CAUSES[step.cause];
      if (now < out) {
        const countdown = formatDuration(out - now);
        return { ...line, phrase: `Retrying in ${countdown} ${attempt}`, countdown, cause, stepTime: null };
      }
      return { ...line, phrase: `Retrying ${attempt}`, cause, stepTime: formatDuration(now - out) };
    }
  }
}
