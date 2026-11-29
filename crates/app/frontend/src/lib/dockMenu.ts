import { useSyncExternalStore } from "react";
import type { KeyLike } from "./chatKeys";

// The dock's one open menu (the `/` menu, `model`'s, later `files`'), and the key handler of whichever is open.

export type MenuKind = "slash" | "model" | "files";
/** What a menu reads of a keydown in the box: a DOM `KeyboardEvent` is one, and so is the dock's `BoxKey`. */
export type MenuKeyEvent = KeyLike & { repeat: boolean };
/** True when the menu took the key. */
export type MenuKey = (e: MenuKeyEvent) => boolean;

export interface DockMenu {
  /** Opens `kind`, replacing any open menu. */
  openMenu: (kind: MenuKind, opts: { onKey: MenuKey }) => void;
  /** With a kind, closes only when that kind is open. `heldCode`, the `code` of the key whose handled keydown closed
   *  it, keeps that key's repeats from reaching the box once the menu is gone. */
  closeMenu: (kind?: MenuKind, opts?: { heldCode?: string }) => void;
  /** Read synchronously, so a later step of the same key event sees a close made before it. */
  openKind: () => MenuKind | null;
  /** Runs the open menu's `onKey`; with none open, true only for a repeat of the held key, which it swallows. */
  handleMenuKey: (e: MenuKeyEvent) => boolean;
  /** The dock's session; a different one closes the open menu. */
  menuSession: (sessionId: string | null) => void;
  subscribe: (listener: () => void) => () => void;
}

export function createDockMenu(): DockMenu {
  let open: { kind: MenuKind; onKey: MenuKey } | null = null;
  let session: string | null = null;
  let held: string | null = null;
  const listeners = new Set<() => void>();
  const set = (next: typeof open) => {
    if (open === next) return;
    open = next;
    for (const l of listeners) l();
  };
  return {
    openMenu: (kind, { onKey }) => {
      held = null;
      set({ kind, onKey });
    },
    closeMenu: (kind, opts) => {
      if (!open || (kind !== undefined && open.kind !== kind)) return;
      held = opts?.heldCode ?? null;
      set(null);
    },
    openKind: () => open?.kind ?? null,
    handleMenuKey: (e) => {
      if (open) return open.onKey(e);
      // One physical press is one action: the held key's repeats after its pick closed the menu do nothing.
      if (e.repeat && held !== null && e.code === held) return true;
      if (!e.repeat) held = null;
      return false;
    },
    menuSession: (sessionId) => {
      if (sessionId === session) return;
      session = sessionId;
      set(null);
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

const menu = createDockMenu();

export const { openMenu, closeMenu, openKind, handleMenuKey, menuSession } = menu;

export function useOpenMenu(): MenuKind | null {
  return useSyncExternalStore(menu.subscribe, menu.openKind, menu.openKind);
}
