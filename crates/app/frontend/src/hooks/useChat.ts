import { useCallback, useEffect, useMemo, useRef, useSyncExternalStore } from "react";
import { initialChat, type ChatState } from "../lib/chat";
import { chatStore, type SendOptions } from "../lib/chatStore";
import { modelStore } from "../lib/modelStore";

export interface ChatTarget {
  sessionId: string;
  filePath: string;
  /** Set for a session created here that has no file yet. */
  cwd?: string;
}

export interface ChatHandle {
  state: ChatState;
  /** Queue `text` as a prompt, starting the host on the session's pick if it has none. */
  send: (text: string, opts?: Omit<SendOptions, "start">) => void;
  interrupt: () => void;
  /** Answer the pending question (question text to chosen label(s)), or allow the permission; true once Claude has it,
   *  otherwise why not. */
  answer: (answers: Record<string, string>) => Promise<true | string>;
  /** Decline the pending question, or deny the permission with `reason`, what the user said to do instead. */
  dismiss: (reason?: string | null) => Promise<true | string>;
  /** Tell the store the transcript now shows `shown`, so it drops what was handed over. */
  settle: (shown: ReadonlySet<string>) => void;
}

const noop = (): void => {};
const notWaiting = async (): Promise<string> => "claude is not waiting on request";
const noSubscribe = (): (() => void) => noop;
const initial = () => initialChat;

/** The chat host of one session, kept per session for the window's lifetime so switching away and back loses nothing. */
export function useChat(target: ChatTarget | null): ChatHandle {
  const sessionId = target?.sessionId ?? null;
  // The file path and cwd of a session can settle after its id; reading them at call time keeps the callbacks stable.
  const targetRef = useRef(target);
  useEffect(() => {
    targetRef.current = target;
  });

  const sub = useCallback(
    (listener: () => void) => (sessionId ? chatStore.subscribeTo(sessionId, listener) : noop),
    [sessionId],
  );
  const state = useSyncExternalStore(
    sessionId ? sub : noSubscribe,
    sessionId ? () => chatStore.getState(sessionId) : initial,
  );

  const actions = useMemo((): Omit<ChatHandle, "state"> => {
    if (!sessionId) return { send: noop, interrupt: noop, answer: notWaiting, dismiss: notWaiting, settle: noop };
    return {
      send: (text, opts) => {
        const t = targetRef.current;
        if (!t || t.sessionId !== sessionId) return;
        const start = modelStore.startFor(sessionId);
        void chatStore.send(t, text, { ...opts, start });
      },
      interrupt: () => {
        void chatStore.interrupt(sessionId);
      },
      answer: (answers) => chatStore.answer(sessionId, answers),
      dismiss: (reason) => chatStore.dismiss(sessionId, reason),
      settle: (shown) => chatStore.settle(sessionId, shown),
    };
  }, [sessionId]);

  return useMemo(() => ({ state, ...actions }), [state, actions]);
}
