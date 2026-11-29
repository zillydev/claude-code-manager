import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode, type RefObject } from "react";
import { ArrowUp, CornerDownLeft, Paperclip, Square } from "lucide-react";
import Button from "./atoms/Button";
import Notice from "./atoms/Notice";
import { measureCaret, measureSelection, revealCaret, type Band } from "../lib/caret";
import { verdict, type Action, type CommandList } from "../lib/slash";
import { composerKey } from "../lib/chatKeys";
import { recallStep, type Recall } from "../lib/composerHistory";
import { compactNum, type DockInfo } from "../lib/dock";
import { modelCommand } from "../lib/model";
import { openModelMenu } from "../lib/modelStore";
import { drafts, type Drafts } from "../lib/drafts";
import { typeInto, type SubmitOptions } from "../hooks/useDock";
import { useConfig } from "../hooks/useConfig";
import type { ChatHandle } from "../hooks/useChat";

export interface ComposerBlocked {
  message: string;
  actions: { label: string; onClick: () => void; primary?: boolean }[];
}

/** While Claude is working, or its host is still coming up, Stop is on offer. */
export function isRunning(chat: ChatHandle): boolean {
  return chat.state.run !== "idle" || chat.state.host === "starting";
}

export type ButtonRole = "send" | "queue" | "stop" | "answer";

/** The one button's role (foundations, "The button"). While Claude waits on a request, `answering` says whether Enter
 *  would send an answer. */
export function buttonRole(running: boolean, hasText: boolean, answering?: { ready: boolean } | null): ButtonRole {
  if (answering) return answering.ready ? "answer" : "stop";
  return running ? (hasText ? "queue" : "stop") : "send";
}

/** A line under the box: what was refused or went wrong, with the backend's words, if any, as its tooltip, and its
 *  ways on, a button each. */
export interface Refusal {
  text: string;
  title?: string;
  actions?: Action[];
}

/** The button and the box while Claude waits on a question or permission (`requests`). */
export interface Answering {
  label: string;
  placeholder: string;
  ready: boolean;
  /** Steps the card as Enter does; `at` is the click's `timeStamp`. */
  submit: (text: string, at: number) => void;
}

/** Sends `text` unless it is blank or the verdict on it against `list` refuses it (unless `anyway`), emptying the box;
 *  returns the refusal, if any. */
export function submit(
  chat: ChatHandle,
  key: string,
  text: string,
  store: Drafts = drafts,
  opts?: SubmitOptions,
  list: CommandList | null = null,
): Refusal | null {
  const t = text.trim();
  if (!t) return null;
  const { anyway, ...send } = opts ?? {};
  if (!anyway) {
    const v = verdict(t, list);
    if (v.kind === "refuse") return { text: v.text, actions: v.actions };
  }
  chat.send(t, anyway === undefined ? opts : send);
  store.set(key, "");
  return null;
}

/** The composer card: what is typed, the toolbar under it, and the one button. */
export default function Composer({
  chat,
  sessionId,
  draftKey = sessionId,
  info,
  history,
  blocked,
  taRef,
  onRefused,
  answering = null,
  attachments,
  menu,
  ghost = null,
  commands = null,
  onEdit,
  submitRef,
  chip,
}: {
  chat: ChatHandle;
  sessionId: string;
  /** The box's key in the draft store; a new session's start screen shares its session's. */
  draftKey?: string;
  info: DockInfo;
  /** This session's prompts, oldest first, for ↑. */
  history: readonly string[];
  blocked?: ComposerBlocked | null;
  taRef: RefObject<HTMLTextAreaElement | null>;
  onRefused: (why: Refusal | null) => void;
  answering?: Answering | null;
  attachments?: ReactNode;
  menu?: ReactNode;
  /** The command's argument hint, drawn dim after the text while the caret is at its end. */
  ghost?: string | null;
  /** The session's command list, which the verdict reads. */
  commands?: CommandList | null;
  /** An edit made in the box (typing, a paste, a delete), not a text set from outside: the text and where the caret is. */
  onEdit?: (text: string, caret: number) => void;
  /** Set to this box's send while it is drawn: the dock's `ComposerHandle.submit`. */
  submitRef?: RefObject<((opts?: SubmitOptions) => void) | null>;
  /** `model`'s chip, first in the toolbar. */
  chip?: ReactNode;
}) {
  const text = useSyncExternalStore(
    (l) => drafts.subscribe(draftKey, l),
    () => drafts.text(draftKey),
    () => drafts.text(draftKey),
  );
  const [recall, setRecall] = useState<{ key: string; at: Recall } | null>(null);
  const caretToEnd = useRef(false);
  const running = isRunning(chat);
  const hasText = !!text.trim();

  // The box's caret or its selection, drawn by the composer (lib/caret.ts). `n` remounts the caret on every move, which
  // restarts its blink: solid while typing, as a native caret is.
  const [caret, setCaret] = useState<{ left: number; top: number; height: number; n: number; end: boolean } | null>(null);
  const [bands, setBands] = useState<Band[]>([]);
  const placeCaret = useCallback(() => {
    const ta = taRef.current;
    const focused = !!ta && document.activeElement === ta;
    const collapsed = !!ta && ta.selectionStart === ta.selectionEnd;
    const r = focused && collapsed ? measureCaret(ta) : null;
    setCaret((c) => (r && ta ? { ...r, n: (c?.n ?? 0) + 1, end: ta.selectionEnd === ta.value.length } : null));
    setBands(focused && !collapsed ? measureSelection(ta) : []);
  }, [taRef]);

  // The box's height is measured in px, so a change of its width (set by the observer below, outside the layout pass that
  // writes the height) or of the root font size, density or font measures it again.
  const { fontSize, density, uiFont } = useConfig().config.typography;
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const ta = taRef.current;
    if (!ta) return;
    ta.style.height = "auto";
    // border-box: scrollHeight leaves out the borders, which the height must include.
    const height = ta.scrollHeight + ta.offsetHeight - ta.clientHeight;
    ta.style.height = `${height}px`;
    // Squeezed by the dock (a tall card), the box keeps three lines, or all it holds when that is less: a floor set on
    // the textarea, its wrapper and the card, since a flex item's own minimum is its full content.
    const wrap = ta.parentElement;
    const card = wrap?.parentElement;
    const floored = [ta, wrap, card].filter((e): e is HTMLElement => !!e);
    for (const e of floored) e.style.minHeight = "";
    const floor = Math.min(height, 3 * parseFloat(getComputedStyle(ta).lineHeight));
    if (wrap && card) {
      const wrapFloor = floor + parseFloat(getComputedStyle(wrap).paddingTop);
      card.style.minHeight = `${card.offsetHeight - wrap.offsetHeight + wrapFloor}px`;
      wrap.style.minHeight = `${wrapFloor}px`;
    }
    ta.style.minHeight = `${floor}px`;
    if (caretToEnd.current) {
      caretToEnd.current = false;
      ta.setSelectionRange(ta.value.length, ta.value.length);
    }
    placeCaret();
    // The card's element outlives the box: the hosted-elsewhere notice draws in it with no floor.
    return () => {
      for (const e of floored) e.style.minHeight = "";
    };
  }, [text, blocked, taRef, placeCaret, width, fontSize, density, uiFont]);

  useEffect(() => {
    const ta = taRef.current;
    if (!ta) return;
    const ro = new ResizeObserver(() => {
      setWidth(ta.clientWidth);
      if (document.activeElement === ta) revealCaret(ta);
      placeCaret();
    });
    ro.observe(ta);
    for (const ev of ["scroll", "focus", "blur"]) ta.addEventListener(ev, placeCaret);
    document.addEventListener("selectionchange", placeCaret);
    return () => {
      ro.disconnect();
      for (const ev of ["scroll", "focus", "blur"]) ta.removeEventListener(ev, placeCaret);
      document.removeEventListener("selectionchange", placeCaret);
    };
  }, [taRef, placeCaret, blocked]);

  // The caret and focus outlive this element: the start screen hands over to the transcript, a session switch comes back.
  // A box the user left (a sidebar click takes focus first) gets its caret at the end, so typing adds to the draft.
  useLayoutEffect(() => {
    const ta = taRef.current;
    if (!ta) return;
    const c = drafts.takeCaret(draftKey);
    if (c?.focused) {
      ta.focus();
      ta.setSelectionRange(Math.min(c.start, ta.value.length), Math.min(c.end, ta.value.length));
    } else {
      ta.setSelectionRange(ta.value.length, ta.value.length);
    }
    return () => {
      drafts.rememberCaret(draftKey, { start: ta.selectionStart, end: ta.selectionEnd, focused: document.activeElement === ta });
    };
  }, [draftKey, blocked, taRef]);

  useEffect(() => onRefused(null), [draftKey, onRefused]);

  const edit = (v: string, caret: number) => {
    drafts.set(draftKey, v);
    onRefused(null);
    onEdit?.(v, caret);
  };

  const send = (opts?: SubmitOptions) => {
    // Read at the call: a key the dock handles comes before this render sees the latest text.
    const typed = drafts.text(draftKey);
    // `/model` or `/effort` sent bare opens the menu, ahead of the verdict, and sends nothing.
    const open = modelCommand(typed);
    if (open) {
      drafts.set(draftKey, "");
      openModelMenu(sessionId, open.open);
      return;
    }
    const why = submit(chat, draftKey, typed, drafts, opts, commands);
    if (why) return onRefused(why);
    setRecall(null);
  };
  useLayoutEffect(() => {
    if (!submitRef) return;
    submitRef.current = blocked ? null : send;
    return () => {
      submitRef.current = null;
    };
  });

  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    const ta = e.currentTarget;
    const act = composerKey(
      {
        key: e.key,
        metaKey: e.metaKey,
        ctrlKey: e.ctrlKey,
        altKey: e.altKey,
        shiftKey: e.shiftKey,
        isComposing: e.nativeEvent.isComposing,
        keyCode: e.keyCode,
      },
      ta.value.slice(0, ta.selectionStart),
    );
    if (act === "send") {
      e.preventDefault();
      send();
    } else if (act === "newline") {
      e.preventDefault();
      typeInto(ta, ta.selectionStart, ta.selectionEnd, "\n");
    } else if (act === "backslash-newline") {
      e.preventDefault();
      typeInto(ta, ta.selectionStart - 1, ta.selectionEnd, "\n");
    } else if (act === "up" || act === "down") {
      const step = recallStep(act, ta, history, recall?.key === draftKey ? recall.at : null);
      if (!step) return;
      e.preventDefault();
      caretToEnd.current = true;
      drafts.set(draftKey, step.text);
      setRecall(step.recall ? { key: draftKey, at: step.recall } : null);
    }
  };

  // The role is read at pointer-down: a press that began on Stop stops, even if a keystroke made it Queue meanwhile.
  const role = buttonRole(running, hasText, answering);
  const downRole = useRef<ButtonRole | null>(null);
  const act = (e: React.MouseEvent) => {
    const r = downRole.current ?? role;
    downRole.current = null;
    if (r === "stop") chat.interrupt();
    else if (r === "answer" && answering) answering.submit(text, e.timeStamp);
    else if (r !== "answer") send();
  };
  const common = {
    onPointerDown: () => (downRole.current = role),
    onClick: act,
    "data-chat-role": role,
    ...(role === "stop" ? { "data-chat-stop": "" } : { "data-chat-send": "" }),
  };
  const button =
    role === "stop" ? (
      <Button kind="primary" round title="Stop" keyHint="Esc" className="!bg-[var(--color-text)] !text-[var(--color-bg)]" {...common}>
        <Square size={10} fill="currentColor" />
      </Button>
    ) : role === "answer" ? (
      <Button kind="primary" title={`${answering?.label} (Enter)`} className="h-7 rounded-full px-2.5" {...common}>
        {answering?.label} <CornerDownLeft size={12} />
      </Button>
    ) : role === "queue" ? (
      <Button kind="primary" title="Queue (Enter)" className="h-7 rounded-full px-2.5" {...common}>
        Queue <CornerDownLeft size={12} />
      </Button>
    ) : (
      <Button kind="primary" round disabled={!hasText} title="Send" keyHint="Enter" {...common}>
        <ArrowUp size={15} strokeWidth={2.25} />
      </Button>
    );

  if (blocked) {
    return (
      <div data-chat-composer className="rounded-xl border border-[var(--color-border)] bg-[var(--color-surface)] px-3 py-2.5">
        <Notice data-chat-blocked actions={blocked.actions}>
          {blocked.message}
        </Notice>
      </div>
    );
  }

  return (
    <div
      data-chat-composer
      className="relative flex min-h-0 flex-col rounded-xl border border-[var(--color-border)] bg-[var(--color-surface)] focus-within:border-[var(--color-text-dim)]"
    >
      <div data-chat-slot="menu" className="absolute inset-x-0 bottom-full z-[var(--z-dock-menu)] mb-1 max-w-[32rem]">
        {menu}
      </div>
      <div data-chat-slot="attachments" className="px-3 pt-2">
        {attachments}
      </div>
      <div className="relative flex min-h-0 flex-col px-3 pt-2">
        {bands.map((b, i) => (
          <span
            key={i}
            data-chat-selection
            aria-hidden
            className="pointer-events-none absolute bg-[color-mix(in_srgb,var(--color-accent)_35%,transparent)]"
            style={{ left: b.left, top: b.top, width: b.width, height: b.height }}
          />
        ))}
        {caret && ghost && caret.end && (
          <span
            data-chat-ghost
            aria-hidden
            className="pointer-events-none absolute overflow-hidden whitespace-nowrap text-sm text-[var(--color-text-dim)]"
            style={{ left: caret.left + 2, top: caret.top, height: caret.height, lineHeight: `${caret.height}px`, right: 12 }}
          >
            {ghost}
          </span>
        )}
        {caret && (
          <span
            key={caret.n}
            data-chat-caret
            aria-hidden
            className="chat-caret pointer-events-none absolute w-[2px] rounded-full bg-[var(--color-text)]"
            style={{ left: caret.left, top: caret.top, height: caret.height }}
          />
        )}
        <textarea
          ref={taRef}
          data-chat-input
          rows={1}
          value={text}
          placeholder={answering?.placeholder ?? (running ? "Message Claude — it will be queued…" : "Message Claude…")}
          onChange={(e) => edit(e.target.value, e.target.selectionStart)}
          onKeyDown={onKeyDown}
          className="block w-full min-w-0 shrink resize-none overflow-y-auto bg-transparent text-sm leading-6 text-[var(--color-text)] caret-transparent selection:bg-transparent relative outline-none placeholder:text-[var(--color-text-dim)] max-h-[min(15.5rem,40cqh)] wrap-anywhere"
        />
      </div>
      <div className="flex items-center gap-1 px-2 pb-2 pt-1">
        <span data-chat-slot="toolbar-left" className="flex min-w-0 items-center gap-1">
          {chip}
          <Button kind="ghost" disabled title="Attaching files comes later; paste and drop work in the Terminal tab">
            <Paperclip size={13} />
          </Button>
        </span>
        <span data-chat-slot="toolbar-right" className="ml-auto flex items-center gap-3">
          {info.contextTokens !== null && (
            <span className="text-xs text-[var(--color-text-dim)]" title="Tokens of context this session uses" data-chat-context>
              {compactNum(info.contextTokens)}
              <span className="@max-[30rem]:hidden"> context</span>
            </span>
          )}
          {button}
        </span>
      </div>
    </div>
  );
}
