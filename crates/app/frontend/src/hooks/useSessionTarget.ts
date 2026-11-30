import { useCallback, useEffect, useRef, useState, type Dispatch, type RefObject, type SetStateAction } from "react";
import { invoke } from "@tauri-apps/api/core";
import { subscribe } from "../lib/unlisten";
import { missingNotice, resolveLink } from "../lib/sessionLink";
import { tabOnOpen, type SessionTab } from "../lib/sessionTab";
import { providerOf } from "../lib/provider";
import { newSessionTab } from "../lib/chatOffer";
import { after } from "../lib/time";
import type { Provider, SessionSummary } from "../types";
import type { LiveActivity } from "./useActivity";
import type { useTranscript } from "./useSessions";

export const basename = (p: string) => p.replace(/\/+$/, "").split("/").pop() || p;

export type TerminalStatus = "live" | "exited" | "busy";

// The single open session, shared by BOTH tabs: Manager renders its transcript,
// Terminal runs its `claude` process. `cwd` set ⇒ a freshly-created session whose
// file doesn't exist until the first turn — the load effect polls for it.
export type SessionTarget = {
  sessionId: string;
  filePath: string;
  projectLabel: string;
  cwd?: string;
  provider: Provider;
  /** Message uuid to scroll the transcript to on open (e.g. a fork point). */
  /** Scroll request as an EVENT: `n` bumps on every jump, so clicking the
   *  same bookmark/result again re-scrolls even though the uuid is equal. */
  scrollToMessage?: { uuid: string; n: number; term?: string };
  /** Show the branch this message is on instead of the one the file ends
   *  with. Set only by "Show this branch"; opening any session clears it. */
  branchUuid?: string;
};

type Transcript = ReturnType<typeof useTranscript>;

/** Which session this window shows, every way of getting to one, loading its file, and marking it viewed. */
export function useSessionTarget({
  sessions,
  loading,
  refresh,
  open,
  close,
  activity,
  windowFocused,
  setLastViewed,
  activeTab,
  setActiveTab,
  terminalStatusRef,
  chatPaneEnabled,
}: {
  sessions: SessionSummary[];
  loading: boolean;
  refresh: () => void;
  open: Transcript["open"];
  close: Transcript["close"];
  activity: Map<string, LiveActivity>;
  windowFocused: boolean;
  setLastViewed: Dispatch<SetStateAction<Record<string, number>>>;
  activeTab: SessionTab;
  setActiveTab: Dispatch<SetStateAction<SessionTab>>;
  /** Read synchronously by openSession, which must stay identity-stable. */
  terminalStatusRef: RefObject<Record<string, TerminalStatus>>;
  chatPaneEnabled: boolean;
}) {
  const [target, setTarget] = useState<SessionTarget | null>(null);
  // The tab each session was last showing in this window, so switching back returns to it.
  const lastTab = useRef(new Map<string, SessionTab>());
  const targetId = target?.sessionId;
  useEffect(() => {
    if (targetId) lastTab.current.set(targetId, activeTab);
  }, [targetId, activeTab]);

  // Open an existing session (Manager + Terminal both follow `target`).
  // `scrollToMessage` optionally scrolls the transcript to a specific message
  // (e.g. a fork point opened from the lineage tree).
  const openSession = useCallback(
    (s: { id: string; file_path: string; project_label: string; newCwd?: string; provider?: Provider }, scrollToMessage?: string, term?: string) => {
      setTarget((prev) => {
        setActiveTab((cur) =>
          tabOnOpen({
            current: cur,
            jump: !!scrollToMessage,
            sameSession: prev?.sessionId === s.id,
            remembered: lastTab.current.get(s.id),
            terminalLive: terminalStatusRef.current[s.id] === "live",
          }),
        );
        return {
          sessionId: s.id,
          filePath: s.file_path,
          projectLabel: s.project_label,
          cwd: s.newCwd,
          provider: providerOf(s),
          scrollToMessage: scrollToMessage
            ? { uuid: scrollToMessage, n: (prev?.scrollToMessage?.n ?? 0) + 1, term }
            : undefined,
        };
      });
    },
    [],
  );

  const targetRef = useRef(target);
  targetRef.current = target;
  const jumpToMessage = useCallback(
    (uuid: string) => {
      const t = targetRef.current;
      if (t) openSession({ id: t.sessionId, file_path: t.filePath, project_label: t.projectLabel, provider: t.provider }, uuid);
    },
    [openSession],
  );

  // A session to open by id — from a clicked link, or a fork just written — held until the session list can answer.
  // The open session's file was looked for and isn't there: a new session before its first message, or one
  // whose file is gone (deleted outside the app, or a restored view of it).
  const [fileMissing, setFileMissing] = useState(false);
  const [pendingOpen, setPendingOpen] = useState<{ id: string; refreshed: boolean; source: "link" | "fork" } | null>(null);
  const [openMissing, setOpenMissing] = useState<string | null>(null);
  const openSessionById = useCallback((id: string, source: "link" | "fork") => {
    setOpenMissing(null);
    setPendingOpen({ id, refreshed: false, source });
  }, []);
  const openForkedSession = useCallback((id: string) => openSessionById(id, "fork"), [openSessionById]);
  useEffect(() => {
    const sub = subscribe<string>("open-session-link", (e) => openSessionById(e.payload, "link"), "window");
    // Only once listening: the backend holds a link until this window can receive it.
    sub.ready.then(() => invoke("link_listener_ready"));
    return sub.off;
  }, [openSessionById]);
  useEffect(() => {
    if (!pendingOpen) return;
    const r = resolveLink(pendingOpen.id, sessions, loading, pendingOpen.refreshed);
    if (r.kind === "open") {
      setPendingOpen(null);
      openSession(r.session);
    } else if (r.kind === "refresh") {
      setPendingOpen({ ...pendingOpen, refreshed: true });
      refresh();
    } else if (r.kind === "missing") {
      setPendingOpen(null);
      setOpenMissing(missingNotice(pendingOpen.source));
    }
  }, [pendingOpen, sessions, loading, openSession, refresh]);

  // Create a new session in `cwd`, opened where `newSessionTab` starts it. Returns the new session's id so the caller
  // can attach metadata to it (the sidebar tags it with any active tag filter).
  const newSession = useCallback(async (cwd: string, provider: Provider): Promise<string> => {
    const res = await invoke<{ session_id: string; file_path: string }>("new_session", { cwd, provider });
    setTarget({
      sessionId: res.session_id,
      filePath: res.file_path,
      projectLabel: basename(cwd),
      cwd,
      provider,
    });
    setActiveTab(newSessionTab(provider, chatPaneEnabled));
    return res.session_id;
  }, [chatPaneEnabled]);

  // The tab a pending terminal duplicated: shown on its Terminal, where the user was.
  const switchToTerminal = useCallback(
    (id: string) => {
      lastTab.current.set(id, "terminal");
      openSessionById(id, "link");
    },
    [openSessionById],
  );

  // Load `target` into the Manager. An existing session's file is there immediately;
  // a new session's appears only after claude writes the first turn — so poll for it,
  // clearing any stale transcript meanwhile, and refresh the sidebar once it lands.
  // Keyed on target's IDENTIFYING values, not the object: openSession builds a
  // fresh object every call, and a same-session jump (bookmark/find hit) only
  // changes scrollToMessage — re-running this effect then re-parses the whole
  // file and flashes "Loading session…" instead of just scrolling. Transcript's
  // scroll effect handles the jump; this one must only care WHICH session.
  useEffect(() => {
    if (!target) {
      close();
      return;
    }
    // A pending agy tab has no file to wait for: its bind names one.
    if (!target.filePath) {
      close();
      return;
    }
    let cancelled = false;
    let polled = false;
    let stopRetry = () => {};
    setFileMissing(false);
    const load = async () => {
      const exists = await invoke<boolean>("path_exists", { path: target.filePath });
      if (cancelled) return;
      if (exists) {
        open(target.filePath, target.projectLabel, target.branchUuid);
        const nowSecs = Math.floor(Date.now() / 1000);
        setLastViewed((m) => ({ ...m, [target.sessionId]: nowSecs }));
        if (polled) refresh(); // new session just appeared in its project dir
      } else {
        if (!polled) close(); // clear the previously-open session so Manager isn't stale
        polled = true;
        setFileMissing(true);
        stopRetry = after(700, load);
      }
    };
    load();
    return () => {
      cancelled = true;
      stopRetry();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- see comment above
  }, [
    target?.sessionId,
    target?.filePath,
    target?.projectLabel,
    target?.branchUuid,
    open,
    close,
    refresh,
    setLastViewed,
  ]);

  // Claude names a new session's folder from its cwd's real path (and shortens long ones), so the path guessed
  // at creation can be wrong, as under /tmp: once discovery lists the session, its real file is followed.
  useEffect(() => {
    if (!target?.cwd) return;
    const found = sessions.find((s) => s.id === target.sessionId);
    if (!found || found.file_path === target.filePath) return;
    setTarget((t) => (t && t.sessionId === found.id ? { ...t, filePath: found.file_path } : t));
  }, [sessions, target?.sessionId, target?.filePath, target?.cwd]);

  // Re-render the open session along the branch `uuid` sits on. Used when a
  // find result points at a prompt the session rewound past: it is in the file,
  // but the transcript draws one path per tree and that path isn't it.
  const showBranch = useCallback((uuid: string) => {
    setTarget((prev) => (prev ? { ...prev, branchUuid: uuid } : prev));
  }, []);

  // Back to the branch the file ends with — and to live tail, which a branch
  // view deliberately has none of.
  const exitBranch = useCallback(() => {
    setTarget((prev) => (prev ? { ...prev, branchUuid: undefined } : prev));
  }, []);

  // While a session is open IN A FOCUSED WINDOW, keep its last-viewed time
  // current, so live-tailed content you are actually watching isn't flagged
  // unread. Gated on focus: a reply landing in a window you left behind on
  // another Space is genuinely unread, and marking it read there was the
  // reason such sessions never lit up. Re-runs when focus returns, so coming
  // back to the window clears it.
  //
  // The mark is the status machine's `seenAt`; a session without a live row is idle, and
  // its own last event is what it has to reach. A time, not `now`, so a caught-up mark stops writing.
  useEffect(() => {
    if (!target || !windowFocused) return;
    const summary = sessions.find((s) => s.id === target.sessionId);
    const seen = activity.get(target.sessionId)?.seenAt ?? summary?.last_event_at?.secs_since_epoch ?? 0;
    if (!seen) return;
    setLastViewed((m) => (seen > (m[target.sessionId] ?? 0) ? { ...m, [target.sessionId]: seen } : m));
  }, [activity, sessions, target, windowFocused, setLastViewed]);

  return {
    target,
    setTarget,
    lastTab,
    openSession,
    jumpToMessage,
    fileMissing,
    openMissing,
    setOpenMissing,
    openForkedSession,
    newSession,
    switchToTerminal,
    showBranch,
    exitBranch,
  };
}
