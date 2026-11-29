import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode, type SetStateAction } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import ComposerDock from "../components/ComposerDock";
import KeysList from "../components/KeysList";
import { isRunning, type ComposerBlocked, type Refusal } from "../components/Composer";
import { liveView } from "../lib/chat";
import { useCommandList } from "../lib/commandList";
import { listed } from "../lib/slash";
import type { LiveTurnInput } from "../lib/liveTurn";
import { CONTROL, isControl, paneKey, type KeyLike, type KeyTarget, type PaneAction } from "../lib/chatKeys";
import { overlayOpen } from "../lib/escStack";
import { sessionPrompts } from "../lib/composerHistory";
import { dockInfo } from "../lib/dock";
import { closeMenu, openKind } from "../lib/dockMenu";
import { modelCommands, modelStore, useModel } from "../lib/modelStore";
import type { RenderedTurn, SessionStats } from "../types";
import type { LiveActivity } from "./useActivity";
import { useChat, type ChatTarget } from "./useChat";
import { useQueue } from "./useQueue";

/** Every event uuid the turns cover: what the live area must stop drawing. */
export function shownUuids(turns: RenderedTurn[]): Set<string> {
  const shown = new Set<string>();
  for (const t of turns) {
    if ("uuids" in t) for (const u of t.uuids) shown.add(u);
    if ("uuid" in t) shown.add(t.uuid);
    if (t.type === "user" && t.sent_as) shown.add(t.sent_as);
    if (t.type === "user") for (const u of t.merged_uuids ?? []) shown.add(u);
  }
  return shown;
}

const FIELD = "input, textarea, select, [contenteditable]";

function keyTarget(t: EventTarget | null): KeyTarget {
  if (!(t instanceof Element) || t === document.body || t === document.documentElement) return "body";
  if (t.matches("textarea[data-chat-input]")) return "composer";
  if (t.closest("[data-chat-dock]") && !t.matches(FIELD)) return "dock";
  if (t.closest(".chat-scroller") && !t.matches(FIELD)) return "transcript";
  return "other";
}

/** Whether a card just shown may take the keyboard to the box: only from the transcript's content or from nothing, never
 *  from a field, a button anywhere, or an overlay. */
export function mayFocusBox(active: Element | null, overlayOpen: boolean): boolean {
  if (overlayOpen) return false;
  if (!active || active === document.body || active === document.documentElement) return true;
  if (active.matches(FIELD) || active.matches(CONTROL)) return false;
  return !!active.closest(".chat-scroller");
}

const keyLike = (e: KeyboardEvent): KeyLike => ({
  key: e.key,
  code: e.code,
  metaKey: e.metaKey,
  ctrlKey: e.ctrlKey,
  altKey: e.altKey,
  shiftKey: e.shiftKey,
  isComposing: e.isComposing,
  keyCode: e.keyCode,
  defaultPrevented: e.defaultPrevented,
  repeat: e.repeat,
});

const THINKING = "These models always think: lower the effort instead (⌥P).";
const FAST = "Fast mode works only in the Terminal tab.";

/** The open session's chat: the stream the transcript folds onto its turns (`stream`, `running`), what to draw under
 *  its scroller (`footer`), and the props of the pane's root (`pane`), whose keys `lib/chatKeys.ts` names. */
export function useChatDock({
  target,
  turns,
  terminalLive,
  row,
  onShowTerminal,
  onTakeOver,
  stats = null,
  active,
}: {
  target: ChatTarget | null;
  turns: RenderedTurn[];
  /** This window's Terminal tab runs the session's claude. */
  terminalLive: boolean;
  row: LiveActivity | undefined;
  onShowTerminal: () => void;
  onTakeOver: (sessionId: string) => void;
  stats?: SessionStats | null;
  /** The Manager view of this session is what the window shows: the pane's keys work only then. */
  active: boolean;
}): {
  stream: LiveTurnInput | undefined;
  running: boolean;
  footer: ReactNode;
  started: boolean;
  /** The calls Claude waits on the user for: the transcript leaves them to their cards until they have a result. */
  waiting: ReadonlySet<string>;
  pane: { ref: (el: HTMLDivElement | null) => void; onKeyDown: (e: ReactKeyboardEvent<HTMLDivElement>) => void };
} {
  const [here] = useState(() => getCurrentWebviewWindow().label);
  const turnsRef = useRef(turns);
  turnsRef.current = turns;
  const chat = useChat(target);
  const shown = useMemo(() => shownUuids(turns), [turns]);
  const sessionId = target?.sessionId ?? null;
  const cwd = target?.cwd ?? stats?.cwd ?? null;
  const commands = useCommandList(sessionId, cwd);
  const view = useMemo(() => liveView(chat.state, shown), [chat.state, shown]);
  const stream = useMemo<LiveTurnInput>(() => ({ ...view, isCommand: (text) => listed(text, commands) }), [view, commands]);
  const { settle } = chat;
  useEffect(() => settle(shown), [settle, shown]);
  const info = useMemo(() => dockInfo(stats), [stats]);
  // The notice slot's one refusal entry, per session: the dock's lines and those the pane's keys and the model menu set.
  const [refusals, setRefusals] = useState<Record<string, Refusal | null>>({});
  const refusal = sessionId ? (refusals[sessionId] ?? null) : null;
  const setRefusal = useCallback(
    (next: SetStateAction<Refusal | null>) => {
      if (!sessionId) return;
      setRefusals((all) => {
        const prev = all[sessionId] ?? null;
        const value = typeof next === "function" ? next(prev) : next;
        return value === prev ? all : { ...all, [sessionId]: value };
      });
    },
    [sessionId],
  );
  useEffect(() => modelStore.onNotice((id, text) => setRefusals((all) => ({ ...all, [id]: { text } }))), []);
  useEffect(() => (sessionId ? modelStore.follow(sessionId, () => modelCommands(turnsRef.current)) : undefined), [sessionId]);
  // Rule 2 with no host: a `/model` or `/effort` run in the Terminal tab becomes the pick the chip shows.
  const hostUp = chat.state.host === "live" || chat.state.host === "starting";
  const models = useModel(sessionId, cwd)?.models;
  useEffect(() => {
    if (sessionId && !hostUp && models) modelStore.take(sessionId);
  }, [sessionId, hostUp, turns, models]);
  // A prompt still queued or sending is `queue`'s to take back; recalling it would send it twice. A withdrawn one is
  // recalled where it left the queue.
  const { withdrawn } = useQueue(sessionId ?? "").tracker;
  const history = useMemo(
    () => sessionPrompts(turns, view.prompts.filter((p) => p.state === "started" || p.state === "done").map((p) => p.text), withdrawn),
    [turns, view.prompts, withdrawn],
  );
  const elsewhere = row?.hosted && row.owner && row.owner !== here ? row.owner : null;
  const [keysOpen, setKeysOpen] = useState(false);
  const closeKeys = useCallback(() => setKeysOpen(false), []);
  // The Terminal tab hides the pane before it takes the keyboard, so the list never sees it leave: it goes with the pane.
  useEffect(() => {
    if (!active) setKeysOpen(false);
  }, [active]);

  const blocked = useMemo<ComposerBlocked | null>(() => {
    if (!sessionId) return null;
    if (terminalLive) {
      return {
        message: "This session is running in the Terminal tab.",
        actions: [
          { label: "Go to Terminal", onClick: onShowTerminal, primary: true },
          { label: "Chat here instead", onClick: () => onTakeOver(sessionId) },
        ],
      };
    }
    if (elsewhere) {
      return {
        message: "This session is open in another window.",
        actions: [
          { label: "Switch to it", onClick: () => void invoke("focus_window", { label: elsewhere }).catch(() => {}), primary: true },
          { label: "Open here instead", onClick: () => onTakeOver(sessionId) },
        ],
      };
    }
    return null;
  }, [sessionId, terminalLive, elsewhere, onShowTerminal, onTakeOver]);

  const rootRef = useRef<HTMLDivElement | null>(null);
  const live = useRef({ chat, request: false, on: false, sessionId, setRefusal });
  live.current = { chat, request: chat.state.requests.length > 0, on: active && !!sessionId, sessionId, setRefusal };

  const perform = useCallback((action: PaneAction, e: { key: string; preventDefault: () => void }) => {
    const root = rootRef.current;
    switch (action) {
      case "stop":
        live.current.chat.interrupt();
        break;
      case "focus-composer":
        // The character lands in the box because focus moves before the browser acts on the key.
        root?.querySelector<HTMLTextAreaElement>("textarea[data-chat-input]")?.focus();
        // Enter only moves the keyboard: it must not land in the box as a new line.
        if (e.key === "Enter") e.preventDefault();
        return;
      case "page-up":
      case "page-down": {
        const s = root?.querySelector<HTMLElement>(".chat-scroller");
        if (!s) return;
        s.scrollBy({ top: (action === "page-up" ? -1 : 1) * s.clientHeight * 0.9 });
        break;
      }
      case "focus-request":
        root?.querySelector<HTMLElement>('[data-chat-slot="request"] [tabindex]')?.focus();
        break;
      case "keys-list":
        setKeysOpen(true);
        break;
      case "model-menu": {
        const id = live.current.sessionId;
        // The menu is driven from the box; a session hosted elsewhere has none.
        const box = root?.querySelector<HTMLTextAreaElement>("textarea[data-chat-input]");
        if (!id || !box) return;
        if (openKind() === "model") {
          modelStore.closeModelMenu();
          break;
        }
        box.focus();
        if (openKind() !== null) closeMenu();
        modelStore.openModelMenu(id, "model");
        break;
      }
      case "thinking":
        live.current.setRefusal({ text: THINKING });
        break;
      case "fast":
        live.current.setRefusal({ text: FAST });
        break;
      case "swallow":
        break;
    }
    e.preventDefault();
  }, []);

  const onKeyDown = useCallback(
    (e: ReactKeyboardEvent<HTMLDivElement>) => {
      const { chat: c, request, on } = live.current;
      if (!on) return;
      const action = paneKey(keyLike(e.nativeEvent), { target: keyTarget(e.target), running: isRunning(c), request, control: isControl(e.target) });
      if (action) perform(action, e);
    },
    [perform],
  );

  // What the pane's root never sees: a key with nothing focused, and ⌘. or ⌘/ from anywhere in the window.
  useEffect(() => {
    if (!active || !sessionId) return;
    const onKey = (e: KeyboardEvent) => {
      const root = rootRef.current;
      if (!root || (e.target instanceof Node && root.contains(e.target))) return;
      const t = keyTarget(e.target);
      const action = paneKey(keyLike(e), {
        target: t,
        running: isRunning(live.current.chat),
        request: live.current.request,
        control: isControl(e.target),
      });
      if (!action || (t !== "body" && action !== "stop" && action !== "keys-list")) return;
      if (t !== "body" && action === "stop" && !(e.metaKey && e.key === ".")) return;
      perform(action, e);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [active, sessionId, perform]);

  // The dock calls this after the commit that draws its card, which also left the call out of the transcript: a header
  // removed with the call has left focus on the body.
  const cardShown = useCallback((box: HTMLTextAreaElement | null) => {
    if (mayFocusBox(document.activeElement, overlayOpen())) box?.focus({ preventScroll: true });
  }, []);

  const waiting = useMemo(() => new Set(chat.state.requests.map((r) => r.toolUseId)), [chat.state.requests]);

  const ref = useCallback((el: HTMLDivElement | null) => {
    rootRef.current = el;
  }, []);

  if (!sessionId) return { stream: undefined, running: false, footer: null, started: false, waiting, pane: { ref, onKeyDown } };
  return {
    stream,
    running: chat.state.run !== "idle",
    // An exit before the file is found (a host that died at once) returns the start screen with the text back in the box.
    started: chat.state.host === "starting" || chat.state.host === "live" || chat.state.prompts.length > 0,
    waiting,
    footer: (
      <>
        <ComposerDock
          chat={chat}
          sessionId={sessionId}
          info={info}
          history={history}
          blocked={blocked}
          cwd={cwd}
          active={active}
          onCardShown={cardShown}
          onShowTerminal={onShowTerminal}
          refusal={refusal}
          onRefused={setRefusal}
        />
        {keysOpen && active && <KeysList onClose={closeKeys} />}
      </>
    ),
    pane: { ref, onKeyDown },
  };
}
