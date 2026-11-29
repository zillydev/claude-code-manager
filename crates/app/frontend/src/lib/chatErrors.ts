// What failed in a chat-hosted session, as this window's host reported it, and the notice that says so.
// Pure: no React, no timers.

import type { ChatAction, ChatState } from "./chat";

/** `ChatEvent::ApiError`'s fields as the backend writes them; also `ChatSnapshot.failure`. */
export interface TurnFailureWire {
  error: string | null;
  status: number | null;
  stop_reason: string | null;
  resets_at: number | null;
  limit: string | null;
  text: string;
  prompts: string[];
}

/** What the window's host reported failing, or what ended it. */
export type Failure =
  | {
      kind: "turn";
      error: string | null;
      status: number | null;
      stopReason: string | null;
      resetsAt: number | null;
      limit: string | null;
      text: string;
      prompts: string[];
    }
  | { kind: "crash"; detail: string | null; tail: string; during: boolean; returned: number }
  | { kind: "start"; detail: string | null; tail: string; returned: number };

type TurnFailure = Extract<Failure, { kind: "turn" }>;

/** `chat_last_exit`'s answer: how this window's host for the session last ended by itself, in this app run. */
export interface LastExit {
  owner: string;
  code: number | null;
  stderr: string;
  /** Its run state was not idle. */
  during: boolean;
  /** It said anything at all. */
  heard: boolean;
  at: number;
}

export function turnFailure(w: TurnFailureWire): Failure {
  return {
    kind: "turn",
    error: w.error,
    status: w.status,
    stopReason: w.stop_reason,
    resetsAt: w.resets_at,
    limit: w.limit,
    text: w.text,
    prompts: w.prompts,
  };
}

const lines = (text: string): string[] => text.split("\n").filter((l) => l.trim() !== "");
const firstLine = (text: string): string | null => lines(text)[0] ?? null;
const lastLine = (text: string): string | null => lines(text).pop() ?? null;

function hostEnded(started: boolean, stderr: string, during: boolean, returned: number): Failure {
  const tail = stderr.trim();
  const detail = lastLine(tail);
  return started ? { kind: "crash", detail, tail, during, returned } : { kind: "start", detail, tail, returned };
}

/** The window's failure after `action`, given the chat state before it. */
export function foldFailure(failure: Failure | null, prev: ChatState, action: ChatAction): Failure | null {
  switch (action.type) {
    case "send":
      return null;
    case "start_failed":
      return hostEnded(false, action.detail ?? "", false, 1);
    case "restore_failure":
      if (action.from === "snapshot") return action.failure;
      return prev.host === "none" && prev.prompts.length === 0 ? action.failure : failure;
    case "signed_in":
      return isAuth(failure) ? null : failure;
    case "event":
      break;
    default:
      return failure;
  }
  const e = action.event;
  switch (e.type) {
    case "api_error":
      return turnFailure(e);
    case "result":
      if (e.ok || e.interrupted || e.local || failure?.kind === "turn") return failure;
      return turnFailure({ error: null, status: null, stop_reason: null, resets_at: null, limit: null, text: e.text ?? "", prompts: [] });
    case "state":
      return e.state === "running" ? null : failure;
    // A prompt queued behind a failed turn starts with no `running` between (`queue-failed`).
    case "queue":
      return e.state === "started" ? null : failure;
    case "exit": {
      if (e.closed) return null;
      const returned = prev.prompts.filter((p) => p.state === "sending" || p.state === "queued").length;
      return hostEnded(prev.host !== "starting", e.stderr, prev.run !== "idle", returned);
    }
    default:
      return failure;
  }
}

/** After a reload the returned prompts are already in the box (the draft survives it), so none are counted. */
export function fromLastExit(exit: LastExit): Failure {
  return hostEnded(exit.heard, exit.stderr, exit.during, 0);
}

const LOGIN_FIXES = ["Not logged in", "Login expired", "Authentication required"];
const ACCOUNT_ERRORS = new Set(["oauth_org_not_allowed", "account_on_hold", "verification_required", "billing_error", "cloud_credential_error"]);

/** The `auth` row of the kind table; `errorNotice` and the `signed_in` clear share it. */
export function isAuth(failure: Failure | null): boolean {
  return failure?.kind === "turn" && failure.error === "authentication_failed" && LOGIN_FIXES.some((t) => failure.text.startsWith(t));
}

export type NoticeKind = "server" | "limit" | "auth" | "account" | "too-long" | "refusal" | "other" | "crash" | "start";
export type NoticeAction = "retry" | "edit";

export interface ErrorNotice {
  kind: NoticeKind;
  tone: "info" | "warning" | "error";
  text: string;
  /** One line drawn dim under the sentence; `title` holds the whole of it (stderr's tail, Claude's text). */
  detail: string | null;
  title: string | null;
  actions: NoticeAction[];
  primary: NoticeAction | null;
  /** A limit's reset, epoch seconds: the notice re-renders when it passes. */
  resetsAt: number | null;
}

const LIMIT_NAMES: Record<string, string> = {
  five_hour: "5-hour limit",
  seven_day: "weekly limit",
  seven_day_overage_included: "weekly limit",
  seven_day_opus: "weekly Opus limit",
  seven_day_sonnet: "weekly Sonnet limit",
  overage: "extra usage",
};

const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** "at 11:30 AM" today, "tomorrow at 9:00 AM" the next calendar day, "on Wed 2 Dec at 9:00 AM" on any other, in local time. */
function when(at: Date, now: Date): string {
  const h = at.getHours();
  const time = `${h % 12 || 12}:${String(at.getMinutes()).padStart(2, "0")} ${h < 12 ? "AM" : "PM"}`;
  if (at.toDateString() === now.toDateString()) return `at ${time}`;
  const tomorrow = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1);
  if (at.toDateString() === tomorrow.toDateString()) return `tomorrow at ${time}`;
  return `on ${DAYS[at.getDay()]} ${at.getDate()} ${MONTHS[at.getMonth()]} at ${time}`;
}

const notice = (
  kind: NoticeKind,
  tone: ErrorNotice["tone"],
  text: string,
  more: Partial<Pick<ErrorNotice, "detail" | "title" | "actions" | "primary" | "resetsAt">> = {},
): ErrorNotice => {
  const actions = more.actions ?? [];
  return {
    kind,
    tone,
    text,
    detail: more.detail ?? null,
    title: more.title ?? more.detail ?? null,
    actions,
    primary: more.primary === undefined ? (actions[0] ?? null) : more.primary,
    resetsAt: more.resetsAt ?? null,
  };
};

/** Claude's own text as a dim line, when it gave one. */
const claudesLine = (text: string) => ({ detail: firstLine(text), title: text.trim() ? text : null });

function turnNotice(f: TurnFailure, now: Date): ErrorNotice {
  if (f.error === "rate_limit") {
    if (f.resetsAt === null) return notice("limit", "warning", "You've reached your usage limit.", { actions: ["retry"], primary: null });
    const name = (f.limit && LIMIT_NAMES[f.limit]) ?? "usage limit";
    const at = when(new Date(f.resetsAt * 1000), now);
    const resetsAt = f.resetsAt;
    if (f.resetsAt * 1000 <= now.getTime()) return notice("limit", "info", `Your ${name} reset ${at}.`, { actions: ["retry"], resetsAt });
    return notice("limit", "warning", `You've used your ${name}. It resets ${at}.`, { actions: ["retry"], primary: null, resetsAt });
  }
  if (isAuth(f)) {
    return notice("auth", "error", "Claude wasn't signed in. To sign in, open this session in the Terminal tab (⌘E) and type /login there.");
  }
  if (f.error === "authentication_failed" || (f.error !== null && ACCOUNT_ERRORS.has(f.error))) {
    return notice("account", "error", "Claude can't use this account right now.", claudesLine(f.text));
  }
  if (f.error === "server_error" || f.error === "overloaded" || (f.status !== null && f.status >= 500)) {
    return notice("server", "error", "Claude's servers had a problem, so this reply failed. Try again in a moment.", { actions: ["retry"] });
  }
  if (f.error === "invalid_request" && f.text.startsWith("Prompt is too long")) {
    return notice(
      "too-long",
      "error",
      "This is more than the model can take at once, and compacting can't make it fit. Start a new session with + Claude, with less pasted or attached.",
    );
  }
  if (f.stopReason === "refusal") {
    return notice("refusal", "warning", "Claude's safeguards ended this reply. Edit your message and send it again.", {
      actions: f.prompts.length > 0 ? ["edit"] : [],
    });
  }
  return notice("other", "error", "This reply failed.", { ...claudesLine(f.text), actions: ["retry"] });
}

function crashText(returned: number): string {
  if (returned === 0) return "Claude stopped unexpectedly. Your next message starts it again.";
  const [messages, them] = returned === 1 ? ["message is", "it"] : ["messages are", "them"];
  return `Claude stopped unexpectedly. Your queued ${messages} back in the box; sending ${them} starts Claude again.`;
}

/** The notice for `failure`, or none; a limit's reset is read against `now`. */
export function errorNotice(input: { failure: Failure | null; running: boolean; now: Date }): ErrorNotice | null {
  const { failure, running, now } = input;
  if (running || !failure) return null;
  if (failure.kind === "turn") return turnNotice(failure, now);
  const stderr = { detail: failure.detail, title: failure.tail || failure.detail };
  if (failure.kind === "start") {
    const back = failure.returned > 1 ? "messages are" : "message is";
    return notice("start", "error", `Claude couldn't start, so your ${back} back in the box.`, stderr);
  }
  return notice("crash", "error", crashText(failure.returned), {
    ...stderr,
    actions: failure.during && failure.returned === 0 ? ["retry"] : [],
  });
}
