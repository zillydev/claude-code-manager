import { useEffect, useSyncExternalStore } from "react";
import { control, type ChatInfo, type InfoReply } from "./control";
import { list, type CommandList } from "./slash";

// Each session's command list for the `/` menu and the verdict: `chat_info`'s cached or live answer, then every
// `chat-info` event for the session.

export interface CommandListDeps {
  info: (sessionId: string, cwd: string) => Promise<InfoReply | null>;
  onInfo: (listener: (sessionId: string, info: ChatInfo) => void) => () => void;
}

export function createCommandLists(deps: CommandListDeps) {
  const lists = new Map<string, CommandList | null>();
  /** Sessions whose list came from a host's event: an answer from the cache landing later is older. */
  const live = new Set<string>();
  const asked = new Set<string>();
  const listeners = new Map<string, Set<() => void>>();
  let off: (() => void) | null = null;

  const set = (sessionId: string, l: CommandList | null) => {
    lists.set(sessionId, l);
    for (const f of listeners.get(sessionId) ?? []) f();
  };
  const listen = () => {
    off ??= deps.onInfo((sessionId, info) => {
      live.add(sessionId);
      set(sessionId, list({ info, live: true, at: 0, folderFrom: null }));
    });
  };

  return {
    /** Asks once per session for the list `chat_info` has for its folder. */
    need(sessionId: string, cwd: string | null): void {
      listen();
      if (!cwd || asked.has(sessionId)) return;
      asked.add(sessionId);
      deps.info(sessionId, cwd).then(
        (reply) => {
          if (!live.has(sessionId)) set(sessionId, list(reply));
        },
        () => asked.delete(sessionId),
      );
    },
    get: (sessionId: string): CommandList | null => lists.get(sessionId) ?? null,
    subscribe(sessionId: string, listener: () => void): () => void {
      const ls = listeners.get(sessionId) ?? new Set();
      listeners.set(sessionId, ls);
      ls.add(listener);
      return () => ls.delete(listener);
    },
    stop(): void {
      off?.();
      off = null;
    },
  };
}

export const commandLists = createCommandLists({ info: control.info, onInfo: control.onInfo });

const none = () => () => {};

/** The session's command list, null while none is known; asks for it once the folder is known. */
export function useCommandList(sessionId: string | null, cwd: string | null): CommandList | null {
  useEffect(() => {
    if (sessionId) commandLists.need(sessionId, cwd);
  }, [sessionId, cwd]);
  const read = () => (sessionId ? commandLists.get(sessionId) : null);
  return useSyncExternalStore(sessionId ? (l) => commandLists.subscribe(sessionId, l) : none, read, read);
}
