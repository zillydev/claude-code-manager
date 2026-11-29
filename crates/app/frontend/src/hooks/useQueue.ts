import { useCallback, useMemo, useSyncExternalStore } from "react";
import type { PendingPrompt } from "../lib/chat";
import { queueStore } from "../lib/chatStore";
import type { QueueTracker } from "../lib/queue";

export interface QueueHandle {
  tracker: QueueTracker;
  /** Withdraws `prompts`; with `toBox` their texts go into the box, else they join ↑ recall. */
  takeBack: (prompts: PendingPrompt[], opts: { toBox: boolean }) => void;
  sendNow: () => void;
}

/** The queue of one session as this window tracks it, and its actions. */
export function useQueue(sessionId: string): QueueHandle {
  const subscribe = useCallback((l: () => void) => queueStore.subscribe(sessionId, l), [sessionId]);
  const read = useCallback(() => queueStore.get(sessionId), [sessionId]);
  const tracker = useSyncExternalStore(subscribe, read, read);
  return useMemo(
    () => ({
      tracker,
      takeBack: (prompts, opts) => void queueStore.takeBack(sessionId, prompts, opts),
      sendNow: () => void queueStore.sendNow(sessionId),
    }),
    [tracker, sessionId],
  );
}
