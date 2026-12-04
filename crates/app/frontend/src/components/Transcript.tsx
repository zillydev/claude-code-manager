import { useRef, useEffect, useCallback, useMemo, Fragment, type CSSProperties, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { RenderedSession, RenderedTurn, ForkRef, SessionSummary } from "../types";
import { bookmarkToggles, sessionLines } from "../lib/sessionMeta";
import { ImagePathContext, useImagePathCtx } from "./PathImage";
import CustomScrollbar from "./CustomScrollbar";
import ContextMenu, { useContextMenu } from "./ContextMenu";
import FindBar from "./FindBar";
import { useFind } from "../hooks/useFind";
import { useEditor } from "../hooks/useEditor";
import CommitResultBanner from "./CommitResultBanner";
import ForkMarker from "./ForkMarker";
import ForkOrigin from "./ForkOrigin";
import MarkLane, { LANE_PX } from "./MarkLane";
import { collectMarks, markTitle, turnSnippet } from "../lib/sessionMarks";
import { menuItemClass } from "./Dropdown";
import { ArrowDown, ArrowUp } from "lucide-react";
import { useWindowView } from "../hooks/useWindowView";
import { AgentEffortsContext, SessionNamesContext, useAgentEfforts } from "../hooks/useAgentEfforts";
import { sessionNames } from "../lib/sessionNames";
import { useSessionMeta } from "../hooks/useSessionMeta";
import { entryTags } from "../lib/sessionMeta";
import { applyMode, DEFAULT_MODE, turnDraws } from "../lib/appearance";
import { turnKey, turnKeys, turnUuids } from "../lib/jumpTarget";
import { joinLive, type Joined, type LiveTurnInput } from "../lib/liveTurn";
import { captureTurn } from "../lib/messageImage";
import { useFlash } from "../hooks/useFlash";
import { useTranscriptScroll } from "../hooks/useTranscriptScroll";
import { useTranscriptJump } from "../hooks/useTranscriptJump";
import { TranscriptHeader } from "./transcript/TranscriptHeader";
import { Turn, type ImageCopy } from "./transcript/Turn";
import { NO_WAITING } from "./transcript/TurnBlocks";

export { Turn };

interface Props {
  session: RenderedSession;
  /** Sessions forked or copied from this one. */
  derived?: ForkRef[];
  /** This session's own summary, and its parent's when it is a fork. */
  summary?: SessionSummary | null;
  parent?: SessionSummary | null;
  onOpenSession?: (s: SessionSummary, messageId?: string) => void;
  /** Scroll to and flash a message of this session, or say why it can't be shown. */
  onJumpToMessage?: (uuid: string) => void;
  /** Open the lineage tree for this session; omitted/null when it has no lineage. */
  onViewTree?: (() => void) | null;
  /** Scroll+flash request (uuid + a nonce that bumps per request, so the same
   *  message can be re-requested); null = jump to bottom on open. */
  scrollToMessage?: { uuid: string; n: number; term?: string } | null;
  /** Whether the transcript's tab is currently showing (false when on Terminal). */
  visible?: boolean;
  /** The Manager/Terminal toggle, slotted into the header's right cluster. */
  tabs?: ReactNode;
  /** The chat stream, folded onto the turns as the turns the file will hold (`lib/liveTurn.ts`). */
  stream?: LiveTurnInput;
  /** Tool calls a request in the dock asks about: each draws nothing until it has a result. */
  waiting?: ReadonlySet<string>;
  /** The session's turn runs: a call with no result in the last reply is still running. */
  running?: boolean;
  /** Drawn under the scroller: the composer. */
  footer?: ReactNode;
  /** The chat pane's keys, on the pane's root (`useChatDock`). */
  pane?: { ref: (el: HTMLDivElement | null) => void; onKeyDown: (e: React.KeyboardEvent<HTMLDivElement>) => void };
  /** ↗ in the find bar: open the global find pinned to this session with `query`. */
  onOpenFind?: (sessionId: string, query: string) => void;
  /** Open a session by id once it is in the session list — used to land on a fork just created. */
  onOpenSessionId?: (id: string) => void;
  /** True while showing a branch the session rewound away (a frozen view). */
  viewingBranch?: boolean;
  /** Re-render the session along the branch this message sits on. */
  onShowBranch?: (uuid: string) => void;
  /** Back to the branch the file ends with. */
  onExitBranch?: () => void;
}

const NOT_JOINED: Joined = { continues: false, tail: [] };

export default function Transcript({
  session,
  derived,
  summary = null,
  parent = null,
  onOpenSession,
  onJumpToMessage,
  onViewTree,
  scrollToMessage,
  visible = true,
  tabs,
  stream,
  waiting = NO_WAITING,
  running = false,
  footer,
  pane,
  onOpenFind,
  onOpenSessionId,
  viewingBranch = false,
  onShowBranch,
  onExitBranch,
}: Props) {
  const { mode, modeSeq, setMode } = useWindowView();
  // Local alias/note for this session (claude-code-manager metadata, not the .jsonl).
  const { meta, setSessionTags, toggleBookmark } = useSessionMeta();
  const metaEntry = meta.sessions[session.id];
  const { name, prompt } = sessionLines(meta, session);
  const editor = useEditor();
  const sourcePath = session.source_path;

  // The set of bookmarked message ids for this session.
  const bookmarkUuids = metaEntry?.bookmarks;
  const bookmarkSet = useMemo(() => new Set(bookmarkUuids ?? []), [bookmarkUuids]);

  // The turns actually rendered. Declared before the scroll effects because
  // they key on its length — switching mode reshapes this (not session.turns).
  // MUST be memoised: useFind's recompute effect keys on this list and sets
  // state — a per-render identity would loop render → effect → setState.
  const visibleTurns = useMemo(
    () => applyMode(session.turns, mode),
    [mode, session.turns],
  );
  const { marks, rows } = useMemo(
    () =>
      collectMarks({
        all: session.turns,
        visible: visibleTurns,
        derived: derived ?? [],
        bookmarks: bookmarkUuids ?? [],
        summary,
        parent,
      }),
    [session.turns, visibleTurns, derived, bookmarkUuids, summary, parent],
  );
  const hasLane = marks.length > 0 && !viewingBranch;
  const markTitles = useMemo(() => {
    const byId = new Map<string, RenderedTurn>();
    for (const t of session.turns) for (const id of turnUuids(t)) byId.set(id, t);
    return marks.map((m) => {
      const turn = byId.get(m.target);
      return markTitle(m, turn ? turnSnippet(turn) : "", mode.name);
    });
  }, [marks, session.turns, mode.name]);
  // Declared before useFind: its layout effects run after the scroll hook's re-wrap anchor.
  const scroll = useTranscriptScroll({
    sessionId: session.id,
    viewingBranch,
    visible,
    turns: session.turns,
    visibleTurns,
    mode,
    hasLane,
    scrollToMessage,
  });
  const { turnsRef, contentRef, bottomRef, atBottom, atTop, jumpToLatest, jumpToTop } = scroll;
  // In-session find (⌘F). Matches what is rendered in this window's mode.
  const find = useFind(turnsRef, visibleTurns, mode, scroll.keptTop);
  const turnKeyList = useMemo(() => turnKeys(visibleTurns), [visibleTurns]);
  // The stream is drawn after the settled turns in the same keyed list; nothing keyed on the settled turns runs per delta.
  const joined = useMemo(() => (stream ? joinLive(session.turns, stream) : NOT_JOINED), [session.turns, stream]);
  const liveTail = useMemo(() => applyMode(joined.tail, mode), [joined.tail, mode]);
  const fileLast = session.turns[session.turns.length - 1];
  // A continued reply replaces the file's last turn in place: same index, same key, same mark row.
  const replaced = joined.continues && liveTail[0] !== undefined && visibleTurns[visibleTurns.length - 1] === fileLast;
  // The drawn list is the settled turns (less a continued one), then the tail.
  const settledCount = replaced ? visibleTurns.length - 1 : visibleTurns.length;
  const drawnCount = settledCount + liveTail.length;
  const drawnAt = (i: number): RenderedTurn => (i < settledCount ? visibleTurns[i] : liveTail[i - settledCount]);
  // A call with no result in the reply that runs now is running, not resultless.
  let runningAt = -1;
  for (let i = drawnCount - 1; running && i >= 0; i--) {
    const t = drawnAt(i);
    if (t.type === "assistant") runningAt = i;
    if (t.type === "assistant" || t.type === "user") break;
  }
  // Each of these moves only when a turn is added or the run starts or ends, never on a delta.
  const settledRunning = runningAt < settledCount ? runningAt : -1;
  const settledDraws = useMemo(
    () => visibleTurns.map((t) => turnDraws(t, mode, waiting)),
    [visibleTurns, mode, waiting],
  );
  const settledKeys = useMemo(() => new Set(turnKeyList), [turnKeyList]);
  const tailKeys = useMemo(
    () =>
      liveTail.map((t, j) => {
        if (j === 0 && replaced) return turnKeyList[turnKeyList.length - 1];
        const k = turnKey(t) ?? `live#${j}`;
        return settledKeys.has(k) ? `${k}#live` : k;
      }),
    [liveTail, replaced, turnKeyList, settledKeys],
  );
  const { open: findOpen, openBar: findOpenBar, close: findClose } = find;
  // Right-click menu for a turn — the same actions as its ⋯ menu.
  const turnMenu = useContextMenu<RenderedTurn>();
  const openTurnMenu = turnMenu.open;
  // Stable handlers so the memoized <Turn>s don't re-render needlessly.
  // useEditor's methods are useCallback([])-stable, and sourcePath is stable.
  // A fork mints a derived session — the same work, continued — so it
  // inherits the source's tags. Tags only: an alias
  // would give two sessions one name, and a note is about THAT session. A failed
  // op returns null, and an untagged source writes nothing.
  // Read the source via a ref so inheritTags — and thus the handlers below,
  // which are props of memoized Turns (see the identity note above) — stay
  // identity-stable: `meta` changes on any tag edit, and the context's
  // setSessionTags is rebuilt on every provider render.
  const tagSrcRef = useRef({ meta, id: session.id, setSessionTags, toggleBookmark });
  tagSrcRef.current = { meta, id: session.id, setSessionTags, toggleBookmark };
  // Stable via the ref for the same reason as inheritTags: context methods are
  // rebuilt every provider render, and this is a prop of memoized Turns.
  const handleToggleBookmark = useCallback((uuid: string, uuids: string[]) => {
    const { id, meta: m, toggleBookmark: tb } = tagSrcRef.current;
    for (const u of bookmarkToggles(uuid, uuids, m.sessions[id]?.bookmarks ?? [])) tb(id, u);
  }, []);
  const [imageCopy, flashImageCopy, holdImageCopy] = useFlash<ImageCopy>(1500);
  // One capture at a time: overlapping ones would race for the pasteboard and the shared status slot.
  const imageCopyBusy = useRef(false);
  const handleCopyImage = useCallback(async (uuid: string) => {
    if (imageCopyBusy.current) return;
    const node = turnsRef.current?.querySelector<HTMLElement>(`[data-msg-uuids~="${uuid}"]`);
    if (!node) return;
    imageCopyBusy.current = true;
    holdImageCopy({ uuid, state: "busy" });
    let next: ImageCopy;
    try {
      await invoke("copy_image_png", await captureTurn(node));
      next = { uuid, state: "done" };
    } catch (e) {
      next = { uuid, state: "error", error: e instanceof Error ? e.message : String(e) };
    }
    imageCopyBusy.current = false;
    flashImageCopy(next);
  }, [flashImageCopy, holdImageCopy]);
  const inheritTags = useCallback((newId: string | undefined) => {
    const { meta: m, id, setSessionTags: set } = tagSrcRef.current;
    const tags = entryTags(m.sessions[id]);
    if (newId && tags.length > 0) set(newId, tags);
  }, []);
  // Through a ref, like inheritTags: handleFork is a prop of memoized Turns and must keep its identity.
  const openIdRef = useRef(onOpenSessionId);
  openIdRef.current = onOpenSessionId;
  // Through a ref too: the parent passes a fresh one on every render, which is every delta while a reply streams.
  const openSessionRef = useRef(onOpenSession);
  openSessionRef.current = onOpenSession;
  const openForked = useCallback((s: SessionSummary, messageId?: string) => openSessionRef.current?.(s, messageId), []);
  const canOpen = !!onOpenSession;
  const handleFork = useCallback(
    async (forkUuid: string) => {
      const res = await editor.fork(sourcePath, forkUuid);
      inheritTags(res?.new_session_id);
      // A fork keeps the forked message's timestamps, so it sorts among old sessions; opening it scrolls the sidebar there.
      if (res) openIdRef.current?.(res.new_session_id);
    },
    [editor.fork, sourcePath, inheritTags],
  );

  // A different session means different turn indices: drop the bar's state. Declared before the jump effect
  // (`useTranscriptJump`), whose find result opens the bar in the same commit.
  useEffect(() => {
    findClose();
  }, [session.id, findClose]);

  // ⌘F opens/refocuses the in-session find bar (Zed's buffer search; ⌘⇧F is
  // the global find, handled in App). Only while this tab is showing — with
  // the Terminal tab up, ⌘F would otherwise open a bar nobody can see. A text
  // selection inside the transcript seeds the query, as in Zed.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.shiftKey || e.altKey || e.key.toLowerCase() !== "f") return;
      if (!visible) return;
      e.preventDefault();
      const sel = window.getSelection();
      const inTranscript = !!sel && !!sel.anchorNode && !!turnsRef.current?.contains(sel.anchorNode);
      const text = inTranscript ? sel!.toString().trim() : "";
      findOpenBar(text && !text.includes("\n") ? text : null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [visible, findOpenBar]);

  const { jumpMiss, setJumpMiss, setRejump } = useTranscriptJump({
    sessionId: session.id,
    turns: session.turns,
    visibleTurns,
    scrollToMessage,
    visible,
    hasLane,
    marks,
    onJumpToMessage,
    findOpts: find.opts,
    findOpenBar,
    scroll,
  });

  const renderRow = useCallback(
    (turn: RenderedTurn, i: number, key: string, draws: boolean, tucked: boolean, isRunning: boolean, prev?: RenderedTurn["type"]) => {
      const forkUuid = turn.type === "user" || turn.type === "assistant" ? turn.fork_uuid : null;
      const ownUuid = turn.type === "user" || turn.type === "assistant" ? turn.uuid : null;
      const forkPending = editor.pending?.kind === "fork" && editor.pending.uuid === forkUuid;
      const row = i < visibleTurns.length ? rows.get(i) : undefined;
      const live = "live" in turn && !!turn.live;
      // A peer message continues the reply it answers: it stacks under it like a tool row, not like a new turn.
      const stacked = turn.type === "peer_message" && (prev === "peer_message" || prev === "assistant");
      return (
        <Fragment key={key}>
          <div className={!draws ? "hidden" : stacked ? "-mt-3" : undefined} onContextMenu={live ? undefined : (e) => openTurnMenu(e, turn)}>
            <Turn
              turn={turn}
              turnIndex={i}
              onFork={handleFork}
              bookmarked={!!row?.bookmarked}
              onToggleBookmark={handleToggleBookmark}
              forkPending={forkPending}
              imageCopy={imageCopy && imageCopy.uuid === ownUuid ? imageCopy : null}
              onCopyImage={handleCopyImage}
              revealedKeys={find.revealedKeys}
              mode={mode}
              modeSeq={modeSeq}
              waiting={waiting}
              running={isRunning}
              tucked={tucked}
            />
          </div>
          {row && row.refs.length > 0 && canOpen && <ForkMarker refs={row.refs} onOpen={openForked} />}
          {row?.origin && canOpen && <ForkOrigin origin={row.origin} onOpen={openForked} />}
        </Fragment>
      );
    },
    [editor.pending, visibleTurns.length, rows, openTurnMenu, handleFork, handleToggleBookmark, imageCopy, handleCopyImage, find.revealedKeys, mode, modeSeq, waiting, canOpen, openForked],
  );
  // The settled rows are built when the file's turns change, not per delta: the stream's rows go after them.
  const settledRows = useMemo(() => {
    const out: ReactNode[] = [];
    for (let i = 0; i < settledCount; i++) {
      const tucked = i > 0 && visibleTurns[i - 1].type === "assistant" && settledDraws[i - 1];
      out.push(renderRow(visibleTurns[i], i, turnKeyList[i], settledDraws[i], tucked, i === settledRunning, visibleTurns[i - 1]?.type));
    }
    return out;
  }, [renderRow, visibleTurns, settledCount, turnKeyList, settledDraws, settledRunning]);
  let drawnRows = settledRows;
  if (liveTail.length > 0) {
    let prevDraws = settledCount > 0 && settledDraws[settledCount - 1];
    const tailRows = liveTail.map((turn, j) => {
      const i = settledCount + j;
      const draws = turnDraws(turn, mode, waiting);
      const tucked = drawnAt(i - 1)?.type === "assistant" && prevDraws;
      prevDraws = draws;
      return renderRow(turn, i, tailKeys[j], draws, tucked, i === runningAt, drawnAt(i - 1)?.type);
    });
    // One keyed list, so a turn the file hands over keeps its element.
    drawnRows = [...settledRows, ...tailRows];
  }

  const { stats } = session;
  const imageCtx = useImagePathCtx(session.id, session.turns, stats.cwd);
  const agentEfforts = useAgentEfforts(session.source_path, session.turns);
  const names = useMemo(() => sessionNames(session.turns), [session.turns]);

  return (
    <ImagePathContext.Provider value={imageCtx}>
    <AgentEffortsContext.Provider value={agentEfforts}>
    <SessionNamesContext.Provider value={names}>
    <div className="relative flex flex-col h-full" {...pane}>
      <TranscriptHeader
        session={session}
        name={name}
        prompt={prompt}
        note={metaEntry?.note}
        visible={visible}
        onViewTree={onViewTree}
        mode={mode}
        setMode={setMode}
        tabs={tabs}
      />

      {findOpen && (
        <FindBar
          query={find.query}
          setQuery={find.setQuery}
          opts={find.opts}
          setOpts={find.setOpts}
          count={find.count}
          activeIndex={find.activeIndex}
          error={find.error}
          focusNonce={find.focusNonce}
          onNext={find.next}
          onPrev={find.prev}
          onGoto={find.goTo}
          onClose={find.close}
          onSearchAll={() => onOpenFind?.(session.id, find.query)}
        />
      )}

      {viewingBranch && (
        <div className="mx-4 mb-2 px-3 py-2 rounded border border-[var(--color-accent)] bg-[var(--color-surface)] text-xs flex items-center justify-between gap-3">
          <span className="text-[var(--color-text-dim)]">
            Showing a branch this session rewound away from. It ends here, and new turns go to the current branch.
          </span>
          <button
            onClick={onExitBranch}
            className="shrink-0 px-2 py-1 rounded border border-[var(--color-border)] hover:border-[var(--color-accent)]"
          >
            Back to current
          </button>
        </div>
      )}

      {jumpMiss && (
        <div className="mx-4 mb-2 px-3 py-2 rounded border border-[var(--color-border)] bg-[var(--color-surface)] text-xs flex items-center justify-between gap-3">
          <span className="text-[var(--color-text-dim)]">
            {jumpMiss === "mode-hidden"
              ? `That message is hidden by ${mode.name} mode.`
              : "That message is on a branch this session rewound away from."}
          </span>
          <div className="flex items-center gap-2 shrink-0">
            {jumpMiss === "mode-hidden" && (
              <button
                onClick={() => {
                  setMode(DEFAULT_MODE.id);
                  setRejump((r) => r + 1);
                }}
                className="px-2 py-1 rounded border border-[var(--color-border)] hover:border-[var(--color-accent)]"
              >
                Show in Default mode
              </button>
            )}
            {jumpMiss === "off-path" && onShowBranch && scrollToMessage && (
              <button
                onClick={() => onShowBranch(scrollToMessage.uuid)}
                className="px-2 py-1 rounded border border-[var(--color-border)] hover:border-[var(--color-accent)]"
              >
                Show this branch
              </button>
            )}
            <button
              onClick={() => setJumpMiss(null)}
              className="text-[var(--color-text-dim)] hover:text-[var(--color-text)]"
            >
              dismiss
            </button>
          </div>
        </div>
      )}

      {/* Turns (wrapped so the find gutter can overlay the scroller's edge) */}
      {/* The pane below the header: the dock's height caps are fractions of it (cqh). */}
      <div className="flex flex-1 min-h-0 flex-col [container-type:size]">
      <div className="relative flex-1 min-h-0">
      <div
        ref={turnsRef}
        tabIndex={-1}
        className="chat-scroller no-native-scrollbar h-full overflow-y-auto overflow-x-hidden pl-4 pr-5 pt-4 pb-10 outline-none"
        style={hasLane ? { paddingRight: `calc(var(--spacing) * 5 + ${LANE_PX}px)` } : undefined}
      >
        {/* The last turn keeps the gap below it that every other turn has, as a margin its own folds into. */}
        <div ref={contentRef} className="space-y-4 [&>:last-child]:mb-4">
        {editor.result && (
          <CommitResultBanner result={editor.result} onDismiss={editor.dismiss} />
        )}
        {editor.error && (
          <div className="text-[var(--color-error)] text-xs mb-2">{editor.error}</div>
        )}
        {drawnRows}
        </div>
        <div ref={bottomRef} />
      </div>

      <CustomScrollbar scrollerRef={turnsRef} contentKey={visibleTurns.length} />
      {hasLane && onJumpToMessage && (
        <MarkLane
          scrollerRef={turnsRef}
          marks={marks}
          titles={markTitles}
          contentKey={visibleTurns.length}
          visible={visible}
          dimmed={findOpen}
          onActivate={(m) => onJumpToMessage(m.target)}
        />
      )}

      {/* Overview ruler: every find match's position, active one brighter.
          pointer-events-none so the scrollbar underneath stays usable. */}
      {findOpen && find.marks.length > 0 && (
        <div className="absolute inset-y-0 right-0 w-[10px] pointer-events-none z-[var(--z-lane)]">
          {find.marks.map((m, i) => (
            <div
              key={i}
              className="absolute rounded-sm"
              style={{
                top: `${m.top * 100}%`,
                right: m.active ? 0 : 1,
                width: m.active ? 9 : 6,
                height: m.active ? 4 : 3,
                backgroundColor: m.active ? "var(--color-find-active)" : "var(--color-system)",
                opacity: m.active ? 1 : 0.55,
              }}
            />
          ))}
        </div>
      )}

      {/* Jump to top / latest, absolute so they take no layout. ↑ shows whenever scrolled away from the top
          (including at the bottom); ↓ shows when away from the bottom; a column keeps ↓ in place when ↑ sits above it. */}
      {(!atTop || !atBottom) && (
        <div
          className="chat-jump absolute bottom-4 z-[var(--z-lane)] flex flex-col gap-2"
          style={{ "--lane": hasLane ? `${LANE_PX}px` : "0px" } as CSSProperties}
        >
          {!atTop && (
            <button
              onClick={jumpToTop}
              title="Scroll to top"
              aria-label="Scroll to top"
              className="flex h-8 w-8 items-center justify-center rounded-full border border-[var(--color-border)] bg-[var(--color-surface)] text-[var(--color-text-dim)] shadow-md transition-colors hover:border-[var(--color-accent)] hover:text-[var(--color-accent)] cursor-pointer"
            >
              <ArrowUp size={16} strokeWidth={1.75} />
            </button>
          )}
          {!atBottom && (
            <button
              onClick={jumpToLatest}
              title="Scroll to latest"
              aria-label="Scroll to latest"
              className="flex h-8 w-8 items-center justify-center rounded-full border border-[var(--color-border)] bg-[var(--color-surface)] text-[var(--color-text-dim)] shadow-md transition-colors hover:border-[var(--color-accent)] hover:text-[var(--color-accent)] cursor-pointer"
            >
              <ArrowDown size={16} strokeWidth={1.75} />
            </button>
          )}
        </div>
      )}
      </div>
      {footer}
      </div>

      {turnMenu.menu && (
        <ContextMenu x={turnMenu.menu.x} y={turnMenu.menu.y} onClose={turnMenu.close}>
          {(() => {
            const turn = turnMenu.menu!.target;
            // Same actions as the per-turn ⋯ menu, on the turns that have
            // a uuid to address (system lines and dividers have none).
            if (turn.type !== "user" && turn.type !== "assistant") {
              return <div className="px-3 py-1.5 text-[11px] text-[var(--color-text-dim)]">No actions</div>;
            }
            const item = (label: string, onClick: () => void, disabled = false) => (
              <button
                role="menuitem"
                className={menuItemClass}
                disabled={disabled}
                onClick={() => {
                  turnMenu.close();
                  onClick();
                }}
              >
                {label}
              </button>
            );
            return (
              <>
                {item("Fork from here", () => handleFork(turn.fork_uuid))}
                {item(turn.uuids.some((u) => bookmarkSet.has(u)) ? "Remove bookmark" : "Bookmark", () =>
                  handleToggleBookmark(turn.uuid, turn.uuids),
                )}
                {item("Copy as image", () => handleCopyImage(turn.uuid), imageCopy?.state === "busy")}
              </>
            );
          })()}
        </ContextMenu>
      )}

    </div>
    </SessionNamesContext.Provider>
    </AgentEffortsContext.Provider>
    </ImagePathContext.Provider>
  );
}
