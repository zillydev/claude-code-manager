// The chat pane's keys.

export interface KeyLike {
  key: string;
  code?: string;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  isComposing: boolean;
  keyCode: number;
  defaultPrevented?: boolean;
  /** A held key's auto-repeat. */
  repeat?: boolean;
}

/** A keydown that belongs to an IME composition. WebKit sends the committing Enter with
 *  `isComposing` false but `keyCode` 229. */
export function imeKey(e: Pick<KeyLike, "isComposing" | "keyCode">): boolean {
  return e.isComposing || e.keyCode === 229;
}

export type ComposerAction = "send" | "newline" | "backslash-newline" | "up" | "down";

/** What a keydown in the box does; null leaves it to the textarea, or to the pane once it bubbles. */
export function composerKey(e: KeyLike, beforeCaret: string): ComposerAction | null {
  if (imeKey(e)) return null;
  const plain = !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey;
  if (e.key === "Enter") {
    if (e.shiftKey || e.metaKey || e.ctrlKey) return null;
    if (e.altKey) return "newline";
    return beforeCaret.endsWith("\\") ? "backslash-newline" : "send";
  }
  if (e.ctrlKey && !e.metaKey && !e.altKey && e.key.toLowerCase() === "j") return "newline";
  if (plain && e.key === "ArrowUp") return "up";
  if (plain && e.key === "ArrowDown") return "down";
  return null;
}

/** Where a keydown came from, as far as the pane's keys care. `dock`: focus in the dock but not the box (a request card, a
 *  queued row, a notice's button). */
/** An element with an Enter (and Space) of its own. */
export const CONTROL = "button, a, [role=button], summary";
export const isControl = (t: EventTarget | null): boolean => t instanceof Element && t.matches(CONTROL);

export type KeyTarget = "composer" | "transcript" | "dock" | "body" | "other";

export type PaneAction =
  | "stop"
  | "focus-composer"
  | "page-up"
  | "page-down"
  | "focus-request"
  | "keys-list"
  | "model-menu"
  | "thinking"
  | "fast"
  /** Taken and does nothing: a held ⌥P, ⌥T or ⌥O is one action. */
  | "swallow";

/** `model`'s ⌥ keys, by `code` so the ⌥ layer's character (π) never decides. */
const OPTION_KEYS: Record<string, PaneAction> = { KeyP: "model-menu", KeyT: "thinking", KeyO: "fast" };

export interface PaneContext {
  target: KeyTarget;
  /** Claude is starting or working on a turn. */
  running: boolean;
  /** A question or permission card is up. */
  request: boolean;
  /** The target is a control with an Enter of its own: a button, a link, a `summary`. */
  control: boolean;
}

export function paneKey(e: KeyLike, ctx: PaneContext): PaneAction | null {
  if (e.defaultPrevented || imeKey(e)) return null;
  const { target, running } = ctx;
  if (e.key === "Escape" && !e.metaKey && !e.ctrlKey && !e.altKey) return running ? "stop" : null;
  if (e.metaKey && !e.ctrlKey && e.key === ".") return running ? "stop" : null;
  if (e.ctrlKey && !e.metaKey && !e.altKey && e.key.toLowerCase() === "c") {
    return running && (target === "composer" || target === "transcript" || target === "dock") ? "stop" : null;
  }
  if (e.metaKey && !e.ctrlKey && e.key === "/") return "keys-list";
  const option = e.code ? OPTION_KEYS[e.code] : undefined;
  if (option && e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey && target !== "other") return e.repeat ? "swallow" : option;
  if (target === "composer") {
    if (e.key === "PageUp" && !e.metaKey && !e.ctrlKey) return "page-up";
    if (e.key === "PageDown" && !e.metaKey && !e.ctrlKey) return "page-down";
    if (e.key === "Tab" && e.shiftKey && ctx.request) return "focus-request";
    return null;
  }
  // With a card up, Enter from the transcript's content or from nothing goes to the box, where the card's keys are.
  const plainEnter = e.key === "Enter" && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey;
  if (plainEnter && ctx.request && (target === "body" || (target === "transcript" && !ctx.control))) return "focus-composer";
  // Space pages the transcript; a key with ⌘ or ⌃ is a shortcut, not a character.
  const printable = e.key.length === 1 && e.key !== " " && !e.metaKey && !e.ctrlKey;
  if (printable && (target === "transcript" || target === "body")) return "focus-composer";
  return null;
}

/** The rows of the ⌘/ list: every pane key that works today. */
export const PANE_KEYS: { keys: string; does: string }[] = [
  { keys: "Enter", does: "Send, or queue while Claude works" },
  { keys: "Shift+Enter, ⌥Enter, ⌃J", does: "A new line" },
  { keys: "\\ then Enter", does: "A new line, in place of the \\" },
  { keys: "↑ / ↓ in an empty box", does: "Take back queued messages, else step through your earlier messages" },
  { keys: "⌃Enter", does: "Send now: stop the reply and send what is queued" },
  { keys: "Esc, ⌘.", does: "Stop the reply; the box keeps its text" },
  { keys: "⌃C", does: "Stop the reply, from the box, the transcript, a card or a queued message" },
  { keys: "PageUp / PageDown", does: "Scroll the transcript from the box" },
  { keys: "↑ / ↓, Enter with a card up", does: "Choose an answer" },
  { keys: "A number on the card (Shift+Tab)", does: "Choose that option at once" },
  { keys: "Enter with a permission up", does: "Take the highlighted choice: Allow, or Deny on a card Claude marks to start there" },
  { keys: "Text, then Enter with a card up", does: "Answer in your own words, or deny and say what to do instead" },
  { keys: "Shift+Tab with a card up", does: "Choose on Claude's question, keeping what's in the box" },
  { keys: "Shift+Tab with messages queued", does: "Go to the queued messages; Enter edits one, Backspace withdraws it" },
  { keys: "/ at the start", does: "Open the command menu; Enter runs a command, Tab completes it" },
  { keys: "⌥P", does: "Choose the model and effort" },
  { keys: "⌥T, ⌥O", does: "Thinking and fast mode, as far as chat allows" },
  { keys: "Any letter", does: "Types into the box from the transcript" },
  { keys: "⌘↑ / ⌘↓, Space", does: "The transcript's top, bottom, next page" },
  { keys: "⌘F", does: "Find in this session" },
  { keys: "⌘/", does: "This list" },
];
