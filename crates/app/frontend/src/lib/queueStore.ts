// One queue tracker per session for the window's lifetime, fed by `chatStore` in the order the chat state sees its
// events, and the queue's actions: take back, Stop, Send now.

import type { ComposerHandle } from "../hooks/useDock";
import type { ChatEvent, PendingPrompt } from "./chat";
import { firesArmed, initialQueue, queueReducer, stopOptions, type QueueAction, type QueueTracker } from "./queue";

export interface QueueStoreDeps {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  /** Withdraws a queued prompt (`cancel_async_message`); rejects with a `ControlError`. */
  ask: (sessionId: string, request: { subtype: "cancel_async_message"; message_uuid: string }) => Promise<{ cancelled: boolean }>;
  /** The session's prompts as the chat state holds them. */
  prompts: (sessionId: string) => PendingPrompt[];
  /** Puts texts in a box that is not drawn, before what it holds. */
  returnToBox: (sessionId: string, texts: string[]) => void;
  now: () => number;
}

export interface QueueStore {
  get: (sessionId: string) => QueueTracker;
  subscribe: (sessionId: string, listener: () => void) => () => void;
  /** An event the chat state has just applied. */
  event: (sessionId: string, event: ChatEvent) => void;
  /** The prompt ⌃Enter sent: Send now once Claude has queued it. */
  arm: (sessionId: string, uuid: string) => void;
  disarm: (sessionId: string, uuid: string) => void;
  /** Withdraws `prompts` from Claude's queue; those Claude gives back go into the box, or join ↑ recall. */
  takeBack: (sessionId: string, prompts: PendingPrompt[], opts: { toBox: boolean }) => Promise<void>;
  /** Stops the turn on screen by name, or with a bare interrupt when the pane knows no prompt of it. */
  stop: (sessionId: string) => Promise<void>;
  /** Stops the reply so that what is queued is read now; nothing when nothing is queued. */
  sendNow: (sessionId: string) => Promise<void>;
  /** The session's box is drawn in this window, through `box`, until the returned call; what a closed window or a quit
   * app kept of its queue goes in it. */
  showBox: (sessionId: string, box: ComposerHandle) => () => void;
}

export function createQueueStore(deps: QueueStoreDeps): QueueStore {
  const trackers = new Map<string, QueueTracker>();
  const listeners = new Map<string, Set<() => void>>();
  const boxes = new Map<string, ComposerHandle>();

  // One object for every session not yet seen, so a read between changes returns the same one.
  const empty = initialQueue();
  const get = (sessionId: string) => trackers.get(sessionId) ?? empty;

  const dispatch = (sessionId: string, action: QueueAction) => {
    const prev = get(sessionId);
    const next = queueReducer(prev, action);
    if (next === prev) return;
    trackers.set(sessionId, next);
    listeners.get(sessionId)?.forEach((l) => l());
  };

  const interrupt = (sessionId: string, options: { forPrompts?: string[]; sendNow?: boolean }) =>
    deps.invoke("chat_interrupt", { sessionId, options }).then(
      () => {},
      () => {},
    );

  const sendNow = async (sessionId: string) => {
    if (!deps.prompts(sessionId).some((p) => p.state === "queued")) return;
    await interrupt(sessionId, { sendNow: true });
  };

  /** Oldest first, separated by blank lines, before what the box holds; the caret ends after them. */
  const intoBox = (sessionId: string, texts: string[]) => {
    if (!texts.length) return;
    const box = boxes.get(sessionId);
    if (!box) return deps.returnToBox(sessionId, texts);
    if (box.text()) box.replace(0, 0, "\n\n");
    box.replace(0, 0, texts.join("\n\n"));
  };

  return {
    get,
    subscribe: (sessionId, listener) => {
      let set = listeners.get(sessionId);
      if (!set) listeners.set(sessionId, (set = new Set()));
      set.add(listener);
      return () => void set.delete(listener);
    },
    event: (sessionId, event) => {
      const fire = firesArmed(get(sessionId), event);
      dispatch(sessionId, { type: "event", event });
      if (fire) void sendNow(sessionId);
    },
    arm: (sessionId, uuid) => dispatch(sessionId, { type: "arm", uuid }),
    disarm: (sessionId, uuid) => dispatch(sessionId, { type: "disarm", uuid }),
    takeBack: async (sessionId, prompts, { toBox }) => {
      const taking = get(sessionId).taking;
      const asked = prompts.filter((p) => !taking.includes(p.uuid));
      if (!asked.length) return;
      dispatch(sessionId, { type: "taking", uuids: asked.map((p) => p.uuid) });
      const answers = await Promise.all(
        asked.map((p) =>
          deps.ask(sessionId, { subtype: "cancel_async_message", message_uuid: p.uuid }).then(
            (r) => r.cancelled,
            () => null,
          ),
        ),
      );
      const back: string[] = [];
      asked.forEach((p, i) => {
        const cancelled = answers[i];
        if (cancelled === null) return dispatch(sessionId, { type: "take_failed", uuid: p.uuid });
        dispatch(sessionId, { type: "took", uuid: p.uuid, cancelled });
        // Not cancelled: Claude started on it meanwhile, and it shows in the transcript instead.
        if (cancelled) back.push(p.text);
      });
      if (toBox) intoBox(sessionId, back);
      else for (const text of back) dispatch(sessionId, { type: "withdrawn", text, at: deps.now() });
    },
    stop: (sessionId) => interrupt(sessionId, stopOptions(get(sessionId))),
    sendNow,
    showBox: (sessionId, box) => {
      boxes.set(sessionId, box);
      deps.invoke<string[]>("chat_take_returned", { sessionId }).then(
        (texts) => intoBox(sessionId, texts ?? []),
        () => {},
      );
      return () => {
        if (boxes.get(sessionId) === box) boxes.delete(sessionId);
      };
    },
  };
}
