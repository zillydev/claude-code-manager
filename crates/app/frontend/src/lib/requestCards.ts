// Each waiting request's card, shared by the card that draws it and the box whose keys move it, kept beside the drafts
// so a reload, a switch of session or another window's reload finds it where it was.

import { getAllWebviewWindows, getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { drafts, type DraftStorage } from "./drafts";
import type { CardState } from "./requestCard";

const PREFIX = "cm.draft.request.";

/** What storage keeps: `shownAt` and `sending` belong to this window's showing of the card. `at` expires it with the drafts;
 *  `sessionId` and `window` (the label of the window that drew it) find it once its request has ended unseen. */
type Stored = Omit<CardState, "shownAt" | "sending"> & { at: number; sessionId: string; window: string };

export interface RequestCards {
  get: (requestId: string) => CardState | undefined;
  set: (sessionId: string, state: CardState) => void;
  subscribe: (requestId: string, listener: () => void) => () => void;
  /** The request left Claude's list: its card goes and, unless its answer went out, its own answers go back in the box. */
  left: (sessionId: string, requestId: string, answered: boolean) => void;
  /** The session's snapshot settled with `live` up: every card kept for it that is not, by this window or one now closed,
   *  had its request end while no page held it (a restart, a reload the host died in, its window closed): it leaves unanswered. */
  sweep: (sessionId: string, live: ReadonlySet<string>) => void;
  /** This window's close was confirmed: its hosts, and every request it drew a card for, end with it. */
  closing: () => void;
}

export function createRequestCards(
  storage: DraftStorage | null,
  returnToBox: (sessionId: string, texts: string[]) => void,
  now: () => number = Date.now,
  window: () => string = () => "",
  openWindows: () => Promise<ReadonlySet<string>> = async () => new Set([window()]),
): RequestCards {
  const cache = new Map<string, CardState>();
  const listeners = new Map<string, Set<() => void>>();
  const notify = (requestId: string) => listeners.get(requestId)?.forEach((l) => l());

  const get = (requestId: string): CardState | undefined => {
    const hit = cache.get(requestId);
    if (hit) return hit;
    try {
      const raw = storage?.getItem(PREFIX + requestId);
      if (!raw) return undefined;
      const { at: _, sessionId: _s, window: _w, ...kept } = JSON.parse(raw) as Stored;
      // Not shown in this window yet: no input acts on it until the dock marks it shown.
      const s: CardState = { ...kept, shownAt: Infinity, sending: false };
      cache.set(requestId, s);
      return s;
    } catch {
      return undefined;
    }
  };

  /** Every stored card, with the session and window it was drawn for. */
  const stored = (): [requestId: string, s: Partial<Stored>][] => {
    const all: [string, Partial<Stored>][] = [];
    try {
      for (let i = 0; storage && i < storage.length; i++) {
        const key = storage.key(i);
        if (!key?.startsWith(PREFIX)) continue;
        const s = JSON.parse(storage.getItem(key) ?? "null") as Partial<Stored> | null;
        if (s) all.push([key.slice(PREFIX.length), s]);
      }
    } catch {
      // Unreadable storage holds nothing to sweep.
    }
    return all;
  };

  const left = (sessionId: string, requestId: string, answered: boolean) => {
    const s = get(requestId);
    if (!s) return;
    // An answer that went out carried the own answers of its earlier parts.
    if (!answered) returnToBox(sessionId, Object.values(s.typed));
    cache.delete(requestId);
    try {
      storage?.removeItem(PREFIX + requestId);
    } catch {
      // Expires with the drafts.
    }
    notify(requestId);
  };

  return {
    get,
    set: (sessionId, s) => {
      if (cache.get(s.requestId) === s) return;
      cache.set(s.requestId, s);
      const { shownAt: _a, sending: _b, ...kept } = s;
      try {
        storage?.setItem(PREFIX + s.requestId, JSON.stringify({ ...kept, at: now(), sessionId, window: window() } satisfies Stored));
      } catch {
        // A full or missing storage keeps the card for this window's lifetime.
      }
      notify(s.requestId);
    },
    subscribe: (requestId, listener) => {
      let set = listeners.get(requestId);
      if (!set) listeners.set(requestId, (set = new Set()));
      set.add(listener);
      return () => {
        set.delete(listener);
      };
    },
    left,
    sweep: (sessionId, live) => {
      const here = window();
      const ended = stored().filter(([id, s]) => s.sessionId === sessionId && !live.has(id));
      for (const [id] of ended.filter(([, s]) => s.window === here)) left(sessionId, id, false);
      const others = ended.filter(([, s]) => s.window !== here);
      if (!others.length) return;
      // An open window's card is that window's to keep; a closed window's host went with it.
      void openWindows().then(
        (open) => others.forEach(([id, s]) => open.has(s.window ?? "") || left(sessionId, id, false)),
        () => {},
      );
    },
    closing: () => {
      const here = window();
      for (const [id, s] of stored()) if (s.window === here && s.sessionId) left(s.sessionId, id, false);
    },
  };
}

export const requestCards: RequestCards = createRequestCards(
  typeof localStorage === "undefined" ? null : localStorage,
  // A part's own answer put back in the box when the card came back to it is there already.
  (sessionId, texts) => drafts.returnToBox(sessionId, texts.filter((t) => !drafts.text(sessionId).includes(t))),
  Date.now,
  () => getCurrentWebviewWindow().label,
  () => getAllWebviewWindows().then((ws) => new Set(ws.map((w) => w.label))),
);
