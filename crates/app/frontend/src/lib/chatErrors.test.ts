import { describe, it, expect } from "vitest";
import {
  errorNotice,
  foldFailure,
  fromLastExit,
  isAuth,
  turnFailure,
  type Failure,
  type LastExit,
  type TurnFailureWire,
} from "./chatErrors";
import { chatReducer, initialChat, type ChatAction, type ChatEvent, type ChatState } from "./chat";

const wire = (over: Partial<TurnFailureWire> = {}): TurnFailureWire => ({
  error: null,
  status: null,
  stop_reason: "stop_sequence",
  resets_at: null,
  limit: null,
  text: "",
  prompts: ["Reply with exactly: x"],
  ...over,
});

// The synthetic messages each recording (`testdata/errors-*.jsonl`) and probe sent, as `ApiError` carries them.
const SERVER = wire({
  error: "server_error",
  status: 500,
  text: "API Error: 500 Internal server error. This is a server-side issue, usually temporary — try again in a moment. If it persists, check your inference gateway (127.0.0.1:59766).",
});
const OVERLOADED = wire({
  error: "server_error",
  status: 529,
  text: "API Error: 529 Overloaded. This is a server-side issue, usually temporary — try again in a moment. If it persists, check your inference gateway (127.0.0.1:59693).",
});
const RESETS = new Date(2026, 10, 26, 11, 30).getTime() / 1000;
const LIMIT = wire({
  error: "rate_limit",
  status: 429,
  resets_at: RESETS,
  limit: "five_hour",
  text: "You've hit your 5-hour limit · resets 11:30am (UTC)",
});
const TOO_LONG = wire({
  error: "invalid_request",
  status: 400,
  text: "Prompt is too long · the request is ~213456 tokens (limit 200000) but this conversation is only ~5456 tokens — the rest is system prompt, tool definitions, and attachment content. A single-exchange conversation cannot be compacted; reduce attached files/tools or start with less context.",
});
const NOT_LOGGED_IN = wire({ error: "authentication_failed", text: "Not logged in · Please run /login" });
const REFUSAL = wire({
  error: "invalid_request",
  status: 400,
  stop_reason: "refusal",
  text: "API Error: Haiku 5.5's safeguards flagged this message. Learn more: https://support.claude.com/x Details: [cyber] Message ID: m1",
});

const turn = (w: TurnFailureWire): Failure => turnFailure(w);
const ev = (event: ChatEvent): ChatAction => ({ type: "event", event });
/** The chat state the fold reads before the action. */
const at = (over: Pick<ChatState, "host" | "run" | "prompts">): ChatState => ({ ...initialChat, ...over });
const idle = at({ host: "live", run: "idle", prompts: [] });
const running = at({ host: "live", run: "running", prompts: [] });
const NOW = new Date(2026, 10, 26, 9, 0);
const notice = (f: Failure | null, now = NOW) => errorNotice({ failure: f, running: false, now });

describe("errorNotice: the kind table", () => {
  it("a server error and an overload: the servers sentence with Retry", () => {
    for (const w of [SERVER, OVERLOADED, wire({ error: "overloaded" }), wire({ error: "api_error", status: 503 })]) {
      expect(notice(turn(w))).toEqual({
        kind: "server",
        tone: "error",
        text: "Claude's servers had a problem, so this reply failed. Try again in a moment.",
        detail: null,
        title: null,
        actions: ["retry"],
        primary: "retry",
        resetsAt: null,
      });
    }
  });

  it("a usage limit resetting later today: a warning with the time and a quiet Retry", () => {
    expect(notice(turn(LIMIT))).toEqual({
      kind: "limit",
      tone: "warning",
      text: "You've used your 5-hour limit. It resets at 11:30 AM.",
      detail: null,
      title: null,
      actions: ["retry"],
      primary: null,
      resetsAt: RESETS,
    });
  });

  it("a limit resetting tomorrow says tomorrow, from just after midnight to its last minute", () => {
    for (const [at, time] of [
      [new Date(2026, 10, 27, 0, 5), "12:05 AM"],
      [new Date(2026, 10, 27, 9, 0), "9:00 AM"],
      [new Date(2026, 10, 27, 23, 59), "11:59 PM"],
    ] as const) {
      expect(notice(turn(wire({ ...LIMIT, resets_at: at.getTime() / 1000 })))?.text).toBe(
        `You've used your 5-hour limit. It resets tomorrow at ${time}.`,
      );
    }
  });

  it("a limit resetting on a later day names the day", () => {
    const at = new Date(2026, 11, 2, 9, 0).getTime() / 1000;
    const n = notice(turn(wire({ ...LIMIT, resets_at: at, limit: "seven_day" })));
    expect(n?.text).toBe("You've used your weekly limit. It resets on Wed 2 Dec at 9:00 AM.");
    const dayAfter = new Date(2026, 10, 28, 0, 0).getTime() / 1000;
    expect(notice(turn(wire({ ...LIMIT, resets_at: dayAfter })))?.text).toBe(
      "You've used your 5-hour limit. It resets on Sat 28 Nov at 12:00 AM.",
    );
  });

  it("tomorrow is the next calendar day across a month's end", () => {
    const f = turn(wire({ ...LIMIT, resets_at: new Date(2026, 11, 1, 9, 0).getTime() / 1000 }));
    expect(notice(f, new Date(2026, 10, 30, 22, 0))?.text).toBe("You've used your 5-hour limit. It resets tomorrow at 9:00 AM.");
  });

  it("a limit whose reset has passed: the past tense, in info, with Retry first", () => {
    const n = notice(turn(LIMIT), new Date(2026, 10, 26, 11, 30));
    expect(n).toMatchObject({ kind: "limit", tone: "info", text: "Your 5-hour limit reset at 11:30 AM.", actions: ["retry"], primary: "retry" });
    const yesterday = new Date(2026, 10, 25, 23, 0).getTime() / 1000;
    expect(notice(turn(wire({ ...LIMIT, resets_at: yesterday })))?.text).toBe("Your 5-hour limit reset on Wed 25 Nov at 11:00 PM.");
  });

  it("the same failure reads by the clock it is rendered at", () => {
    const f = turn(LIMIT);
    expect(notice(f, new Date(2026, 10, 26, 11, 29))?.text).toMatch(/It resets at/);
    expect(notice(f, new Date(2026, 10, 26, 11, 31))?.text).toMatch(/reset at/);
  });

  it("a limit without a reset time", () => {
    expect(notice(turn(wire({ ...LIMIT, resets_at: null })))).toMatchObject({
      kind: "limit",
      tone: "warning",
      text: "You've reached your usage limit.",
      actions: ["retry"],
      primary: null,
      resetsAt: null,
    });
  });

  it("names each limit Claude reports", () => {
    const names: [string, string][] = [
      ["five_hour", "5-hour limit"],
      ["seven_day", "weekly limit"],
      ["seven_day_overage_included", "weekly limit"],
      ["seven_day_opus", "weekly Opus limit"],
      ["seven_day_sonnet", "weekly Sonnet limit"],
      ["overage", "extra usage"],
      ["something_new", "usage limit"],
    ];
    for (const [limit, name] of names) {
      expect(notice(turn(wire({ ...LIMIT, limit })))?.text).toBe(`You've used your ${name}. It resets at 11:30 AM.`);
    }
  });

  it("not signed in, for each of the three texts /login fixes: the instruction and no button", () => {
    for (const text of [
      "Not logged in · Please run /login",
      "Login expired · Please run /login",
      "Authentication required · Sign in again to continue",
    ]) {
      const f = turn(wire({ error: "authentication_failed", text }));
      expect(isAuth(f)).toBe(true);
      expect(notice(f)).toEqual({
        kind: "auth",
        tone: "error",
        text: "Claude wasn't signed in. To sign in, open this session in the Terminal tab (⌘E) and type /login there.",
        detail: null,
        title: null,
        actions: [],
        primary: null,
        resetsAt: null,
      });
    }
  });

  it("any other authentication_failed is the account, with Claude's line dim and no button", () => {
    for (const text of [
      "Invalid API key · Fix external API key",
      "This session has no login that it can use, because a setting forbids it. To use an account of your own, run /login.",
      "A wording a newer Claude adds",
    ]) {
      const f = turn(wire({ error: "authentication_failed", text }));
      expect(isAuth(f)).toBe(false);
      expect(notice(f)).toEqual({
        kind: "account",
        tone: "error",
        text: "Claude can't use this account right now.",
        detail: text,
        title: text,
        actions: [],
        primary: null,
        resetsAt: null,
      });
    }
  });

  it("billing, a hold, an organisation, verification and a cloud credential are the account", () => {
    for (const error of ["oauth_org_not_allowed", "account_on_hold", "verification_required", "billing_error", "cloud_credential_error"]) {
      expect(notice(turn(wire({ error, text: "Credit balance too low · Add funds: x" })))?.kind).toBe("account");
    }
  });

  it("each too-long text Claude surfaces: the sentence and no button", () => {
    const texts = [
      TOO_LONG.text,
      "Prompt is too long · the request is ~250000 tokens (limit 200000) and this conversation's own content is most of it. A single-exchange conversation cannot be compacted; start with less content (smaller files or pasted text).",
      "Prompt is too long · this conversation is a single exchange and cannot be compacted — the request size comes mostly from system prompt, tool definitions, or attachments.",
      "Prompt is too long · the provider said: input length exceeds the context window",
    ];
    for (const text of texts) {
      expect(notice(turn(wire({ ...TOO_LONG, text })))).toEqual({
        kind: "too-long",
        tone: "error",
        text: "This is more than the model can take at once, and compacting can't make it fit. Start a new session with + Claude, with less pasted or attached.",
        detail: null,
        title: null,
        actions: [],
        primary: null,
        resetsAt: null,
      });
    }
  });

  it("an invalid request that is not too long reads as other", () => {
    expect(notice(turn(wire({ error: "invalid_request", status: 400, text: "Invalid auth token · Fix external auth token" })))?.kind).toBe("other");
  });

  it("a refusal: a warning with Edit while the failed prompts are known", () => {
    expect(notice(turn(REFUSAL))).toEqual({
      kind: "refusal",
      tone: "warning",
      text: "Claude's safeguards ended this reply. Edit your message and send it again.",
      detail: null,
      title: null,
      actions: ["edit"],
      primary: "edit",
      resetsAt: null,
    });
    expect(notice(turn(wire({ ...REFUSAL, prompts: [] })))).toMatchObject({ kind: "refusal", actions: [], primary: null });
  });

  it("any other failure: Claude's first line dim, the whole of it in the title, and Retry", () => {
    const text = "\nAn image in the conversation exceeds the dimension limit.\nmore";
    expect(notice(turn(wire({ error: "image_error", status: 400, text })))).toEqual({
      kind: "other",
      tone: "error",
      text: "This reply failed.",
      detail: "An image in the conversation exceeds the dimension limit.",
      title: text,
      actions: ["retry"],
      primary: "retry",
      resetsAt: null,
    });
    expect(notice(turn(wire({ error: "model_not_found", text: "There's an issue with the selected model." })))?.kind).toBe("other");
  });

  it("a crash: the sentence, stderr's last line dim and its tail in the title; Retry only mid-reply with nothing returned", () => {
    const crash = (over: Partial<Extract<Failure, { kind: "crash" }>>): Failure => ({
      kind: "crash",
      detail: "Error: boom",
      tail: "at x\nError: boom",
      during: true,
      returned: 0,
      ...over,
    });
    expect(notice(crash({}))).toEqual({
      kind: "crash",
      tone: "error",
      text: "Claude stopped unexpectedly. Your next message starts it again.",
      detail: "Error: boom",
      title: "at x\nError: boom",
      actions: ["retry"],
      primary: "retry",
      resetsAt: null,
    });
    expect(notice(crash({ during: false }))).toMatchObject({ actions: [], primary: null });
    expect(notice(crash({ returned: 1 }))).toMatchObject({
      text: "Claude stopped unexpectedly. Your queued message is back in the box; sending it starts Claude again.",
      actions: [],
    });
    expect(notice(crash({ returned: 3 }))?.text).toBe(
      "Claude stopped unexpectedly. Your queued messages are back in the box; sending them starts Claude again.",
    );
    expect(notice(crash({ detail: null, tail: "" }))).toMatchObject({ detail: null, title: null });
  });

  it("a host that never started: the reason dim, no button", () => {
    expect(notice({ kind: "start", detail: "No such file or directory (os error 2)", tail: "", returned: 1 })).toEqual({
      kind: "start",
      tone: "error",
      text: "Claude couldn't start, so your message is back in the box.",
      detail: "No such file or directory (os error 2)",
      title: "No such file or directory (os error 2)",
      actions: [],
      primary: null,
      resetsAt: null,
    });
    expect(notice({ kind: "start", detail: null, tail: "", returned: 3 })?.text).toBe("Claude couldn't start, so your messages are back in the box.");
    expect(notice({ kind: "start", detail: null, tail: "", returned: 0 })?.text).toBe("Claude couldn't start, so your message is back in the box.");
  });

  it("nothing while running, and nothing without a failure", () => {
    expect(errorNotice({ failure: turn(SERVER), running: true, now: NOW })).toBeNull();
    expect(notice(null)).toBeNull();
  });
});

describe("foldFailure", () => {
  it("api_error sets the turn's failure from the event", () => {
    const f = foldFailure(null, running, ev({ type: "api_error", ...LIMIT }));
    expect(f).toEqual({
      kind: "turn",
      error: "rate_limit",
      status: 429,
      stopReason: "stop_sequence",
      resetsAt: RESETS,
      limit: "five_hour",
      text: LIMIT.text,
      prompts: LIMIT.prompts,
    });
  });

  const failed = (over: Record<string, unknown> = {}): ChatEvent =>
    ({ type: "result", ok: false, subtype: "error_during_execution", text: "boom", local: false, ...over }) as ChatEvent;

  it("a failed result alone is other, with its text", () => {
    const f = foldFailure(null, running, ev(failed()));
    expect(f).toMatchObject({ kind: "turn", error: null, text: "boom", prompts: [] });
    expect(notice(f)).toMatchObject({ kind: "other", detail: "boom" });
  });

  it("a failed result after this turn's api_error leaves it", () => {
    const f = foldFailure(turn(SERVER), running, ev(failed({ subtype: "success", text: SERVER.text })));
    expect(f).toEqual(turn(SERVER));
  });

  it("a failed result with no text: This reply failed., no detail", () => {
    const f = foldFailure(null, running, ev(failed({ text: null, interrupted: false })));
    expect(notice(f)).toMatchObject({ kind: "other", text: "This reply failed.", detail: null, title: null });
  });

  it("an interrupt, an ok result and a local one are no failure", () => {
    expect(foldFailure(null, running, ev(failed({ text: null, interrupted: true })))).toBeNull();
    expect(foldFailure(null, running, ev(failed({ ok: true, subtype: "success", text: null })))).toBeNull();
    expect(foldFailure(null, idle, ev(failed({ local: true })))).toBeNull();
  });

  const exit = (closed: boolean, code: number | null = 1, stderr = "warn\nError: boom\n\n"): ChatAction =>
    ev({ type: "exit", code, stderr, closed });

  it("an exit ccm made is nothing, and clears a failure before it", () => {
    expect(foldFailure(null, running, exit(true, null))).toBeNull();
    expect(foldFailure(turn(NOT_LOGGED_IN), idle, exit(true, null))).toBeNull();
  });

  it("an exit by itself mid-reply is a crash with stderr's last line, counting the prompts it returns", () => {
    const prev = at({
      host: "live",
      run: "running",
      prompts: [
        { uuid: "a", text: "a", state: "started" },
        { uuid: "b", text: "b", state: "queued" },
        { uuid: "c", text: "c", state: "sending" },
        { uuid: "d", text: "d", state: "done" },
      ],
    });
    expect(foldFailure(null, prev, exit(false))).toEqual({ kind: "crash", detail: "Error: boom", tail: "warn\nError: boom", during: true, returned: 2 });
  });

  it("an exit by itself while idle, code 0 or a signal, is a crash without during", () => {
    expect(foldFailure(turn(SERVER), idle, exit(false, 0, ""))).toEqual({ kind: "crash", detail: null, tail: "", during: false, returned: 0 });
    expect(foldFailure(null, idle, exit(false, null))).toMatchObject({ kind: "crash", during: false });
  });

  it("an exit from starting is a start failure, counting the prompts it returns", () => {
    const prev = at({ host: "starting", run: "idle", prompts: [{ uuid: "a", text: "a", state: "sending" }] });
    expect(foldFailure(null, prev, exit(false, 1, "fake-claude: fail-start\n"))).toEqual({
      kind: "start",
      detail: "fake-claude: fail-start",
      tail: "fake-claude: fail-start",
      returned: 1,
    });
    const queuedBehind = at({
      host: "starting",
      run: "idle",
      prompts: [
        { uuid: "a", text: "a", state: "sending" },
        { uuid: "b", text: "b", state: "queued" },
        { uuid: "c", text: "c", state: "queued" },
      ],
    });
    expect(foldFailure(null, queuedBehind, exit(false, null))).toMatchObject({ kind: "start", returned: 3 });
  });

  it("a send and the next turn's start clear it", () => {
    expect(foldFailure(turn(SERVER), idle, { type: "send", uuid: "p", text: "continue", at: 0 })).toBeNull();
    expect(foldFailure(turn(SERVER), idle, ev({ type: "state", state: "running" }))).toBeNull();
    expect(foldFailure(turn(SERVER), idle, ev({ type: "state", state: "idle" }))).toEqual(turn(SERVER));
    expect(foldFailure(turn(SERVER), idle, ev({ type: "stream_start", message_id: "m" }))).toEqual(turn(SERVER));
  });

  it("a queued prompt's start clears the failed turn before it", () => {
    expect(foldFailure(turn(SERVER), running, ev({ type: "queue", uuid: "b", state: "started" }))).toBeNull();
    expect(foldFailure(turn(SERVER), running, ev({ type: "queue", uuid: "b", state: "queued" }))).toEqual(turn(SERVER));
  });

  it("queue-failed's order with an ok second turn is no failure at idle, and a failed one is its own", () => {
    const queued = (second: ChatEvent[]): ChatState =>
      [
        { type: "send", uuid: "a", text: "a", at: 0 },
        { type: "send", uuid: "b", text: "b", at: 0 },
        ev({ type: "state", state: "running" }),
        ev({ type: "queue", uuid: "a", state: "started" }),
        ev({ type: "queue", uuid: "b", state: "queued" }),
        ev({ type: "api_error", ...SERVER }),
        ev(failed({ subtype: "success", text: SERVER.text })),
        ev({ type: "queue", uuid: "a", state: "cancelled" }),
        ev({ type: "queue", uuid: "b", state: "started" }),
        ...second.map(ev),
        ev({ type: "state", state: "idle" }),
      ].reduce<ChatState>((s, a) => chatReducer(s, a as ChatAction), initialChat);
    const ok = queued([failed({ ok: true, subtype: "success", text: "Echo: b" }), { type: "queue", uuid: "b", state: "completed" }]);
    expect(ok.run).toBe("idle");
    expect(ok.failure).toBeNull();
    expect(queued([failed({ text: "boom" })]).failure).toMatchObject({ kind: "turn", error: null, text: "boom" });
  });

  it("start_failed sets start with the spawn's error", () => {
    const prev = at({ host: "starting", run: "idle", prompts: [{ uuid: "a", text: "a", state: "sending" }] });
    expect(foldFailure(null, prev, { type: "start_failed", uuid: "a", detail: "No such file or directory (os error 2)" })).toEqual({
      kind: "start",
      detail: "No such file or directory (os error 2)",
      tail: "No such file or directory (os error 2)",
      returned: 1,
    });
    expect(foldFailure(null, prev, { type: "start_failed", uuid: "a", detail: null })).toEqual({ kind: "start", detail: null, tail: "", returned: 1 });
  });

  it("a snapshot's failure is taken with the host up", () => {
    expect(foldFailure(null, idle, { type: "restore_failure", from: "snapshot", failure: turn(SERVER) })).toEqual(turn(SERVER));
  });

  it("a kept exit is taken only with no host and no prompt", () => {
    const crash: Failure = { kind: "crash", detail: "x", tail: "x", during: false, returned: 0 };
    const restore: ChatAction = { type: "restore_failure", from: "last_exit", failure: crash };
    expect(foldFailure(null, at({ host: "none", run: "idle", prompts: [] }), restore)).toEqual(crash);
    expect(foldFailure(null, at({ host: "starting", run: "idle", prompts: [{ uuid: "a", text: "a", state: "sending" }] }), restore)).toBeNull();
    expect(foldFailure(null, at({ host: "none", run: "idle", prompts: [{ uuid: "a", text: "a", state: "sending" }] }), restore)).toBeNull();
    expect(foldFailure(turn(SERVER), idle, restore)).toEqual(turn(SERVER));
  });

  it("a send dispatched before the kept exit lands keeps no failure", () => {
    const none = at({ host: "none", run: "idle", prompts: [] });
    const afterSend = foldFailure(null, none, { type: "send", uuid: "a", text: "hi", at: 0 });
    const sent = at({ host: "starting", run: "idle", prompts: [{ uuid: "a", text: "hi", state: "sending" }] });
    const crash: Failure = { kind: "crash", detail: "x", tail: "x", during: false, returned: 0 };
    expect(foldFailure(afterSend, sent, { type: "restore_failure", from: "last_exit", failure: crash })).toBeNull();
  });

  it("signed_in clears auth and leaves every other kind", () => {
    expect(foldFailure(turn(NOT_LOGGED_IN), idle, { type: "signed_in" })).toBeNull();
    const others: Failure[] = [
      turn(SERVER),
      turn(LIMIT),
      turn(wire({ error: "authentication_failed", text: "Invalid API key · Fix external API key" })),
      turn(REFUSAL),
      { kind: "crash", detail: null, tail: "", during: false, returned: 0 },
      { kind: "start", detail: null, tail: "", returned: 1 },
    ];
    for (const f of others) expect(foldFailure(f, idle, { type: "signed_in" })).toBe(f);
  });

  it("other actions leave it", () => {
    expect(foldFailure(turn(SERVER), idle, { type: "send_failed", uuid: "a", error: "x", detail: null })).toEqual(turn(SERVER));
    expect(foldFailure(turn(SERVER), idle, { type: "answered", requestId: "r" })).toEqual(turn(SERVER));
  });
});

describe("fromLastExit", () => {
  const exit = (over: Partial<LastExit>): LastExit => ({
    owner: "main",
    code: 1,
    stderr: "x\nError: boom",
    during: true,
    heard: true,
    at: 1_000,
    ...over,
  });

  it("a host heard from is a crash, keeping during and returning nothing", () => {
    expect(fromLastExit(exit({}))).toEqual({ kind: "crash", detail: "Error: boom", tail: "x\nError: boom", during: true, returned: 0 });
    expect(fromLastExit(exit({ during: false }))).toMatchObject({ kind: "crash", during: false, returned: 0 });
  });

  it("a host never heard from is a start failure", () => {
    expect(fromLastExit(exit({ heard: false, stderr: "fake-claude: fail-start" }))).toEqual({
      kind: "start",
      detail: "fake-claude: fail-start",
      tail: "fake-claude: fail-start",
      returned: 0,
    });
  });
});

describe("isAuth", () => {
  it("only a turn's authentication_failed with a /login text", () => {
    expect(isAuth(null)).toBe(false);
    expect(isAuth(turn(SERVER))).toBe(false);
    expect(isAuth(turn(wire({ error: "billing_error", text: "Not logged in" })))).toBe(false);
    expect(isAuth({ kind: "crash", detail: "Not logged in", tail: "", during: false, returned: 0 })).toBe(false);
  });
});
