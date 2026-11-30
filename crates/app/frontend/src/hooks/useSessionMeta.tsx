import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { subscribe } from "../lib/unlisten";
import { createMetaSync, type Stored } from "../lib/metaSync";
import {
  DEFAULT_META,
  setAliasIn,
  setNoteIn,
  setSessionTagsIn,
  upsertTagIn,
  removeTagIn,
  renameTagIn,
  setTagArchivedIn,
  toggleBookmarkIn,
  addSessionTagIn,
  reconcileMeta,
  migrateSessionIn,
  dropSessionIn,
  type SessionMeta,
} from "../lib/sessionMeta";

interface SessionMetaCtx {
  meta: SessionMeta;
  setAlias: (id: string, alias: string | null) => void;
  setNote: (id: string, note: string | null) => void;
  setSessionTags: (id: string, names: string[]) => void;
  /** Toggle a message bookmark (uuid = the turn's head uuid). */
  toggleBookmark: (id: string, uuid: string) => void;
  /** Atomic create-if-missing + add-to-session (one write; see addSessionTagIn). */
  addSessionTag: (id: string, name: string) => void;
  upsertTag: (name: string, color: string) => void;
  renameTag: (oldName: string, newName: string) => void;
  removeTag: (name: string) => void;
  /** Archive/unarchive a tag: it leaves the choosers but stays on sessions. */
  setTagArchived: (name: string, archived: boolean) => void;
  /** A pending agy tab bound to `newId`: its tags follow (see migrateSessionIn). */
  migrateSession: (oldId: string, newId: string) => void;
  dropSession: (id: string) => void;
}

const Ctx = createContext<SessionMetaCtx>({
  meta: DEFAULT_META,
  setAlias: () => {},
  setNote: () => {},
  setSessionTags: () => {},
  toggleBookmark: () => {},
  addSessionTag: () => {},
  upsertTag: () => {},
  renameTag: () => {},
  removeTag: () => {},
  setTagArchived: () => {},
  migrateSession: () => {},
  dropSession: () => {},
});

export function useSessionMeta() {
  return useContext(Ctx);
}

export function SessionMetaProvider({ children }: { children: ReactNode }) {
  const [meta, setMeta] = useState<SessionMeta>(DEFAULT_META);
  const metaRef = useRef(meta);
  metaRef.current = meta;
  const [sync] = useState(() =>
    createMetaSync((m) => {
      metaRef.current = m;
      setMeta(m);
    }),
  );

  // The backend writes only what changed from `base`, so a stale copy here never reverts another window's edit.
  const persist = useCallback(
    (base: SessionMeta, next: SessionMeta) => {
      sync.sending();
      invoke<Stored>("set_session_meta", { meta: next, base })
        .then(sync.answered)
        .catch(() => sync.answered(null));
    },
    [sync],
  );

  useEffect(() => {
    let alive = true;
    invoke<Stored>("get_session_meta")
      .then((stored) => {
        if (!alive) return;
        sync.heard(stored);
        // Self-heal legacy data: register any session tag missing from the
        // registry (else it never shows in the selector) and persist once.
        const base = metaRef.current;
        const healed = reconcileMeta(base);
        if (healed !== base) {
          metaRef.current = healed;
          setMeta(healed);
          persist(base, healed);
        }
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [sync, persist]);

  useEffect(() => {
    const un = subscribe<Stored>("session-meta-changed", (e) => sync.heard(e.payload));
    return () => {
      un.off();
    };
  }, [sync]);

  // Apply a pure mutation, set optimistically, persist (broadcasts to others).
  // metaRef is updated HERE (not just on render) so two apply() calls in the
  // same event handler chain correctly instead of the second clobbering the
  // first — the cause of the lost-registry-entry tag bug.
  const apply = useCallback((fn: (m: SessionMeta) => SessionMeta) => {
    const base = metaRef.current;
    const next = fn(base);
    metaRef.current = next;
    setMeta(next);
    persist(base, next);
  }, [persist]);

  const value: SessionMetaCtx = {
    meta,
    setAlias: (id, alias) => apply((m) => setAliasIn(m, id, alias)),
    setNote: (id, note) => apply((m) => setNoteIn(m, id, note)),
    setSessionTags: (id, names) => apply((m) => setSessionTagsIn(m, id, names)),
    toggleBookmark: (id, uuid) => apply((m) => toggleBookmarkIn(m, id, uuid)),
    addSessionTag: (id, name) => apply((m) => addSessionTagIn(m, id, name)),
    upsertTag: (name, color) => apply((m) => upsertTagIn(m, name, color)),
    renameTag: (oldName, newName) => apply((m) => renameTagIn(m, oldName, newName)),
    removeTag: (name) => apply((m) => removeTagIn(m, name)),
    setTagArchived: (name, archived) => apply((m) => setTagArchivedIn(m, name, archived)),
    migrateSession: (oldId, newId) => apply((m) => migrateSessionIn(m, oldId, newId)),
    dropSession: (id) => apply((m) => dropSessionIn(m, id)),
  };

  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}
