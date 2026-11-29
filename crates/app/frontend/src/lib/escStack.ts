import { useEffect, useRef } from "react";

// Esc closes the innermost open overlay and nothing else: one window capture listener calls the newest handler.
// Two overlays' own window listeners would run in the order they were added, the outer one first.

type Handler = (e: KeyboardEvent) => void;

export interface EscStack {
  /** Gives Esc to `handler` until the returned function is called. */
  push: (handler: Handler) => () => void;
  /** The window listener's body: true when an overlay took the key. */
  handle: (e: KeyboardEvent) => boolean;
  /** An overlay holds Esc. */
  open: () => boolean;
}

export function createEscStack(): EscStack {
  const stack: Handler[] = [];
  return {
    push: (handler) => {
      stack.push(handler);
      return () => {
        const i = stack.lastIndexOf(handler);
        if (i >= 0) stack.splice(i, 1);
      };
    },
    handle: (e) => {
      if (e.key !== "Escape" || e.defaultPrevented || stack.length === 0) return false;
      // An Esc that cancels an IME composition is the IME's.
      if (e.isComposing || e.keyCode === 229) return false;
      // A field that reverts itself on Esc (Settings' binary path) keeps the key; the overlay stays open.
      if ((e.target as Element | null)?.closest?.("[data-esc-local]")) return false;
      e.preventDefault();
      e.stopPropagation();
      stack[stack.length - 1](e);
      return true;
    },
    open: () => stack.length > 0,
  };
}

const stack = createEscStack();
let listening = false;

/** An overlay is open. */
export const overlayOpen = (): boolean => stack.open();

/** Gives Esc to `handler` while an overlay is open; call the result when it closes. */
export function onEscape(handler: Handler): () => void {
  if (!listening && typeof window !== "undefined") {
    window.addEventListener("keydown", (e) => void stack.handle(e), true);
    listening = true;
  }
  return stack.push(handler);
}

/** Gives Esc to `handler` while mounted and `active`. It registers once, so a parent re-render passing a new handler never
 *  moves this overlay above one opened inside it later. */
export function useEscape(handler: () => void, active = true): void {
  const ref = useRef(handler);
  useEffect(() => {
    ref.current = handler;
  });
  useEffect(() => (active ? onEscape(() => ref.current()) : undefined), [active]);
}
