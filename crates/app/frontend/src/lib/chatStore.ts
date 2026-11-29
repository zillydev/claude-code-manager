import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { subscribe as tauriSubscribe, type Subscription } from "./unlisten";
import { drafts } from "./drafts";
import { requestCards } from "./requestCards";
import { control } from "./control";
import { createQueueStore, type QueueStore } from "./queueStore";
import { activityStore, type ActivityStore } from "./activityStore";
import type { Activity, ActivityEvent } from "./activity";
import { chatReducer, initialChat, isBehind, type ChatAction, type ChatEvent, type ChatEventEnvelope, type ChatState, type RestoredPrompt, type RunState } from "./chat";
import { fromLastExit, isAuth, turnFailure, type LastExit, type TurnFailureWire } from "./chatErrors";
import type { Start } from "./control";
import { modelStore, type HostState } from "./modelStore";

export interface ChatSendTarget {
  sessionId: string;
  filePath: string;
  cwd?: string;
}

export interface ChatStoreDeps {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  subscribe: (event: string, handler: (e: { payload: ChatEventEnvelope }) => void, scope: "window") => Subscription;
  uuid: () => string;
  /** Puts prompts Claude never read back in the session's box. */
  returnToBox: (sessionId: string, texts: string[]) => void;
  /** A request left the session's list: `answered` when Claude took its answer. */
  requestLeft?: (sessionId: string, requestId: string, answered: boolean) => void;
  /** The session's snapshot settled with these requests up, and those with an answer on its way. */
  requestsSettled?: (sessionId: string, live: ReadonlySet<string>) => void;
  /** The time a prompt is taken or a block starts at, in ms. */
  now: () => number;
  /** Hears every event after the chat state, in the same order; names a Stop's turn and sends an armed Send now. */
  queue?: QueueStore;
  /** Each session's activity row, fed in the order events apply. */
  activity?: ActivityStore;
  /** `model`'s store: the host's state and turns' ends refresh what Claude applies. */
  model?: {
    hostChanged: (sessionId: string, host: HostState) => void;
    turnEnded: (sessionId: string) => void;
    /** The live feed said Claude no longer has the session's model. */
    modelGone: (sessionId: string) => void;
  };
}

export interface SendOptions {
  /** Send now once Claude has queued it: ⌃Enter with text while Claude works. */
  sendNow?: boolean;
  /** The pick's start flags, used only when this send starts the host. */
  start?: Start | null;
}

export interface ChatStore {
  getState: (sessionId: string) => ChatState;
  /** For `useSyncExternalStore`; the first call for a session also starts the event feed and asks for its snapshot. */
  subscribeTo: (sessionId: string, listener: () => void) => () => void;
  dispatch: (sessionId: string, action: ChatAction) => void;
  send: (target: ChatSendTarget, text: string, opts?: SendOptions) => Promise<void>;
  interrupt: (sessionId: string) => Promise<void>;
  /** True once Claude has the answer; otherwise why not. */
  answer: (sessionId: string, answers: Record<string, string>) => Promise<true | string>;
  /** Declines the question, or denies the permission with `reason`, what the user said to do instead. */
  dismiss: (sessionId: string, reason?: string | null) => Promise<true | string>;
  /** The transcript shows `shown`: drop what it has taken over. */
  settle: (sessionId: string, shown: ReadonlySet<string>) => void;
}

type SendResult = {
  status: "sent" | "busy" | "closing" | "not_started";
  owner: string | null;
  host: "terminal" | "chat" | null;
  /** Why no host started, when `not_started`. */
  reason?: "folder_gone" | "spawn";
  detail?: string;
};
/** A `block_start` of the replay carries `at`, when its block started. */
type Snapshot = {
  host: string;
  seq: number;
  run: RunState;
  /** The host has said nothing yet. */
  starting?: boolean;
  requests: ChatEvent[];
  stream: (ChatEvent & { at?: number })[];
  prompts?: RestoredPrompt[];
  activity?: Activity;
  failure?: TurnFailureWire | null;
} | null;

/** The last event of a session applied: one of that host at or below it was applied already. */
type Floor = { host: string; seq: number };

/** Why a send the backend did not take went nowhere, and that its text is back in the box. */
function notSent(r: SendResult): string {
  if (r.status === "closing") return "Your message wasn't sent: this session is still closing. It's back in the box; send it again in a moment.";
  if (r.status === "not_started") return `Your message wasn't sent: this session's folder no longer exists (${r.detail ?? ""}). It's back in the box.`;
  if (r.host === "terminal") return "Your message wasn't sent: this session is running in the Terminal tab. It's back in the box.";
  return "Your message wasn't sent: this session is open in another window. It's back in the box.";
}

const NOT_SENT = "Your message wasn't sent. It's back in the box.";

const errorText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

export function createChatStore(deps: ChatStoreDeps): ChatStore {
  const states = new Map<string, ChatState>();
  const listeners = new Map<string, Set<() => void>>();
  const floors = new Map<string, Floor>();
  /** Sessions whose snapshot was asked for; while it is pending, their events wait here. */
  const asked = new Set<string>();
  const held = new Map<string, ChatEventEnvelope[]>();
  let feed: Subscription | null = null;
  /** Requests whose answer is on its way, and those of them Claude dropped before the call returned. */
  const sending = new Set<string>();
  const goneWhileSending = new Set<string>();

  const getState = (sessionId: string) => states.get(sessionId) ?? initialChat;

  const dispatch = (sessionId: string, action: ChatAction) => {
    const prev = getState(sessionId);
    const next = chatReducer(prev, action);
    if (next === prev) return;
    states.set(sessionId, next);
    if (next.host !== prev.host) deps.model?.hostChanged(sessionId, next.host);
    if (prev.run !== "idle" && next.run === "idle") deps.model?.turnEnded(sessionId);
    if (next.requests !== prev.requests) {
      for (const r of prev.requests) {
        if (next.requests.some((q) => q.requestId === r.requestId)) continue;
        // Claude takes an answer before the call that sent it returns: whether it was answered waits for that call.
        if (sending.has(r.requestId)) goneWhileSending.add(r.requestId);
        else deps.requestLeft?.(sessionId, r.requestId, action.type === "answered" && action.requestId === r.requestId);
      }
    }
    listeners.get(sessionId)?.forEach((l) => l());
  };

  const applyEvent = (sessionId: string, event: ChatEvent | ActivityEvent, at = deps.now()) => {
    if (event.type === "activity") return deps.activity?.set(sessionId, event.activity);
    if (event.type === "exit") {
      const unread = getState(sessionId).prompts.filter((p) => p.state === "sending" || p.state === "queued");
      deps.returnToBox(sessionId, unread.map((p) => p.text));
    }
    dispatch(sessionId, { type: "event", event, at });
    if (event.type === "exit") deps.activity?.clear(sessionId);
    // A turn the API answered proves the app's login works: every other session's sign-in notice is stale.
    if (event.type === "result" && event.ok && !event.local) {
      for (const [other, s] of states) if (other !== sessionId && isAuth(s.failure)) dispatch(other, { type: "signed_in" });
    }
    deps.queue?.event(sessionId, event);
  };

  /** Applies `e` unless its host's events up to it were applied already, by an event or a snapshot. */
  const applyAbove = (e: ChatEventEnvelope) => {
    const floor = floors.get(e.sessionId);
    if (floor && floor.host === e.host && e.seq <= floor.seq) return;
    floors.set(e.sessionId, { host: e.host, seq: e.seq });
    applyEvent(e.sessionId, e.event);
    if (e.event.type === "api_error" && e.event.error === "model_not_found") deps.model?.modelGone(e.sessionId);
  };

  const startFeed = (): Subscription => {
    feed ??= deps.subscribe(
      "chat-event",
      (e) => {
        const waiting = held.get(e.payload.sessionId);
        if (waiting) waiting.push(e.payload);
        else applyAbove(e.payload);
      },
      "window",
    );
    return feed;
  };

  /** The snapshot first, then what came in while it was asked for. A host this window already hears needs none. */
  const settleSnapshot = (sessionId: string, snap: Snapshot) => {
    const waiting = held.get(sessionId) ?? [];
    held.delete(sessionId);
    if (snap && floors.get(sessionId)?.host !== snap.host) {
      floors.set(sessionId, { host: snap.host, seq: snap.seq });
      // A state event would say the process is up: one that has said nothing is still starting.
      if (snap.starting) dispatch(sessionId, { type: "restore_starting" });
      else applyEvent(sessionId, { type: "state", state: snap.run });
      for (const event of snap.requests) applyEvent(sessionId, event);
      dispatch(sessionId, { type: "restore_prompts", prompts: snap.prompts ?? [] });
      if (snap.activity) deps.activity?.set(sessionId, snap.activity);
      for (const event of snap.stream) applyEvent(sessionId, event, event.at);
      if (snap.failure) dispatch(sessionId, { type: "restore_failure", from: "snapshot", failure: turnFailure(snap.failure) });
    }
    for (const e of waiting) applyAbove(e);
    deps.requestsSettled?.(sessionId, new Set([...getState(sessionId).requests.map((r) => r.requestId), ...sending]));
  };

  const use = (sessionId: string): Subscription => {
    const sub = startFeed();
    if (!asked.has(sessionId)) {
      asked.add(sessionId);
      held.set(sessionId, []);
      const lastExit = deps.invoke<LastExit | null>("chat_last_exit", { sessionId }).catch(() => null);
      deps
        .invoke<Snapshot>("chat_snapshot", { sessionId })
        .then(
          (snap) => settleSnapshot(sessionId, snap),
          () => settleSnapshot(sessionId, null),
        )
        // After the snapshot, so a host it brought back keeps its own state.
        .then(() => lastExit)
        .then((exit) => {
          if (exit) dispatch(sessionId, { type: "restore_failure", from: "last_exit", failure: fromLastExit(exit) });
        });
    }
    return sub;
  };

  const requestId = (sessionId: string) => getState(sessionId).requests[0]?.requestId ?? null;

  /** Sends the head request's answer; on failure the card stays up, so the user can try again. */
  const settleRequest = async (sessionId: string, call: (requestId: string) => Promise<unknown>): Promise<true | string> => {
    const id = requestId(sessionId);
    if (!id) return "claude is not waiting on request";
    sending.add(id);
    const settled = (answered: boolean) => {
      sending.delete(id);
      if (goneWhileSending.delete(id)) deps.requestLeft?.(sessionId, id, answered);
    };
    try {
      await call(id);
    } catch (e) {
      settled(false);
      return errorText(e);
    }
    settled(true);
    dispatch(sessionId, { type: "answered", requestId: id });
    return true;
  };

  return {
    getState,
    subscribeTo: (sessionId, listener) => {
      use(sessionId);
      let set = listeners.get(sessionId);
      if (!set) listeners.set(sessionId, (set = new Set()));
      set.add(listener);
      return () => {
        set.delete(listener);
      };
    },
    dispatch,
    send: async (target, text, opts = {}) => {
      const { sessionId, filePath } = target;
      const sub = use(sessionId);
      const uuid = deps.uuid();
      dispatch(sessionId, { type: "send", uuid, text, at: deps.now() });
      // An idle send is never armed: it would stop its own turn.
      const sent = getState(sessionId).prompts.find((p) => p.uuid === uuid);
      if (opts.sendNow && sent && isBehind(sent)) deps.queue?.arm(sessionId, uuid);
      const failed = (action: ChatAction) => {
        deps.queue?.disarm(sessionId, uuid);
        // An exit meanwhile has already returned it.
        if (getState(sessionId).prompts.some((p) => p.uuid === uuid)) deps.returnToBox(sessionId, [text]);
        dispatch(sessionId, action);
      };
      try {
        // A host spawned before the feed is listening would lose its first events.
        await sub.ready;
        const r = await deps.invoke<SendResult>("chat_send", { sessionId, filePath, newCwd: target.cwd ?? null, uuid, text, start: opts.start ?? null });
        if (r.status === "not_started" && r.reason === "spawn") failed({ type: "start_failed", uuid, detail: r.detail ?? null });
        else if (r.status !== "sent") failed({ type: "send_failed", uuid, error: notSent(r), detail: null });
      } catch (e) {
        failed({ type: "send_failed", uuid, error: NOT_SENT, detail: errorText(e) });
      }
    },
    interrupt: async (sessionId) => {
      if (deps.queue) return deps.queue.stop(sessionId);
      await deps.invoke("chat_interrupt", { sessionId }).catch(() => {});
    },
    answer: (sessionId, answers) => settleRequest(sessionId, (requestId) => deps.invoke("chat_answer", { sessionId, requestId, answers })),
    dismiss: (sessionId, reason) =>
      settleRequest(sessionId, (requestId) => deps.invoke("chat_dismiss", { sessionId, requestId, reason: reason ?? null })),
    settle: (sessionId, shown) => dispatch(sessionId, { type: "handed_over", shown }),
  };
}

/** The window's queue trackers, fed by its chat store below. */
export const queueStore: QueueStore = createQueueStore({
  invoke: (cmd, args) => tauriInvoke(cmd, args),
  ask: (sessionId, request) => control.ask(sessionId, request),
  prompts: (sessionId) => chatStore.getState(sessionId).prompts,
  returnToBox: drafts.returnToBox,
  now: () => Date.now(),
});

/** The window's store, for the window's lifetime. */
export const chatStore: ChatStore = createChatStore({
  invoke: (cmd, args) => tauriInvoke(cmd, args),
  subscribe: (event, handler, scope) => tauriSubscribe<ChatEventEnvelope>(event, handler, scope),
  uuid: () => crypto.randomUUID(),
  returnToBox: drafts.returnToBox,
  requestLeft: requestCards.left,
  requestsSettled: requestCards.sweep,
  now: () => Date.now(),
  queue: queueStore,
  activity: activityStore,
  model: {
    hostChanged: modelStore.hostChanged,
    turnEnded: modelStore.turnEnded,
    modelGone: (sessionId) => void modelStore.dropModel(sessionId),
  },
});
