import { invoke, transformCallback } from "@tauri-apps/api/core";
import type { Event } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";

declare global {
  interface Window {
    __TAURI_INTERNALS__: { unregisterCallback: (id: number) => void };
  }
}

export type Subscription = {
  /** Resolves once the backend will deliver the event to this page. */
  ready: Promise<void>;
  /** Stops delivery at once; safe to call any time, even before `ready`. */
  off: () => void;
};

/** Listen for a Tauri event (`window`: only those sent to this window). Tauri's own unlisten drops the page
 *  handler before the backend stops sending, so an event in between logs "Couldn't find callback id"; this stops the backend first. */
export function subscribe<T>(event: string, handler: (e: Event<T>) => void, scope: "app" | "window" = "app"): Subscription {
  let active = true;
  const handlerId = transformCallback((e: Event<T>) => {
    if (active) handler(e);
  });
  const target = scope === "window" ? { kind: "WebviewWindow", label: getCurrentWebviewWindow().label } : { kind: "Any" };
  const pending = invoke<number>("plugin:event|listen", { event, target, handler: handlerId });
  return {
    ready: pending.then(() => {}),
    off: () => {
      if (!active) return;
      active = false;
      pending
        .then((eventId) => invoke("plugin:event|unlisten", { event, eventId }))
        .catch(() => {})
        .finally(() => window.__TAURI_INTERNALS__.unregisterCallback(handlerId));
    },
  };
}
