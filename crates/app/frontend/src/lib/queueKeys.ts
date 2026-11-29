// The queue's keys in the box, the third step of the dock's key chain after an open menu and a waiting
// request.

import { imeKey, type KeyLike } from "./chatKeys";

export type QueueKeyAction = "take-back" | "send-now" | "submit-send-now" | "submit" | "swallow";

export interface QueueKeyContext {
  running: boolean;
  /** Prompts Claude has queued and not taken. */
  queued: number;
  /** A question or permission waits on the user. */
  request: boolean;
}

/** What a keydown in the box does to the queue; null passes it on to the composer. */
export function queueKey(e: KeyLike, box: { empty: boolean }, ctx: QueueKeyContext): QueueKeyAction | null {
  if (imeKey(e)) return null;
  if (e.key === "ArrowUp" && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) {
    return box.empty && ctx.queued > 0 ? "take-back" : null;
  }
  if (e.key === "Enter" && e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey) {
    // A waiting request owns the box's text; Send now would stop the turn it waits in.
    if (ctx.request) return "swallow";
    if (!box.empty) return ctx.running ? "submit-send-now" : "submit";
    return ctx.running && ctx.queued > 0 ? "send-now" : null;
  }
  return null;
}
