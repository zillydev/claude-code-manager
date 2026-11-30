import { useState, useCallback, useRef, useEffect, useMemo } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useSessions, useTranscript } from "./hooks/useSessions";
import Sidebar from "./components/Sidebar";
import type { SidebarTab } from "./components/sidebar/SidebarTabs";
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
import { keepNativeMenuToFields } from "./lib/nativeMenu";
import type { SessionTab } from "./lib/sessionTab";
import { ChevronsRight } from "lucide-react";
import { usePersistentState } from "./hooks/usePersistentState";
import { useActivity } from "./hooks/useActivity";
import { useChatDock } from "./hooks/useChatDock";
import NewSessionScreen from "./components/NewSessionScreen";
import { LiveTurns } from "./components/LiveArea";
import { useWindowFocused } from "./hooks/useWindowFocused";
import { useConfig } from "./hooks/useConfig";
import { useWindowView } from "./hooks/useWindowView";
import type { ForkRef, RenderedTurn } from "./types";
import { useSessionMeta } from "./hooks/useSessionMeta";
import { sessionLines } from "./lib/sessionMeta";
import { providerName } from "./lib/provider";
import { chatOffered } from "./lib/chatOffer";
import { basename, useSessionTarget, type TerminalStatus } from "./hooks/useSessionTarget";
import { confirmStop, useStopPrompts } from "./hooks/useStopPrompts";
import { useTerminalBind } from "./hooks/useTerminalBind";
import { useSidebarResize } from "./hooks/useSidebarResize";
import { useDevRestore } from "./hooks/useDevRestore";
import { useAppShortcuts } from "./hooks/useAppShortcuts";

const NO_TURNS: RenderedTurn[] = [];

export default function App() {
  const { sessions, loading, refresh } = useSessions();
  const { transcript, loading: txLoading, open, close } = useTranscript();
  // Sidebar width/collapsed + the launch default tab are config-backed.
  const { config, setConfig, loaded: configLoaded } = useConfig();
  const collapsed = config.ui.sidebarCollapsed;
  const [activeTab, setActiveTab] = useState<SessionTab>("manager");
  const { mode, setMode } = useWindowView();
  const [settingsOpen, setSettingsOpen] = useState(false);
  // Obsidian-style sidebar tabs. Tab state lives here (single writer) because
  // the ⌘F/⌘⇧F shortcuts and the find prefill flow through App.
  const [sidebarTab, setSidebarTab] = useState<SidebarTab>("sessions");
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
    (t: Exclude<SidebarTab, "find">) => {
      setConfig({ ui: { sidebarCollapsed: false } });
      setSidebarTab(t);
    },
    [setConfig],
  );
  // Per-session terminal liveness for THIS window: drives the Terminal tab dot
  // and enables the close-✕. Fed by TerminalView via TerminalPane's onStatus.
  const [terminalStatus, setTerminalStatus] = useState<Record<string, TerminalStatus>>({});
  // Same facts, read synchronously by openSession — which must stay
  // identity-stable (it is a prop of memoized panes), so it can't close over
  // the state itself.
  const terminalStatusRef = useRef(terminalStatus);
  terminalStatusRef.current = terminalStatus;

  // Live per-session activity (epoch s of last real turn) for the sidebar
  // running dot, and the per-session last-viewed times that drive "unread".
  const activity = useActivity();

  // "Viewed" means seen, not merely open: a session live-tailing in a window on
  // another Space isn't being read, so its turns must still count as unread.
  const windowFocused = useWindowFocused();
  const [lastViewed, setLastViewed] = usePersistentState<Record<string, number>>(
    "cm:lastViewed",
    {},
  );
  useEffect(() => {
    window.addEventListener("contextmenu", keepNativeMenuToFields);
    return () => window.removeEventListener("contextmenu", keepNativeMenuToFields);
  }, []);

  // Publish view times to the backend: the status file needs them to tell
  // "finished and unseen" from "finished and already read".
  useEffect(() => {
    invoke("set_last_viewed", { map: lastViewed }).catch(() => {});
  }, [lastViewed]);

  const { meta, migrateSession, dropSession } = useSessionMeta();
  const heading = transcript ? sessionLines(meta, transcript) : null;
  const metaOpsRef = useRef({ migrateSession, dropSession, refresh });
  metaOpsRef.current = { migrateSession, dropSession, refresh };

  const chatPaneEnabled = config.sessions.chatPaneEnabled;
  const {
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
  } = useSessionTarget({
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
  });
  const {
    stopPrompt,
    setStopPrompt,
    deletePrompt,
    setDeletePrompt,
    deleteError,
    setDeleteError,
    trashSessions,
    deleteSessions,
    takeOver,
    setTakeOver,
    requestTakeOver,
  } = useStopPrompts({ sessions, activity, target, setTarget, refresh, metaOpsRef });

  // Session whose lineage tree is shown in the overlay (null = closed).
  const [lineageFor, setLineageFor] = useState<string | null>(null);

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

  const onTerminalStatus = useCallback(
    (sid: string, status: TerminalStatus) =>
      setTerminalStatus((m) => (m[sid] === status ? m : { ...m, [sid]: status })),
    [],
  );

  // Close = kill the PTY; the resulting terminal-exit drives status back to
  // "exited" (clearing the dot) and the pane into its [process exited]+Restart state.
  const closeTerminal = useCallback(() => {
    if (target) invoke("terminal_close", { sessionId: target.sessionId }).catch(() => {});
  }, [target]);

  const paneRef = useRef<TerminalPaneHandle>(null);
  useTerminalBind({ paneRef, lastTab, setTerminalStatus, setLastViewed, setTarget, metaOpsRef });
  // A pending tab closed before it bound: the tags its row was given have nothing to follow.
  const onTerminalsDropped = useCallback((ids: string[]) => {
    for (const id of ids) if (id.startsWith("pending:")) metaOpsRef.current.dropSession(id);
  }, []);

  const { shownWidth, onMouseDown } = useSidebarResize(config.ui.sidebarWidth, setConfig);
  useDevRestore({
    target,
    setTarget,
    sidebarTab,
    setSidebarTab,
    setActiveTab,
    configLoaded,
    defaultTab: config.ui.defaultTab,
  });
  useAppShortcuts({
    modeId: mode.id,
    onTerminal: activeTab === "terminal",
    setMode,
    collapsed,
    setConfig,
    openFindTab,
    showSidebarTab,
    setActiveTab,
    setSettingsOpen,
  });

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
