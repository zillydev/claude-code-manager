// What the pane tracks about Claude's queue beside the chat state: the turn a Stop names, take-backs in
// flight, withdrawn texts for recall, and an armed Send now.

import { isBehind, type ChatEvent, type PendingPrompt } from "./chat";

export interface QueueTracker {
  /** The prompts of the turn on screen, newest last; empty when the running turn carries none known to the pane. */
  turn: string[];
  /** `turn`'s turn has ended (`result`) and no later one has been seen to start. */
  ended: boolean;
  /** Uuids being taken back, so their row dims and a second press does nothing. */
  taking: string[];
  /** Withdrawn texts with when each left the queue, for ↑ recall. Window lifetime only. */
  withdrawn: { text: string; at: number }[];
  /** The prompt ⌃Enter sent: Send now once Claude has queued it. */
  armed: string | null;
}

export type QueueAction =
  | { type: "event"; event: ChatEvent }
  | { type: "taking"; uuids: string[] }
  | { type: "took"; uuid: string; cancelled: boolean }
  | { type: "take_failed"; uuid: string }
  | { type: "withdrawn"; text: string; at: number }
  | { type: "arm"; uuid: string }
  | { type: "disarm"; uuid: string };

const STOP_NAMES = 8;

export function initialQueue(): QueueTracker {
  return { turn: [], ended: false, taking: [], withdrawn: [], armed: null };
}

function joinTurn(s: QueueTracker, uuids: string[]): QueueTracker {
  const base = s.ended ? [] : s.turn;
  const turn = [...base, ...uuids.filter((u, i) => !base.includes(u) && uuids.indexOf(u) === i)];
  return { ...s, turn, ended: false };
}

function onEvent(s: QueueTracker, e: ChatEvent): QueueTracker {
  switch (e.type) {
    case "queue": {
      const armed = s.armed === e.uuid ? null : s.armed;
      const next = armed === s.armed ? s : { ...s, armed };
      return e.state === "started" ? joinTurn(next, [e.uuid]) : next;
    }
    case "stream_start":
      if (e.prompts?.length) return joinTurn(s, e.prompts);
      return s.ended ? { ...s, turn: [], ended: false } : s;
    case "result":
      return s.ended ? s : { ...s, ended: true };
    case "state":
      return e.state === "idle" && (s.turn.length || s.ended) ? { ...s, turn: [], ended: false } : s;
    case "exit":
      return { ...initialQueue(), withdrawn: s.withdrawn };
    default:
      return s;
  }
}

export function queueReducer(s: QueueTracker, a: QueueAction): QueueTracker {
  switch (a.type) {
    case "event":
      return onEvent(s, a.event);
    case "taking": {
      const add = a.uuids.filter((u, i) => !s.taking.includes(u) && a.uuids.indexOf(u) === i);
      return add.length ? { ...s, taking: [...s.taking, ...add] } : s;
    }
    case "took":
    case "take_failed":
      return s.taking.includes(a.uuid) ? { ...s, taking: s.taking.filter((u) => u !== a.uuid) } : s;
    case "withdrawn":
      return { ...s, withdrawn: [...s.withdrawn, { text: a.text, at: a.at }] };
    case "arm":
      return { ...s, armed: a.uuid };
    case "disarm":
      return s.armed === a.uuid ? { ...s, armed: null } : s;
  }
}

/** The interrupt a Stop sends: the turn on screen by name, or a bare one when the pane knows no prompt of it. */
export function stopOptions(s: QueueTracker): { forPrompts?: string[] } {
  return s.turn.length ? { forPrompts: s.turn.slice(-STOP_NAMES) } : {};
}

/** Whether this event is the armed prompt's `queued`, so Send now goes now. */
export function firesArmed(s: QueueTracker, e: ChatEvent): boolean {
  return s.armed !== null && e.type === "queue" && e.state === "queued" && e.uuid === s.armed;
}

/** What ↑ takes back: every queued prompt not already being taken, oldest first. */
export function takeAll(prompts: PendingPrompt[], s: QueueTracker): PendingPrompt[] {
  // A prompt still sending is not Claude's to give back yet.
  return prompts.filter((p) => isBehind(p) && p.state === "queued" && !s.taking.includes(p.uuid));
}
