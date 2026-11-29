// Each chat-hosted session's `Activity` for the window's lifetime, fed by `chatStore` in the order it applies
// events.
import type { Activity } from "./activity";

export interface ActivityStore {
  get: (sessionId: string) => Activity | null;
  set: (sessionId: string, activity: Activity) => void;
  clear: (sessionId: string) => void;
  /** For `useSyncExternalStore`. */
  subscribe: (sessionId: string, listener: () => void) => () => void;
}

export function createActivityStore(): ActivityStore {
  const activities = new Map<string, Activity>();
  const listeners = new Map<string, Set<() => void>>();

  const put = (sessionId: string, activity: Activity | null) => {
    if ((activities.get(sessionId) ?? null) === activity) return;
    if (activity) activities.set(sessionId, activity);
    else activities.delete(sessionId);
    listeners.get(sessionId)?.forEach((l) => l());
  };

  return {
    get: (sessionId) => activities.get(sessionId) ?? null,
    set: (sessionId, activity) => put(sessionId, activity),
    clear: (sessionId) => put(sessionId, null),
    subscribe: (sessionId, listener) => {
      let set = listeners.get(sessionId);
      if (!set) listeners.set(sessionId, (set = new Set()));
      set.add(listener);
      return () => {
        set.delete(listener);
        if (set.size === 0) listeners.delete(sessionId);
      };
    },
  };
}

export const activityStore: ActivityStore = createActivityStore();
