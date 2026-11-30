import type { SessionMeta } from "./sessionMeta";

/** The store as the backend returned or broadcast it: every write raises `rev`. */
export interface Stored {
  rev: number;
  meta: SessionMeta;
}

/** One window's view of the shared store. Its own edits show at once and stay shown while any of its saves is
 *  unanswered; then it shows the newest revision it has seen, which holds those edits and every other window's.
 *  Replies and broadcasts may arrive in any order, so only `rev` says which is newer. */
export function createMetaSync(show: (meta: SessionMeta) => void) {
  let inFlight = 0;
  let latest: Stored | null = null;
  let shown: Stored | null = null;

  const seen = (stored: Stored | null) => {
    if (stored && (!latest || stored.rev > latest.rev)) latest = stored;
    if (inFlight === 0 && latest && latest !== shown) {
      shown = latest;
      show(latest.meta);
    }
  };

  return {
    /** A save of this window's own edit started. */
    sending: () => void inFlight++,
    /** A save was answered: with what is stored, or `null` when it failed. */
    answered: (stored: Stored | null) => {
      inFlight--;
      // Once settled the window shows the store again, even at a revision it already showed: an edit whose save
      // failed, or that the store already held, left the window's optimistic copy apart from it.
      if (inFlight === 0) shown = null;
      seen(stored);
    },
    /** The initial load, or a broadcast of any window's save. */
    heard: (stored: Stored) => seen(stored),
  };
}
