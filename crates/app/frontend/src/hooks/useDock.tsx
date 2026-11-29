import { createContext, useContext } from "react";
import type { DockInfo } from "../lib/dock";
import type { ChatHandle } from "./useChat";
import type { SendOptions } from "../lib/chatStore";

/** A submit's options: ⌃Enter's, and `anyway` for "Send anyway", which sends past the verdict. */
export interface SubmitOptions extends SendOptions {
  anyway?: boolean;
}

/** How a piece types into the box without owning the textarea. Every call is a no-op while the box is not drawn. */
export interface ComposerHandle {
  text: () => string;
  selection: () => { start: number; end: number };
  /** Replaces `start`..`end` with `text` through the browser's editing, so ⌘Z undoes it. */
  replace: (start: number, end: number, text: string) => void;
  /** Types `text` at the caret, over any selection. */
  insert: (text: string) => void;
  focus: () => void;
  /** What Enter does with the box's text: the verdict, the send, the box emptied. */
  submit: (opts?: SubmitOptions) => void;
}

/** What a slot's component receives: the open session, its chat, what the dock knows of it, and the box. */
export interface DockContextValue {
  sessionId: string;
  chat: ChatHandle;
  info: DockInfo;
  composer: ComposerHandle;
  /** Shows the Terminal tab, nothing more: its own screen offers to take the session over. */
  showTerminal: () => void;
}

export const DockContext = createContext<DockContextValue | null>(null);

export function useDock(): DockContextValue {
  const v = useContext(DockContext);
  if (!v) throw new Error("useDock is for components mounted in a dock slot");
  return v;
}

type Field = HTMLTextAreaElement;

/** Edits `ta` as typing would: React's onChange sees it and the edit joins the undo stack. */
export function typeInto(ta: Field, start: number, end: number, text: string): void {
  ta.focus();
  ta.setSelectionRange(start, end);
  const done = text ? document.execCommand("insertText", false, text) : document.execCommand("delete");
  if (done) return;
  ta.setRangeText(text, start, end, "end");
  ta.dispatchEvent(new Event("input", { bubbles: true }));
}

/** The handle over `field`; `submitter` is the drawn box's send, null while none is drawn. */
export function composerHandle(field: () => Field | null, submitter: () => ((opts?: SubmitOptions) => void) | null = () => null): ComposerHandle {
  return {
    text: () => field()?.value ?? "",
    selection: () => {
      const ta = field();
      return { start: ta?.selectionStart ?? 0, end: ta?.selectionEnd ?? 0 };
    },
    replace: (start, end, text) => {
      const ta = field();
      if (ta) typeInto(ta, start, end, text);
    },
    insert: (text) => {
      const ta = field();
      if (ta) typeInto(ta, ta.selectionStart, ta.selectionEnd, text);
    },
    focus: () => field()?.focus(),
    submit: (opts) => submitter()?.(opts),
  };
}
