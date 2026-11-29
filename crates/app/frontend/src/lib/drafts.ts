// What each session's box holds and has not sent, kept across sessions, reloads and restarts.

export interface DraftStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
  key(index: number): string | null;
  readonly length: number;
}

export interface Caret {
  start: number;
  end: number;
  focused: boolean;
}

const PREFIX = "cm.draft.";
const MAX_AGE_MS = 30 * 24 * 60 * 60 * 1000;

export interface Drafts {
  text: (key: string) => string;
  set: (key: string, text: string) => void;
  /** Puts `texts` back in the box, oldest first, before what it holds. */
  returnToBox: (key: string, texts: string[]) => void;
  /** Moves a draft into an empty box; a box with text keeps its own. */
  move: (from: string, to: string) => boolean;
  subscribe: (key: string, listener: () => void) => () => void;
  rememberCaret: (key: string, caret: Caret) => void;
  /** The caret a box left behind, once. */
  takeCaret: (key: string) => Caret | null;
  /** Another window wrote `storageKey`: read it again and redraw its box. */
  changedElsewhere: (storageKey: string) => void;
}

/** One storage key per draft, so two windows writing different sessions never overwrite each other. */
export function createDrafts(storage: DraftStorage | null, now: () => number = Date.now): Drafts {
  const cache = new Map<string, string>();
  const carets = new Map<string, Caret>();
  const listeners = new Map<string, Set<() => void>>();

  const read = (key: string): string => {
    const hit = cache.get(key);
    if (hit !== undefined) return hit;
    let text = "";
    try {
      const raw = storage?.getItem(PREFIX + key);
      if (raw) text = (JSON.parse(raw) as { text?: string }).text ?? "";
    } catch {
      text = "";
    }
    cache.set(key, text);
    return text;
  };

  const write = (key: string, text: string) => {
    if (read(key) === text) return;
    cache.set(key, text);
    try {
      if (text) storage?.setItem(PREFIX + key, JSON.stringify({ text, at: now() }));
      else storage?.removeItem(PREFIX + key);
    } catch {
      // A full or missing storage keeps the draft for this window's lifetime.
    }
    listeners.get(key)?.forEach((l) => l());
  };

  if (storage) {
    const stale: string[] = [];
    for (let i = 0; i < storage.length; i++) {
      const k = storage.key(i);
      if (!k?.startsWith(PREFIX)) continue;
      try {
        const { at } = JSON.parse(storage.getItem(k) ?? "{}") as { at?: number };
        if (typeof at !== "number" || now() - at > MAX_AGE_MS) stale.push(k);
      } catch {
        stale.push(k);
      }
    }
    for (const k of stale) storage.removeItem(k);
  }

  return {
    text: read,
    set: write,
    returnToBox: (key, texts) => {
      const back = texts.filter((t) => t.trim());
      if (!back.length) return;
      const box = read(key);
      write(key, [...back, ...(box.trim() ? [box] : [])].join("\n\n"));
    },
    move: (from, to) => {
      const text = read(from);
      if (!text || from === to || read(to).trim()) return false;
      write(to, text);
      write(from, "");
      return true;
    },
    subscribe: (key, listener) => {
      let set = listeners.get(key);
      if (!set) listeners.set(key, (set = new Set()));
      set.add(listener);
      return () => {
        set.delete(listener);
      };
    },
    rememberCaret: (key, caret) => {
      carets.set(key, caret);
    },
    takeCaret: (key) => {
      const c = carets.get(key) ?? null;
      carets.delete(key);
      return c;
    },
    changedElsewhere: (storageKey) => {
      if (!storageKey.startsWith(PREFIX)) return;
      const key = storageKey.slice(PREFIX.length);
      cache.delete(key);
      listeners.get(key)?.forEach((l) => l());
    },
  };
}

/** The key a new session's start screen parks a draft under when the user leaves it unsent. */
export const folderDraftKey = (cwd: string): string => `new:${cwd}`;

export const drafts: Drafts = createDrafts(typeof localStorage === "undefined" ? null : localStorage);
if (typeof window !== "undefined") window.addEventListener("storage", (e) => e.key && drafts.changedElsewhere(e.key));
