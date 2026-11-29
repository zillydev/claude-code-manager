import { useState, useCallback, useRef, useEffect, useMemo, useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useSessions, useTranscript } from "./hooks/useSessions";
import Sidebar from "./components/Sidebar";
import Transcript from "./components/Transcript";
import TerminalPane, { type TerminalPaneHandle } from "./components/TerminalPane";
import TabToggle from "./components/TabToggle";
import LineageBanner from "./components/LineageBanner";
import LineageTree from "./components/LineageTree";
import Settings from "./components/Settings";
import Spinner from "./components/Spinner";
import DevRebuildBanner from "./components/DevRebuildBanner";
import ConfirmStopDialog from "./components/ConfirmStopDialog";
import { SessionHeading } from "./components/SessionHeading";
import { subscribe } from "./lib/unlisten";
import { workingSessions } from "./lib/closeGuard";
import { requestCards } from "./lib/requestCards";
import { missingNotice, resolveLink } from "./lib/sessionLink";
import { tabOnOpen, type SessionTab } from "./lib/sessionTab";
import type { Provider, SessionSummary } from "./types";
import { ChevronsRight } from "lucide-react";
import { usePersistentState } from "./hooks/usePersistentState";
import { useActivity } from "./hooks/useActivity";
import { useChatDock } from "./hooks/useChatDock";
import NewSessionScreen from "./components/NewSessionScreen";
import { LiveTurns } from "./components/LiveArea";
import { useWindowFocused } from "./hooks/useWindowFocused";
import { useConfig } from "./hooks/useConfig";
import { useWindowView } from "./hooks/useWindowView";
import { nextMode } from "./lib/appearance";
import type { ForkRef, RenderedTurn } from "./types";
import { useSessionMeta } from "./hooks/useSessionMeta";
import { sessionLines } from "./lib/sessionMeta";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { providerName, providerOf } from "./lib/provider";
import { chatOffered, newSessionTab } from "./lib/chatOffer";
import { draggedWidth, sidebarWidthFor } from "./lib/sidebarWidth";

const NO_TURNS: RenderedTurn[] = [];
const onWindowResize = (cb: () => void) => {
  window.addEventListener("resize", cb);
  return () => window.removeEventListener("resize", cb);
};

const basename = (p: string) => p.replace(/\/+$/, "").split("/").pop() || p;

/** A confirmed close ends this window's hosts, and with them the requests it drew cards for. */
function confirmStop(kind: "close" | "quit") {
  if (kind === "close") requestCards.closing();
  return invoke(kind === "close" ? "confirm_close" : "confirm_quit");
}

export default function App() {
  const { sessions, loading, refresh } = useSessions();
  const { transcript, loading: txLoading, open, close } = useTranscript();
  // Sidebar width/collapsed + the launch default tab are config-backed. Width is
  // mirrored locally for smooth dragging (synced from config except mid-drag).
  const { config, setConfig, loaded: configLoaded } = useConfig();
  const collapsed = config.ui.sidebarCollapsed;
  const [sidebarWidth, setSidebarWidth] = useState(config.ui.sidebarWidth);
  const [activeTab, setActiveTab] = useState<SessionTab>("manager");
  const { mode, setMode } = useWindowView();
  // Read by the shortcut handler, which subscribes once.
  const modeKeyRef = useRef({ modeId: mode.id, onTerminal: activeTab === "terminal" });
  modeKeyRef.current = { modeId: mode.id, onTerminal: activeTab === "terminal" };
  const [settingsOpen, setSettingsOpen] = useState(false);
  // Obsidian-style sidebar tabs. Tab state lives here (single writer) because
  // the ⌘F/⌘⇧F shortcuts and the find prefill flow through App.
  const [sidebarTab, setSidebarTab] = useState<"sessions" | "bookmarks" | "find" | "open">("sessions");
  const [findActivate, setFindActivate] = useState<{ q: string | null; n: number }>({
    q: null,
    n: 0,
  });
  // Switch to the find tab (expanding a collapsed sidebar) and focus its input;
  // q non-null replaces the query (⌘F's session pin), null keeps it (⌘⇧F).
  const openFindTab = useCallback(
    (q: string | null) => {
      setConfig({ ui: { sidebarCollapsed: false } });
      setSidebarTab("find");
      setFindActivate((a) => ({ q, n: a.n + 1 }));
    },
    [setConfig],
  );
  // ⌘1/⌘2 — show a sidebar tab (expanding a collapsed sidebar, like ⌘⇧F).
  // ⌘3 goes through openFindTab so the find input also takes focus.
  const showSidebarTab = useCallback(
    (t: "sessions" | "bookmarks" | "open") => {
      setConfig({ ui: { sidebarCollapsed: false } });
      setSidebarTab(t);
    },
    [setConfig],
  );
  // Per-session terminal liveness for THIS window: drives the Terminal tab dot
  // and enables the close-✕. Fed by TerminalView via TerminalPane's onStatus.
  const [terminalStatus, setTerminalStatus] = useState<
    Record<string, "live" | "exited" | "busy">
  >({});
  // Same facts, read synchronously by openSession — which must stay
  // identity-stable (it is a prop of memoized panes), so it can't close over
  // the state itself.
  const terminalStatusRef = useRef(terminalStatus);
  terminalStatusRef.current = terminalStatus;
  // The single open session, shared by BOTH tabs: Manager renders its transcript,
  // Terminal runs its `claude` process. `cwd` set ⇒ a freshly-created session whose
  // file doesn't exist until the first turn — the effect below polls for it.
  const [target, setTarget] = useState<{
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
  } | null>(null);
  // The tab each session was last showing in this window, so switching back returns to it.
  const lastTab = useRef(new Map<string, SessionTab>());
  const targetId = target?.sessionId;
  useEffect(() => {
    if (targetId) lastTab.current.set(targetId, activeTab);
  }, [targetId, activeTab]);

  // Live per-session activity (epoch s of last real turn) for the sidebar
  // running dot, and the per-session last-viewed times that drive "unread".
  const activity = useActivity();

  // Closing this window (⌘W) or quitting (⌘Q) kills the terminals it hosts; the backend sends
  // their ids and this decides — confirm at once when none is mid-turn, else ask.
  const [stopPrompt, setStopPrompt] = useState<{ kind: "close" | "quit"; sessions: SessionSummary[] } | null>(null);
  const closeGuardRef = useRef({ sessions, activity });
  closeGuardRef.current = { sessions, activity };
  useEffect(() => {
    const handle = (kind: "close" | "quit") => (e: { payload: string[] }) => {
      const { sessions: all, activity: act } = closeGuardRef.current;
      const working = workingSessions(e.payload, all, act);
      if (working.length === 0) confirmStop(kind);
      else setStopPrompt({ kind, sessions: working });
    };
    const subs = [subscribe<string[]>("close-requested", handle("close"), "window"), subscribe<string[]>("quit-requested", handle("quit"), "window")];
    return () => subs.forEach((s) => s.off());
  }, []);
  // "Viewed" means seen, not merely open: a session live-tailing in a window on
  // another Space isn't being read, so its turns must still count as unread.
  const windowFocused = useWindowFocused();
  const [lastViewed, setLastViewed] = usePersistentState<Record<string, number>>(
    "cm:lastViewed",
    {},
  );
  // Suppress WKWebView's own context menu (its only item here is Reload), so
  // the surfaces that DO have a menu own the gesture and the ones that don't
  // stay quiet. Editable fields keep the native menu: that is where Cut / Copy
  // / Paste and dictation live, and nothing custom would improve on it.
  useEffect(() => {
    const onMenu = (e: MouseEvent) => {
      const el = e.target as HTMLElement | null;
      if (el?.closest("input, textarea, [contenteditable='true']")) return;
      e.preventDefault();
    };
    window.addEventListener("contextmenu", onMenu);
    return () => window.removeEventListener("contextmenu", onMenu);
  }, []);

  // Publish view times to the backend: the status file needs them to tell
  // "finished and unseen" from "finished and already read".
  useEffect(() => {
    invoke("set_last_viewed", { map: lastViewed }).catch(() => {});
  }, [lastViewed]);

  // Session whose lineage tree is shown in the overlay (null = closed).
  const [lineageFor, setLineageFor] = useState<string | null>(null);

  // Open an existing session (Manager + Terminal both follow `target`).
  // `scrollToMessage` optionally scrolls the transcript to a specific message
  // (e.g. a fork point opened from the lineage tree).
  const openSession = useCallback(
    (s: { id: string; file_path: string; project_label: string; newCwd?: string; provider?: Provider }, scrollToMessage?: string, term?: string) => {
      setTarget((prev) => {
        // A different session returns to the tab it was left on, but never to a Terminal that would spawn a fresh
        // `claude --resume` the user didn't ask for.
        if (prev?.sessionId !== s.id) {
          setActiveTab((cur) => tabOnOpen(lastTab.current.get(s.id), cur, terminalStatusRef.current[s.id] === "live"));
        }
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

  // Memoised: Transcript keys its marks on these identities.
  const openId = transcript?.id ?? null;
  const lineage = useMemo(() => {
    const summary = openId ? sessions.find((s) => s.id === openId) ?? null : null;
    const parent = summary?.forked_from ? sessions.find((s) => s.id === summary.forked_from) ?? null : null;
    const derived: ForkRef[] = [];
    for (const s of sessions) {
      if (s.forked_from === openId && s.forked_from_message) derived.push({ session: s, kind: "forked" });
      if (s.copied_from === openId && s.copied_from_message) derived.push({ session: s, kind: "copied" });
    }
    return { summary, parent, derived };
  }, [sessions, openId]);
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

  const onTerminalStatus = useCallback(
    (sid: string, status: "live" | "exited" | "busy") =>
      setTerminalStatus((m) => (m[sid] === status ? m : { ...m, [sid]: status })),
    [],
  );

  // Close = kill the PTY; the resulting terminal-exit drives status back to
  // "exited" (clearing the dot) and the pane into its [process exited]+Restart state.
  const closeTerminal = useCallback(() => {
    if (target) invoke("terminal_close", { sessionId: target.sessionId }).catch(() => {});
  }, [target]);

  // A CLI still running would write after its session's files went, so each terminal closes first, awaited: an agy
  // holds its session's lock until it exits. Asks first, the way ⌘W does, if a CLI is mid-turn in any of them.
  const [deletePrompt, setDeletePrompt] = useState<{ all: SessionSummary[]; working: SessionSummary[] } | null>(null);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const trashSessions = useCallback(
    async (all: SessionSummary[]) => {
      await Promise.all(all.map((s) => invoke("terminal_close", { sessionId: s.id }).catch(() => {})));
      const results = await Promise.allSettled(all.map((s) => invoke("delete_session", { filePath: s.file_path })));
      const deleted = all.filter((_, i) => results[i].status === "fulfilled");
      const failed = results.flatMap((r) => (r.status === "rejected" ? [String(r.reason)] : []));
      // A trashed Claude session can come back with its tags; a deleted Agy session cannot.
      for (const s of deleted) if (providerOf(s) === "agy") metaOpsRef.current.dropSession(s.id);
      if (deleted.some((s) => s.id === target?.sessionId)) setTarget(null);
      setDeleteError(failed.length > 0 ? failed.join("\n") : null);
      refresh();
    },
    [target, refresh],
  );
  const deleteSessions = useCallback(
    async (all: SessionSummary[]) => {
      const working = workingSessions(
        all.map((s) => s.id),
        sessions,
        activity,
      );
      if (working.length > 0) setDeletePrompt({ all, working });
      else await trashSessions(all);
    },
    [sessions, activity, trashSessions],
  );

  // "Open here instead" on a session another window runs: stopping its terminal frees the session, and
  // that window's pane retakes it on the `terminal-released` broadcast. Asks first only while Claude works
  // there, the one case the Open tab's ✕ asks about too.
  const [takeOver, setTakeOver] = useState<SessionSummary | null>(null);
  const requestTakeOver = useCallback(
    (sessionId: string) => {
      const [working] = workingSessions([sessionId], sessions, activity);
      if (working) setTakeOver(working);
      else invoke("terminal_close", { sessionId }).catch(() => {});
    },
    [sessions, activity],
  );

  // Create a new session in `cwd`, opened where `newSessionTab` starts it. Returns the new session's id so the caller
  // can attach metadata to it (the sidebar tags it with any active tag filter).
  const chatPaneEnabled = config.sessions.chatPaneEnabled;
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

  // A pending agy tab bound to the conversation its first prompt made. Handled here alone, in one commit with
  // the terminal pane's rekey, so the pane never sees the new id without its view and starts a second agy.
  const paneRef = useRef<TerminalPaneHandle>(null);
  const { meta, migrateSession, dropSession } = useSessionMeta();
  const heading = transcript ? sessionLines(meta, transcript) : null;
  const metaOpsRef = useRef({ migrateSession, dropSession, refresh });
  metaOpsRef.current = { migrateSession, dropSession, refresh };
  const [here] = useState(() => getCurrentWebviewWindow().label);
  useEffect(() => {
    const sub = subscribe<{ oldId: string; newId: string; filePath: string | null; owner: string }>(
      "terminal-session-bound",
      ({ payload: { oldId, newId, filePath, owner } }) => {
        paneRef.current?.rekey(oldId, newId, filePath ?? "");
        const tab = lastTab.current.get(oldId);
        if (tab) lastTab.current.set(newId, tab);
        const move = <T,>(m: Record<string, T>) => {
          if (!(oldId in m)) return m;
          const { [oldId]: v, ...rest } = m;
          return { ...rest, [newId]: v };
        };
        setTerminalStatus(move);
        setLastViewed(move);
        setTarget((t) => (t?.sessionId === oldId ? { ...t, sessionId: newId, filePath: filePath ?? "" } : t));
        metaOpsRef.current.refresh();
        // Every window hears this; the one hosting the tab writes the metadata, once.
        if (owner === here) metaOpsRef.current.migrateSession(oldId, newId);
      },
    );
    return sub.off;
  }, [here, setLastViewed]);
  // The tab a pending terminal duplicated: shown on its Terminal, where the user was.
  const switchToTerminal = useCallback(
    (id: string) => {
      lastTab.current.set(id, "terminal");
      openSessionById(id, "link");
    },
    [openSessionById],
  );
  // A pending tab closed before it bound: the tags its row was given have nothing to follow.
  const onTerminalsDropped = useCallback((ids: string[]) => {
    for (const id of ids) if (id.startsWith("pending:")) metaOpsRef.current.dropSession(id);
  }, []);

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
        setTimeout(load, 700);
      }
    };
    load();
    return () => {
      cancelled = true;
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

  const windowWidth = useSyncExternalStore(onWindowResize, () => window.innerWidth);
  const shownWidth = sidebarWidthFor(sidebarWidth, windowWidth);
  const dragging = useRef(false);
  const startX = useRef(0);
  const startW = useRef(0);
  const savedW = useRef(0);
  const widthRef = useRef(sidebarWidth);

  const onMouseDown = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      dragging.current = true;
      startX.current = e.clientX;
      startW.current = shownWidth;
      savedW.current = sidebarWidth;
    },
    [shownWidth, sidebarWidth]
  );

  useEffect(() => {
    const onMouseMove = (e: MouseEvent) => {
      if (!dragging.current) return;
      const delta = e.clientX - startX.current;
      const next = draggedWidth(startW.current + delta, savedW.current, window.innerWidth);
      widthRef.current = next;
      setSidebarWidth(next);
    };
    const onMouseUp = () => {
      if (!dragging.current) return;
      dragging.current = false;
      // Persist the final width once (not on every mousemove).
      setConfig({ ui: { sidebarWidth: widthRef.current } });
    };
    window.addEventListener("mousemove", onMouseMove);
    window.addEventListener("mouseup", onMouseUp);
    return () => {
      window.removeEventListener("mousemove", onMouseMove);
      window.removeEventListener("mouseup", onMouseUp);
    };
  }, [setConfig]);

  // Mirror config width locally (initial load + cross-window), except mid-drag.
  useEffect(() => {
    if (!dragging.current) {
      setSidebarWidth(config.ui.sidebarWidth);
      widthRef.current = config.ui.sidebarWidth;
    }
  }, [config.ui.sidebarWidth]);

  // Apply the launch-only default tab once the real config has loaded.
  const didInitTab = useRef(false);

  // `make dev`'s Rebuild & Relaunch: reopen what this window showed before the
  // relaunch. Restored windows stay on Manager — landing on Terminal would
  // spawn `claude --resume` unasked — so the launch default tab is skipped.
  const [devRestore, setDevRestore] = useState<{ checked: boolean; available: boolean }>({
    checked: false,
    available: false,
  });
  useEffect(() => {
    invoke<{
      available: boolean;
      view: { target: typeof target; sidebarTab: typeof sidebarTab } | null;
    }>("dev_take_view")
      .then(({ available, view }) => {
        if (view) {
          didInitTab.current = true;
          setTarget(view.target);
          setSidebarTab(view.sidebarTab);
        }
        setDevRestore({ checked: true, available });
      })
      .catch(() => setDevRestore({ checked: true, available: false }));
  }, []);
  useEffect(() => {
    if (!devRestore.available) return;
    const view = {
      // A pending tab's process ends with the relaunch, and there is no conversation to reopen.
      target: target && !target.sessionId.startsWith("pending:") && {
        sessionId: target.sessionId,
        filePath: target.filePath,
        projectLabel: target.projectLabel,
        cwd: target.cwd,
        provider: target.provider,
      },
      sidebarTab,
    };
    invoke("dev_set_view", { view }).catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps -- a scroll jump isn't view state
  }, [devRestore.available, target?.sessionId, target?.filePath, target?.projectLabel, target?.cwd, target?.provider, sidebarTab]);

  useEffect(() => {
    if (configLoaded && devRestore.checked && !didInitTab.current) {
      didInitTab.current = true;
      setActiveTab(config.ui.defaultTab);
    }
  }, [configLoaded, devRestore.checked, config.ui.defaultTab]);

  // Cmd+E toggles Manager ↔ Terminal; Cmd+B toggles the sidebar; Cmd+, opens
  // Settings (the macOS Preferences shortcut); Cmd+1/2/3 pick the sidebar tab
  // (Sessions / Bookmarks / Find). Cmd (not Ctrl) so they never
  // collide with the terminal — Ctrl+E/Ctrl+B are line-editing keys in
  // claude/shells. Capture phase so it beats xterm when the terminal is focused.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // ⌘⇧F — global find tab. Checked before the no-shift guard below.
      if (e.metaKey && e.shiftKey && !e.ctrlKey && !e.altKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        e.stopPropagation();
        openFindTab(null);
        return;
      }
      // ⌘⇧D — next appearance mode, while the transcript is showing.
      if (e.metaKey && e.shiftKey && !e.ctrlKey && !e.altKey && e.key.toLowerCase() === "d") {
        if (modeKeyRef.current.onTerminal) return;
        e.preventDefault();
        e.stopPropagation();
        setMode(nextMode(modeKeyRef.current.modeId).id);
        return;
      }
      if (!e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      const k = e.key.toLowerCase();
      if (k === "e") {
        e.preventDefault();
        e.stopPropagation();
        setActiveTab((t) => (t === "manager" ? "terminal" : "manager"));
      } else if (k === "b") {
        e.preventDefault();
        e.stopPropagation();
        setConfig({ ui: { sidebarCollapsed: !collapsed } });
      } else if (k === ",") {
        e.preventDefault();
        e.stopPropagation();
        setSettingsOpen(true);
      } else if (k === "1" || k === "2" || k === "3" || k === "4") {
        e.preventDefault();
        e.stopPropagation();
        if (k === "1") showSidebarTab("sessions");
        else if (k === "2") showSidebarTab("bookmarks");
        else if (k === "4") showSidebarTab("open");
        else openFindTab(null);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [collapsed, setConfig, openFindTab, showSidebarTab, setMode]);

  const terminalLive = !!target && terminalStatus[target.sessionId] === "live";
  const showTerminal = useCallback(() => setActiveTab("terminal"), []);
  const chatTarget = useMemo(
    () =>
      target && chatOffered({ ...target, fileMissing }, chatPaneEnabled)
        ? { sessionId: target.sessionId, filePath: target.filePath, cwd: target.cwd }
        : null,
    [target?.sessionId, target?.filePath, target?.cwd, target?.branchUuid, target?.provider, fileMissing, chatPaneEnabled],
  );
  const dock = useChatDock({
    target: chatTarget,
    turns: transcript && transcript.id === target?.sessionId ? transcript.turns : NO_TURNS,
    terminalLive,
    row: target ? activity.get(target.sessionId) : undefined,
    onShowTerminal: showTerminal,
    onTakeOver: requestTakeOver,
    stats: transcript && transcript.id === target?.sessionId ? transcript.stats : null,
    active: activeTab === "manager",
  });

  return (
    <div className="flex h-screen overflow-hidden">
      {collapsed ? (
        <div className="flex flex-col border-r border-[var(--color-border)] bg-[var(--color-surface)]">
          <button
            onClick={() => setConfig({ ui: { sidebarCollapsed: false } })}
            className="flex items-center px-3 py-3 text-[var(--color-text-dim)] hover:text-[var(--color-accent)] hover:bg-[var(--color-surface-hover)]"
            title="Expand sidebar (⌘B)"
          >
            <ChevronsRight size={15} strokeWidth={1.75} />
          </button>
        </div>
      ) : (
        <>
          <div style={{ width: shownWidth, minWidth: shownWidth }} className="flex flex-col">
            <Sidebar
              sessions={sessions}
              loading={loading}
              activeId={target?.sessionId ?? null}
              windowFocused={windowFocused}
              activity={activity}
              onSelect={(s, messageUuid, term) => openSession(s, messageUuid, term)}
              onOpenNew={(s, cwd) => openSession({ ...s, newCwd: cwd })}
              onCollapse={() => setConfig({ ui: { sidebarCollapsed: true } })}
              onDelete={deleteSessions}
              onNewSession={newSession}
              onViewTree={(s) => setLineageFor(s.id)}
              onOpenSettings={() => setSettingsOpen(true)}
              tab={sidebarTab}
              onTabChange={setSidebarTab}
              findActivate={findActivate}
            />
          </div>
          {/* Drag handle */}
          <div
            onMouseDown={onMouseDown}
            className="w-1 cursor-col-resize hover:bg-[var(--color-accent)] active:bg-[var(--color-accent)] transition-colors shrink-0"
          />
        </>
      )}
      <main
        className="flex-1 overflow-hidden flex flex-col"
        data-host={target ? (activity.get(target.sessionId)?.host ?? "none") : undefined}
      >
        {deleteError && (
          <div className="mx-4 mt-2 px-3 py-2 rounded border border-[var(--color-error)] bg-[var(--color-surface)] text-xs flex items-start justify-between gap-3">
            <span className="text-[var(--color-error)] whitespace-pre-line">{deleteError}</span>
            <button
              onClick={() => setDeleteError(null)}
              className="text-[var(--color-text-dim)] hover:text-[var(--color-text)]"
            >
              dismiss
            </button>
          </div>
        )}
        {openMissing && (
          <div className="mx-4 mt-2 px-3 py-2 rounded border border-[var(--color-border)] bg-[var(--color-surface)] text-xs flex items-center justify-between gap-3">
            <span className="text-[var(--color-text-dim)]">{openMissing}</span>
            <button
              onClick={() => setOpenMissing(null)}
              className="text-[var(--color-text-dim)] hover:text-[var(--color-text)]"
            >
              dismiss
            </button>
          </div>
        )}
        <div className="flex-1 overflow-hidden">
          <div className="h-full" style={{ display: activeTab === "manager" ? "block" : "none" }}>
            <div className="flex flex-col h-full">
        {/* A new session's start screen already draws its first turns: it stays up while the file opens. */}
        {txLoading && !target?.cwd ? (
          <div className="flex flex-col items-center justify-center h-full gap-2 text-[var(--color-text-dim)]">
            <Spinner size="md" />
            <span>Loading session…</span>
          </div>
        ) : transcript && transcript.id === target?.sessionId ? (
          (() => {
            const openSummary = sessions.find((s) => s.id === transcript.id) ?? null;
            const copiedFrom = openSummary?.copied_from
              ? sessions.find((s) => s.id === openSummary.copied_from) ?? null
              : null;
            const copies = sessions.filter((s) => s.copied_from === transcript.id);
            const hasLineage =
              !!(openSummary && (openSummary.forked_from || openSummary.copied_from)) ||
              sessions.some(
                (s) => s.forked_from === transcript.id || s.copied_from === transcript.id,
              );
            return (
              <>
                <LineageBanner
                  copiedFrom={copiedFrom}
                  copies={copies}
                  overlap={openSummary?.copied_overlap ?? null}
                  onOpen={(s) => openSession(s)}
                />
                <div className="flex-1 overflow-hidden">
                  <Transcript
                    session={transcript}
                    derived={lineage.derived}
                    summary={lineage.summary}
                    parent={lineage.parent}
                    onOpenSession={(s, msg) => openSession(s, msg)}
                    onJumpToMessage={jumpToMessage}
                    onOpenSessionId={openForkedSession}
                    onViewTree={hasLineage ? () => setLineageFor(transcript.id) : null}
                    scrollToMessage={target?.scrollToMessage ?? null}
                    viewingBranch={!!target?.branchUuid}
                    onShowBranch={showBranch}
                    onExitBranch={exitBranch}
                    visible={activeTab === "manager"}
                    onOpenFind={(id, q) => openFindTab(q ? `session:${id} ${q}` : `session:${id} `)}
                    stream={dock.stream}
                    running={dock.running}
                    waiting={dock.waiting}
                    footer={dock.footer}
                    pane={chatTarget ? dock.pane : undefined}
                    tabs={
                      <TabToggle
                        activeTab={activeTab}
                        onSelect={setActiveTab}
                        terminalLive={terminalLive}
                        onClose={closeTerminal}
                        provider={target?.provider}
                      />
                    }
                  />
                </div>
              </>
            );
          })()
        ) : target && !target.cwd ? (
          <div className="flex items-center justify-center h-full text-[var(--color-text-dim)]" data-session-gone>
            {fileMissing ? "This session's file is no longer there." : null}
          </div>
        ) : target ? (
          !chatTarget ? (
            <div className="flex flex-col items-center justify-center h-full gap-2 text-[var(--color-text-dim)]">
              <div>
                New {providerName(target.provider)} session in {target.cwd ? basename(target.cwd) : target.projectLabel}.
              </div>
              <button
                onClick={() => setActiveTab("terminal")}
                className="px-3 py-1 rounded bg-[var(--color-accent-emphasis)] text-white text-sm"
              >
                Open Terminal to begin
              </button>
              <div className="text-xs">It appears here once you send the first message.</div>
            </div>
          ) : (
            <div className="flex flex-col h-full" data-new-session {...dock.pane}>
              <div className="flex items-center gap-3 px-4 py-2.5 border-b border-[var(--color-border)] bg-[var(--color-surface)] shrink-0">
                <SessionHeading provider={target.provider} project={target.cwd ? basename(target.cwd) : target.projectLabel} title="New session" />
                <div className="ml-auto shrink-0">
                  <TabToggle activeTab={activeTab} onSelect={setActiveTab} terminalLive={terminalLive} onClose={closeTerminal} provider={target.provider} />
                </div>
              </div>
              <NewSessionScreen
                sessionId={target.sessionId}
                project={target.cwd ? basename(target.cwd) : target.projectLabel}
                cwd={target.cwd ?? null}
                sessions={sessions}
                onOpen={(s) => openSession(s)}
                live={dock.stream && <LiveTurns live={dock.stream} waiting={dock.waiting} />}
                footer={dock.footer}
                started={dock.started}
              />
            </div>
          )
        ) : (
          <div className="flex items-center justify-center h-full text-[var(--color-text-dim)]">
            Select a session to view
          </div>
        )}
            </div>
          </div>
          <div className="h-full" style={{ display: activeTab === "terminal" ? "block" : "none" }}>
            <div className="flex flex-col h-full">
              {/* Slim header mirrors the transcript's: session title + the toggle. */}
              <div className="flex flex-wrap items-center gap-x-3 gap-y-2 px-4 py-2.5 border-b border-[var(--color-border)] bg-[var(--color-surface)] shrink-0">
                <SessionHeading
                  provider={transcript?.provider ?? target?.provider}
                  project={transcript?.project_label ?? target?.projectLabel}
                  title={heading?.name}
                  subtitle={heading?.prompt ? `› ${heading.prompt}` : undefined}
                />
                <div className="ml-auto shrink-0">
                  <TabToggle
                    activeTab={activeTab}
                    onSelect={setActiveTab}
                    terminalLive={terminalLive}
                    onClose={closeTerminal}
                    provider={target?.provider}
                  />
                </div>
              </div>
              <div className="flex-1 overflow-hidden">
                <TerminalPane
                  ref={paneRef}
                  sessionId={target?.sessionId ?? null}
                  filePath={target?.filePath ?? null}
                  cwd={target?.cwd}
                  provider={target?.provider ?? "claude"}
                  tabActive={activeTab === "terminal"}
                  onStatus={onTerminalStatus}
                  onTakeOver={requestTakeOver}
                  onOpenSessionId={switchToTerminal}
                  onDropped={onTerminalsDropped}
                />
              </div>
            </div>
          </div>
        </div>
      </main>
      {lineageFor && (
        <LineageTree
          sessions={sessions}
          centerId={lineageFor}
          onOpen={(s, scrollToMessage) => {
            openSession(s, scrollToMessage);
            setLineageFor(null);
          }}
          onClose={() => setLineageFor(null)}
        />
      )}
      {settingsOpen && <Settings onClose={() => setSettingsOpen(false)} />}
      {deletePrompt && (
        <ConfirmStopDialog
          kind="delete"
          sessions={deletePrompt.working}
          deleteTargets={deletePrompt.all}
          onCancel={() => setDeletePrompt(null)}
          onConfirm={() => {
            void trashSessions(deletePrompt.all);
            setDeletePrompt(null);
          }}
        />
      )}
      {takeOver && (
        <ConfirmStopDialog
          kind="takeover"
          sessions={[takeOver]}
          onCancel={() => setTakeOver(null)}
          onConfirm={() => {
            invoke("terminal_close", { sessionId: takeOver.id }).catch(() => {});
            setTakeOver(null);
          }}
        />
      )}
      {stopPrompt && (
        <ConfirmStopDialog
          kind={stopPrompt.kind}
          sessions={stopPrompt.sessions}
          onCancel={() => setStopPrompt(null)}
          onConfirm={() => confirmStop(stopPrompt.kind)}
        />
      )}
      <DevRebuildBanner />
    </div>
  );
}
