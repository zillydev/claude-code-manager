import { useState, useEffect, useRef } from "react";
import type { Provider, SessionSummary } from "../types";
import Spinner from "./Spinner";
import { ChevronsLeft, Settings as SettingsIcon, X } from "lucide-react";
import { useContextMenu } from "./ContextMenu";
import SessionFilters from "./SessionFilters";
import TagEditor from "./TagEditor";
import NoteEditor from "./NoteEditor";
import TagManager from "./TagManager";
import GlobalFind from "./GlobalFind";
import OpenSessionsPane from "./OpenSessionsPane";
import BookmarkBrowser from "./BookmarkBrowser";
import SidebarTabs, { type SidebarTab } from "./sidebar/SidebarTabs";
import NewSessionButton from "./sidebar/NewSessionButton";
import SortBar from "./sidebar/SortBar";
import SessionRow, { type RowActions } from "./sidebar/SessionRow";
import SessionContextMenu from "./sidebar/SessionContextMenu";
import SelectionFooter from "./sidebar/SelectionFooter";
import { useSessionMeta } from "../hooks/useSessionMeta";
import { useSessionList } from "../hooks/useSessionList";
import { useSessionLineage } from "../hooks/useSessionLineage";
import { useSessionSelection } from "../hooks/useSessionSelection";
import { sessionTitle } from "../lib/sessionMeta";
import { copyText } from "../lib/clipboard";
import { sessionLink } from "../lib/sessionLink";
import { useOpenSessions } from "../hooks/useOpenSessions";
import type { LiveActivity } from "../hooks/useActivity";
import { useFlash } from "../hooks/useFlash";

export { relativeTime } from "./sidebar/SessionRow";

interface Props {
  sessions: SessionSummary[];
  loading: boolean;
  activeId: string | null;
  /** Whether THIS window has focus — an unseen window doesn't count as read. */
  windowFocused: boolean;
  activity: Map<string, LiveActivity>;
  /** Open a session; with a message uuid, scrolled to + flashing that message. */
  onSelect: (s: SessionSummary, messageUuid?: string, term?: string) => void;
  /** Open a session claude hasn't written yet, whose terminal starts in `cwd`. */
  onOpenNew: (s: SessionSummary, cwd: string) => void;
  onCollapse: () => void;
  /** Deletes these sessions (one, from a row's menus, or a ⌘/⇧-click selection). */
  onDelete: (sessions: SessionSummary[]) => void | Promise<void>;
  /** Creates the session and resolves with its new id (so we can tag it). */
  onNewSession: (cwd: string, provider: Provider) => Promise<string>;
  onViewTree: (s: SessionSummary) => void;
  onOpenSettings: () => void;
  /** Which sidebar pane is showing (Obsidian-style icon tabs). */
  tab: SidebarTab;
  onTabChange: (t: SidebarTab) => void;
  /** Focus/prefill request for the find pane (see GlobalFind.activate). */
  findActivate: { q: string | null; n: number };
}

export default function Sidebar({
  sessions,
  loading,
  activeId,
  windowFocused,
  activity,
  onSelect,
  onOpenNew,
  onCollapse,
  onDelete,
  onNewSession,
  onViewTree,
  onOpenSettings,
  tab,
  onTabChange,
  findActivate,
}: Props) {
  const { meta, setAlias } = useSessionMeta();
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [draftAlias, setDraftAlias] = useState("");
  const [tagsFor, setTagsFor] = useState<SessionSummary | null>(null);
  const [noteFor, setNoteFor] = useState<SessionSummary | null>(null);
  // The row whose link was just copied; its time label confirms, since the menu closes on click.
  const [linkCopiedId, flashLinkCopied] = useFlash<string>(1200);
  const copyLink = (id: string) =>
    copyText(sessionLink(id)).then(
      () => flashLinkCopied(id),
      (err) => console.error("copy link failed:", err),
    );
  // Right-click menu for a row — the ⋯ menu's actions plus the ones that only
  // make sense from a pointer (open in terminal, copy ids, reveal in Finder).
  const rowMenu = useContextMenu<SessionSummary>();
  // Two-step delete, as in the ⋯ menu: a context menu is easy to hit by accident.
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [manageTags, setManageTags] = useState(false);
  const list = useSessionList(sessions, meta, activity);
  const { sorted, sortedIds } = list;
  // Keep the active row visible. A session opened from the ⚑/🔍 panes (or the
  // lineage tree) is often far down the list; when you switch back to Sessions
  // the row should already be in view. Keyed on activeId only, so a manual
  // scroll away isn't fought — it re-centers only when the selection changes.
  // The pane may be display:none at that moment (another tab showing); a
  // scrollIntoView on a hidden element is a no-op, so also re-run when the
  // pane becomes visible. Centered (not "nearest") so the row lands mid-pane
  // with its neighbours around it, rather than pinned to an edge.
  const listRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!activeId || tab !== "sessions") return;
    const el = listRef.current?.querySelector<HTMLElement>(
      `[data-session-id="${activeId}"]`,
    );
    el?.scrollIntoView({ block: "center" });
  }, [activeId, tab]);

  const [deletingId, setDeletingId] = useState<string | null>(null);
  const [hoveredId, setHoveredId] = useState<string | null>(null);
  const { byId, childrenBySource, copiedChildrenBySource, relatedIds } = useSessionLineage(sessions, hoveredId);

  const open = useOpenSessions(sessions, activity);
  const sel = useSessionSelection(sorted, sortedIds, activeId, listRef, onDelete);

  const actions: RowActions = {
    rename: (s) => {
      const entry = meta.sessions[s.id];
      setDraftAlias(entry?.alias ?? "");
      setRenamingId(s.id);
    },
    editTags: setTagsFor,
    editNote: setNoteFor,
    copyLink,
  };
  const deleteRow = async (s: SessionSummary) => {
    setDeletingId(s.id);
    try {
      await onDelete([s]);
    } finally {
      setDeletingId(null);
    }
  };

  return (
    <aside className="flex flex-col flex-1 border-r border-[var(--color-border)] bg-[var(--color-surface)] overflow-hidden">
      {/* Panes below hide with display:none rather than unmounting, so search
          results / previews survive tab switches. */}
      <SidebarTabs tab={tab} onTabChange={onTabChange} openRows={open.rows} />

      <div
        className="flex flex-col flex-1 min-h-0"
        style={{ display: tab === "sessions" ? undefined : "none" }}
      >
      {/* Search */}
      <div className="p-2 border-b border-[var(--color-border)] space-y-1.5">
        <div className="flex gap-1.5">
          {/* relative: hosts the clear-✕ inside the field's right edge. */}
          <div className="relative flex-1">
            <input
              type="text"
              value={list.textFilter}
              onChange={(e) => list.setTextFilter(e.target.value)}
              placeholder="Filter sessions…"
              className="w-full bg-[var(--color-bg)] text-[var(--color-text)] pl-2 pr-6 py-1 rounded text-xs border border-[var(--color-border)] outline-none focus:border-[var(--color-accent)]"
            />
            {list.textFilter && (
              <button
                // Same path as typing: also clears the deep-search hits/spinner.
                onClick={() => list.setTextFilter("")}
                title="Clear filter"
                className="absolute right-1 top-1/2 -translate-y-1/2 flex items-center px-1 text-[var(--color-text-dim)] hover:text-[var(--color-text)]"
              >
                <X size={12} strokeWidth={2} />
              </button>
            )}
          </div>
          <button
            onClick={onOpenSettings}
            className="flex items-center px-1.5 py-1 rounded text-[var(--color-text-dim)] hover:text-[var(--color-accent)] hover:bg-[var(--color-surface-hover)]"
            title="Settings (⌘,)"
          >
            <SettingsIcon size={15} strokeWidth={1.75} />
          </button>
          <button
            onClick={onCollapse}
            className="flex items-center px-1.5 py-1 rounded text-[var(--color-text-dim)] hover:text-[var(--color-accent)] hover:bg-[var(--color-surface-hover)]"
            title="Collapse sidebar (⌘B)"
          >
            <ChevronsLeft size={15} strokeWidth={1.75} />
          </button>
        </div>

        {/* Filters row */}
        <div className="relative flex gap-1 flex-wrap items-center">
          <NewSessionButton
            selectedCwd={list.selectedCwd}
            tagFilter={list.tagFilter}
            onNewSession={onNewSession}
            onOpenSettings={onOpenSettings}
          />
          <SessionFilters
            groups={list.projectMenuGroups}
            project={list.filter}
            setProject={list.setFilter}
            projectCwd={list.selectedCwd}
            dateRange={list.dateRange}
            setDateRange={list.setDateRange}
            provider={list.providerFilter}
            setProvider={list.setProviderFilter}
            tagFilter={list.tagFilter}
            setTagFilter={list.setTagFilter}
            meta={meta}
            onManageTags={() => setManageTags(true)}
          />
        </div>
      </div>

      <SortBar sortField={list.sortField} sortDir={list.sortDir} toggleSort={list.toggleSort} />

      {/* Session list */}
      <div
        ref={listRef}
        className="flex-1 overflow-y-auto"
      >
        {loading && sessions.length === 0 ? (
          <div className="p-4 flex items-center gap-2 text-[var(--color-text-dim)] text-sm">
            <Spinner /> Loading…
          </div>
        ) : sorted.length === 0 ? (
          <div className="p-4 text-[var(--color-text-dim)] text-sm">
            No sessions found
          </div>
        ) : (
          sorted.map((s) => (
            <SessionRow
              key={s.id}
              s={s}
              meta={meta}
              activeId={activeId}
              windowFocused={windowFocused}
              act={activity.get(s.id)}
              picked={sel.selection.ids.has(s.id)}
              related={!!relatedIds?.has(s.id)}
              renaming={
                renamingId === s.id
                  ? {
                      draft: draftAlias,
                      setDraft: setDraftAlias,
                      save: () => {
                        setAlias(s.id, draftAlias); // trimmed-empty clears
                        setRenamingId(null);
                      },
                      cancel: () => setRenamingId(null),
                    }
                  : null
              }
              linkCopied={linkCopiedId === s.id}
              deleting={deletingId === s.id}
              forks={childrenBySource.get(s.id)}
              copies={copiedChildrenBySource.get(s.id)}
              byId={byId}
              actions={actions}
              onContextMenu={(e) => {
                setConfirmDelete(false);
                rowMenu.open(e, s);
              }}
              setHoveredId={setHoveredId}
              onPick={(toggle) => sel.pick(s.id, toggle)}
              onOpen={() => {
                sel.clear();
                onSelect(s);
              }}
              onSelect={onSelect}
              onViewTree={onViewTree}
              onDelete={() => deleteRow(s)}
            />
          ))
        )}
      </div>

      <SelectionFooter sel={sel} shown={sorted.length} total={sessions.length} />

      {rowMenu.menu && (
        <SessionContextMenu
          menu={rowMenu.menu}
          onClose={rowMenu.close}
          sel={sel}
          actions={actions}
          confirmDelete={confirmDelete}
          setConfirmDelete={setConfirmDelete}
          onDelete={onDelete}
        />
      )}

      {tagsFor && (
        <TagEditor
          sessionId={tagsFor.id}
          title={sessionTitle(meta, tagsFor.id, tagsFor.title)}
          onClose={() => setTagsFor(null)}
        />
      )}
      {noteFor && (
        <NoteEditor
          sessionId={noteFor.id}
          title={sessionTitle(meta, noteFor.id, noteFor.title)}
          onClose={() => setNoteFor(null)}
        />
      )}
      {manageTags && <TagManager onClose={() => setManageTags(false)} />}
      </div>
      <div
        className="flex-1 min-h-0"
        style={{ display: tab === "bookmarks" ? undefined : "none" }}
      >
        <BookmarkBrowser sessions={sessions} onOpen={(s, uuid) => onSelect(s, uuid)} />
      </div>
      <div
        className="flex flex-col flex-1 min-h-0"
        style={{ display: tab === "find" ? undefined : "none" }}
      >
        <GlobalFind
          sessions={sessions}
          activate={findActivate}
          onOpen={(s, uuid, term) => onSelect(s, uuid, term)}
        />
      </div>
      <div
        className="flex flex-col flex-1 min-h-0"
        style={{ display: tab === "open" ? undefined : "none" }}
      >
        <OpenSessionsPane rows={open.rows} onClose={open.close} onOpen={(s, cwd) => (cwd ? onOpenNew(s, cwd) : onSelect(s))} />
      </div>
    </aside>
  );
}
