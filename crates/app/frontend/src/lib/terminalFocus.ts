// Where focus goes when the Terminal tab is shown or its own open answers, so ⌘E then Enter reaches the right
// button and never one that costs anything.

import type { ChatState } from "./chat";
import type { Blocked } from "./terminalBlock";

export type TerminalFocus = "take-over" | "switch" | "restart" | "terminal";

export interface TerminalFocusView {
  blocked: Blocked | null;
  exited: boolean;
  /** This window's chat holds the session. */
  chatHere: boolean;
  /** That chat is idle (`chatIdle`): ending it loses nothing typed. */
  chatIdle: boolean;
}

export function terminalFocus(view: TerminalFocusView): TerminalFocus {
  const { blocked, exited, chatHere, chatIdle } = view;
  if (blocked?.kind === "busy") {
    if (chatHere) return chatIdle ? "take-over" : "terminal";
    return blocked.owner ? "switch" : "terminal";
  }
  return exited && !blocked ? "restart" : "terminal";
}

/** A waiting request reports `requires_action`, which the take-over's close guard does not ask about. */
export function chatIdle(state: Pick<ChatState, "run" | "prompts">): boolean {
  return state.run === "idle" && !state.prompts.some((p) => p.state === "sending" || p.state === "queued");
}
